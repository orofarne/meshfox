//! Evaluating embedded ` ```starlark constraint ` fences: sandboxed
//! Starlark contracts over the document tree, run by `meshfox check`.
//!
//! A constraint is a fence living in some node's Markdown body (see
//! `crate::fence::scan_constraint_blocks`), not a node type of its own — a
//! node can carry zero, one, or several. Each constraint's script gets
//! `doc` — the document's root node — and `self` — the node whose body the
//! fence lives in — built fresh from the `Canvas` before every run: plain
//! Starlark values (structs, closures over a shared node list) with no
//! reference back into Rust, so there's nothing for the sandbox to leak
//! into or mutate. There's no separate "document" type — every node,
//! `doc` included, exposes `.children()`/`.descendants()`/`.node(id)`/
//! `.nodes_with_tag(tag)`, so a script scopes a check to its own subtree
//! with `self.descendants()` the same way it would reach the whole
//! document via `doc.descendants()`. `fail(msg)` records a violation
//! without stopping the script, so one constraint can report every
//! offending node in a single run instead of just the first. Evaluation is
//! bounded (tick count, callstack depth, heap size) so a buggy or
//! adversarial script can't hang or blow up whatever's calling `evaluate`
//! (`meshfox check`, or the server evaluating every constraint on every
//! canvas load).
//!
//! Every node also exposes `.text` (its own raw Markdown body -- already
//! part of the document, just not previously threaded into the sandbox)
//! and, for a `file`-type node, `.content()`/`.json()`/`.yaml()`/`.toml()`/
//! `.csv()` -- the bytes its target already points at on disk (see
//! `crate::file_read`, confined to `base_dir` the same way the server's
//! `display="code"` preview is), parsed and re-expressed as Starlark
//! values. This is the sandbox's *only* window onto anything outside the
//! document: the target was a choice the document's own author already
//! made (visible right there as the node's link), and `evaluate`/
//! `annotate_status` only resolve targets when their caller opts in by
//! passing a `base_dir` -- `None` (e.g. every test below, or any consumer
//! evaluating a canvas that was never read from a real file) makes every
//! one of these calls return `None`, same as a `file` node with no target
//! or one that fails to resolve/parse. All five are computed once per
//! `evaluate` call (while building the prelude, not lazily mid-script), so
//! one `evaluate` run means at most one disk read and one parse attempt
//! per parser per `file` node, however many constraint fences the document
//! has -- but also means that cost is paid for every `file` node in a
//! canvas with at least one constraint fence, whether or not any fence
//! actually calls these methods.

use crate::canvas::{Canvas, Node, NodeType};
use starlark::any::ProvidesStaticType;
use starlark::environment::{Globals, GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use std::path::Path;

/// `Dialect::Standard` alone only allows `for`/`if` inside a `def` (as in a
/// Bazel BUILD file) — too restrictive for a short predicate script that's
/// really just "loop over some nodes and call `fail`". Everything else
/// about `Standard` (no type annotations, no f-strings, ...) stays as-is.
pub(crate) fn dialect() -> Dialect {
    Dialect {
        enable_top_level_stmt: true,
        ..Dialect::Standard
    }
}
use serde::{Deserialize, Serialize};
use starlark::values::none::NoneType;
use starlark::values::Value;
use std::cell::RefCell;
use std::fmt::Write as _;

/// Result of running one embedded constraint fence's script.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConstraintResult {
    /// Id of the node whose body the fence lives in.
    pub node_id: String,
    /// Title of the node whose body the fence lives in.
    pub title: String,
    /// Human-readable identifier for this fence specifically, since a node
    /// can carry more than one: the explicit `name="..."` attribute (as
    /// `"<node-id>/<name>"`) if given, else just `node_id` when it's the
    /// node's only constraint, else `"<node-id>#<n>"` (1-based, in document
    /// order) to keep multiple unnamed ones apart.
    pub label: String,
    pub ok: bool,
    /// Every `fail(msg)` call the script made, in order. On a script/parse
    /// error or a resource-limit trip, this holds that one error message
    /// instead — either way, `ok` is false whenever this is non-empty.
    pub messages: Vec<String>,
}

/// One constraint fence's result, in the shape sent over `GET /api/canvas`
/// (see `crate::canvas::Node::constraint_results`) — same information as
/// `ConstraintResult` minus the node's own id/title, which the `Node` this
/// rides along on already carries.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConstraintStatus {
    pub label: String,
    pub ok: bool,
    pub messages: Vec<String>,
}

impl From<ConstraintResult> for ConstraintStatus {
    fn from(r: ConstraintResult) -> Self {
        ConstraintStatus {
            label: r.label,
            ok: r.ok,
            messages: r.messages,
        }
    }
}

