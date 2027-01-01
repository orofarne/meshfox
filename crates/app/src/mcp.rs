//! `meshfox mcp` — an MCP stdio server for AI agents (see TODO.canvas.md's
//! "MCP-сессия"/"Несколько канвасов в одном MCP-сервере?" nodes). Takes no
//! arguments: whatever directory it's started in becomes its root. One
//! process: [`MeshfoxMcpRoot`] is what a host launches, and it keeps a
//! registry of open canvases, one [`CanvasCtx`] each.
//!
//! A `CanvasCtx` owns no canvas file and does no editing itself — every read
//! and every edit goes to that canvas's **worker** (`meshfox view`, found or
//! started through `coordinator`), which owns the file and is shared with the
//! web UI, the TUI and the CLI. What a context does own is the little state
//! the worker does not: the debug shells this server started
//! (`debug_start`/`debug_send`/`debug_stop`, a persistent `bash` kept alive in
//! a node/block's own resolved cwd/env, so state between calls survives the
//! way a one-shot `meshfox run` never could) and the last worker port it
//! talked to, so `canvas_list` can ask whether that worker still answers.
//!
//! Calls on one canvas run one at a time ([`CanvasCtx::call_lock`]); calls on
//! different canvases never wait for each other. Every call has a deadline, so
//! a hung worker costs one call an honest error rather than the session. The
//! worker is shared with other clients, so a hung one is reported, never
//! killed. A canvas that sat idle is dropped from the registry (ending its
//! debug shells) and is reopened by the next call.
//!
//! `canvas_open` only ever resolves paths under the **root directory** — the
//! canonicalized directory `meshfox mcp` was started in — rejecting anything
//! that escapes it (`..`, an absolute path elsewhere, a symlink pointing
//! out). A canvas id is that file's path relative to the root; opening an
//! already-open file just returns the same id.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use meshfox_core::Canvas;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ServerCapabilities, ServerConfig};
use rmcp::{tool, tool_handler, tool_router, ErrorData, ServerHandler, ServiceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Mutex;

const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const DEFAULT_SWEEP_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// How long an open canvas may go without a call before it is dropped from
/// the registry (ending its debug shells; the next call reopens it, see
/// `MeshfoxMcpRoot::lookup`). `MESHFOX_MCP_IDLE_SECS` overrides it — a test
/// hook, same spirit as `MESHFOX_TEST_UNTOUCHED_TIMEOUT_SECS`, so the idle
/// path can be exercised without waiting half an hour.
fn idle_timeout() -> Duration {
    env_secs("MESHFOX_MCP_IDLE_SECS").unwrap_or(DEFAULT_IDLE_TIMEOUT)
}

/// How often the sweep looks for idle canvases. `MESHFOX_MCP_SWEEP_SECS`
/// overrides it (test hook).
fn sweep_interval() -> Duration {
    env_secs("MESHFOX_MCP_SWEEP_SECS").unwrap_or(DEFAULT_SWEEP_INTERVAL)
}

/// What a canvas's call says when its worker is the one not answering.
const WORKER_UNRESPONSIVE: &str = "its worker is not answering";

/// How long one tool call may take before it is abandoned. A backstop: the
/// calls to the worker have their own time limits, and `debug_send`/`run`
/// manage a command timeout of their own. Generous, since a call may first
/// have to find or start a worker (up to 31 s: two tries of the coordinator's
/// 15 s) and then wait on it (up to 60 s). `MESHFOX_MCP_CALL_DEADLINE_SECS`
/// overrides every deadline (test hook).
fn call_deadline(own_budget: Option<Duration>) -> Duration {
    if let Some(overridden) = env_secs("MESHFOX_MCP_CALL_DEADLINE_SECS") {
        return overridden;
    }
    match own_budget {
        Some(budget) => budget + Duration::from_secs(60),
        None => Duration::from_secs(90),
    }
}

/// How long a `run` call lets its chain run before killing the step that is
/// still going: the call's own `timeout_ms`, default 10 minutes, at most an
/// hour (the call's deadline is this plus a minute — see `call_deadline`).
/// The longest a service may take to stop (`stop_timeout` caps at an hour).
const SERVICE_STOP_BUDGET: Duration = Duration::from_secs(3600);
const DEFAULT_RUN_TIMEOUT_MS: u64 = 600_000;
/// How many invocations `logs` lists when `limit` isn't given.
const DEFAULT_LOGS_LIST_LIMIT: usize = 20;
const MAX_RUN_TIMEOUT_MS: u64 = 3_600_000;
/// Per step, the tail of its output kept in a `run` result.
const RUN_OUTPUT_CAP_BYTES: usize = 20_000;

fn env_secs(name: &str) -> Option<Duration> {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_secs)
}
const DEFAULT_SEND_TIMEOUT_MS: u64 = 60_000;
/// How long ending one debug shell may take when its canvas is closed.
const CANVAS_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

pub async fn run() -> Result<(), String> {
    let cwd = std::env::current_dir()
        .map_err(|e| format!("failed to resolve the current directory: {e}"))?;
    let root = cwd.canonicalize().map_err(|e| {
        format!(
            "failed to resolve {} as a root directory: {e}",
            cwd.display()
        )
    })?;
    let server = MeshfoxMcpRoot::new(root);
    server.spawn_idle_sweep();
    let registry = server.clone();
    let service = server
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| format!("failed to start MCP server: {e}"))?;
    let ended = service.waiting().await;
    // The host went away: the debug shells it started go with it.
    registry.shutdown().await;
    ended.map_err(|e| format!("MCP server ended unexpectedly: {e}"))?;
    Ok(())
}

fn invalid_params(msg: impl Into<String>) -> ErrorData {
    ErrorData::invalid_params(msg.into(), None)
}

/// Collects the argument names a tool's input schema accepts into `names`
/// (`properties`, looking through `$ref`/`allOf`/`anyOf`/`oneOf`, since a
/// `#[serde(flatten)]` field's properties land wherever `schemars` puts
/// them). Returns `true` when the schema is open — it allows extra
/// properties, or is too deep or odd to read — and nothing can be called
/// unknown.
fn collect_argument_names(
    schema: &serde_json::Value,
    root: &serde_json::Value,
    names: &mut BTreeSet<String>,
    depth: usize,
) -> bool {
    use serde_json::Value;
    let Some(object) = schema.as_object() else {
        return false;
    };
    if depth > 8 {
        return true;
    }
    if let Some(properties) = object.get("properties").and_then(Value::as_object) {
        names.extend(properties.keys().cloned());
    }
    match object.get("additionalProperties") {
        None | Some(Value::Bool(false)) => {}
        Some(_) => return true,
    }
    if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
        let target = reference
            .strip_prefix("#/")
            .and_then(|path| path.split('/').try_fold(root, |node, key| node.get(key)));
        match target {
            Some(target) => {
                if collect_argument_names(target, root, names, depth + 1) {
                    return true;
                }
            }
            None => return true,
        }
    }
    for key in ["allOf", "anyOf", "oneOf"] {
        for branch in object
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if collect_argument_names(branch, root, names, depth + 1) {
                return true;
            }
        }
    }
    false
}

/// Edit distance between two names, for the "did you mean" hint.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != *cb))
                .min(above + 1)
                .min(row[j] + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// Strict argument check: serde silently drops unknown fields (and cannot
/// refuse them next to `#[serde(flatten)]`), so a misspelled parameter such
/// as `add_tag` for `add_tags` used to run the tool with that argument
/// missing. Rejecting it up front means nothing runs on a call that wasn't
/// understood.
fn reject_unknown_arguments(
    tool: &rmcp::model::Tool,
    arguments: Option<&serde_json::Map<String, serde_json::Value>>,
) -> Result<(), ErrorData> {
    let Some(arguments) = arguments else {
        return Ok(());
    };
    let root = serde_json::Value::Object((*tool.input_schema).clone());
    let mut accepted = BTreeSet::new();
    if collect_argument_names(&root, &root, &mut accepted, 0) {
        return Ok(());
    }
    let unknown: Vec<String> = arguments
        .keys()
        .filter(|key| !accepted.contains(key.as_str()))
        .map(|key| {
            match accepted
                .iter()
                .map(|name| (edit_distance(key, name), name))
                .filter(|(distance, _)| *distance <= 2)
                .min()
            {
                Some((_, name)) => format!("\"{key}\" (did you mean \"{name}\"?)"),
                None => format!("\"{key}\""),
            }
        })
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    Err(invalid_params(format!(
        "{}: unknown parameter {}; nothing was done. Accepted parameters: {}",
        tool.name,
        unknown.join(", "),
        accepted.into_iter().collect::<Vec<_>>().join(", "),
    )))
}

// =======================================================================
// One open canvas: what a call on it needs.
// =======================================================================

/// Address of a debug session owned by the canvas worker.
enum DebugHandle {
    /// The worker's own session id (usually — but not necessarily, if a
    /// caller supplied its own — equal to this map's own key) and which
    /// port it lives on. `debug_send`/`debug_stop` must reach *this exact*
    /// worker, not whatever `coordinator::resolve` happens to return next
    /// time — resolving once at `debug_start` and remembering it here is
    /// what guarantees that.
    Remote { port: u16, session_id: String },
}

/// One open canvas. Everything the registry has to know about it *without
/// waiting for a call to finish* (busy, idle, health) is readable without
/// `call_lock`: a call holds it for as long as it runs, so anything that
/// needed it to look would stall behind a call that is stuck, which is exactly
/// when it matters.
struct CanvasCtx {
    canvas_path: PathBuf,
    sessions: Mutex<HashMap<String, DebugHandle>>,
    /// The worker this canvas last talked to, so `canvas_list` can ask whether
    /// it is still answering — without starting one if there never was one.
    last_worker_port: std::sync::Mutex<Option<u16>>,
    /// One call at a time on a canvas: held for the call's whole duration.
    call_lock: Mutex<()>,
    last_used: std::sync::Mutex<Instant>,
}

impl CanvasCtx {
    fn new(canvas_path: PathBuf) -> Self {
        Self {
            canvas_path,
            sessions: Mutex::new(HashMap::new()),
            last_worker_port: std::sync::Mutex::new(None),
            call_lock: Mutex::new(()),
            last_used: std::sync::Mutex::new(Instant::now()),
        }
    }

    fn touch(&self) {
        *self.last_used.lock().unwrap() = Instant::now();
    }

    fn idle_for(&self) -> Duration {
        self.last_used.lock().unwrap().elapsed()
    }

    /// A call is in flight right now.
    fn is_busy(&self) -> bool {
        self.call_lock.try_lock().is_err()
    }

    /// What `canvas_list` says about it: whether the worker it last talked to
    /// still answers. A worker that has exited is no problem (the next call
    /// finds or starts another), and none is started to find out; one that is
    /// there and not answering is reported — never stopped, it is shared with
    /// the web UI, the TUI and the CLI.
    async fn health(&self) -> String {
        let port = *self.last_worker_port.lock().unwrap();
        let Some(port) = port else {
            return "ok".to_string();
        };
        match crate::worker_client::ping(port).await {
            crate::worker_client::WorkerHealth::Answering => "ok".to_string(),
            crate::worker_client::WorkerHealth::Gone => {
                *self.last_worker_port.lock().unwrap() = None;
                "ok".to_string()
            }
            crate::worker_client::WorkerHealth::Unresponsive => WORKER_UNRESPONSIVE.to_string(),
        }
    }

    /// Ends every debug shell this canvas started, each within
    /// `CANVAS_CLOSE_TIMEOUT` — a hung worker must not hold up closing.
    async fn stop_debug_sessions(&self) {
        let handles: Vec<DebugHandle> =
            self.sessions.lock().await.drain().map(|(_, h)| h).collect();
        for DebugHandle::Remote { port, session_id } in handles {
            let _ = tokio::time::timeout(
                CANVAS_CLOSE_TIMEOUT,
                crate::worker_client::debug_stop(port, &session_id),
            )
            .await;
        }
    }

    async fn read_raw(&self) -> Result<String, ErrorData> {
        let port = self.worker_port().await?;
        crate::worker_client::get_canvas_raw(port)
            .await
            .map_err(|e| ErrorData::internal_error(format!("worker read failed: {e}"), None))
    }

    /// The port of this canvas's worker, starting one if none is running.
    /// A worker that did not come up in time (the coordinator gives it 15
    /// seconds and then kills it — a large canvas on a busy machine can
    /// miss that) is tried once more before the call fails: the next
    /// attempt starts a fresh one.
    async fn worker_port(&self) -> Result<u16, ErrorData> {
        let first = crate::coordinator::get_or_spawn(&self.canvas_path).await;
        let result = match first {
            Ok(port) => Ok(port),
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(500)).await;
                crate::coordinator::get_or_spawn(&self.canvas_path).await
            }
        };
        let port = result
            .map_err(|e| ErrorData::internal_error(format!("worker unavailable: {e}"), None))?;
        *self.last_worker_port.lock().unwrap() = Some(port);
        Ok(port)
    }
}

// ---------------------------------------------------------------------
// Leaf tool parameter types
// ---------------------------------------------------------------------

