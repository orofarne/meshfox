//! Resolves "who is *the* worker for this canvas" for every core-launch
//! operation (`view`, `tui`, `node <op>`, `run`, MCP `debug_*`) — one
//! function every one of them calls instead of reaching for
//! `meshfox_core::worker_lock` directly.
//!
//! Two independent sources feed the same decision, tried in order:
//!
//! 1. [`meshfox_core::config::server_socket`] — an external, persistent
//!    coordinator (the macOS menu-bar daemon today; a future Linux/VS Code
//!    equivalent later — anything speaking `meshfox_server::watcher_protocol`)
//!    that this machine/project has been pointed at. When set, this is
//!    always used and never falls back to spawning locally — see
//!    `resolve`'s own doc comment for why a dead socket is a real error, not
//!    a silent local spawn.
//! 2. [`meshfox_core::worker_lock`] — the local, per-file `flock` a `view`/
//!    `tui` session already holds while it's running. This is what let
//!    `node body`/`node rm` join an already-open `view`/`tui` instead of
//!    racing it before this module existed; every other operation now gets
//!    the same treatment, unconditionally, not just when `server_socket`
//!    happens to be set.
//!
//! Net effect: `server_socket` is *one more way to find* a worker to become
//! a client of, layered on top of local discovery that already existed —
//! not a separate mechanism a caller has to special-case.

use crate::worker_client::WorkerHealth;
use meshfox_core::worker_lock::{self, Acquired, LockGuard};
use meshfox_server::watcher_protocol;
use std::io;
use std::path::Path;

/// Outcome of [`resolve`] — mirrors [`worker_lock::Acquired`] exactly
/// (same two cases, same caller contract: `Us` means bind/spawn and keep
/// the guard alive for the worker's whole lifetime, `Other` means become an
/// HTTP/WS client of `port` and never bind anything). Kept as a distinct
/// type rather than reusing `Acquired` itself only because `Us` can now
/// arise from a caller that never even touched `worker_lock` (a
/// `server_socket` client never returns `Us` at all — see `resolve`).
pub enum Resolved {
    /// No live worker anywhere (no `server_socket` configured, and no
    /// local `view`/`tui` session holds this file's lock) — caller becomes
    /// the worker itself.
    Us(LockGuard),
    /// A worker already exists — either a local sibling `view`/`tui`
    /// session, or one an external coordinator just get-or-spawned. Caller
    /// should not bind/spawn anything of its own, just talk HTTP/WS to this
    /// port.
    Other(u16),
}

/// Resolves a worker for `canvas_path`, trying `server_socket` first, then
/// local `flock` discovery — see this module's own doc comment for why in
/// that order and why both exist. A `server_socket` that's configured but
/// unreachable is a real, propagated error (never a silent fallback to
/// local discovery, matching the "no silent fallback to isolated embedded
/// mode" rule `TODO.canvas.md`'s own coordinator discussion settled on) —
/// the caller asked for an external coordinator specifically, so treating
/// it as absent instead would silently give a different guarantee (no
/// longer sharing state with whatever else that coordinator manages) than
/// what was configured.
pub async fn resolve(canvas_path: &Path) -> io::Result<Resolved> {
    // `--read-only` never joins a shared worker, neither a local one nor one
    // an external coordinator would hand out: the caller always serves the
    // canvas itself, in a private worker that keeps nothing on disk.
    if meshfox_core::capabilities::requested().read_only {
        return Ok(Resolved::Us(LockGuard::read_only()));
    }
    let canvas_root = crate::canvas_root_dir(canvas_path);
    if let Some(socket) = meshfox_core::config::server_socket(canvas_root) {
        // Canonicalize before crossing the socket: the coordinator resolves
        // a relative path against *its own* cwd, not this process's — a
        // bare `meshfox run doc.canvas.md ...` from some other directory
        // would otherwise silently ask the daemon to open a same-named file
        // wherever it happens to have been launched from (confirmed live
        // against a real daemon process: "No such file or directory" from
        // the worker it spawned, for exactly this reason).
        let canonical = canvas_path
            .canonicalize()
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", canvas_path.display())))?;
        // The request itself says if this process runs with `--no-exec` (see
        // `watcher_protocol::Message::GetPort`), but a coordinator that
        // predates the field ignores it, so the answer is checked as well.
        let port = watcher_protocol::request_port(&socket, &canonical).await?;
        refuse_worker_that_can_run_code(port).await?;
        return Ok(Resolved::Other(port));
    }
    match worker_lock::try_acquire(canvas_path)? {
        Acquired::Us(guard) => Ok(Resolved::Us(guard)),
        Acquired::Other { port } => {
            refuse_worker_that_can_run_code(port).await?;
            Ok(Resolved::Other(port))
        }
    }
}