/// The default identifier for a constraint fence with no explicit
/// `name="..."` — see `ConstraintResult::label`.
fn label_for(node_id: &str, name: Option<&str>, index: usize, total_in_node: usize) -> String {
    match name {
        Some(name) => format!("{node_id}/{name}"),
        None if total_in_node <= 1 => node_id.to_string(),
        None => format!("{node_id}#{index}"),
    }
}

/// Instruction-count budget per constraint run (checked periodically, not
/// per-instruction — see `starlark::eval::Evaluator::set_max_tick_count`).
/// Generous for a script that's just filtering/looping over a node list,
/// tight enough to fail fast on a real infinite loop.
const MAX_TICKS: u64 = 1_000_000;
const MAX_CALLSTACK: usize = 64;
const MAX_HEAP_BYTES: usize = 64 * 1024 * 1024;

/// Every `fail(msg)` call a running script has made so far, shared with the
/// `fail` builtin through `Evaluator::extra` (see the crate-level "Collect
/// Starlark values" pattern this mirrors).
#[derive(Debug, Default, ProvidesStaticType)]
pub(crate) struct Violations(RefCell<Vec<String>>);

impl Violations {
    fn push(&self, msg: String) {
        self.0.borrow_mut().push(msg);
    }
}

#[starlark::starlark_module]
fn constraint_globals(builder: &mut GlobalsBuilder) {
    /// Record a violation without stopping the script — call it once per
    /// offending node so one constraint can report all of them in one run.
    fn fail<'v>(msg: &str, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<NoneType> {
        eval.extra
            .expect("Violations always set before eval_module")
            .downcast_ref::<Violations>()
            .expect("extra is always a Violations")
            .push(msg.to_string());
        Ok(NoneType)
    }
}

/// Builtins the Starlark standard library lacks but a document script
/// reaches for as soon as it counts or totals things — shared by constraint
/// and render fences so both dialects agree.
#[starlark::starlark_module]
pub(crate) fn sequence_globals(builder: &mut GlobalsBuilder) {
    /// `sum(items, start=0)`: adds up the items of an iterable (ints, floats,
    /// or anything else `+` accepts, such as lists or strings when `start` is
    /// of that type); `start` is returned for an empty iterable.
    fn sum<'v>(
        items: Value<'v>,
        start: Option<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        let heap = eval.heap();
        let mut total = start.unwrap_or_else(|| heap.alloc(0));
        for item in items.iterate(heap)? {
            total = total.add(item, heap)?;
        }
        Ok(total)
    }
}

fn globals() -> Globals {
    let mut builder =
        GlobalsBuilder::extended_by(&[LibraryExtension::StructType, LibraryExtension::Json]);
    crate::starlark_lib::register(&mut builder);
    builder
        .with(constraint_globals)
        .with(sequence_globals)
        .build()
}

/// `evaluate`, additionally letting `file` nodes read targets under the
/// directories `access` trusts (`type="dir"` variables, `@tmp`).
pub fn evaluate_with_access(
    canvas: &Canvas,
    base_dir: Option<&Path>,
    access: &dyn crate::file_source::FileSource,
    vars: &crate::script_vars::ScriptVars,
) -> Vec<ConstraintResult> {
    let prelude = build_prelude(canvas, base_dir, access);
    let globals = globals();
    let mut results = Vec::new();
    for node in &canvas.nodes {
        let blocks = crate::fence::scan_constraint_blocks(node.own_text());
        let total = blocks.len();
        for (i, block) in blocks.into_iter().enumerate() {
            let prelude = format!("{prelude}{}", vars.prelude_for(canvas, &node.id));
            results.push(evaluate_one(&prelude, &globals, node, block, i + 1, total));
        }
    }
    results
}

/// `annotate_status` with a [`crate::dirvars::FileAccess`] (see
/// `evaluate_with_access`).
pub fn annotate_status_with_access(
    canvas: &mut Canvas,
    base_dir: Option<&Path>,
    access: &dyn crate::file_source::FileSource,
    vars: &crate::script_vars::ScriptVars,
) {
    let mut by_node: std::collections::HashMap<String, Vec<ConstraintStatus>> =
        std::collections::HashMap::new();
    for result in evaluate_with_access(canvas, base_dir, access, vars) {
        by_node
            .entry(result.node_id.clone())
            .or_default()
            .push(result.into());
    }
    for node in &mut canvas.nodes {
        if let Some(results) = by_node.remove(&node.id) {
            node.constraint_results = results;
        }
    }
}