#[derive(Deserialize, Serialize, JsonSchema)]
struct DebugStartParams {
    /// The node whose own cwd/env this session runs in.
    node_id: String,
    /// The runnable block whose `env=` to resolve for this session's
    /// environment. Omit to use the node's sole/default block, same
    /// convention `meshfox run` uses (an explicit `default` flag, or a
    /// node with exactly one unnamed/implicitly-named block).
    #[serde(default)]
    block_name: Option<String>,
    /// Explicit values for `meshfox:var` declarations this block's `env=`
    /// references — same role as `meshfox run --var NAME=VALUE`. A
    /// `required` variable with no default and no override here comes
    /// back as a structured error (`missing_vars`), never a hang or a
    /// guess — there's no interactive terminal on the other end of this
    /// call to prompt.
    #[serde(default, deserialize_with = "meshfox_core::nullable::deserialize_map")]
    #[schemars(with = "HashMap<String, Option<String>>")]
    vars: HashMap<String, String>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct DebugSendParams {
    session_id: String,
    /// Shell code to run in this session's own shell — the same process,
    /// cwd, and exported variables every earlier `debug_send` in this
    /// session left behind.
    code: String,
    /// How long to wait for `code` to finish before giving up. On timeout
    /// the whole session is killed (`SIGTERM`, then `SIGKILL` if it's still
    /// alive shortly after) and ends — see `timed_out`/`session_ended` in
    /// the result; call `debug_start` again for a fresh one. Defaults to
    /// 60000 (one minute).
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct DebugStopParams {
    session_id: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeIdParams {
    node_id: String,
    /// Include the node's own Markdown body (its `text`, between this
    /// heading and the next) in the result. Omitted by default since most
    /// callers only want the structural metadata.
    #[serde(default)]
    include_body: bool,
    /// With `include_body`, cut each body to its first this-many characters
    /// and add `body_truncated` (how many characters were left out) to that
    /// node's result. The `body_rev` is still the revision of the *whole*
    /// body, but a truncated `body` must not be sent back through
    /// `node_body`. Omitted: whole bodies.
    #[serde(default)]
    body_limit: Option<usize>,
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct McpNodeFields {
    #[serde(default)]
    x: Option<f64>,
    #[serde(default)]
    y: Option<f64>,
    #[serde(default)]
    width: Option<f64>,
    #[serde(default)]
    height: Option<f64>,
    #[serde(default)]
    color: Option<String>,
    /// `text` (the default), `file`, `link`, `group`, or `include`.
    #[serde(default, rename = "type")]
    node_type: Option<String>,
    /// `file`-node display mode: `link` (the default), `code` (a read-only code
    /// preview) or `table` (an interactive, read-only table — needs the `duckdb` CLI).
    #[serde(default)]
    display: Option<String>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    interpreter: Option<String>,
    #[serde(default)]
    preview: Option<bool>,
    /// `true`/`false` for an explicit per-node override, `"default"` to
    /// clear it back to following the document's own default.
    #[serde(default)]
    fold: Option<String>,
    /// Override `createdAt=` (RFC3339, e.g. `2026-08-29T10:15:00Z` or with
    /// an explicit offset). Meant for backfilling/importing existing data —
    /// meshfox only stamps a fresh one automatically at creation time when
    /// the document declares the `auto-timestamps` option (off by default,
    /// see SPEC.md's "Timestamps"), so this is the only way to get a
    /// `createdAt` on a document that doesn't. Omit to leave whatever's
    /// already there untouched.
    #[serde(default, rename = "createdAt")]
    created_at: Option<String>,
}

impl McpNodeFields {
    fn into_node_meta_fields(self) -> crate::NodeMetaFields {
        crate::NodeMetaFields {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            color: self.color,
            node_type: self.node_type,
            display: self.display,
            lang: self.lang,
            interpreter: self.interpreter,
            preview: self.preview,
            fold: self.fold,
            tags: None,
            add_tag: None,
            remove_tag: None,
            created_at: self.created_at,
        }
    }
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeAddParams {
    parent_id: String,
    title: String,
    /// Sets the new node's body in the same call — the fenced code, for
    /// instance — instead of a separate follow-up `node_body` call.
    #[serde(default)]
    body: Option<String>,
    /// Comma-separated tags to give the new node.
    #[serde(default)]
    tags: Option<String>,
    #[serde(flatten)]
    fields: McpNodeFields,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeMetaParams {
    node_id: String,
    /// Clears x/y/width/height back to unset. Mutually exclusive with
    /// passing any of them in `fields`.
    #[serde(default)]
    clear_position: bool,
    /// Tags to add to the node; tags it already has stay where they are.
    /// There is deliberately no way to replace the whole tag list: a
    /// replacement written from a stale read silently drops tags someone
    /// else added in between.
    #[serde(default)]
    add_tags: Vec<String>,
    /// Tags to remove from the node; a tag it doesn't have is ignored.
    #[serde(default)]
    remove_tags: Vec<String>,
    #[serde(flatten)]
    fields: McpNodeFields,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeBodyParams {
    node_id: String,
    body: String,
    /// The `body_rev` `node_show`/`node_find` returned when you read the
    /// node's body — required. If the body has changed since, nothing is
    /// written and the error carries the current body and revision to merge
    /// against and retry with.
    base_rev: String,
    /// If the body changed since `base_rev`, three-way merge your `body`
    /// with the current one instead of refusing. A clean merge is written
    /// and the result carries `merged: true` with the body as stored (check
    /// it — a line-level merge of prose can read wrong); when your edit
    /// overlaps the other one, nothing is written and the error lists the
    /// overlapping lines and the body with conflict markers to resolve and
    /// resend against the current revision. Default false.
    #[serde(default)]
    merge: bool,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeAppendParams {
    node_id: String,
    /// Text to append after whatever's already in the node's body.
    addition: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeRmParams {
    node_id: String,
    /// Promote direct children to this node's own parent instead of
    /// deleting them too.
    #[serde(default)]
    keep_children: bool,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeMvParams {
    node_id: String,
    new_parent_id: String,
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct NodeBlockParams {
    node_id: String,
    block_name: String,
    #[serde(default)]
    rename: Option<String>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    cache: Option<bool>,
    #[serde(default)]
    always: Option<bool>,
    #[serde(default)]
    default: Option<bool>,
    #[serde(default)]
    tty: Option<bool>,
    #[serde(default)]
    autoclose: Option<bool>,
    /// See SPEC.md's "Service blocks".
    #[serde(default)]
    service: Option<bool>,
    /// Comma-separated `deps=` list, replacing the whole thing (same
    /// syntax as the fence attribute itself — bare `name` or
    /// `node-id/name`). Mutually exclusive with `clear_deps`.
    #[serde(default)]
    deps: Option<String>,
    #[serde(default)]
    clear_deps: bool,
    /// Comma-separated `env=` list, same syntax as the fence attribute.
    #[serde(default)]
    env: Option<String>,
    #[serde(default)]
    clear_env: bool,
    #[serde(default)]
    interpreter: Option<String>,
    #[serde(default)]
    clear_interpreter: bool,
    /// Replaces the fence's own code. Omit to leave the code untouched.
    #[serde(default)]
    code: Option<String>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct RunParams {
    /// Explicit user approval for this invocation's confirm-marked blocks.
    /// On confirmation-required errors, ask the user before retrying with true.
    #[serde(default)]
    confirm: bool,
    /// The node that owns the block to run.
    node_id: String,
    /// The block's `name=`. Omit it to run the node's default block (the one
    /// flagged `default`, or named like the node).
    #[serde(default)]
    block: Option<String>,
    /// Run only this block, skipping its `deps=` chain.
    #[serde(default)]
    no_deps: bool,
    /// Run every block of the chain for real, ignoring "already ran this
    /// session and hasn't changed" for this call only — for a build/test
    /// step whose result depends on files rather than on the block's own
    /// text. The results are recorded as usual; nothing is forgotten (see
    /// session_reset). Not combinable with no_deps.
    #[serde(default)]
    fresh: bool,
    /// The opposite of fresh: hold the named block itself to the same
    /// "already ran this session and hasn't changed" check a dependency gets,
    /// and skip it when it passes — so a step that declares `inputs=`/
    /// `outputs=` (an install, a build) only works when something changed.
    /// Without it a block requested by name always runs. Not combinable
    /// with fresh.
    #[serde(default)]
    skip_fresh: bool,
    /// Return as soon as the worker has accepted the chain, with its
    /// `chain_id`, instead of waiting for it to finish. The run keeps going
    /// in the worker, independent of this call and of this session; follow it
    /// with `logs` (`id` = the returned chain_id) or `stats`. timeout_ms
    /// doesn't apply to a detached run.
    #[serde(default)]
    detach: bool,
    /// Values for declared `meshfox:var`s, for this run only: they take
    /// precedence over answers, configured values and defaults, and are
    /// never stored. The environment is not read. Never for a `secret`
    /// variable — secrets are not passed through this tool.
    #[serde(default, deserialize_with = "meshfox_core::nullable::deserialize_map")]
    #[schemars(with = "HashMap<String, Option<String>>")]
    vars: HashMap<String, String>,
    /// Literal local block arguments. Required arguments must be supplied,
    /// even when their declaration carries a UI default. Never cached as vars.
    #[serde(default, deserialize_with = "meshfox_core::nullable::deserialize_map")]
    #[schemars(with = "std::collections::BTreeMap<String, Option<String>>")]
    args: std::collections::BTreeMap<String, String>,
    /// Give up after this many milliseconds, killing the step that is still
    /// running (default 600000, at most 3600000).
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct SessionResetParams {}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct FormSubmitParams {
    /// The id of the node that owns the `form` fence.
    node_id: String,
    /// The form fence's `name=`.
    block: String,
    /// Field values by variable name. Only the variables named here are
    /// sent; the form's other fields keep their current value (an earlier
    /// answer, a configured or shared value, or the default).
    /// Never for a `secret` variable — secrets are not passed through this
    /// tool.
    #[serde(default, deserialize_with = "meshfox_core::nullable::deserialize_map")]
    #[schemars(with = "std::collections::BTreeMap<String, Option<String>>")]
    values: std::collections::BTreeMap<String, String>,
    /// Wait for the `autorun` blocks the Send started and report each one's
    /// exit code and output tail (default true). With false the call
    /// returns as soon as they are started; follow them with `logs`.
    #[serde(default = "default_true")]
    wait: bool,
    /// With `wait`: give up after this many milliseconds (default 10
    /// minutes, at most an hour); a block still running then is reported
    /// as `timed_out` and left running.
    #[serde(default)]
    timeout_ms: Option<u64>,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct FormResetParams {
    /// The id of the node that owns the `form` fence.
    node_id: String,
    /// The form fence's `name=`.
    block: String,
    /// Leave the fields marked `keep` alone, as the automatic reset after a
    /// Send does. Default false: the answers of every field are forgotten.
    #[serde(default)]
    respect_keep: bool,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct BlockShowParams {
    /// The node that owns the block, as `run` takes it.
    node_id: String,
    /// The block's name; omit for the node's default block.
    #[serde(default)]
    block: Option<String>,
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct ServiceListParams {}

#[derive(Deserialize, Serialize, JsonSchema)]
struct ServiceStopParams {
    /// Service address as in `run`: the node-id path leading to the node,
    /// then the block name. A block name alone is enough when it is unique.
    selector: Vec<String>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct ServiceRestartParams {
    /// Service address as in `run`: the node-id path leading to the node,
    /// then the block name. A block name alone is enough when it is unique.
    selector: Vec<String>,
    /// Approves a block marked `confirm`. Set only after the user agreed.
    #[serde(default)]
    confirm: bool,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct ServiceLogsParams {
    /// Service address as in `run`: the node-id path leading to the node,
    /// then the block name. A block name alone is enough when it is unique.
    selector: Vec<String>,
    /// Read from this line on: the previous call's `next_seq`.
    #[serde(default)]
    since_seq: u64,
    /// At most this many of the newest lines. Default 100.
    #[serde(default)]
    tail: Option<usize>,
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct LogsParams {
    /// Block address as in `run`: the node-id path leading to the node, then
    /// the block name (or just the node id for its default block). Omit to
    /// select the latest chain.
    #[serde(default)]
    selector: Vec<String>,
    /// Select the whole chain requested for this target, not just its block.
    #[serde(default)]
    chain: bool,
    /// Select one particular chain run (its id, as listed by `list: true` or
    /// returned by a detached `run`).
    #[serde(default)]
    id: Option<i64>,
    /// Include the original output used by steps that were skipped.
    #[serde(default)]
    effective: bool,
    /// List the matching invocations, newest first, instead of one
    /// transcript: `runs` holds their summaries.
    #[serde(default)]
    list: bool,
    /// With `list`: how many of the newest invocations to return (default
    /// 20). Each comes without its `options` (the chain's full step list);
    /// read one with `id` for the whole story. `runs_total` says how many
    /// matched.
    #[serde(default)]
    limit: Option<usize>,
    /// Events up to this sequence number were already seen: pass the
    /// previous result's `next_seq` to read on (poll a running chain). A page
    /// with `more: true` has further events ready right away.
    #[serde(default)]
    since_seq: i64,
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct StatsParams {
    /// Block address as in `run`; omit for every block.
    #[serde(default)]
    selector: Vec<String>,
    /// Select the chains requested for this target, including their
    /// dependencies.
    #[serde(default)]
    chain: bool,
    /// Only invocations started since this instant: RFC3339 or a duration
    /// such as `7d`, `2w`, `1h`.
    #[serde(default)]
    since: Option<String>,
    /// Keep each block's `recent` list (its latest invocations, one entry
    /// per chain). Off by default: the aggregates (durations, outcomes, rates)
    /// are what most questions need, and the lists make the report long.
    #[serde(default)]
    include_recent: bool,
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct ListParams {}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct RenderParams {
    /// Only the render blocks of this node.
    #[serde(default)]
    node: Option<String>,
    /// Only render blocks with this `name=`.
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize, JsonSchema, Default)]
struct PruneParams {
    /// The directory to scan, relative to this server's root directory (or
    /// absolute, as long as it is under it). Default: the root itself.
    #[serde(default)]
    path: Option<String>,
    /// Also scan subdirectories (version-control and dependency directories
    /// are always skipped).
    #[serde(default)]
    recursive: bool,
    /// Actually remove what was found. Without it this only reports what
    /// would be removed. Run history and variable caches are never touched.
    #[serde(default)]
    yes: bool,
}

#[derive(Deserialize, JsonSchema, Default)]
struct EnvListParams {
    /// A directory, or one canvas file, relative to this server's root
    /// directory (or absolute, as long as it is under it). Default: the
    /// root itself.
    #[serde(default)]
    path: Option<String>,
    /// Also look in subdirectories (version-control and dependency
    /// directories are always skipped).
    #[serde(default)]
    recursive: bool,
}

#[derive(Deserialize, JsonSchema)]
struct EnvRmParams {
    /// The canvas whose environments to delete, relative to this server's
    /// root directory (or absolute, under it). The file may already be gone.
    path: String,
    /// Only the environment selected by this `name=` (default: the usual
    /// environment together with every named one).
    #[serde(default)]
    name: Option<String>,
    /// `python` (`@python_venv`) or `node` (`@node_env`); default: both.
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct CoresKillParams {
    /// The canvas whose core to stop, relative to this server's root
    /// directory (or absolute, under it). The file may already be gone.
    path: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeRenameParams {
    node_id: String,
    /// New heading text. The node's id, heading level, and body are left
    /// untouched — an id is pinned the first time it's written and never
    /// follows later title edits. (The root is always `root` unless it
    /// declares another id; a non-root node with no explicit id — its id is
    /// derived from its title — is refused: pin one first with `node_set_id`.)
    title: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeSetIdParams {
    node_id: String,
    /// The new stable id. Every `parent=`/`meshfox:edge from=` reference to
    /// the old id is rewritten exactly; `deps=` references are rewritten
    /// best-effort (plain text, not parser-validated).
    new_id: String,
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct NodeEdgesParams {
    node_id: String,
    /// Ids to add as extra parents (`meshfox:edge from="..."` lines). An
    /// edge that's already there is left exactly as it is, label and route
    /// included.
    #[serde(default)]
    add: Vec<String>,
    /// Ids to remove from the extra parents.
    #[serde(default)]
    remove: Vec<String>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeMoveParams {
    node_id: String,
    /// Move `node_id` to sit immediately before this sibling. Exactly one
    /// of `before`/`after` is required; both must share `node_id`'s own
    /// structural parent.
    #[serde(default)]
    before: Option<String>,
    /// Move `node_id` to sit immediately after this sibling.
    #[serde(default)]
    after: Option<String>,
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct NodeReorderParams {}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct UndoParams {}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct RedoParams {}

fn default_history_limit() -> usize {
    50
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct HistoryParams {
    /// How many applied steps to list, most recent first. The current
    /// redo tail (if any) is always listed in full regardless of this.
    #[serde(default = "default_history_limit")]
    limit: usize,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct HistoryGotoParams {
    /// The target step to jump to, as listed by `history`'s own `seq`
    /// field — `0` means "undo everything".
    seq: i64,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct ValidateParams {}

#[derive(Deserialize, Serialize, JsonSchema)]
struct CheckParams {}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NodeFindParams {
    /// A CSS selector matched against the canvas tree: a node is an
    /// element, each tag is a class (`.bag`), `id`/`type`/`color` are
    /// ordinary attributes (`[type="file"]`), structural nesting is DOM
    /// nesting (`#todo > .bag` for direct children, `#todo .bag` for
    /// descendants at any depth). Omit (or pass `"*"`) to match every
    /// node — useful when filtering purely by `text`/the date fields
    /// below, which AND together with this as independent predicates,
    /// not a CSS extension (CSS selectors have no substring-search or
    /// numeric-range primitives to begin with).
    #[serde(default = "default_selector")]
    selector: String,
    /// Include each match's full `node_show`-equivalent metadata instead of
    /// just its id.
    #[serde(default)]
    show: bool,
    /// With `show`, also include each match's own Markdown body. No effect
    /// without `show`, since a bare id list has no metadata to attach it to.
    #[serde(default)]
    include_body: bool,
    /// With `include_body`, cut each body to its first this-many characters
    /// and add `body_truncated` (how many characters were left out) to that
    /// node's result. The `body_rev` is still the revision of the *whole*
    /// body, but a truncated `body` must not be sent back through
    /// `node_body`. Omitted: whole bodies.
    #[serde(default)]
    body_limit: Option<usize>,
    /// Case-insensitive substring match against each node's title or body
    /// text. A match's own result carries a short `excerpt` of the
    /// matching line, so a caller doesn't need a separate `node_show` just
    /// to see why it matched.
    #[serde(default)]
    text: Option<String>,
    /// Keep only nodes `createdAt`'d at or after this instant — RFC3339
    /// (`2026-08-29T10:00:00Z`), or a relative duration ago (`7d`, `2w`,
    /// `1h`, `30m`, `45s`). A node with no `createdAt` at all never
    /// matches any of these five date fields — "unset" isn't "in range".
    #[serde(default, rename = "createdAfter")]
    created_after: Option<String>,
    /// Keep only nodes `createdAt`'d strictly before this instant. Same
    /// RFC3339-or-relative parsing as `createdAfter`.
    #[serde(default, rename = "createdBefore")]
    created_before: Option<String>,
    /// Keep only nodes `updatedAt`'d at or after this instant. Same
    /// RFC3339-or-relative parsing as `createdAfter`.
    #[serde(default, rename = "updatedAfter")]
    updated_after: Option<String>,
    /// Keep only nodes `updatedAt`'d strictly before this instant. Same
    /// RFC3339-or-relative parsing as `createdAfter`.
    #[serde(default, rename = "updatedBefore")]
    updated_before: Option<String>,
    /// Keep only nodes touched (created OR updated) at or after this
    /// instant — shorthand for "what changed recently", equivalent to
    /// `createdAfter`/`updatedAfter` together. Same RFC3339-or-relative
    /// parsing.
    #[serde(default)]
    since: Option<String>,
}

fn default_selector() -> String {
    "*".to_string()
}

fn bool_pair(v: Option<bool>) -> (bool, bool) {
    match v {
        Some(true) => (true, false),
        Some(false) => (false, true),
        None => (false, false),
    }
}

// ---------------------------------------------------------------------
// Leaf tools
// ---------------------------------------------------------------------

impl CanvasCtx {
    /// Starts a persistent debug shell in a node/block's own resolved cwd and env — state (exported vars, files written) survives across debug_send calls, unlike a one-shot `run`. Returns a session_id.
    async fn debug_start(&self, params: DebugStartParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        self.debug_start_remote(port, params).await
    }

    /// Starts the session at the worker (`POST /api/debug/start`), tracked under `DebugHandle::
    /// Remote` keyed by the *worker's own* session id (no separate local id
    /// needed on top of it). The worker itself knows the session is wanted —
    /// it keeps its debug sessions in a registry it consults before exiting,
    /// like its runs, services and `tty` sessions — so nothing here has to
    /// hold a connection open on its behalf.
    async fn debug_start_remote(
        &self,
        port: u16,
        params: DebugStartParams,
    ) -> Result<CallToolResult, ErrorData> {
        let (session_id, block_name, cwd) = crate::worker_client::debug_start(
            port,
            &params.node_id,
            params.block_name.as_deref(),
            params.vars,
        )
        .await
        .map_err(invalid_params)?;
        self.sessions.lock().await.insert(
            session_id.clone(),
            DebugHandle::Remote {
                port,
                session_id: session_id.clone(),
            },
        );
        Ok(CallToolResult::structured(json!({
            "session_id": session_id,
            "node_id": params.node_id,
            "block_name": block_name,
            "cwd": cwd,
        })))
    }

    /// Runs shell code in an already-started debug session's own shell (same process, cwd, and exported variables every earlier debug_send in this session left behind). Returns stdout, stderr, exit_code.
    async fn debug_send(&self, params: DebugSendParams) -> Result<CallToolResult, ErrorData> {
        let (port, session_id) = {
            let sessions = self.sessions.lock().await;
            match sessions.get(&params.session_id) {
                Some(DebugHandle::Remote { port, session_id }) => (*port, session_id.clone()),
                None => {
                    return Err(invalid_params(format!(
                        "no debug session {:?}",
                        params.session_id
                    )))
                }
            }
        };
        let timeout_ms = params.timeout_ms.unwrap_or(DEFAULT_SEND_TIMEOUT_MS);
        let outcome = crate::worker_client::debug_send(port, &session_id, &params.code, timeout_ms)
            .await
            .map_err(invalid_params)?;
        let (stdout, stderr, exit_code, timed_out, session_ended) = (
            outcome.stdout,
            outcome.stderr,
            outcome.exit_code,
            outcome.timed_out,
            outcome.session_ended,
        );
        if session_ended {
            self.sessions.lock().await.remove(&params.session_id);
        }
        Ok(CallToolResult::structured(json!({
            "stdout": stdout,
            "stderr": stderr,
            "exit_code": exit_code,
            "timed_out": timed_out,
            "session_ended": session_ended,
        })))
    }

    /// Stops a debug session, killing its shell and every process it started.
    async fn debug_stop(&self, params: DebugStopParams) -> Result<CallToolResult, ErrorData> {
        let removed = self.sessions.lock().await.remove(&params.session_id);
        match removed {
            Some(DebugHandle::Remote { port, session_id }) => {
                crate::worker_client::debug_stop(port, &session_id)
                    .await
                    .map_err(invalid_params)?;
                Ok(CallToolResult::structured(
                    json!({ "stopped": params.session_id }),
                ))
            }
            None => Err(invalid_params(format!(
                "no debug session {:?}",
                params.session_id
            ))),
        }
    }

    /// Reads one node's structured metadata — id, title, type, parent, children, position, color, tags, and, for a file/link node, target/display. Pass include_body to also get its Markdown body.
    async fn node_show(&self, params: NodeIdParams) -> Result<CallToolResult, ErrorData> {
        let raw = self.read_raw().await?;
        let canvas = Canvas::from_markdown(&raw).map_err(|e| invalid_params(e.to_string()))?;
        let node = canvas
            .node(&params.node_id)
            .ok_or_else(|| invalid_params(format!("no node {:?}", params.node_id)))?;
        Ok(CallToolResult::structured(node_json(
            &canvas,
            node,
            params.include_body,
            params.body_limit,
        )))
    }

    /// Adds a new child node under parent_id, as the last item in its subtree. Optionally sets its body and meta fields in the same call. Returns the new node's id.
    async fn node_add(&self, params: NodeAddParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        // Validate the tags and fields before creating anything: a bad value
        // must fail the call without leaving a half-configured node behind
        // (a retry would then create a duplicate).
        let mut meta_fields = params.fields.into_node_meta_fields();
        meta_fields.tags = params.tags;
        let update = if meta_fields.is_set() {
            Some(crate::node_update_from_fields(&meta_fields, None).map_err(invalid_params)?)
        } else {
            None
        };
        // The body goes in with the node itself — a node that doesn't exist
        // yet has no earlier body revision to be stale against.
        let new_id = crate::worker_client::create_node(
            port,
            &params.parent_id,
            &params.title,
            true,
            params.body.as_deref(),
        )
        .await
        .map_err(invalid_params)?;
        if let Some(update) = update {
            crate::worker_client::update_node(port, &new_id, &update)
                .await
                .map_err(invalid_params)?;
        }
        Ok(CallToolResult::structured(json!({ "node_id": new_id })))
    }

    /// Updates a node's position/style/type fields. Any field left unset (or absent) keeps its current value.
    async fn node_meta(&self, params: NodeMetaParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let mut meta_fields = params.fields.into_node_meta_fields();
        if !params.add_tags.is_empty() {
            meta_fields.add_tag = Some(params.add_tags.join(","));
        }
        if !params.remove_tags.is_empty() {
            meta_fields.remove_tag = Some(params.remove_tags.join(","));
        }
        if !meta_fields.is_set() && !params.clear_position {
            return Err(invalid_params(
                "node_meta: nothing to change — pass at least one of x, y, width, height, color, \
                 type, display, lang, interpreter, preview, fold, createdAt, add_tags, \
                 remove_tags or clear_position",
            ));
        }
        let mut update =
            crate::node_update_from_fields(&meta_fields, None).map_err(invalid_params)?;
        update.clear_position = params.clear_position;
        crate::worker_client::update_node(port, &params.node_id, &update)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(
            json!({ "updated": params.node_id }),
        ))
    }

    /// Replaces a node's whole Markdown body. Requires `base_rev`, the `body_rev` node_show/node_find returned when you read it; if the body changed since, nothing is written and the error carries the current body and revision so you can merge and retry. Pass `merge: true` to have the server three-way merge your text with the concurrent change instead (a clean merge is written and returned as `merged: true` with the resulting `body` and `body_rev`; overlapping edits are an error listing the conflicting lines and the body with conflict markers). To add to a body without reading it first, use node_append.
    async fn node_body(&self, params: NodeBodyParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let written = crate::worker_client::update_node_body(
            port,
            &params.node_id,
            &params.body,
            &params.base_rev,
            params.merge,
        )
        .await
        .map_err(invalid_params)?;
        // A plain write stored exactly what was sent; only a merge has
        // something the caller doesn't already have.
        let result = if written.merged {
            json!({
                "updated": params.node_id,
                "merged": true,
                "body": written.body,
                "body_rev": written.rev,
            })
        } else {
            json!({ "updated": params.node_id })
        };
        Ok(CallToolResult::structured(result))
    }

    /// Appends text to the end of a node's existing Markdown body — after whatever's already there, still before its first child's own heading — without having to read the current body back first just to resend it unchanged.
    async fn node_append(&self, params: NodeAppendParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        crate::worker_client::append_node_body(port, &params.node_id, &params.addition)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(
            json!({ "updated": params.node_id }),
        ))
    }

    /// Rewrites just one runnable fence's own attributes (and, optionally, its code) inside a node, leaving the rest of the node's body untouched.
    async fn node_block(&self, params: NodeBlockParams) -> Result<CallToolResult, ErrorData> {
        let (cache, no_cache) = bool_pair(params.cache);
        let (always, no_always) = bool_pair(params.always);
        let (default, no_default) = bool_pair(params.default);
        let (tty, no_tty) = bool_pair(params.tty);
        let (autoclose, no_autoclose) = bool_pair(params.autoclose);
        let (service, no_service) = bool_pair(params.service);
        let args = crate::BlockArgs {
            rename: params.rename.clone(),
            lang: params.lang.clone(),
            cache,
            no_cache,
            always,
            no_always,
            default,
            no_default,
            tty,
            no_tty,
            autoclose,
            no_autoclose,
            service,
            no_service,
            deps: params.deps.clone(),
            clear_deps: params.clear_deps,
            env: params.env.clone(),
            clear_env: params.clear_env,
            interpreter: params.interpreter.clone(),
            clear_interpreter: params.clear_interpreter,
            code_file: None,
        };
        let port = self.worker_port().await?;
        let update = crate::block_attrs_update_from_args(&args, params.code.as_deref())
            .map_err(invalid_params)?;
        crate::worker_client::set_block_attrs(port, &params.node_id, &params.block_name, &update)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({
            "updated": params.node_id,
            "block": params.block_name,
        })))
    }

    /// Deletes a node. By default its whole subtree goes with it; keep_children promotes its direct children to its own former parent instead.
    async fn node_rm(&self, params: NodeRmParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        crate::worker_client::remove_node(port, &params.node_id, params.keep_children)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(
            json!({ "deleted": params.node_id, "keep_children": params.keep_children }),
        ))
    }

    /// Moves a node to a new structural parent.
    async fn node_mv(&self, params: NodeMvParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        crate::node_mv_via_worker(
            port,
            &self.canvas_path,
            &params.node_id,
            &params.new_parent_id,
        )
        .await
        .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({
            "moved": params.node_id,
            "new_parent_id": params.new_parent_id,
        })))
    }

    /// Runs a runnable block (a code fence with a name=) together with its deps= chain, like `meshfox run`, and returns every step's exit code, duration and output (the tail of each, up to 20 KB), plus an overall success flag. A dependency that already ran this session and looks unchanged is skipped — pass fresh: true to run the whole chain for real this once (for builds/tests that depend on files, not on the block's text), or no_deps: true to run just this block. `cache`d output is saved into the canvas file, as with the CLI. Not for interactive (`tty`) blocks. Variables not yet resolved must be given in `vars` (never secrets). A step still running after timeout_ms (default 10 minutes) is killed.
    async fn run(&self, params: RunParams) -> Result<CallToolResult, ErrorData> {
        if params.fresh && params.no_deps {
            return Err(invalid_params(
                "fresh and no_deps can't be combined — no_deps already runs just the named block"
                    .to_string(),
            ));
        }
        if params.fresh && params.skip_fresh {
            return Err(invalid_params(
                "fresh and skip_fresh can't be combined — one forces the run, the other skips it"
                    .to_string(),
            ));
        }
        let port = self.worker_port().await?;
        let raw = crate::worker_client::get_canvas_raw(port)
            .await
            .map_err(|e| ErrorData::internal_error(format!("worker read failed: {e}"), None))?;
        let primary = Canvas::from_markdown(&raw).map_err(|e| invalid_params(e.to_string()))?;
        let canvas = meshfox_core::include::resolve(&primary, &self.canvas_path).unwrap_or(primary);
        let mut path = canvas
            .id_path_to(&params.node_id)
            .ok_or_else(|| invalid_params(format!("no node {:?}", params.node_id)))?;
        // `meshfox run a b` addresses a node's default block by giving the
        // node's own id where the block name goes (see `resolve_run_chain`).
        let name = match &params.block {
            Some(block) => block.clone(),
            None => {
                path.pop();
                params.node_id.clone()
            }
        };

        let prepared = crate::worker_client::prepare_arguments(
            port,
            &path,
            &name,
            &params.args,
            params.no_deps,
        )
        .await
        .map_err(invalid_params)?;
        let path = prepared.path;
        let name = prepared.block.ok_or_else(|| {
            invalid_params(format!(
                "missing required argument(s): {} — supply args or use a named application",
                prepared
                    .fields
                    .iter()
                    .filter(|field| !field.resolved)
                    .map(|field| field.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })?;

        let path_refs: Vec<&str> = path.iter().map(String::as_str).collect();
        if crate::chain_contains_tty(
            &self.canvas_path,
            &raw,
            &path_refs,
            &[&name],
            params.no_deps,
        ) {
            return Err(invalid_params(
                "this chain contains an interactive (`tty`) block, which needs a real terminal \
                 — run it with `meshfox run` yourself"
                    .to_string(),
            ));
        }

        let gates = crate::worker_client::confirmation_blocks(port, &path, &name, params.no_deps)
            .await
            .map_err(invalid_params)?;
        if !params.confirm && !gates.is_empty() {
            return Err(invalid_params(format!(
                "confirmation required for {} — ask the user for explicit approval, then retry with confirm: true",
                gates.join(", "))));
        }

        // Variables: only what the caller supplied for a declared, non-secret
        // variable; anything still unresolved is reported rather than asked.
        let statuses = crate::worker_client::get_vars(port, &path, &name, params.no_deps)
            .await
            .map_err(invalid_params)?;
        let mut vars = HashMap::new();
        let mut missing = Vec::new();
        for status in &statuses {
            match params.vars.get(&status.name) {
                Some(_) if status.secret => {
                    return Err(invalid_params(format!(
                        "{} is a secret variable — secrets are not passed through this tool; \
                         save it with `meshfox configure` or `meshfox secret set`, \
                         or provide it through the config's `[[env]]`",
                        status.name
                    )))
                }
                Some(value) => {
                    vars.insert(status.name.clone(), value.clone());
                }
                None if !status.resolved => missing.push(status.name.clone()),
                None => {}
            }
        }
        if !missing.is_empty() {
            return Err(invalid_params(format!(
                "missing required variable(s): {} — pass the non-secret ones in `vars`; a secret \
                 has to be saved with `meshfox configure` or `meshfox secret set`, or come from the config's `[[env]]`",
                missing.join(", ")
            )));
        }

        let mut rx = crate::worker_client::run_stream_persisted(
            port,
            &path,
            &name,
            params.no_deps,
            params.fresh,
            params.skip_fresh,
            crate::worker_client::RunInputs::values(vars),
            None,
            params.confirm,
            params.detach,
        )
        .await
        .map_err(|e| ErrorData::internal_error(format!("couldn't start the run: {e}"), None))?;

        if params.detach {
            // The worker's first word is the accepted chain's id; the chain
            // itself carries on without this call (as `meshfox run -d` does).
            return match tokio::time::timeout(Duration::from_secs(30), rx.recv()).await {
                Ok(Some(crate::worker_client::RunEvent::Started {
                    chain_id: Some(chain_id),
                    ..
                })) => Ok(CallToolResult::structured(json!({
                    "detached": true,
                    "chain_id": chain_id,
                }))),
                Ok(event) => Err(ErrorData::internal_error(
                    format!("the worker didn't accept the detached run: {event:?}"),
                    None,
                )),
                Err(_) => Err(ErrorData::internal_error(
                    "the worker didn't answer a detached run within 30 s",
                    None,
                )),
            };
        }

        let timeout_ms = params
            .timeout_ms
            .unwrap_or(DEFAULT_RUN_TIMEOUT_MS)
            .clamp(1, MAX_RUN_TIMEOUT_MS);
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        let mut report = RunReport::default();
        loop {
            let event = if report.timed_out {
                // Killed: give the worker a moment to say how it ended.
                match tokio::time::timeout(Duration::from_secs(10), rx.recv()).await {
                    Ok(event) => event,
                    Err(_) => break,
                }
            } else {
                match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Ok(event) => event,
                    Err(_) => {
                        report.timed_out = true;
                        if let Some(step) = report.running_step() {
                            let _ = crate::worker_client::kill_run(
                                port,
                                &step.node_id.clone(),
                                &step.block.clone(),
                            )
                            .await;
                        }
                        continue;
                    }
                }
            };
            let Some(event) = event else { break };
            if report.apply(event) {
                break;
            }
        }
        report.finish()
    }

    /// One runnable block: its code as written in the file (no arguments bound, no `extends` code added), language, attributes and the owning node's `body_rev`. Change it with node_block.
    async fn block_show(&self, params: BlockShowParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let canvas = crate::worker_client::get_canvas(port)
            .await
            .map_err(invalid_params)?;
        let mut path = canvas
            .id_path_to(&params.node_id)
            .ok_or_else(|| invalid_params(format!("no node {:?}", params.node_id)))?;
        // Same default-block shorthand as `run`.
        let name = match &params.block {
            Some(block) => block.clone(),
            None => {
                path.pop();
                params.node_id.clone()
            }
        };
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let view = crate::block_cmd::view(&canvas, &path, &name).map_err(invalid_params)?;
        let view = serde_json::to_value(&view)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(CallToolResult::structured(view))
    }

    /// Every service the canvas declares with its live state: status (`not_started`, `starting`, `running`, `stopping`, `restarting`, `stop_failed`, `crashed`, `stopped`), pid, uptime, CPU, memory, exit code. Start one with `run`.
    async fn service_list(&self, _params: ServiceListParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let services = crate::service_cmd::rows(port)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({ "services": services })))
    }

    async fn find_service(
        &self,
        selector: &[String],
    ) -> Result<(u16, crate::service_cmd::Row), ErrorData> {
        let port = self.worker_port().await?;
        let rows = crate::service_cmd::rows(port)
            .await
            .map_err(invalid_params)?;
        let row = crate::service_cmd::select(&rows, selector).map_err(invalid_params)?;
        Ok((port, row.clone()))
    }

    /// Reads a service's retained output (a bounded in-memory buffer). Read on by passing `next_seq` as `since_seq`; numbering restarts when `service.pid` changes.
    async fn service_logs(&self, params: ServiceLogsParams) -> Result<CallToolResult, ErrorData> {
        let (port, row) = self.find_service(&params.selector).await?;
        let page =
            crate::service_cmd::log_page(port, row, params.since_seq, params.tail.unwrap_or(100))
                .await
                .map_err(invalid_params)?;
        let page = serde_json::to_value(&page)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(CallToolResult::structured(page))
    }

    /// Stops a service and waits for its cleanup; `stopped: false` means it was not running.
    async fn service_stop(&self, params: ServiceStopParams) -> Result<CallToolResult, ErrorData> {
        let (port, row) = self.find_service(&params.selector).await?;
        let stopped = crate::service_cmd::stop(port, &row)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(
            json!({ "service": row.address(), "stopped": stopped }),
        ))
    }

    /// Restarts just this service with the parameters it was last started with (no `deps`). A block marked `confirm` needs `confirm: true`, after the user agreed.
    async fn service_restart(
        &self,
        params: ServiceRestartParams,
    ) -> Result<CallToolResult, ErrorData> {
        let (port, row) = self.find_service(&params.selector).await?;
        let pid = crate::service_cmd::restart(port, &row, params.confirm)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(
            json!({ "service": row.address(), "pid": pid }),
        ))
    }

    /// Forgets every block's "already ran this session" record, so the next run executes every block for real. Also forgets the answers for node-scoped and `ephemeral` variables and deletes `@tmp`, the canvas's scratch directory, with the files in it. Answers for other root variables and configured values stay. Finished runs stay as history; the canvas file and saved output are untouched. For a single run use run's fresh: true instead.
    async fn session_reset(
        &self,
        _params: SessionResetParams,
    ) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        crate::worker_client::reset_session(port)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({ "reset": true })))
    }

    /// Sends a `form` fence the way its Send button does: commits the given values into the session and starts every `autorun` block they reach (in the worker). Waits for those blocks (unless `wait: false`) and returns each one's exit code and output tail, with an overall `success` flag. Fields you do not send keep their current value. Unlike `run` with `vars`, what is sent changes what the form shows and what later runs see, except for `ephemeral` fields: their values serve this Send only. Also the way to answer a form a `run` is parked on (`run` then reports `status: awaiting_form`): the parked run continues in the worker. Otherwise refused while a foreground run is in progress. Not for `secret` fields.
    async fn form_submit(&self, params: FormSubmitParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let values: std::collections::HashMap<String, String> = params.values.into_iter().collect();
        let triggered =
            crate::worker_client::submit_form(port, &params.node_id, &params.block, values)
                .await
                .map_err(invalid_params)?;
        let mut runs = Vec::new();
        let mut success = true;
        if params.wait {
            let timeout_ms = params
                .timeout_ms
                .unwrap_or(DEFAULT_RUN_TIMEOUT_MS)
                .min(MAX_RUN_TIMEOUT_MS);
            let finished = crate::worker_client::wait_for_runs(
                port,
                &triggered,
                Duration::from_millis(timeout_ms),
            )
            .await;
            for mut run in finished {
                let truncated = run.output.len() > RUN_OUTPUT_CAP_BYTES;
                cap_tail(&mut run.output, RUN_OUTPUT_CAP_BYTES);
                success &= !run.timed_out && run.exit_code == Some(0);
                runs.push(json!({
                    "node_id": run.node_id,
                    "block": run.block,
                    "exit_code": run.exit_code,
                    "timed_out": run.timed_out,
                    "output": run.output,
                    "output_truncated": truncated,
                }));
            }
        } else {
            runs = triggered
                .iter()
                .map(|t| json!({ "node_id": t.node_id, "block": t.block }))
                .collect();
        }
        Ok(CallToolResult::structured(json!({
            "submitted": format!("{}/{}", params.node_id, params.block),
            "success": success,
            "autorun": runs,
        })))
    }

    /// Forgets the answers for a `form` fence's fields, so each shows its configured value, shared setting or default again. Configured values stay. Starts nothing, not even `autorun` blocks; output of blocks that already ran is left alone. Refused while a foreground run is in progress.
    async fn form_reset(&self, params: FormResetParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let cleared = crate::worker_client::reset_form(
            port,
            &params.node_id,
            &params.block,
            params.respect_keep,
        )
        .await
        .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({
            "reset": format!("{}/{}", params.node_id, params.block),
            "cleared": cleared,
        })))
    }

    /// Renames a node's heading text, leaving its id, heading level, and body untouched.
    async fn node_rename(&self, params: NodeRenameParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let update = crate::worker_client::NodeUpdate {
            title: Some(params.title.clone()),
            ..Default::default()
        };
        crate::worker_client::update_node(port, &params.node_id, &update)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({
            "renamed": params.node_id,
            "title": params.title,
        })))
    }

    /// Changes a node's id, the stable handle used for addressing, meshfox:edge/parent= references, and deps= references. Rewrites every reference it can find (best-effort for deps=). Fails if new_id is empty, contains a disallowed character, or is already used.
    async fn node_set_id(&self, params: NodeSetIdParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        crate::worker_client::rename_node_id(port, &params.node_id, &params.new_id)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({
            "old_id": params.node_id,
            "new_id": params.new_id,
        })))
    }

    /// Adds or removes extra incoming edges on a node (meshfox:edge from="..." lines) — the non-structural, non-nesting cross-references. Never replaces the whole set: `add` leaves an edge that already exists exactly as it is, `remove` drops just the ones named.
    async fn node_edges(&self, params: NodeEdgesParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        if params.add.is_empty() && params.remove.is_empty() {
            return Err(invalid_params(
                "nothing to do — pass `add` and/or `remove`".to_string(),
            ));
        }
        let update = crate::worker_client::NodeUpdate {
            edges: Some(crate::worker_client::EdgeOps {
                add: params.add.clone(),
                remove: params.remove.clone(),
            }),
            ..Default::default()
        };
        crate::worker_client::update_node(port, &params.node_id, &update)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({
            "updated": params.node_id,
            "added": params.add,
            "removed": params.remove,
        })))
    }

    /// Moves a node's whole subtree to sit immediately before or after another sibling under the same structural parent — the on-disk heading order, which is a node's only sibling order until it also has a real x/y. Exactly one of before/after is required.
    async fn node_move(&self, params: NodeMoveParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let (target_id, is_before) = match (&params.before, &params.after) {
            (Some(t), None) => (t.clone(), true),
            (None, Some(t)) => (t.clone(), false),
            (None, None) => {
                return Err(invalid_params(
                    "exactly one of before/after is required".to_string(),
                ))
            }
            (Some(_), Some(_)) => {
                return Err(invalid_params(
                    "before and after are mutually exclusive".to_string(),
                ))
            }
        };
        crate::worker_client::move_sibling(port, &params.node_id, &target_id, is_before)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({
            "moved": params.node_id,
            "position": if is_before { "before" } else { "after" },
            "target_id": target_id,
        })))
    }

    /// Reorders every parent's direct children in the file to match their canvas layout (sorted by y then x among ties) — the same resync the server runs on every web-UI save, exposed standalone for whenever positions changed by hand (or via node_meta) and the on-disk heading order should catch up.
    async fn node_reorder(&self, _params: NodeReorderParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        crate::worker_client::reorder_document(port)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(json!({ "reordered": true })))
    }

    /// Reverts the most recent still-undoable edit to this canvas — any node/edge/reorder change, from any client (web UI, CLI, another MCP call), since undo history lives with the canvas's own worker, not with whoever made the edit. A no-op (changed: false), not an error, when there's nothing left to undo — safe to call speculatively.
    async fn undo(&self, _params: UndoParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let result = crate::worker_client::undo(port)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(
            serde_json::to_value(result)
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?,
        ))
    }

    /// The mirror image of undo: reapplies the most recent still-redoable edit. A no-op (changed: false), not an error, when there's nothing left to redo — including right after any fresh edit, which always drops whatever redo history existed before it.
    async fn redo(&self, _params: RedoParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let result = crate::worker_client::redo(port)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(
            serde_json::to_value(result)
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?,
        ))
    }

    /// Lists the last `limit` applied edits plus the entire current redo tail (never capped by `limit`), each with a human-readable summary and its own seq — pass that seq to history_goto to jump straight to it, forward or backward.
    async fn history(&self, params: HistoryParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let dto = crate::worker_client::history(port, Some(params.limit))
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(
            serde_json::to_value(dto)
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?,
        ))
    }

    /// Jumps directly to a specific history step (a seq from history), in whichever direction that is from the current position — undoing or redoing as many steps as needed in one call. An unreachable or stale seq lands as far as it can rather than erroring (changed says whether anything actually moved).
    async fn history_goto(&self, params: HistoryGotoParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let result = crate::worker_client::history_goto(port, params.seq)
            .await
            .map_err(invalid_params)?;
        Ok(CallToolResult::structured(
            serde_json::to_value(result)
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?,
        ))
    }

    /// Validates that the canvas parses as well-formed meshfox — no duplicate ids, no dangling include/deps=/env=/var references, valid meshfox:option declarations, no unrecognized attribute names. Doesn't execute anything or write the file back. Returns the node count on success; a validation failure comes back as a tool error naming the specific problem, same as node_add etc. already do for a bad write.
    async fn validate(&self, _params: ValidateParams) -> Result<CallToolResult, ErrorData> {
        let raw = self.read_raw().await?;
        let node_count = crate::validate_canvas(&raw, &self.canvas_path).map_err(invalid_params)?;
        let canvas =
            meshfox_core::Canvas::from_markdown(&raw).map_err(|e| invalid_params(e.to_string()))?;
        let warnings = meshfox_core::diagnostics::warnings(&canvas)
            .map_err(|e| invalid_params(e.to_string()))?;
        Ok(CallToolResult::structured(json!({
            "ok": true,
            "node_count": node_count,
            "warnings": warnings,
        })))
    }

    /// Runs every embedded `starlark constraint` fence's Starlark contract against the document (implies validate first, over the fully include-resolved tree) and reports pass/fail per fence. Also evaluates every `starlark render` fence and lists them under `renders` (`ok: false` with the Starlark `error` for a block that fails, which makes the overall `ok` false too). Unlike validate, one constraint failing isn't a tool error — it comes back as structured data (ok: false, with that fence's own fail() messages) so a caller can inspect what's wrong without try/catch. A parse/include failure (the document doesn't even reach a checkable state) is still a tool error, same as validate's.
    async fn check(&self, _params: CheckParams) -> Result<CallToolResult, ErrorData> {
        let raw = self.read_raw().await?;
        let report = crate::check_canvas(&raw, &self.canvas_path).map_err(invalid_params)?;
        let renders: Vec<serde_json::Value> = report
            .renders
            .iter()
            .map(|r| {
                json!({
                    "node_id": r.node_id,
                    "title": r.title,
                    "label": r.result.label,
                    "ok": r.result.error.is_none(),
                    "error": r.result.error,
                })
            })
            .collect();
        Ok(CallToolResult::structured(json!({
            "ok": report.ok(),
            "results": report.constraints,
            "renders": renders,
        })))
    }

    /// Reads the saved transcript of a run from the worker's persistent run history — a finished chain's steps and their output, or (with `list: true`) the newest-first list of invocations. Follow a running chain by calling again with the previous `next_seq` as `since_seq`; a detached run's `chain_id` goes in `id`. Never starts a run.
    async fn logs(&self, params: LogsParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let mut query = vec![
            (
                "selector".to_string(),
                serde_json::to_string(&params.selector)
                    .map_err(|e| ErrorData::internal_error(e.to_string(), None))?,
            ),
            ("chain".to_string(), params.chain.to_string()),
            ("effective".to_string(), params.effective.to_string()),
            ("list".to_string(), params.list.to_string()),
            ("sinceSeq".to_string(), params.since_seq.to_string()),
        ];
        if let Some(id) = params.id {
            query.push(("id".to_string(), id.to_string()));
        }
        let page = crate::worker_client::logs(port, &query)
            .await
            .map_err(|e| invalid_params(e.message))?;
        let mut page = serde_json::to_value(&page)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        if params.list {
            compact_run_list(&mut page, params.limit.unwrap_or(DEFAULT_LOGS_LIST_LIMIT));
        }
        Ok(CallToolResult::structured(page))
    }

    /// Summarises the run history the worker still retains (not all-time execution history): per block, how many runs succeeded, failed or were skipped, and their durations. Narrow it with a block address, `chain`, or `since` (RFC3339 or a duration like `7d`).
    async fn stats(&self, params: StatsParams) -> Result<CallToolResult, ErrorData> {
        let port = self.worker_port().await?;
        let mut query = vec![
            (
                "selector".to_string(),
                serde_json::to_string(&params.selector)
                    .map_err(|e| ErrorData::internal_error(e.to_string(), None))?,
            ),
            ("chain".to_string(), params.chain.to_string()),
        ];
        if let Some(since) = params.since {
            query.push((
                "since".to_string(),
                crate::stats_cmd::since_arg(&since).map_err(invalid_params)?,
            ));
        }
        let report = crate::worker_client::stats(port, &query)
            .await
            .map_err(invalid_params)?;
        let mut report = serde_json::to_value(&report)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        if !params.include_recent {
            drop_recent(&mut report);
        }
        Ok(CallToolResult::structured(report))
    }

    /// Lists every runnable block (a code fence with a name=) as a tree path plus block name — what `run` takes as node_id/block — with the equivalent `meshfox run …` command line. Like the CLI's `list`, it reads this file only (no `include` resolution).
    async fn list(&self, _params: ListParams) -> Result<CallToolResult, ErrorData> {
        let raw = self.read_raw().await?;
        let canvas = Canvas::from_markdown(&raw).map_err(|e| invalid_params(e.to_string()))?;
        let blocks = canvas
            .list_runnable()
            .map_err(|e| invalid_params(e.to_string()))?;
        let blocks: Vec<serde_json::Value> = blocks
            .iter()
            .map(|b| {
                let name = b.block.name.as_deref().unwrap_or("?");
                json!({
                    "node_id": b.node_id,
                    "path": b.path,
                    "block": name,
                    "default": meshfox_core::fence::is_default(&b.block, &b.node_id),
                    "tty": b.block.tty,
                    "service": b.block.service,
                    "cache": b.block.cache,
                    "command": crate::run_command(&b.path, name, &b.node_id),
                })
            })
            .collect();
        Ok(CallToolResult::structured(json!({ "blocks": blocks })))
    }

    /// Evaluates the `starlark render` fences and returns the Markdown each computes — the view the web UI and TUI show under its `starlark · name` header. `node` and `name` narrow it. A block that fails comes back with `ok: false` and its Starlark `error` (and makes the overall `ok` false); naming a node or block with no render fence is a tool error.
    async fn render(&self, params: RenderParams) -> Result<CallToolResult, ErrorData> {
        let raw = self.read_raw().await?;
        let (mut canvas, access, vars) =
            crate::resolved_for_evaluation(&raw, &self.canvas_path).map_err(invalid_params)?;
        let outcomes = crate::render_outcomes(&mut canvas, &self.canvas_path, &access, &vars);
        let total = outcomes.len();
        let selected: Vec<_> = outcomes
            .iter()
            .filter(|o| params.node.as_deref().is_none_or(|id| o.node_id == id))
            .filter(|o| {
                params
                    .name
                    .as_deref()
                    .is_none_or(|n| o.result.label.ends_with(&format!("/{n}")))
            })
            .collect();
        if selected.is_empty() {
            return Err(invalid_params(format!(
                "no starlark render block{}{} ({total} in the document)",
                params
                    .node
                    .as_deref()
                    .map(|id| format!(" in node {id:?}"))
                    .unwrap_or_default(),
                params
                    .name
                    .as_deref()
                    .map(|n| format!(" named {n:?}"))
                    .unwrap_or_default(),
            )));
        }
        let ok = selected.iter().all(|o| o.result.error.is_none());
        let blocks: Vec<serde_json::Value> = selected
            .iter()
            .map(|o| {
                json!({
                    "node_id": o.node_id,
                    "title": o.title,
                    "label": o.result.label,
                    "ok": o.result.error.is_none(),
                    "markdown": o.result.markdown,
                    "error": o.result.error,
                })
            })
            .collect();
        Ok(CallToolResult::structured(
            json!({ "ok": ok, "blocks": blocks }),
        ))
    }

    /// Finds every node matching a CSS selector — answers "which nodes have tag X" / "children of node Y" without grepping the raw file or walking node_show one node at a time. Matching runs against a synthetic document built from the canvas tree, via the same CSS engine a browser uses.
    async fn node_find(&self, params: NodeFindParams) -> Result<CallToolResult, ErrorData> {
        let raw = self.read_raw().await?;
        let canvas = Canvas::from_markdown(&raw).map_err(|e| invalid_params(e.to_string()))?;
        let ids = crate::find_node_ids(&canvas, &params.selector).map_err(invalid_params)?;
        let ids = crate::filter_by_text(&canvas, ids, params.text.as_deref());
        let ids = crate::filter_by_dates(
            &canvas,
            ids,
            params.created_after.as_deref(),
            params.created_before.as_deref(),
            params.updated_after.as_deref(),
            params.updated_before.as_deref(),
            params.since.as_deref(),
        )
        .map_err(invalid_params)?;
        let mut result = json!({ "ids": ids });
        if let Some(needle) = params.text.as_deref() {
            let excerpts: serde_json::Map<String, serde_json::Value> = ids
                .iter()
                .filter_map(|id| {
                    let n = canvas.node(id)?;
                    let e = crate::excerpt_for(n, needle)?;
                    Some((id.clone(), json!(e)))
                })
                .collect();
            result["excerpts"] = json!(excerpts);
        }
        if params.show {
            let nodes: Vec<serde_json::Value> = ids
                .iter()
                .filter_map(|id| canvas.node(id))
                .map(|n| node_json(&canvas, n, params.include_body, params.body_limit))
                .collect();
            result["nodes"] = json!(nodes);
        }
        Ok(CallToolResult::structured(result))
    }
}

/// `stats` without `include_recent`: removes each block's `recent` list.
fn drop_recent(report: &mut serde_json::Value) {
    let Some(blocks) = report.get_mut("blocks").and_then(|b| b.as_array_mut()) else {
        return;
    };
    for block in blocks {
        if let Some(block) = block.as_object_mut() {
            block.remove("recent");
        }
    }
}

/// `logs`' `list` mode keeps the newest `limit` invocations (the worker
/// lists them newest first) and drops each one's `options` — the chain's
/// whole step list, the bulk of a summary — so a long history stays readable.
/// Adds `runs_total`.
fn compact_run_list(page: &mut serde_json::Value, limit: usize) {
    let Some(runs) = page.get_mut("runs").and_then(|r| r.as_array_mut()) else {
        return;
    };
    let total = runs.len();
    runs.truncate(limit);
    for run in runs.iter_mut() {
        if let Some(run) = run.as_object_mut() {
            run.remove("options");
        }
    }
    page["runs_total"] = json!(total);
}

/// `text`'s first `limit` characters and how many characters that left out
/// (`limit: None` keeps all of it).
fn truncate_body(text: &str, limit: Option<usize>) -> (&str, usize) {
    let Some(limit) = limit else {
        return (text, 0);
    };
    match text.char_indices().nth(limit) {
        Some((cut, _)) => (&text[..cut], text[cut..].chars().count()),
        None => (text, 0),
    }
}

fn node_json(
    canvas: &Canvas,
    node: &meshfox_core::Node,
    include_body: bool,
    body_limit: Option<usize>,
) -> serde_json::Value {
    let children: Vec<&str> = canvas
        .children(&node.id)
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    let extra_parents: Vec<&str> = node.extra_parents.iter().map(|e| e.from.as_str()).collect();
    let mut result = json!({
        "id": node.id,
        "title": node.title,
        "type": node.node_type.as_str(),
        "parent": node.parent,
        "children": children,
        "extra_parents": extra_parents,
        "x": node.x,
        "y": node.y,
        "width": node.width,
        "height": node.height,
        "color": node.color,
        "tags": node.tags,
        // What `node_body` needs as `base_rev` to replace this node's body.
        "body_rev": meshfox_core::body_rev(&node.text),
        "target": node.target,
        "display": node.display.map(|d| d.as_str()),
        "preview": node.preview,
        "lang": node.lang,
        "createdAt": node.created_at,
        "updatedAt": node.updated_at,
    });
    if include_body {
        let (body, omitted) = truncate_body(&node.text, body_limit);
        result["body"] = json!(body);
        if omitted > 0 {
            result["body_truncated"] = json!(omitted);
        }
    }
    result
}

// =======================================================================
// Root: what a host actually launches. Owns no canvas file itself — every
// canvas-scoped tool goes to that canvas's [`CanvasCtx`], which goes to its
// worker.
// =======================================================================

#[derive(Clone)]
struct MeshfoxMcpRoot {
    root: PathBuf,
    canvases: Arc<Mutex<HashMap<String, Arc<CanvasCtx>>>>,
    tool_router: ToolRouter<Self>,
}

impl MeshfoxMcpRoot {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            canvases: Arc::new(Mutex::new(HashMap::new())),
            tool_router: Self::tool_router(),
        }
    }

    /// Every open canvas, as `(id, canvas)` — a snapshot taken under the
    /// registry lock and used after it is released.
    async fn snapshot(&self) -> Vec<(String, Arc<CanvasCtx>)> {
        self.canvases
            .lock()
            .await
            .iter()
            .map(|(id, canvas)| (id.clone(), Arc::clone(canvas)))
            .collect()
    }

    /// Drops canvases that sat idle too long, ending their debug shells —
    /// that is all an open canvas holds, so it is all there is to free. One
    /// with a call in flight is not idle (the call has its own deadline).
    fn spawn_idle_sweep(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(sweep_interval()).await;
                // Decided and removed under the registry lock, which `lookup`
                // also holds while it touches a canvas: a call that has just
                // found one cannot be swept out from under it.
                let idle: Vec<Arc<CanvasCtx>> = {
                    let mut canvases = this.canvases.lock().await;
                    let ids: Vec<String> = canvases
                        .iter()
                        .filter(|(_, c)| !c.is_busy() && c.idle_for() > idle_timeout())
                        .map(|(id, _)| id.clone())
                        .collect();
                    ids.into_iter()
                        .filter_map(|id| canvases.remove(&id))
                        .collect()
                };
                for canvas in idle {
                    canvas.stop_debug_sessions().await;
                }
            }
        });
    }

    /// Ends every debug shell of every open canvas: the host is gone.
    async fn shutdown(&self) {
        let all: Vec<Arc<CanvasCtx>> = self.canvases.lock().await.drain().map(|(_, c)| c).collect();
        for canvas in all {
            canvas.stop_debug_sessions().await;
        }
    }

    /// Resolves `requested` (relative to this server's own root, or
    /// absolute) to a canonical path that must live under that root —
    /// rejects `..`/absolute/symlink escapes — and derives its canvas id
    /// (the resolved path relative to the root, forward-slash separated).
    fn resolve_under_root(&self, requested: &str) -> Result<(PathBuf, String), ErrorData> {
        let requested_path = Path::new(requested);
        let joined = if requested_path.is_absolute() {
            requested_path.to_path_buf()
        } else {
            self.root.join(requested_path)
        };
        let canonical = joined.canonicalize().map_err(|e| {
            invalid_params(format!(
                "cannot resolve {requested:?} under {}: {e}",
                self.root.display()
            ))
        })?;
        if !canonical.starts_with(&self.root) {
            return Err(invalid_params(format!(
                "{requested:?} resolves outside this server's root directory ({}) — \
                 canvas_open is limited to files under it",
                self.root.display()
            )));
        }
        let rel = canonical
            .strip_prefix(&self.root)
            .expect("just checked starts_with the same root");
        let canvas_id = rel.to_string_lossy().replace('\\', "/");
        Ok((canonical, canvas_id))
    }

    /// `resolve_under_root`'s boundary check for a directory (`prune`).
    fn resolve_dir_under_root(&self, requested: &str) -> Result<PathBuf, ErrorData> {
        let (canonical, _) = self.resolve_under_root(requested)?;
        if !canonical.is_dir() {
            return Err(invalid_params(format!("{requested:?} isn't a directory")));
        }
        Ok(canonical)
    }

    /// Same boundary check as `resolve_under_root`, but for a path that
    /// doesn't have to exist yet (`canvas_open`'s own `create` flag) — the
    /// file itself can't be canonicalized before it's written, so this
    /// canonicalizes its *parent* directory instead (which does have to
    /// already exist) and rejects a missing/escaping parent the same way
    /// `resolve_under_root` rejects a missing/escaping file.
    fn resolve_under_root_for_create(
        &self,
        requested: &str,
    ) -> Result<(PathBuf, String), ErrorData> {
        let requested_path = Path::new(requested);
        let joined = if requested_path.is_absolute() {
            requested_path.to_path_buf()
        } else {
            self.root.join(requested_path)
        };
        let file_name = joined
            .file_name()
            .ok_or_else(|| invalid_params(format!("{requested:?} has no file name")))?;
        let parent = joined.parent().unwrap_or(Path::new("."));
        let canonical_parent = parent.canonicalize().map_err(|e| {
            invalid_params(format!(
                "cannot resolve the directory for {requested:?} under {}: {e}",
                self.root.display()
            ))
        })?;
        if !canonical_parent.starts_with(&self.root) {
            return Err(invalid_params(format!(
                "{requested:?} resolves outside this server's root directory ({}) — \
                 canvas_open is limited to files under it",
                self.root.display()
            )));
        }
        let canonical = canonical_parent.join(file_name);
        let rel = canonical
            .strip_prefix(&self.root)
            .expect("just checked starts_with the same root");
        let canvas_id = rel.to_string_lossy().replace('\\', "/");
        Ok((canonical, canvas_id))
    }

    /// The registry's entry for `canvas_id`, registering `resolved` under it
    /// first if there is none. No process is started: the canvas's worker is
    /// found or started by its first call.
    async fn open_canvas(&self, resolved: PathBuf, canvas_id: String) -> Arc<CanvasCtx> {
        let mut canvases = self.canvases.lock().await;
        let canvas = canvases
            .entry(canvas_id)
            .or_insert_with(|| Arc::new(CanvasCtx::new(resolved)));
        canvas.touch();
        Arc::clone(canvas)
    }

    /// The entry for `canvas_id`, opening the canvas first if it isn't open —
    /// never opened, or dropped by the idle sweep. A `canvas_id` is the canvas
    /// file's path relative to this server's root (that is all `canvas_open`
    /// ever derived it from), so it names what to open as well as what is
    /// open; a tool call therefore never needs a preceding `canvas_open` to
    /// succeed, and a canvas that went away between two calls costs the
    /// caller nothing.
    async fn lookup(&self, canvas_id: &str) -> Result<Arc<CanvasCtx>, ErrorData> {
        if let Some(canvas) = self.canvases.lock().await.get(canvas_id) {
            canvas.touch();
            return Ok(Arc::clone(canvas));
        }
        let (resolved, canonical_id) = self.resolve_under_root(canvas_id).map_err(|e| {
            invalid_params(format!(
                "canvas {canvas_id:?} is not open, and there is no canvas file by that path \
                 under {} to open on demand: {}",
                self.root.display(),
                e.message
            ))
        })?;
        Ok(self.open_canvas(resolved, canonical_id).await)
    }

    /// Runs one tool call on `canvas_id`'s context: after any call already in
    /// flight on that canvas, bounded by `deadline`, and with a panic in the
    /// handler turned into an error for this call alone.
    ///
    /// A call that outlives its deadline is abandoned, not retried: whether it
    /// was applied is unknown, and an edit could land twice. The canvas stays
    /// open; a hung worker is reported, never killed (it is shared).
    async fn call<F, Fut>(
        &self,
        canvas_id: &str,
        tool_name: &'static str,
        deadline: Duration,
        run: F,
    ) -> Result<CallToolResult, ErrorData>
    where
        F: FnOnce(Arc<CanvasCtx>) -> Fut,
        Fut: Future<Output = Result<CallToolResult, ErrorData>>,
    {
        let canvas = self.lookup(canvas_id).await?;
        let _turn = canvas.call_lock.lock().await;
        canvas.touch();
        let outcome =
            std::panic::AssertUnwindSafe(tokio::time::timeout(deadline, run(Arc::clone(&canvas))))
                .catch_unwind()
                .await;
        canvas.touch();
        match outcome {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(ErrorData::internal_error(
                format!(
                    "canvas {canvas_id:?}: {tool_name} did not finish within {}s and was \
                     abandoned; the call may or may not have been applied — read the current \
                     state before repeating it.",
                    deadline.as_secs()
                ),
                None,
            )),
            Err(_) => Err(ErrorData::internal_error(
                format!(
                    "canvas {canvas_id:?}: {tool_name} panicked; the call may or may not have \
                     been applied — read the current state before repeating it."
                ),
                None,
            )),
        }
    }
}