/// A process started with `--no-exec` (or `MESHFOX_NO_EXEC`) must never end up
/// as the client of a worker that can run code: the restriction is the
/// caller's, and a shared worker (an editor's, a coordinator's, an earlier
/// `view`) was started by someone else. A worker that is already gone is not
/// refused here; the caller looks one up again, and that lookup is checked
/// the same way.
async fn refuse_worker_that_can_run_code(port: u16) -> io::Result<()> {
    if !meshfox_core::capabilities::requested().no_exec {
        return Ok(());
    }
    if matches!(crate::worker_client::ping(port).await, WorkerHealth::Gone) {
        return Ok(());
    }
    if crate::worker_client::info(port).await.no_exec {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "the worker on port {port} can run code, and this process runs with --no-exec; stop that \
         worker, or open the canvas with --read-only to get a private one"
    )))
}

/// Find a running worker. Never asks the coordinator to start one.
pub async fn get(canvas_path: &Path) -> io::Result<Option<u16>> {
    let root = crate::canvas_root_dir(canvas_path);
    if let Some(socket) = meshfox_core::config::server_socket(root) {
        let canonical = canvas_path.canonicalize()?;
        let cores = watcher_protocol::request_list_cores(&socket).await?;
        return match cores.into_iter().find(|c| c.canvas_path == canonical) {
            Some(core) => core
                .port
                .map(Some)
                .ok_or_else(|| io::Error::other("core is still starting")),
            None => Ok(None),
        };
    }
    worker_lock::get(canvas_path)
}

/// Return a worker that can own a short CLI or MCP operation. If this
/// process wins the per-file lock, keep it in an embedded worker until the
/// caller's Tokio runtime ends. A failed bind is an error, never permission
/// to write the canvas directly.
///
/// A worker found in another process is probed before it is returned: one
/// embedded in a short command (`logs --list`, `status`) goes away with that
/// command, and a caller that wins no lock can read its port in the moment
/// between the command finishing and the lock being released. Handing that
/// port out makes `run` fail with "could not connect to the worker", so a
/// worker that is already gone is looked up (or started) again instead.
pub async fn get_or_spawn(canvas_path: &Path) -> io::Result<u16> {
    const ATTEMPTS: u32 = 40;
    const RETRY_AFTER: std::time::Duration = std::time::Duration::from_millis(50);
    for attempt in 1..=ATTEMPTS {
        match resolve(canvas_path).await? {
            Resolved::Other(port) => {
                let gone = matches!(crate::worker_client::ping(port).await, WorkerHealth::Gone);
                if !gone || attempt == ATTEMPTS {
                    return Ok(port);
                }
                tokio::time::sleep(RETRY_AFTER).await;
            }
            Resolved::Us(guard) => {
                let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
                let worker = tokio::spawn(meshfox_server::serve_as_worker(
                    canvas_path.to_path_buf(),
                    0,
                    false,
                    None,
                    true,
                    guard,
                    Some(ready_tx),
                ));
                return ready_port(worker, ready_rx).await;
            }
        }
    }
    unreachable!("the last attempt returns")
}

/// The port an embedded worker reports once it serves. A worker that stops
/// before that fails with its own reason, such as a canvas that doesn't parse.
pub async fn ready_port(
    worker: tokio::task::JoinHandle<io::Result<()>>,
    ready: tokio::sync::oneshot::Receiver<u16>,
) -> io::Result<u16> {
    if let Ok(port) = ready.await {
        return Ok(port);
    }
    let failed = |why: String| io::Error::other(format!("failed to start the worker{why}"));
    Err(match worker.await {
        Ok(Err(e)) => e,
        Ok(Ok(())) => failed(String::new()),
        Err(e) => failed(format!(": {e}")),
    })
}