fn evaluate_one(
    prelude: &str,
    globals: &Globals,
    node: &Node,
    block: crate::fence::ConstraintBlock,
    index: usize,
    total_in_node: usize,
) -> ConstraintResult {
    let node_id = node.id.clone();
    let title = node.title.clone();
    let label = label_for(&node_id, block.name.as_deref(), index, total_in_node);

    let prelude = format!("{prelude}self = doc.node({})\n", star_str(&node_id));
    let violations = Violations::default();

    let outcome: Result<(), String> = Module::with_temp_heap(|module| {
        run_module(
            &module,
            &prelude,
            &block.code,
            &label,
            globals,
            Some(&violations),
            None,
        )
    });

    let mut messages = violations.0.into_inner();
    let ok = messages.is_empty() && outcome.is_ok();
    if let Err(e) = outcome {
        messages.push(e);
    }

    ConstraintResult {
        node_id,
        title,
        label,
        ok,
        messages,
    }
}

/// Shared bounded evaluator for constraints and computed Markdown.
pub(crate) fn run_module<'v, 'a>(
    module: &'a Module<'v>,
    prelude: &str,
    source: &str,
    label: &str,
    globals: &Globals,
    violations: Option<&'a Violations>,
    printer: Option<&'a dyn starlark::PrintHandler>,
) -> Result<(), String> {
    let ast = AstModule::parse(&format!("{label}.star"), source.to_owned(), &dialect())
        .map_err(|e| e.to_string())?;
    let mut eval = Evaluator::new(module);
    eval.set_max_callstack_size(MAX_CALLSTACK)
        .map_err(|e| e.to_string())?;
    eval.set_max_heap_size(MAX_HEAP_BYTES)
        .map_err(|e| e.to_string())?;
    eval.set_max_tick_count(MAX_TICKS)
        .map_err(|e| e.to_string())?;
    if let Some(violations) = violations {
        eval.extra = Some(violations);
    }
    if let Some(printer) = printer {
        eval.set_print_handler(printer);
    }
    let setup = AstModule::parse("document.star", prelude.to_owned(), &dialect())
        .map_err(|e| e.to_string())?;
    eval.eval_module(setup, globals)
        .map_err(|e| e.to_string())?;
    eval.eval_module(ast, globals).map_err(|e| e.to_string())?;
    Ok(())
}

/// Starlark source defining `doc` — the document's root node — and every
/// other node in `canvas` as a read-only struct reachable from it via
/// `.children()`/`.descendants()`. There's no separate "document" type:
/// `doc` is exactly the same shape as any node a script reaches through
/// `.children()`, just the one with no `parent`. Built fresh from the
/// `Canvas` for every `evaluate` call (not held onto or reused across
/// calls), so a script can never see a stale document. `base_dir` is only
/// used here, to resolve each `file`-type node's target once up front —
/// see `file_data_literals`.
pub(crate) fn build_prelude(
    canvas: &Canvas,
    base_dir: Option<&Path>,
    access: &dyn crate::file_source::FileSource,
) -> String {
    let mut out = String::new();
    out.push_str(
        "def _children_of(id):\n\
         \x20   return [n for n in _nodes if n.parent == id]\n\
         \n\
         def _descendants_of(id):\n\
         \x20   result = []\n\
         \x20   for c in _children_of(id):\n\
         \x20       result.append(c)\n\
         \x20       result += _descendants_of(c.id)\n\
         \x20   return result\n\
         \n\
         def _node_by_id(id):\n\
         \x20   for n in _nodes:\n\
         \x20       if n.id == id:\n\
         \x20           return n\n\
         \x20   return None\n\
         \n\
         def _nodes_with_tag(tag):\n\
         \x20   return [n for n in _nodes if tag in n.tags]\n\
         \n\
         def _make_node(id, title, type, parent, tags, text, created_at, updated_at, created_at_ts, updated_at_ts, _content, _json, _yaml, _toml, _csv):\n\
         \x20   return struct(\n\
         \x20       id = id,\n\
         \x20       title = title,\n\
         \x20       type = type,\n\
         \x20       parent = parent,\n\
         \x20       tags = tags,\n\
         \x20       text = text,\n\
         \x20       created_at = created_at,\n\
         \x20       updated_at = updated_at,\n\
         \x20       created_at_ts = created_at_ts,\n\
         \x20       updated_at_ts = updated_at_ts,\n\
         \x20       children = lambda: _children_of(id),\n\
         \x20       descendants = lambda: _descendants_of(id),\n\
         \x20       node = _node_by_id,\n\
         \x20       nodes_with_tag = _nodes_with_tag,\n\
         \x20       content = lambda: _content,\n\
         \x20       json = lambda: _json,\n\
         \x20       yaml = lambda: _yaml,\n\
         \x20       toml = lambda: _toml,\n\
         \x20       csv = lambda: _csv,\n\
         \x20   )\n\
         \n",
    );

    out.push_str("_nodes = [\n");
    for n in &canvas.nodes {
        let tags = n
            .tags
            .iter()
            .map(|t| star_str(t))
            .collect::<Vec<_>>()
            .join(", ");
        let parent = match &n.parent {
            Some(p) => star_str(p),
            None => "None".to_string(),
        };
        let created_at = match &n.created_at {
            Some(v) => star_str(v),
            None => "None".to_string(),
        };
        let updated_at = match &n.updated_at {
            Some(v) => star_str(v),
            None => "None".to_string(),
        };
        let created_at_ts = match n
            .created_at
            .as_deref()
            .and_then(crate::timestamp::unix_timestamp)
        {
            Some(ts) => ts.to_string(),
            None => "None".to_string(),
        };
        let updated_at_ts = match n
            .updated_at
            .as_deref()
            .and_then(crate::timestamp::unix_timestamp)
        {
            Some(ts) => ts.to_string(),
            None => "None".to_string(),
        };
        let file_data = file_data_literals(n, base_dir, access);
        let _ = writeln!(
            out,
            "    _make_node(id={}, title={}, type={}, parent={}, tags=[{}], text={}, \
             created_at={}, updated_at={}, created_at_ts={}, updated_at_ts={}, \
             _content={}, _json={}, _yaml={}, _toml={}, _csv={}),",
            star_str(&n.id),
            star_str(&n.title),
            star_str(n.node_type.as_str()),
            parent,
            tags,
            star_str(&n.text),
            created_at,
            updated_at,
            created_at_ts,
            updated_at_ts,
            file_data.content,
            file_data.json,
            file_data.yaml,
            file_data.toml,
            file_data.csv,
        );
    }
    out.push_str("]\n\n");
    out.push_str("doc = [n for n in _nodes if n.parent == None][0]\n\n");
    out
}