// ---------------------------------------------------------------------
// Root tool parameter types
// ---------------------------------------------------------------------

/// One step of a `run` call, as reported back to the agent.
#[derive(Serialize)]
struct RunStepReport {
    node_id: String,
    block: String,
    /// `ran`, `failed`, `skipped` (already fresh this session), `running`
    /// (still going when the call ended), `service_started`, `killed` or
    /// `awaiting_form` (parked on a `form` step until it is submitted).
    status: &'static str,
    exit_code: Option<i32>,
    duration_ms: Option<u64>,
    /// The tail of the step's output (stdout and stderr merged).
    output: String,
    output_truncated: bool,
}

/// What a `run` call collected from the worker's `RunEvent` stream.
#[derive(Default)]
struct RunReport {
    steps: Vec<RunStepReport>,
    /// The chain parked on a `form` step: `(node_id, block, run_id)`.
    awaiting_form: Option<(String, String, String)>,
    timed_out: bool,
    done: Option<i32>,
    error: Option<String>,
    conflict: Option<String>,
}

impl RunReport {
    fn step_mut(&mut self, node_id: &str, block: &str) -> &mut RunStepReport {
        if let Some(i) = self
            .steps
            .iter()
            .rposition(|s| s.node_id == node_id && s.block == block && s.status == "running")
        {
            return &mut self.steps[i];
        }
        self.steps.push(RunStepReport {
            node_id: node_id.to_string(),
            block: block.to_string(),
            status: "running",
            exit_code: None,
            duration_ms: None,
            output: String::new(),
            output_truncated: false,
        });
        self.steps.last_mut().expect("just pushed")
    }