/// Detached execution requires a configured external coordinator to own the core.
/// An existing standalone core is insufficient: never fall back to local discovery.
pub async fn get_or_spawn_detached(canvas_path: &Path) -> io::Result<u16> {
    let root = crate::canvas_root_dir(canvas_path);
    let socket = meshfox_core::config::server_socket(root).ok_or_else(|| {
        io::Error::other("--detach requires a configured coordinator (server_socket)")
    })?;
    watcher_protocol::request_port(&socket, &canvas_path.canonicalize()?).await
}

/// Hands `canvas_path` off to the `server_socket`-configured coordinator
/// instead of `view` becoming its own watcher — the replacement for the
/// now-removed `meshfox open` command, folded into `view`'s own top-level
/// dispatch (see `crate::main`'s `Command::View` arm).
///
/// No "find and launch the app if it's not running" fallback here (an
/// earlier version of this had one, mirroring the old `meshfox open`'s
/// `resolve_daemon_app` + spawn + poll-retry) — the coordinator's own
/// LaunchAgent now uses launchd socket activation (`macos/app.canvas.md`'s
/// `build` node registers it, `UnixSocketServer.swift` inherits the fd via
/// `launch_activate_socket`), so the well-known socket is *always* live
/// from the moment that LaunchAgent is loaded, whether or not the daemon
/// process happens to be running at this exact instant: launchd itself
/// spawns/wakes it on first connection. A [`watcher_protocol::request_open`]
/// failure here therefore means the LaunchAgent isn't installed at all
/// (not "temporarily not started") — a real, actionable error pointing at
/// `macos/app.canvas.md`, never a silent fallback to `view`'s own private
/// watcher (that would defeat the entire point of configuring
/// `server_socket` in the first place).
///
/// Returns `Ok(None)` if no `server_socket` is configured at all (the
/// common case — caller should fall through to `view`'s own watcher/worker
/// behavior unchanged), `Ok(Some(()))` once handed off successfully, `Err`
/// otherwise — either the coordinator itself was unreachable (see the
/// `io::ErrorKind::Other` check below for how that's told apart from the
/// next case), or it *was* reached but failed to actually open anything —
/// a real error from the worker it spawned (a malformed canvas file, most
/// commonly), relayed back exactly as `request_open` received it rather
/// than wrapped in a "can't reach it" message that would no longer be true
/// (see `watcher_protocol.rs`'s own doc comment for why `Open` can fail
/// this way at all now).
pub async fn hand_off_to_configured_coordinator(
    canvas_path: &Path,
    fragment: Option<String>,
) -> Result<Option<()>, String> {
    let canvas_root = crate::canvas_root_dir(canvas_path);
    let Some(socket) = meshfox_core::config::server_socket(canvas_root) else {
        return Ok(None);
    };
    // A read-only core is always private (see `resolve`): handing it to a
    // coordinator would start one that shares state and is not restricted.
    // Said out loud, because a configured coordinator is otherwise the rule.
    if meshfox_core::capabilities::requested().read_only {
        eprintln!(
            "meshfox view: --read-only: the configured external coordinator ({}) is not used; \
             serving {} in a private worker",
            socket.display(),
            canvas_path.display()
        );
        return Ok(None);
    }
    let canonical = canvas_path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", canvas_path.display()))?;

    watcher_protocol::request_open(&socket, &canonical, fragment)
        .await
        .map(Some)
        .map_err(|e| {
            // `parse_ack`'s own `io::Error::other(error)` is exactly (and
            // only) how a *reached* coordinator's real `{"error": ...}"`
            // reply surfaces here — every other failure (connection
            // refused/not found, a malformed reply, a timeout) means the
            // coordinator itself is the problem.
            if e.kind() == io::ErrorKind::Other {
                e.to_string()
            } else {
                format!(
                    "couldn't reach the coordinator at {}: {e} — is its LaunchAgent installed? \
                     see macos/app.canvas.md's \"Build & install\"",
                    socket.display()
                )
            }
        })
}