/// The Starlark-literal-source form of a `file`-type node's target: its raw
/// content (for `.content()`), plus the same content re-parsed three ways
/// (for `.json()`/`.yaml()`/`.toml()`) and, separately, as tabular data
/// (for `.csv()`) — each `"None"` (the literal, not absence-of-a-field) if
/// the node isn't a `file` node, has no target, the target doesn't resolve
/// under `base_dir` (see `crate::file_read::preview`), or that particular
/// parse fails. A node calling `.json()` on a `.toml` file just gets `None`
/// back, same as calling it on a node with no target at all — the script
/// decides what that means, same as any other `fail`-worthy condition.
struct FileDataLiterals {
    content: String,
    json: String,
    yaml: String,
    toml: String,
    csv: String,
}

fn file_data_literals(
    node: &Node,
    base_dir: Option<&Path>,
    access: &dyn crate::file_source::FileSource,
) -> FileDataLiterals {
    let none = || FileDataLiterals {
        content: "None".to_string(),
        json: "None".to_string(),
        yaml: "None".to_string(),
        toml: "None".to_string(),
        csv: "None".to_string(),
    };
    if node.node_type != NodeType::File {
        return none();
    }
    let (Some(dir), Some(target)) = (base_dir, node.target.as_deref()) else {
        return none();
    };
    let Ok(preview) = crate::file_source::FileSource::preview(access, dir, target) else {
        return none();
    };

    let as_lit = |parsed: Option<serde_json::Value>| match parsed {
        Some(v) => json_value_to_starlark(&v),
        None => "None".to_string(),
    };

    FileDataLiterals {
        content: star_str(&preview.content),
        json: as_lit(serde_json::from_str(&preview.content).ok()),
        yaml: as_lit(serde_norway::from_str(&preview.content).ok()),
        toml: as_lit(toml::from_str(&preview.content).ok()),
        csv: as_lit(parse_csv(&preview.content)),
    }
}

/// A `serde_json::Value` re-expressed as a Starlark literal expression —
/// how every parsed `file` node's data reaches the sandbox (see
/// `file_data_literals`), same "generate source text, not runtime values"
/// approach `build_prelude` already uses for node fields. Numbers pass
/// through `serde_json::Number`'s own `Display`, which already renders
/// exactly the token Starlark expects (`123`, `-4`, `1.5`, ...).
fn json_value_to_starlark(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "None".to_string(),
        serde_json::Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => star_str(s),
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(json_value_to_starlark).collect();
            format!("[{}]", parts.join(", "))
        }
        serde_json::Value::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{}: {}", star_str(k), json_value_to_starlark(v)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

/// CSV text parsed into a `Value::Array` of `Value::Object` rows, each
/// keyed by header — the shape `.csv()` hands to a constraint. `None` for
/// anything that doesn't parse as CSV (including "no header row"), rather
/// than a partial result.
fn parse_csv(content: &str) -> Option<serde_json::Value> {
    let mut reader = csv::ReaderBuilder::new().from_reader(content.as_bytes());
    let headers = reader.headers().ok()?.clone();
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.ok()?;
        let mut row = serde_json::Map::new();
        for (header, cell) in headers.iter().zip(record.iter()) {
            row.insert(
                header.to_string(),
                serde_json::Value::String(cell.to_string()),
            );
        }
        rows.push(serde_json::Value::Object(row));
    }
    Some(serde_json::Value::Array(rows))
}