    fn running_step(&self) -> Option<&RunStepReport> {
        self.steps.iter().rev().find(|s| s.status == "running")
    }

    /// Folds one event in; `true` once the stream is over.
    fn apply(&mut self, event: crate::worker_client::RunEvent) -> bool {
        use crate::worker_client::RunEvent;
        match event {
            RunEvent::Started { .. }
            | RunEvent::TtyStart { .. }
            | RunEvent::FormAnswered { .. } => {}
            RunEvent::AwaitingForm {
                node_id,
                block,
                run_id,
            } => {
                // The run keeps waiting in the worker without us; the agent
                // answers with `form_submit` (or the form is cancelled).
                self.step_mut(&node_id, &block).status = "awaiting_form";
                self.awaiting_form = Some((node_id, block, run_id));
                return true;
            }
            RunEvent::StepStart { node_id, block } => {
                self.step_mut(&node_id, &block);
            }
            RunEvent::StepSkipped {
                node_id,
                block,
                duration_ms,
                ..
            } => {
                let step = self.step_mut(&node_id, &block);
                step.status = "skipped";
                step.duration_ms = Some(duration_ms);
            }
            RunEvent::Output {
                node_id,
                block,
                text,
                ..
            } => {
                let step = self.step_mut(&node_id, &block);
                step.output.push_str(&text);
                step.output.push('\n');
                if step.output.len() > RUN_OUTPUT_CAP_BYTES * 2 {
                    cap_tail(&mut step.output, RUN_OUTPUT_CAP_BYTES);
                    step.output_truncated = true;
                }
            }
            RunEvent::ServiceStarted { node_id, block, .. } => {
                self.step_mut(&node_id, &block).status = "service_started";
            }
            RunEvent::StepEnd {
                node_id,
                block,
                exit_code,
                duration_ms,
            } => {
                let step = self.step_mut(&node_id, &block);
                step.status = if exit_code == 0 { "ran" } else { "failed" };
                step.exit_code = Some(exit_code);
                step.duration_ms = Some(duration_ms);
            }
            RunEvent::Killed { node_id, block } => {
                self.step_mut(&node_id, &block).status = "killed";
            }
            RunEvent::LockConflict {
                node_id,
                block,
                owner_pid,
                owner_desc,
            } => {
                self.conflict = Some(format!(
                    "{node_id}/{block} is already running (pid {owner_pid}, started via {owner_desc})"
                ));
                return true;
            }
            RunEvent::Error { message } => {
                self.error = Some(message);
                return true;
            }
            RunEvent::Done { exit_code } => {
                self.done = Some(exit_code);
                return true;
            }
        }
        false
    }

    fn finish(mut self) -> Result<CallToolResult, ErrorData> {
        if let Some(conflict) = self.conflict.take() {
            return Err(invalid_params(format!(
                "can't start: {conflict} — wait for it, or stop it, then try again"
            )));
        }
        for step in &mut self.steps {
            if step.output.len() > RUN_OUTPUT_CAP_BYTES {
                cap_tail(&mut step.output, RUN_OUTPUT_CAP_BYTES);
                step.output_truncated = true;
            }
        }
        let success = !self.timed_out
            && self.error.is_none()
            && self.done == Some(0)
            && self
                .steps
                .iter()
                .all(|s| matches!(s.status, "ran" | "skipped" | "service_started"));
        if let Some((node_id, block, run_id)) = self.awaiting_form.take() {
            // Not a failure: the run is parked until the form is answered.
            return Ok(CallToolResult::structured(json!({
                "success": false,
                "status": "awaiting_form",
                "awaiting_form": {
                    "node_id": node_id,
                    "block": block,
                    "run_id": run_id,
                    "next": "read the form with its fields, then call form_submit for this node_id/block to continue the run",
                },
                "steps": self.steps,
            })));
        }
        let value = json!({
            "success": success,
            "exit_code": self.done,
            "timed_out": self.timed_out,
            "error": self.error,
            "steps": self.steps,
        });
        Ok(if success {
            CallToolResult::structured(value)
        } else {
            CallToolResult::structured_error(value)
        })
    }
}