/// A Starlark double-quoted string literal for `s` — same escaping rules
/// as Python's, which is all a node id/title/tag should ever need since
/// they're arbitrary user text (a heading can contain a `"` or a newline).
pub(crate) fn star_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use crate::test_disk::DiskFiles;

    fn evaluate(c: &crate::canvas::Canvas, base: Option<&Path>) -> Vec<ConstraintResult> {
        evaluate_with_access(c, base, &DiskFiles, &Default::default())
    }

    fn annotate_status(c: &mut crate::canvas::Canvas, base: Option<&Path>) {
        annotate_status_with_access(c, base, &DiskFiles, &Default::default())
    }

    use super::*;
    pub use crate::canvas::Canvas;

    fn canvas(md: &str) -> Canvas {
        Canvas::from_markdown(md).unwrap()
    }

    #[test]
    fn a_passing_constraint_has_no_messages() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\npass\n```\n",
        );
        let results = evaluate(&c, None);
        assert_eq!(results.len(), 1);
        assert!(results[0].ok, "{:?}", results[0].messages);
        assert!(results[0].messages.is_empty());
        assert_eq!(results[0].label, "check");
    }

    #[test]
    fn fail_records_a_message_without_stopping_the_script() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\nfail(\"first\")\nfail(\"second\")\n```\n",
        );
        let results = evaluate(&c, None);
        assert!(!results[0].ok);
        assert_eq!(
            results[0].messages,
            vec!["first".to_string(), "second".to_string()]
        );
    }

    #[test]
    fn sum_is_available_to_constraints() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\nif sum([1, 2, 3]) != 6 or sum([], 4) != 4:\n    fail(\"sum is wrong\")\n```\n",
        );
        let results = evaluate(&c, None);
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn a_plain_starlark_fence_without_the_flag_is_not_a_constraint() {
        // A documentation example showing Starlark syntax, not an actual
        // check — same as an unnamed bash fence isn't runnable.
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Example\n<!-- meshfox:node id=\"example\" -->\n\n\
             ```starlark\nfail(\"not actually run\")\n```\n",
        );
        assert!(evaluate(&c, None).is_empty());
    }

    #[test]
    fn a_constraint_fence_coexists_with_prose_and_other_content() {
        // The whole point of embedding: a node keeps its normal prose (and
        // other fences) alongside its check, rather than needing a
        // dedicated node whose body is exactly one fence.
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             Some prose explaining the rule.\n\n\
             ```bash name=\"build\"\ncargo build\n```\n\n\
             ```starlark constraint\npass\n```\n\n\
             More prose after.\n",
        );
        let results = evaluate(&c, None);
        assert_eq!(results.len(), 1);
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn multiple_unnamed_constraints_in_one_node_get_indexed_labels() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\npass\n```\n\n\
             ```starlark constraint\nfail(\"second one\")\n```\n",
        );
        let results = evaluate(&c, None);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].label, "check#1");
        assert!(results[0].ok);
        assert_eq!(results[1].label, "check#2");
        assert!(!results[1].ok);
    }

    #[test]
    fn a_named_constraint_is_labeled_node_id_slash_name() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint name=\"table-shape\"\npass\n```\n",
        );
        let results = evaluate(&c, None);
        assert_eq!(results[0].label, "check/table-shape");
    }

    #[test]
    fn nodes_with_tag_and_children_see_the_real_tree() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Table\n<!-- meshfox:node id=\"table\" tags=\"table\" -->\n\n\
             ### Schema\n<!-- meshfox:node id=\"schema\" type=\"file\" -->\n\n[schema](schema.sql)\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             for n in doc.nodes_with_tag(\"table\"):\n\
             \x20   files = [c for c in n.children() if c.type == \"file\"]\n\
             \x20   if len(files) != 1:\n\
             \x20       fail(n.id + \": expected exactly one file child, got \" + str(len(files)))\n\
             ```\n",
        );
        let results = evaluate(&c, None);
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn nodes_with_tag_catches_a_real_violation() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Table\n<!-- meshfox:node id=\"table\" tags=\"table\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             for n in doc.nodes_with_tag(\"table\"):\n\
             \x20   files = [c for c in n.children() if c.type == \"file\"]\n\
             \x20   if len(files) != 1:\n\
             \x20       fail(n.id + \": expected exactly one file child, got \" + str(len(files)))\n\
             ```\n",
        );
        let results = evaluate(&c, None);
        assert!(!results[0].ok);
        assert_eq!(
            results[0].messages,
            vec!["table: expected exactly one file child, got 0".to_string()]
        );
    }

    #[test]
    fn nodes_with_tag_is_available_from_any_node_not_just_doc() {
        // `nodes_with_tag`/`node` are document-wide lookups, but they're
        // the same closure on every node (not doc-specific) — calling them
        // via `self` instead of `doc` works identically.
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Table\n<!-- meshfox:node id=\"table\" tags=\"table\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\nif len(self.nodes_with_tag(\"table\")) != 1:\n\x20   fail(\"expected one\")\n```\n",
        );
        let results = evaluate(&c, None);
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn self_is_the_node_the_fence_lives_in() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             if self.id != \"check\" or self.type != \"text\":\n\
             \x20   fail(\"self is wrong: \" + self.id)\n\
             ```\n",
        );
        let results = evaluate(&c, None);
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn self_descendants_scopes_a_check_to_its_own_node_s_subtree() {
        // Mirrors the real shape that motivated `descendants`: a
        // constraint typically governs the subtree of the node its fence
        // lives in (like `table-shape` living directly in `entities`,
        // above `references`/`user-data`/`app-data`), and the
        // `table`-tagged node is nested two levels under that node — a
        // plain `self.children()` wouldn't reach it, only `descendants`
        // does. A sibling subtree with its own `table` node sits outside
        // `self`, and must NOT be seen — unlike the whole-document
        // `nodes_with_tag`, `descendants` only walks `self`'s own subtree.
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             for n in self.descendants():\n\
             \x20   if \"table\" in n.tags:\n\
             \x20       files = [c for c in n.children() if c.type == \"file\"]\n\
             \x20       if len(files) != 1:\n\
             \x20           fail(n.id + \": expected exactly one file child, got \" + str(len(files)))\n\
             ```\n\n\
             ### User Data\n<!-- meshfox:node id=\"user-data\" parent=\"check\" -->\n\n\
             #### Schedule\n<!-- meshfox:node id=\"schedule\" tags=\"table\" -->\n\n\
             ##### schema.sql\n<!-- meshfox:node id=\"schedule-schema\" type=\"file\" -->\n\n[s](s.sql)\n\n\
             ## Outside\n<!-- meshfox:node id=\"outside\" -->\n\n\
             ### Unrelated table\n<!-- meshfox:node id=\"unrelated-table\" tags=\"table\" -->\n\n\
             body\n",
        );
        let results = evaluate(&c, None);
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn self_descendants_still_catches_a_violation_nested_two_levels_down() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             for n in self.descendants():\n\
             \x20   if \"table\" in n.tags:\n\
             \x20       files = [c for c in n.children() if c.type == \"file\"]\n\
             \x20       if len(files) != 1:\n\
             \x20           fail(n.id + \": expected exactly one file child, got \" + str(len(files)))\n\
             ```\n\n\
             ### User Data\n<!-- meshfox:node id=\"user-data\" parent=\"check\" -->\n\n\
             #### Schedule\n<!-- meshfox:node id=\"schedule\" tags=\"table\" -->\n\nbody\n",
        );
        let results = evaluate(&c, None);
        assert!(!results[0].ok);
        assert_eq!(
            results[0].messages,
            vec!["schedule: expected exactly one file child, got 0".to_string()]
        );
    }

    #[test]
    fn a_syntax_error_is_reported_as_a_failure_not_a_panic() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\nthis is not valid starlark(((\n```\n",
        );
        let results = evaluate(&c, None);
        assert!(!results[0].ok);
        assert_eq!(results[0].messages.len(), 1);
    }

    #[test]
    fn a_runaway_loop_is_stopped_by_the_tick_limit() {
        // Starlark has no `while` (disallowed by the grammar entirely, for
        // exactly this reason) — a huge-but-finite `for` over `range()` is
        // the way to build an expensive-enough loop to trip the budget.
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\nfor i in range(100000000):\n\x20   pass\n```\n",
        );
        let results = evaluate(&c, None);
        assert!(!results[0].ok);
        assert_eq!(results[0].messages.len(), 1);
    }

    #[test]
    fn a_title_with_special_characters_round_trips_through_the_prelude() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## He said \"hi\"\n<!-- meshfox:node id=\"quoted\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             n = doc.node(\"quoted\")\n\
             if n.title != 'He said \"hi\"':\n\
             \x20   fail(\"title mismatch: \" + n.title)\n\
             ```\n",
        );
        let results = evaluate(&c, None);
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn nodes_without_constraint_fences_are_not_evaluated() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\nsome text\n");
        assert!(evaluate(&c, None).is_empty());
    }

    #[test]
    fn annotate_status_writes_results_onto_the_owning_node() {
        let mut c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\nfail(\"nope\")\n```\n",
        );
        assert!(c.node("root").unwrap().constraint_results.is_empty());
        assert!(c.node("check").unwrap().constraint_results.is_empty());

        annotate_status(&mut c, None);

        assert!(c.node("root").unwrap().constraint_results.is_empty());
        let results = &c.node("check").unwrap().constraint_results;
        assert_eq!(results.len(), 1);
        assert!(!results[0].ok);
        assert_eq!(results[0].messages, vec!["nope".to_string()]);
    }

    #[test]
    fn annotate_status_marks_a_passing_constraint_ok() {
        let mut c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\npass\n```\n",
        );
        annotate_status(&mut c, None);
        let results = &c.node("check").unwrap().constraint_results;
        assert!(results[0].ok);
        assert!(results[0].messages.is_empty());
    }

    #[test]
    fn annotate_status_writes_multiple_results_for_multiple_fences() {
        let mut c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint name=\"a\"\npass\n```\n\n\
             ```starlark constraint name=\"b\"\nfail(\"nope\")\n```\n",
        );
        annotate_status(&mut c, None);
        let results = &c.node("check").unwrap().constraint_results;
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].label, "check/a");
        assert!(results[0].ok);
        assert_eq!(results[1].label, "check/b");
        assert!(!results[1].ok);
    }

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("meshfox-constraint-test-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn evaluate_with_vars(
        c: &crate::canvas::Canvas,
        vars: &crate::script_vars::ScriptVars,
    ) -> Vec<ConstraintResult> {
        evaluate_with_access(c, None, &DiskFiles, vars)
    }

    #[test]
    fn vars_are_typed_and_scoped_to_the_declaring_subtree() {
        use crate::script_vars::{ScriptValue, ScriptVars};
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ```starlark constraint name=\"global\"\n\
             if vars[\"NAME\"] != \"x\" or vars[\"N\"] != 3 or vars[\"ON\"] != True:\n\x20   fail(\"wrong values: \" + str(vars))\n\
             if vars[\"TAGS\"] != [\"a\", \"b\"]:\n\x20   fail(\"wrong list\")\n\
             if \"LOCAL\" in vars or vars.get(\"MISSING\") != None:\n\x20   fail(\"out of scope or missing leaked\")\n\
             ```\n\n\
             ## Inner\n<!-- meshfox:node id=\"inner\" -->\n\n\
             ```starlark constraint name=\"local\"\n\
             if vars[\"LOCAL\"] != \"here\" or vars[\"NAME\"] != \"x\":\n\x20   fail(\"inner scope lost a value\")\n\
             ```\n",
        );
        let mut vars = ScriptVars::new();
        vars.insert("NAME", "root", ScriptValue::Str("x".into()));
        vars.insert("N", "root", ScriptValue::Int(3));
        vars.insert("ON", "root", ScriptValue::Bool(true));
        vars.insert(
            "TAGS",
            "root",
            ScriptValue::List(vec![
                ScriptValue::Str("a".into()),
                ScriptValue::Str("b".into()),
            ]),
        );
        vars.insert("LOCAL", "inner", ScriptValue::Str("here".into()));
        let results = evaluate_with_vars(&c, &vars);
        assert_eq!(results.len(), 2);
        for r in &results {
            assert!(r.ok, "{}: {:?}", r.label, r.messages);
        }
    }

    #[test]
    fn vars_is_an_empty_dict_when_nothing_is_offered() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ```starlark constraint\nif len(vars) != 0:\n\x20   fail(\"not empty\")\n```\n",
        );
        assert!(evaluate(&c, None)[0].ok);
    }

    #[test]
    fn self_text_exposes_the_node_s_own_markdown_body() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             Some prose right here.\n\n\
             ```starlark constraint\nif \"Some prose\" not in self.text:\n\x20   fail(\"missing prose\")\n```\n",
        );
        let results = evaluate(&c, None);
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn file_node_content_reads_its_target_confined_to_base_dir() {
        let dir = tmp_dir("content");
        std::fs::write(dir.join("data.txt"), "hello from disk").unwrap();
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Data\n<!-- meshfox:node id=\"data\" type=\"file\" -->\n\n[data](data.txt)\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             if doc.node(\"data\").content() != \"hello from disk\":\n\
             \x20   fail(\"unexpected content: \" + str(doc.node(\"data\").content()))\n\
             ```\n",
        );
        let results = evaluate(&c, Some(&dir));
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn file_node_content_is_none_without_a_base_dir() {
        let dir = tmp_dir("no-base-dir");
        std::fs::write(dir.join("data.txt"), "hello").unwrap();
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Data\n<!-- meshfox:node id=\"data\" type=\"file\" -->\n\n[data](data.txt)\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             if doc.node(\"data\").content() != None:\n\
             \x20   fail(\"expected None with no base_dir\")\n\
             ```\n",
        );
        // No base_dir passed at all -- same as an in-memory canvas that was
        // never read from a real file.
        let results = evaluate(&c, None);
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn file_node_content_is_none_for_a_target_outside_base_dir() {
        let dir = tmp_dir("escape");
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Data\n<!-- meshfox:node id=\"data\" type=\"file\" -->\n\n[data](../../../../../etc/passwd)\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             if doc.node(\"data\").content() != None:\n\
             \x20   fail(\"escaping target should not resolve\")\n\
             ```\n",
        );
        let results = evaluate(&c, Some(&dir));
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn non_file_node_methods_all_return_none() {
        let dir = tmp_dir("non-file");
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             if self.content() != None or self.json() != None or self.yaml() != None or self.toml() != None or self.csv() != None:\n\
             \x20   fail(\"a plain node should expose no file data\")\n\
             ```\n",
        );
        let results = evaluate(&c, Some(&dir));
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn file_node_json_parses_its_target_into_a_starlark_dict() {
        let dir = tmp_dir("json");
        std::fs::write(
            dir.join("pkg.json"),
            r#"{"name": "demo", "count": 3, "tags": ["a", "b"]}"#,
        )
        .unwrap();
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Pkg\n<!-- meshfox:node id=\"pkg\" type=\"file\" -->\n\n[pkg](pkg.json)\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             data = doc.node(\"pkg\").json()\n\
             if data[\"name\"] != \"demo\" or data[\"count\"] != 3 or data[\"tags\"] != [\"a\", \"b\"]:\n\
             \x20   fail(\"unexpected json: \" + str(data))\n\
             ```\n",
        );
        let results = evaluate(&c, Some(&dir));
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn file_node_yaml_parses_its_target_into_a_starlark_dict() {
        let dir = tmp_dir("yaml");
        std::fs::write(dir.join("data.yaml"), "name: demo\ncount: 3\n").unwrap();
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Data\n<!-- meshfox:node id=\"data\" type=\"file\" -->\n\n[data](data.yaml)\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             data = doc.node(\"data\").yaml()\n\
             if data[\"name\"] != \"demo\" or data[\"count\"] != 3:\n\
             \x20   fail(\"unexpected yaml: \" + str(data))\n\
             ```\n",
        );
        let results = evaluate(&c, Some(&dir));
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn file_node_toml_parses_its_target_into_a_starlark_dict() {
        let dir = tmp_dir("toml");
        std::fs::write(
            dir.join("Cargo.toml"),
            "[dependencies]\nanyhow = \"1\"\nserde = \"1\"\n",
        )
        .unwrap();
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Manifest\n<!-- meshfox:node id=\"manifest\" type=\"file\" -->\n\n[Cargo.toml](Cargo.toml)\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             deps = doc.node(\"manifest\").toml()[\"dependencies\"]\n\
             if \"anyhow\" not in deps or \"serde\" not in deps:\n\
             \x20   fail(\"missing expected deps: \" + str(deps))\n\
             ```\n",
        );
        let results = evaluate(&c, Some(&dir));
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn file_node_csv_parses_rows_keyed_by_header() {
        let dir = tmp_dir("csv");
        std::fs::write(
            dir.join("data.csv"),
            "name,license\nanyhow,MIT\nserde,MIT\n",
        )
        .unwrap();
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Data\n<!-- meshfox:node id=\"data\" type=\"file\" -->\n\n[data](data.csv)\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             rows = doc.node(\"data\").csv()\n\
             if len(rows) != 2 or rows[0][\"name\"] != \"anyhow\" or rows[1][\"license\"] != \"MIT\":\n\
             \x20   fail(\"unexpected rows: \" + str(rows))\n\
             ```\n",
        );
        let results = evaluate(&c, Some(&dir));
        assert!(results[0].ok, "{:?}", results[0].messages);
    }

    #[test]
    fn file_node_json_is_none_when_the_target_does_not_parse_as_json() {
        let dir = tmp_dir("bad-json");
        std::fs::write(dir.join("notes.txt"), "just some prose, not json").unwrap();
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Notes\n<!-- meshfox:node id=\"notes\" type=\"file\" -->\n\n[notes](notes.txt)\n\n\
             ## Check\n<!-- meshfox:node id=\"check\" -->\n\n\
             ```starlark constraint\n\
             if doc.node(\"notes\").json() != None:\n\
             \x20   fail(\"expected None for unparseable json\")\n\
             ```\n",
        );
        let results = evaluate(&c, Some(&dir));
        assert!(results[0].ok, "{:?}", results[0].messages);
    }
}