/// Keeps the last `max` bytes of `text` (cut on a char boundary).
fn cap_tail(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut cut = text.len() - max;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    text.drain(..cut);
}

/// Wraps any canvas tool's own parameter type with the `canvas_id` every
/// canvas-scoped tool requires — one generic wrapper instead of a bespoke
/// `canvas_id`-plus-everything-else struct per tool.
#[derive(Deserialize, JsonSchema)]
struct WithCanvas<T> {
    /// Which open canvas to operate on — from `canvas_open`.
    canvas_id: String,
    #[serde(flatten)]
    inner: T,
}

#[derive(Deserialize, JsonSchema)]
struct CanvasOpenParams {
    /// Path to the canvas file, relative to this server's own root
    /// directory (absolute is fine too, as long as it still resolves under
    /// that same root). Escaping above the root — `..`, an absolute path
    /// elsewhere, a symlink pointing out — is rejected.
    path: String,
    /// If the file doesn't exist yet, create it first (same empty
    /// `meshfox:canvas` template `meshfox create`/`meshfox view --create`
    /// use) rather than failing. A no-op if the file already exists.
    #[serde(default)]
    create: bool,
}

#[derive(Deserialize, JsonSchema)]
struct CanvasIdOnlyParams {
    canvas_id: String,
}

#[derive(Deserialize, JsonSchema, Default)]
struct EmptyParams {}

// ---------------------------------------------------------------------
// Root tools
// ---------------------------------------------------------------------

#[tool_router]
impl MeshfoxMcpRoot {
    #[tool(
        description = "Opens a canvas file for editing/debugging, registering it if it isn't already open. `path` must resolve under this server's own root directory. Returns a canvas_id — the file's path relative to that root, which every other tool takes. Opening an already-open file just returns its existing id. Calling any other tool with the canvas_id of a canvas that isn't open (never opened, or closed after sitting idle) reopens it on demand, so calling canvas_open first is only needed to create a file or to see its id. Pass `create: true` to create the file first (an empty canvas) if it doesn't exist yet — a no-op if it already does."
    )]
    async fn canvas_open(
        &self,
        Parameters(params): Parameters<CanvasOpenParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let (resolved, canvas_id) = if params.create {
            let (resolved, canvas_id) = self.resolve_under_root_for_create(&params.path)?;
            if !resolved.exists() {
                use std::io::Write;
                let content = crate::canvas_template_content(&resolved);
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&resolved)
                    .and_then(|mut file| file.write_all(content.as_bytes()))
                    .map_err(|e| {
                        ErrorData::internal_error(
                            format!("failed to create {}: {e}", resolved.display()),
                            None,
                        )
                    })?;
            }
            (resolved, canvas_id)
        } else {
            self.resolve_under_root(&params.path)?
        };

        // Already open: just its id.
        self.open_canvas(resolved, canvas_id.clone()).await;
        Ok(CallToolResult::structured(
            json!({ "canvas_id": canvas_id, "path": canvas_id }),
        ))
    }

    #[tool(description = "Closes an open canvas (any live debug sessions on it end too).")]
    async fn canvas_close(
        &self,
        Parameters(params): Parameters<CanvasIdOnlyParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let canvas = self
            .canvases
            .lock()
            .await
            .remove(&params.canvas_id)
            .ok_or_else(|| invalid_params(format!("no open canvas {:?}", params.canvas_id)))?;
        canvas.stop_debug_sessions().await;
        Ok(CallToolResult::structured(
            json!({ "closed": params.canvas_id }),
        ))
    }

    #[tool(
        description = "Lists every currently open canvas: its id, whether a call is in flight (busy), and its health — ok, or its worker not answering. Never waits for a busy canvas."
    )]
    async fn canvas_list(
        &self,
        Parameters(_params): Parameters<EmptyParams>,
    ) -> Result<CallToolResult, ErrorData> {
        // Nothing below waits on a canvas's call lock: a call stuck in one
        // canvas must not stop this from answering about all the others. The
        // workers are asked at once, each within the ping's own 3 seconds.
        let items = futures_util::future::join_all(self.snapshot().await.into_iter().map(
            |(id, canvas)| async move {
                json!({
                    "canvas_id": id,
                    "path": id,
                    "resolved_path": canvas.canvas_path.display().to_string(),
                    "busy": canvas.is_busy(),
                    "health": canvas.health().await,
                })
            },
        ))
        .await;
        Ok(CallToolResult::structured(json!({ "canvases": items })))
    }

    #[tool(
        description = "Lists the secrets meshfox has stored in the system secret store, from its local index: scope, name, created-at and status (ok, orphan-decl, orphan-path, unknown). Never returns values. Only entries for canvases and projects under this server's root directory are listed, plus global ones."
    )]
    async fn secret_list(
        &self,
        Parameters(_params): Parameters<EmptyParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let index = meshfox_core::secret_index::SecretIndex::default_location()
            .ok_or_else(|| ErrorData::internal_error("HOME isn't set", None))?;
        let reports = meshfox_core::secret_index::report(&index)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        let visible: Vec<_> = reports
            .into_iter()
            .filter(|r| secret_visible_under(&r.entry.scope, &self.root))
            .collect();
        Ok(CallToolResult::structured(
            json!({ "secrets": crate::secret_cmd::reports_json(&visible) }),
        ))
    }

    #[tool(
        description = "Same as debug_start, scoped to canvas_id (see canvas_open) — starts a persistent debug shell in that canvas."
    )]
    async fn debug_start(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<DebugStartParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "debug_start",
            call_deadline(None),
            |ctx| async move { ctx.debug_start(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as debug_send, scoped to canvas_id (see canvas_open) — runs code in that canvas's debug session."
    )]
    async fn debug_send(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<DebugSendParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        let budget = Duration::from_millis(inner.timeout_ms.unwrap_or(DEFAULT_SEND_TIMEOUT_MS));
        self.call(
            &canvas_id,
            "debug_send",
            call_deadline(Some(budget)),
            |ctx| async move { ctx.debug_send(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as debug_stop, scoped to canvas_id (see canvas_open) — stops a debug session in that canvas."
    )]
    async fn debug_stop(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<DebugStopParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "debug_stop",
            call_deadline(None),
            |ctx| async move { ctx.debug_stop(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_show, scoped to canvas_id (see canvas_open) — reads one node's structured metadata in that canvas."
    )]
    async fn node_show(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeIdParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_show",
            call_deadline(None),
            |ctx| async move { ctx.node_show(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_add, scoped to canvas_id (see canvas_open) — adds a new child node in that canvas."
    )]
    async fn node_add(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeAddParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_add",
            call_deadline(None),
            |ctx| async move { ctx.node_add(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_meta, scoped to canvas_id (see canvas_open) — updates a node's position/style/type fields in that canvas."
    )]
    async fn node_meta(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeMetaParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_meta",
            call_deadline(None),
            |ctx| async move { ctx.node_meta(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_body, scoped to canvas_id (see canvas_open) — replaces a node's whole Markdown body in that canvas."
    )]
    async fn node_body(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeBodyParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_body",
            call_deadline(None),
            |ctx| async move { ctx.node_body(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_append, scoped to canvas_id (see canvas_open) — appends to a node's Markdown body in that canvas."
    )]
    async fn node_append(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeAppendParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_append",
            call_deadline(None),
            |ctx| async move { ctx.node_append(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_block, scoped to canvas_id (see canvas_open) — rewrites one runnable fence's attributes/code in that canvas."
    )]
    async fn node_block(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeBlockParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_block",
            call_deadline(None),
            |ctx| async move { ctx.node_block(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_rm, scoped to canvas_id (see canvas_open) — deletes a node in that canvas."
    )]
    async fn node_rm(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeRmParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_rm",
            call_deadline(None),
            |ctx| async move { ctx.node_rm(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_mv, scoped to canvas_id (see canvas_open) — moves a node to a new structural parent in that canvas."
    )]
    async fn node_mv(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeMvParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_mv",
            call_deadline(None),
            |ctx| async move { ctx.node_mv(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as run, scoped to canvas_id (see canvas_open) — runs a block and its deps= chain in that canvas; fresh: true runs the whole chain for real, skip_fresh: true skips the block itself when it is still fresh, detach: true returns the chain_id at once and leaves the run going (read it with logs)."
    )]
    async fn run(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<RunParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        let budget = Duration::from_millis(
            inner
                .timeout_ms
                .unwrap_or(DEFAULT_RUN_TIMEOUT_MS)
                .clamp(1, MAX_RUN_TIMEOUT_MS),
        );
        self.call(
            &canvas_id,
            "run",
            call_deadline(Some(budget)),
            |ctx| async move { ctx.run(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as session_reset, scoped to canvas_id (see canvas_open) — forgets what already ran, node-scoped and `ephemeral` answers and `@tmp` with its files; other root answers and configured values stay."
    )]
    async fn session_reset(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<SessionResetParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "session_reset",
            call_deadline(None),
            |ctx| async move { ctx.session_reset(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as form_submit, scoped to canvas_id (see canvas_open) — sends a `form` fence of that canvas like its Send button: commits values into the session (`ephemeral` ones serve this Send only), starts the autorun blocks they reach and waits for them (wait: false returns at once). Fields not sent keep their current value."
    )]
    async fn form_submit(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<FormSubmitParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        let budget = inner.wait.then(|| {
            Duration::from_millis(
                inner
                    .timeout_ms
                    .unwrap_or(DEFAULT_RUN_TIMEOUT_MS)
                    .clamp(1, MAX_RUN_TIMEOUT_MS),
            )
        });
        self.call(
            &canvas_id,
            "form_submit",
            call_deadline(budget),
            |ctx| async move { ctx.form_submit(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as form_reset, scoped to canvas_id (see canvas_open) — forgets the answers for a `form` fence of that canvas, so configured, shared or default values show again; starts nothing."
    )]
    async fn form_reset(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<FormResetParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "form_reset",
            call_deadline(None),
            |ctx| async move { ctx.form_reset(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_rename, scoped to canvas_id (see canvas_open) — renames a node's heading text in that canvas."
    )]
    async fn node_rename(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeRenameParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_rename",
            call_deadline(None),
            |ctx| async move { ctx.node_rename(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_set_id, scoped to canvas_id (see canvas_open) — changes a node's id in that canvas."
    )]
    async fn node_set_id(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeSetIdParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_set_id",
            call_deadline(None),
            |ctx| async move { ctx.node_set_id(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_edges, scoped to canvas_id (see canvas_open) — adds or removes a node's extra incoming edges in that canvas."
    )]
    async fn node_edges(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeEdgesParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_edges",
            call_deadline(None),
            |ctx| async move { ctx.node_edges(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_move, scoped to canvas_id (see canvas_open) — reorders a node among its siblings in that canvas."
    )]
    async fn node_move(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeMoveParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_move",
            call_deadline(None),
            |ctx| async move { ctx.node_move(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as node_reorder, scoped to canvas_id (see canvas_open) — resyncs sibling order to canvas layout in that canvas."
    )]
    async fn node_reorder(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeReorderParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_reorder",
            call_deadline(None),
            |ctx| async move { ctx.node_reorder(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as undo, scoped to canvas_id (see canvas_open) — reverts the most recent still-undoable edit in that canvas."
    )]
    async fn undo(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<UndoParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(&canvas_id, "undo", call_deadline(None), |ctx| async move {
            ctx.undo(inner).await
        })
        .await
    }

    #[tool(description = "Same as redo, scoped to canvas_id (see canvas_open).")]
    async fn redo(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<RedoParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(&canvas_id, "redo", call_deadline(None), |ctx| async move {
            ctx.redo(inner).await
        })
        .await
    }

    #[tool(
        description = "Same as history, scoped to canvas_id (see canvas_open) — lists that canvas's own recent edits."
    )]
    async fn history(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<HistoryParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "history",
            call_deadline(None),
            |ctx| async move { ctx.history(inner).await },
        )
        .await
    }

    #[tool(description = "Same as history_goto, scoped to canvas_id (see canvas_open).")]
    async fn history_goto(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<HistoryGotoParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "history_goto",
            call_deadline(None),
            |ctx| async move { ctx.history_goto(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as validate, scoped to canvas_id (see canvas_open) — checks that canvas parses as well-formed meshfox."
    )]
    async fn validate(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<ValidateParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "validate",
            call_deadline(None),
            |ctx| async move { ctx.validate(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as check, scoped to canvas_id (see canvas_open) — runs that canvas's own constraint fences and reports pass/fail per fence."
    )]
    async fn check(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<CheckParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(&canvas_id, "check", call_deadline(None), |ctx| async move {
            ctx.check(inner).await
        })
        .await
    }

    #[tool(
        description = "Same as node_find, scoped to canvas_id (see canvas_open) — finds nodes matching a CSS selector in that canvas."
    )]
    async fn node_find(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<NodeFindParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "node_find",
            call_deadline(None),
            |ctx| async move { ctx.node_find(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as block_show, scoped to canvas_id (see canvas_open) — returns one runnable block's code, language and attributes."
    )]
    async fn block_show(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<BlockShowParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "block_show",
            call_deadline(None),
            |ctx| async move { ctx.block_show(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as service_list, scoped to canvas_id (see canvas_open) — lists that canvas's declared services with their live state (status, pid, uptime, CPU, memory)."
    )]
    async fn service_list(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<ServiceListParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "service_list",
            call_deadline(None),
            |ctx| async move { ctx.service_list(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as service_logs, scoped to canvas_id (see canvas_open) — reads a service's retained output; pass next_seq as since_seq to read on."
    )]
    async fn service_logs(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<ServiceLogsParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "service_logs",
            call_deadline(None),
            |ctx| async move { ctx.service_logs(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as service_stop, scoped to canvas_id (see canvas_open) — stops a service and waits for its cleanup."
    )]
    async fn service_stop(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<ServiceStopParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "service_stop",
            call_deadline(Some(SERVICE_STOP_BUDGET)),
            |ctx| async move { ctx.service_stop(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as service_restart, scoped to canvas_id (see canvas_open) — restarts just that service; a `confirm` block needs confirm: true after the user agreed."
    )]
    async fn service_restart(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<ServiceRestartParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "service_restart",
            call_deadline(Some(SERVICE_STOP_BUDGET)),
            |ctx| async move { ctx.service_restart(inner).await },
        )
        .await
    }

    #[tool(
        description = "Same as logs, scoped to canvas_id (see canvas_open) — reads a saved run transcript (or lists invocations with list: true) from that canvas's run history; follow a running chain by passing the previous next_seq as since_seq."
    )]
    async fn logs(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<LogsParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(&canvas_id, "logs", call_deadline(None), |ctx| async move {
            ctx.logs(inner).await
        })
        .await
    }

    #[tool(
        description = "Same as stats, scoped to canvas_id (see canvas_open) — summarises the run history that canvas's worker still retains."
    )]
    async fn stats(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<StatsParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(&canvas_id, "stats", call_deadline(None), |ctx| async move {
            ctx.stats(inner).await
        })
        .await
    }

    #[tool(
        description = "Same as list, scoped to canvas_id (see canvas_open) — lists that canvas's runnable blocks with the node_id/block to pass to run."
    )]
    async fn list(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<ListParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(&canvas_id, "list", call_deadline(None), |ctx| async move {
            ctx.list(inner).await
        })
        .await
    }

    #[tool(
        description = "Same as render, scoped to canvas_id (see canvas_open) — the Markdown each `starlark render` fence in that canvas computes."
    )]
    async fn render(
        &self,
        Parameters(WithCanvas { canvas_id, inner }): Parameters<WithCanvas<RenderParams>>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            &canvas_id,
            "render",
            call_deadline(None),
            |ctx| async move { ctx.render(inner).await },
        )
        .await
    }

    #[tool(
        description = "Finds — and with yes: true removes — the regenerable files meshfox leaves behind in a directory under this server's root: tangled files whose block or canvas is gone, environments (.meshfox/<canvas>.venv/.node) whose canvas file is gone, and stale meshfox temp files. Only reports unless yes is set. A canvas with a running worker is skipped; run history and variable caches are never touched."
    )]
    async fn prune(
        &self,
        Parameters(params): Parameters<PruneParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let dir = match params.path.as_deref() {
            Some(path) => self.resolve_dir_under_root(path)?,
            None => self.root.clone(),
        };
        let (recursive, yes) = (params.recursive, params.yes);
        let report = tokio::task::spawn_blocking(move || {
            let report = meshfox_core::prune::scan(&meshfox_core::prune::Scan {
                root: &dir,
                recursive,
                temp_dir: &std::env::temp_dir(),
                now: std::time::SystemTime::now(),
            });
            let mut removed = Vec::new();
            let mut failed = Vec::new();
            if yes {
                for candidate in &report.candidates {
                    match meshfox_core::prune::remove(candidate) {
                        Ok(()) => removed.push(candidate.path.display().to_string()),
                        Err(e) => failed.push(format!("{}: {e}", candidate.path.display())),
                    }
                }
            }
            json!({
                "applied": yes,
                "candidates": report.candidates.iter().map(|c| json!({
                    "path": c.path.display().to_string(),
                    "kind": c.kind.heading(),
                    "bytes": c.bytes,
                    "reason": c.reason,
                })).collect::<Vec<_>>(),
                "skipped": report.skipped.iter().map(|s| json!({
                    "path": s.path.display().to_string(),
                    "reason": s.reason,
                })).collect::<Vec<_>>(),
                "removed": removed,
                "failed": failed,
            })
        })
        .await
        .map_err(|e| ErrorData::internal_error(format!("prune failed: {e}"), None))?;
        let failed = !report["failed"].as_array().is_none_or(Vec::is_empty);
        let mut result = CallToolResult::structured(report);
        if failed {
            result.is_error = Some(true);
        }
        Ok(result)
    }

    #[tool(
        description = "Lists the Python (@python_venv) and Node (@node_env) environments meshfox built under a directory or for one canvas under this server's root: .meshfox/<canvas>.venv and .meshfox/<canvas>.node, and the named ones inside them. Changes nothing."
    )]
    async fn env_list(
        &self,
        Parameters(params): Parameters<EnvListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let target = match params.path.as_deref() {
            Some(path) => self.resolve_under_root(path)?.0,
            None => self.root.clone(),
        };
        let recursive = params.recursive;
        let environments = tokio::task::spawn_blocking(move || {
            if target.is_dir() {
                meshfox_core::env_state::list(&target, recursive)
            } else {
                let parent = target.parent().map(Path::to_path_buf).unwrap_or_default();
                meshfox_core::env_state::list(&parent, false)
                    .into_iter()
                    .filter(|e| e.canvas == target)
                    .collect()
            }
        })
        .await
        .map_err(|e| ErrorData::internal_error(format!("env_list failed: {e}"), None))?;
        Ok(CallToolResult::structured(json!({
            "environments": environments.iter().map(|e| json!({
                "canvas": e.canvas.display().to_string(),
                "kind": e.kind.label(),
                "name": e.name,
                "path": e.path.display().to_string(),
                "bytes": e.bytes,
                "canvas_exists": e.canvas_exists,
            })).collect::<Vec<_>>(),
        })))
    }

    #[tool(
        description = "Deletes a canvas's Python/Node environments under this server's root so the next run of its setup block (run with fresh: true) builds them again — e.g. after a system Python upgrade. Without name, removes the usual environment together with every named one; kind limits it to python or node. Fails while a worker is running for the canvas, or when there is nothing to remove. Run history and variable caches are never touched. The canvas file may already be gone."
    )]
    async fn env_rm(
        &self,
        Parameters(params): Parameters<EnvRmParams>,
    ) -> Result<CallToolResult, ErrorData> {
        use meshfox_core::env_state::Kind;
        let kinds = match params.kind.as_deref() {
            None => vec![Kind::Python, Kind::Node],
            Some("python") => vec![Kind::Python],
            Some("node") => vec![Kind::Node],
            Some(other) => {
                return Err(invalid_params(format!(
                    "kind must be \"python\" or \"node\", not {other:?}"
                )))
            }
        };
        let requested = Path::new(&params.path);
        let joined = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            self.root.join(requested)
        };
        let canvas = joined.canonicalize().unwrap_or(joined);
        if !canvas.starts_with(&self.root)
            || canvas
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(invalid_params(format!(
                "{:?} is outside this server's root directory ({})",
                params.path,
                self.root.display()
            )));
        }
        let name = params.name;
        let removed = tokio::task::spawn_blocking(move || {
            meshfox_core::env_state::remove(&canvas, name.as_deref(), &kinds)
        })
        .await
        .map_err(|e| ErrorData::internal_error(format!("env_rm failed: {e}"), None))?
        .map_err(|e| invalid_params(e.to_string()))?;
        Ok(CallToolResult::structured(json!({
            "removed": removed.iter().map(|r| json!({
                "path": r.path.display().to_string(),
                "bytes": r.bytes,
            })).collect::<Vec<_>>(),
        })))
    }

    #[tool(
        description = "Lists the live cores (per-canvas workers) of the persistent coordinator `server_socket` points at — canvas path, port (null while starting) and pid — limited to canvases under this server's root. Fails when no `server_socket` is configured."
    )]
    async fn cores_list(
        &self,
        Parameters(_params): Parameters<EmptyParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let socket = crate::cores_cmd::configured_socket().map_err(invalid_params)?;
        let cores = meshfox_server::watcher_protocol::request_list_cores(&socket)
            .await
            .map_err(|e| invalid_params(crate::cores_cmd::describe(&socket, e)))?;
        let cores: Vec<_> = cores
            .into_iter()
            .filter(|c| c.canvas_path.starts_with(&self.root))
            .collect();
        Ok(CallToolResult::structured(json!({ "cores": cores })))
    }

    #[tool(
        description = "Stops the core (worker) serving a canvas under this server's root, via the persistent coordinator `server_socket` points at. Fails with `no such core` if none is running for it, or when no `server_socket` is configured. The canvas file may already be gone."
    )]
    async fn cores_kill(
        &self,
        Parameters(params): Parameters<CoresKillParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let socket = crate::cores_cmd::configured_socket().map_err(invalid_params)?;
        let requested = Path::new(&params.path);
        let joined = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            self.root.join(requested)
        };
        // A deleted canvas can't be canonicalized; the coordinator matches by
        // the path it recorded, so fall back to the path as given.
        let path = joined.canonicalize().unwrap_or(joined);
        if !path.starts_with(&self.root)
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(invalid_params(format!(
                "{:?} is outside this server's root directory ({})",
                params.path,
                self.root.display()
            )));
        }
        meshfox_server::watcher_protocol::request_kill(&socket, &path)
            .await
            .map_err(|e| invalid_params(crate::cores_cmd::describe(&socket, e)))?;
        Ok(CallToolResult::structured(
            json!({ "killed": path.display().to_string() }),
        ))
    }
}

/// Whether an index scope may be shown to an MCP client rooted at `root`:
/// a `doc:`/`project:` scope only when its path is under `root`, so an agent
/// working in one tree can't enumerate the rest of the machine; `global`
/// scopes always.
fn secret_visible_under(scope: &str, root: &std::path::Path) -> bool {
    match meshfox_core::secret_index::scope_path(scope) {
        Some(path) => path.starts_with(root),
        None => true,
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for MeshfoxMcpRoot {
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, ErrorData> {
        if let Some(tool) = self.tool_router.get(&request.name) {
            reject_unknown_arguments(tool, request.arguments.as_ref())?;
        }
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        self.tool_router.call(tcc).await
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            "Multi-canvas meshfox MCP server. Every canvas-scoped tool requires a canvas_id from \
             canvas_open first — there is no implicit 'current' canvas. canvas_open/canvas_close/ \
             canvas_list manage a registry of canvases, each served \
             by that file's own worker (a hung worker is reported by canvas_list and fails only \
             that canvas's calls). canvas_open only resolves paths under this server's own root directory \
             (the directory of the canvas path meshfox mcp was launched with) — it refuses to open \
             anything above that. Every other tool mirrors its single-canvas equivalent exactly, just \
             with canvas_id added as the first argument. Prefer these node_* tools over hand-editing \
             a .canvas.md file's text directly for structural changes — ids, parent=, meshfox:edge \
             targets, heading depth, sibling order. mdcanvas validates the whole resulting document \
             on every write, so a bad hand-edit can land as a corrupt file instead of failing loudly. \
             Editing prose inside an existing node's body by hand is fine; node_body does the same \
             thing through this surface.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{node_json, secret_visible_under, MeshfoxMcpRoot};
    use meshfox_core::Canvas;
    use meshfox_server::debug_session::DebugSession;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    #[test]
    fn secret_list_only_shows_scopes_under_the_root_plus_global() {
        let root = std::path::Path::new("/work/proj");
        assert!(secret_visible_under("doc:/work/proj/a.canvas.md", root));
        assert!(secret_visible_under("project:/work/proj/sub", root));
        assert!(secret_visible_under("global", root));
        assert!(secret_visible_under("global:~/work", root));
        assert!(!secret_visible_under("doc:/work/other/a.canvas.md", root));
        assert!(!secret_visible_under(
            "doc:/work/project2/a.canvas.md",
            root
        ));
        assert!(!secret_visible_under("project:/elsewhere", root));
    }

    #[tokio::test]
    async fn debug_session_has_no_controlling_terminal() {
        let cwd = std::env::temp_dir();
        let mut session = DebugSession::spawn(&cwd, HashMap::new()).unwrap();
        // Without a controlling terminal, `/dev/tty` can't be opened at all
        // (`ENXIO`) — this is what stops libpq's password prompt from
        // blocking forever on a tty nobody will ever write to (see
        // TODO.canvas.md's "PGPASSWORD-подстановка..." node).
        let outcome = session
            .send(": > /dev/tty", Duration::from_secs(5))
            .await
            .unwrap();
        assert!(
            !outcome.timed_out && outcome.exit_code != 0,
            "writing to /dev/tty should fail fast, not hang or succeed: {outcome:?}"
        );
        session.stop().await;
    }

    #[tokio::test]
    async fn debug_send_timeout_kills_a_command_that_exits_on_sigterm() {
        let cwd = std::env::temp_dir();
        let mut session = DebugSession::spawn(&cwd, HashMap::new()).unwrap();
        let outcome = session
            .send("sleep 30", Duration::from_millis(200))
            .await
            .unwrap();
        assert!(outcome.timed_out);
        assert!(outcome.session_ended);
        assert!(
            session.has_exited(),
            "the shell should already be reaped by the time send() returns"
        );
    }

    #[tokio::test]
    async fn debug_send_timeout_escalates_to_sigkill_when_sigterm_is_ignored() {
        let cwd = std::env::temp_dir();
        let mut session = DebugSession::spawn(&cwd, HashMap::new()).unwrap();
        let outcome = session
            .send("trap '' TERM; sleep 30", Duration::from_millis(200))
            .await
            .unwrap();
        assert!(outcome.timed_out);
        assert!(outcome.session_ended);
        assert!(
            session.has_exited(),
            "SIGKILL after the grace period should have reaped the shell by now"
        );
    }

    #[test]
    fn drop_recent_removes_each_blocks_recent_list_and_keeps_the_rest() {
        let mut report = serde_json::json!({
            "blocks": [
                { "block": "a", "duration": { "samples": 2 }, "recent": [{ "chainId": 1 }] },
                { "block": "b", "recent": [] },
            ],
            "chainDuration": { "samples": 2 },
        });
        super::drop_recent(&mut report);
        assert_eq!(
            report,
            serde_json::json!({
                "blocks": [
                    { "block": "a", "duration": { "samples": 2 } },
                    { "block": "b" },
                ],
                "chainDuration": { "samples": 2 },
            })
        );

        // A report without blocks is left alone.
        let mut empty = serde_json::json!({ "scope": "chain" });
        super::drop_recent(&mut empty);
        assert_eq!(empty, serde_json::json!({ "scope": "chain" }));
    }

    #[test]
    fn compact_run_list_keeps_the_newest_runs_without_their_options() {
        let mut page = serde_json::json!({
            "runs": [
                { "id": 3, "options": { "steps": [1, 2] } },
                { "id": 2, "options": {} },
                { "id": 1 },
            ],
            "events": [],
        });
        super::compact_run_list(&mut page, 2);
        assert_eq!(
            page["runs"],
            serde_json::json!([{ "id": 3 }, { "id": 2 }]),
            "{page}"
        );
        assert_eq!(page["runs_total"], 3);

        // A limit above the count keeps everything; a page without `runs`
        // (a transcript read) is left alone.
        let mut all = serde_json::json!({ "runs": [{ "id": 1 }] });
        super::compact_run_list(&mut all, 20);
        assert_eq!(all["runs_total"], 1);
        let mut transcript = serde_json::json!({ "selected": null });
        super::compact_run_list(&mut transcript, 20);
        assert!(transcript.get("runs_total").is_none());
    }

    #[test]
    fn node_json_omits_body_by_default_and_includes_it_when_asked() {
        let markdown = "<!-- meshfox:canvas -->\n# Root\n\n## Child\n<!-- meshfox:node id=\"child\" -->\n\nsome node text\n";
        let canvas = Canvas::from_markdown(markdown).unwrap();
        let node = canvas.node("child").unwrap();

        let without_body = node_json(&canvas, node, false, None);
        assert!(without_body.get("body").is_none());

        let with_body = node_json(&canvas, node, true, None);
        assert_eq!(with_body["body"], "some node text");
        assert!(with_body.get("body_truncated").is_none());
    }

    #[test]
    fn node_json_cuts_a_long_body_at_body_limit_on_a_char_boundary() {
        let markdown = "<!-- meshfox:canvas -->\n# Root\n\n## Child\n<!-- meshfox:node id=\"child\" -->\n\nпривет, мир\n";
        let canvas = Canvas::from_markdown(markdown).unwrap();
        let node = canvas.node("child").unwrap();

        let cut = node_json(&canvas, node, true, Some(6));
        assert_eq!(cut["body"], "привет");
        assert_eq!(cut["body_truncated"], 5);
        // The revision still names the whole body, so it stays a valid base_rev.
        assert_eq!(
            cut["body_rev"],
            node_json(&canvas, node, false, None)["body_rev"]
        );

        let fits = node_json(&canvas, node, true, Some(100));
        assert_eq!(fits["body"], "привет, мир");
        assert!(fits.get("body_truncated").is_none());
    }

    #[test]
    fn every_tool_schema_is_readable_enough_for_strict_argument_checks() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root);
        let tools = server.tool_router.list_all();
        assert!(tools.len() > 20, "{} tools", tools.len());
        for tool in tools {
            let schema = serde_json::Value::Object((*tool.input_schema).clone());
            let mut names = std::collections::BTreeSet::new();
            let open = super::collect_argument_names(&schema, &schema, &mut names, 0);
            assert!(
                !open,
                "{}'s schema reads as open, so unknown arguments would pass: {schema}",
                tool.name
            );
            // The root tools that aren't scoped to one canvas.
            if ![
                "canvas_open",
                "canvas_list",
                "secret_list",
                "prune",
                "env_list",
                "env_rm",
                "cores_list",
                "cores_kill",
            ]
            .contains(&&*tool.name)
            {
                assert!(
                    names.contains("canvas_id"),
                    "{}: names {names:?}",
                    tool.name
                );
            }
        }
    }

    #[test]
    fn unknown_arguments_get_a_closest_name_hint_and_known_ones_pass() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root);
        let tool = server.tool_router.get("node_meta").unwrap();
        let args = |value: serde_json::Value| value.as_object().unwrap().clone();

        assert!(super::reject_unknown_arguments(
            tool,
            Some(&args(serde_json::json!({
                "canvas_id": "a", "node_id": "n", "x": 1.0, "add_tags": ["t"], "createdAt": "z"
            })))
        )
        .is_ok());
        let error = super::reject_unknown_arguments(
            tool,
            Some(&args(
                serde_json::json!({ "canvas_id": "a", "node_id": "n", "add_tag": "t" }),
            )),
        )
        .unwrap_err();
        assert!(
            error.message.contains("did you mean \"add_tags\""),
            "{}",
            error.message
        );
        let error = super::reject_unknown_arguments(
            tool,
            Some(&args(
                serde_json::json!({ "canvas_id": "a", "zzzzzzzz": 1 }),
            )),
        )
        .unwrap_err();
        assert!(!error.message.contains("did you mean"), "{}", error.message);
        assert!(
            error.message.contains("Accepted parameters"),
            "{}",
            error.message
        );
    }

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// A fresh `<root>/a.canvas.md`, `<root>/sub/b.canvas.md`, and a sibling
    /// `<root>/../outside.canvas.md` — enough to exercise every
    /// `resolve_under_root` outcome without spawning any real MCP process.
    fn fixture() -> (std::path::PathBuf, std::path::PathBuf) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("meshfox-mcp-root-test-{nanos}-{n}"));
        let root = base.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.canvas.md"), "").unwrap();
        std::fs::write(root.join("sub/b.canvas.md"), "").unwrap();
        std::fs::write(base.join("outside.canvas.md"), "").unwrap();
        (base, root.canonicalize().unwrap())
    }

    #[test]
    fn resolve_under_root_accepts_a_file_directly_in_the_root() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root.clone());
        let (resolved, id) = server.resolve_under_root("a.canvas.md").unwrap();
        assert_eq!(resolved, root.join("a.canvas.md"));
        assert_eq!(id, "a.canvas.md");
    }

    #[test]
    fn resolve_under_root_accepts_a_nested_file_and_normalizes_the_id() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root.clone());
        let (resolved, id) = server.resolve_under_root("sub/b.canvas.md").unwrap();
        assert_eq!(resolved, root.join("sub").join("b.canvas.md"));
        assert_eq!(id, "sub/b.canvas.md");
    }

    #[test]
    fn resolve_under_root_rejects_a_dot_dot_escape() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root);
        let err = server
            .resolve_under_root("../outside.canvas.md")
            .unwrap_err();
        assert!(
            err.message.contains("outside this server's root directory"),
            "{err:?}"
        );
    }

    #[test]
    fn resolve_under_root_rejects_an_absolute_path_outside_the_root() {
        let (base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root);
        let outside = base.join("outside.canvas.md");
        let err = server
            .resolve_under_root(outside.to_str().unwrap())
            .unwrap_err();
        assert!(
            err.message.contains("outside this server's root directory"),
            "{err:?}"
        );
    }

    #[test]
    fn resolve_under_root_rejects_a_nonexistent_path() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root);
        assert!(server.resolve_under_root("no-such-file.canvas.md").is_err());
    }

    #[test]
    fn resolve_under_root_same_path_yields_the_same_id_every_time() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root);
        let (_, id1) = server.resolve_under_root("sub/b.canvas.md").unwrap();
        let (_, id2) = server.resolve_under_root("sub/b.canvas.md").unwrap();
        assert_eq!(id1, id2);
    }

    #[test]
    fn resolve_under_root_for_create_accepts_a_new_file_in_an_existing_subdir() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root.clone());
        let (resolved, id) = server
            .resolve_under_root_for_create("sub/new.canvas.md")
            .unwrap();
        assert_eq!(resolved, root.join("sub").join("new.canvas.md"));
        assert_eq!(id, "sub/new.canvas.md");
        assert!(!resolved.exists());
    }

    #[test]
    fn resolve_under_root_for_create_rejects_a_dot_dot_escape() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root);
        let err = server
            .resolve_under_root_for_create("../new.canvas.md")
            .unwrap_err();
        assert!(
            err.message.contains("outside this server's root directory"),
            "{err:?}"
        );
    }

    #[test]
    fn resolve_under_root_for_create_rejects_a_missing_parent_directory() {
        let (_base, root) = fixture();
        let server = MeshfoxMcpRoot::new(root);
        assert!(server
            .resolve_under_root_for_create("no-such-dir/new.canvas.md")
            .is_err());
    }
}
