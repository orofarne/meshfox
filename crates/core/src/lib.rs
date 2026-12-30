//! Shared brain for meshfox's server and CLI: the canvas data model,
//! `.canvas.md` parsing/rendering, Markdown runnable-fence scanning,
//! cached-output rewriting, and code executors.
//!
//! The document model itself (parsing and patching, fence scanning, output
//! regions, the Starlark constraint/render passes) lives in `meshfox-model`,
//! which has no filesystem, process or OS dependency and builds for
//! `wasm32-unknown-unknown`. This crate re-exports it under the same module
//! paths and adds everything that touches the machine: running blocks,
//! variables and secrets, locks, and the disk-backed `FileAccess` that
//! implements the model's `FileSource`.
//!
//! See the repository README for the on-disk format and conventions (the
//! README is itself a valid meshfox document).

pub mod args;
pub mod artifacts;
pub use meshfox_model::attrs;
pub use meshfox_model::block_refs;
pub use meshfox_model::body_rev;
pub mod builtin_interpreter;
pub use meshfox_model::canvas;
pub mod canvas_call;
pub mod canvas_index;
pub mod capabilities;
pub mod cast;
pub use meshfox_model::color_spans;
pub use meshfox_model::comment;
pub mod config;
pub mod constraint;
pub mod datevars;
pub mod deps;
pub mod diagnostics;
mod dotenv;
pub mod env_state;
pub mod envjson;
pub mod exec;
pub use meshfox_model::fence;
pub mod file_read;
pub use meshfox_model::file_source;
pub mod form;
pub mod fsbrowse;
pub mod gateway_header;
pub use meshfox_model::host;
pub use meshfox_model::image_attrs;
pub mod include;
pub mod listvars;
pub use meshfox_model::locate;
pub mod mdcanvas;
pub use meshfox_model::merge;
pub use meshfox_model::nullable;
pub mod open_rules;
pub use meshfox_model::options;
pub use meshfox_model::output;
pub mod pack;
pub use meshfox_model::render;
pub mod process_env;
pub mod prune;
pub mod relocate;
pub mod run_plan;
pub mod secret_index;
pub mod secret_store;
pub mod service;
pub mod service_lock;
pub mod shared_env;
pub mod slug;
pub use meshfox_model::script_vars;
pub use meshfox_model::starlark_render;
pub use meshfox_model::subsup;
pub use meshfox_model::suggest;
pub use meshfox_model::svg;
pub mod syntax_dirs;
pub use meshfox_model::tag_colors;
pub mod tangle;
pub use meshfox_model::timestamp;
pub use meshfox_model::tree;
pub mod tui_theme;
pub mod varcache;
pub mod varout;
pub mod vars;
pub mod worker_lock;

pub use body_rev::{annotate_body_revs, body_rev};
pub use builtin_interpreter::{
    is_builtin, resolve_builtin_spec, resolve_with_env, ResolvedInterpreter,
};
pub use canvas::{ArrowEnd, Canvas, EdgeLineStyle, ExtraEdge, FileDisplay, Node, NodeType};
pub use constraint::{evaluate as evaluate_constraints, ConstraintResult, ConstraintStatus};
pub use deps::{
    closure_fingerprint, closure_fingerprint_with, compute_forced_reruns, BlockAddr, DepsError,
};
pub use exec::{
    interpreter_var_refs, is_button, is_form, is_supported_lang, resolve_command,
    resolve_interpreter, script_extension, script_file, split_interpreter, write_script_file,
    ResolvedCommand, BUTTON_LANG, FORM_LANG,
};
pub use fence::{
    fingerprint, parse_deps_list, parse_env_list, scan_code_blocks, scan_runnable_blocks,
    session_fingerprint, BlockRef, CodeBlock, EnvRef, RENDER_KINDS,
};
pub mod dirvars;
pub use dirvars::{
    expand_dir_value, expand_file_value, expand_target, hydrate_target_digests, is_tmp_ref,
    reset_tmp, tmp_dir, tmp_size, FileAccess,
};
pub use file_read::{
    confine, confine_in, preview, preview_in, ConfineError, FilePreview, PreviewError,
    FILE_PREVIEW_MAX_BYTES,
};
pub use form::{form_block, parse_form_body, parse_form_content, FormBlock, FormError, FormField};
pub use include::IncludeError;
pub use locate::{locate_node, LocateError, LocatedNode};
pub use mdcanvas::{parse_fold_override, parse_tags, FenceAttrsPatch, NodeMeta, ParseError};
pub use merge::{merge3, side_by_side, ConflictHunk, DiffKind, DiffRow, Merge, MergeConflict};
pub use options::{declared_options, OptionsError};
pub use output::{
    cached_node_output_hash, cached_output_hash, format_duration_ms, write_block_output,
    write_output, ExecOutput,
};
pub use shared_env::{load as load_shared_env, SharedEnv, SharedOrigin, SharedVar};
pub use tag_colors::{
    annotate_effective_colors, declared_tag_colors, effective_color, TagColorError,
};
pub use tree::{RunnableBlock, TreeError};
pub use varcache::VarCache;
pub use varout::{
    allocate_path as allocate_vars_out_path, from_targets,
    read_and_cleanup as read_and_cleanup_vars_out, vars_out_env, VARS_OUT_ENV, VARS_OUT_JSON_ENV,
};
pub use vars::{
    canonical_output, close_over_display_refs, close_over_var_refs, declared_vars, filter_choices,
    invalid_vars_error, map_block_env, pending_choices_source, preview_with_shared,
    resolve as resolve_vars, resolve_block_env, resolve_block_env_with_shared, resolve_with_shared,
    script_vars_for_canvas_path, script_vars_with, validate_env_refs, validate_value,
    validate_var_refs, validate_var_scope, BlockEnvResolution, ChoicesPending, FileMode,
    InvalidVar, ResolvedVars, ValueSource, VarDecl, VarType, VarsError,
};

pub use attrs::UnknownAttrError;

/// `meshfox validate`-only: fails on the first `meshfox:node`/
/// `meshfox:edge`/`meshfox:var`/`meshfox:option`/runnable-fence attribute
/// anywhere in `markdown` that its own construct doesn't recognize —
/// every other reader (`run`/`view`/`tui`/the server) keeps silently
/// accepting one it doesn't know, so a canvas written against a newer
/// format version still opens (see `attrs::UnknownAttrError`'s own doc
/// comment for why this is a separate pass rather than living in any of
/// those constructs' own parse-time error types).
pub fn validate_known_attrs(markdown: &str) -> Result<(), UnknownAttrError> {
    if let Some(e) = mdcanvas::unknown_node_edge_attr(markdown) {
        return Err(e);
    }
    if let Some(e) = vars::unknown_var_attr(markdown) {
        return Err(e);
    }
    if let Some(e) = options::unknown_option_attr(markdown) {
        return Err(e);
    }
    if let Some(e) = fence::unknown_fence_attr(markdown) {
        return Err(e);
    }
    if let Some(e) = tag_colors::unknown_tag_color_attr(markdown) {
        return Err(e);
    }
    Ok(())
}

use thiserror::Error;

#[derive(Debug, Error)]
pub enum RunError {
    #[error(transparent)]
    Tree(#[from] TreeError),
    #[error("no runnable code block named {0:?} in node {1:?}")]
    BlockNotFound(String, String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Deps(#[from] DepsError),
    /// A supplied variable value (environment, cache, shared config) does
    /// not satisfy its declared `type=` — see `vars::ResolvedVars::invalid`.
    #[error("{0}")]
    InvalidVariables(String),
}

/// Resolve `path` + `block_name` to a `BlockAddr`, then, if `with_deps` is
/// set, expand it into the full run order — every block it transitively
/// `deps=`-depends on, in dependency order, ending with the target itself
/// (see `deps::resolve_chain`). With `with_deps` false, `deps=` is skipped
/// — for a caller that wants to run *this* block only (e.g. the web UI's
/// plain "run" button next to "run chain", or the CLI's `--no-deps`) — but
/// the target's transitive `from=` sources (see `vars::VarDecl::from`,
/// `deps::resolve_from_chain`) are included either way: unlike a `deps=`
/// dependency, which might already have fresh cached output, a
/// `from=`-declared variable has no value at all until its source block
/// runs, so skipping that edge is never something `--no-deps` can mean.
/// Feed the result to a real spawner (`meshfox_server::stream_exec`), one
/// step at a time, re-parsing the canvas between steps if any step's cached
/// output is applied back to the source first (mirrors how the CLI already
/// runs a list of independently-requested blocks).
pub fn resolve_run_chain(
    canvas: &Canvas,
    path: &[&str],
    block_name: &str,
    with_deps: bool,
) -> Result<Vec<BlockAddr>, RunError> {
    let target = resolve_target(canvas, path, block_name)?;
    if with_deps {
        Ok(deps::resolve_chain(canvas, target)?)
    } else {
        Ok(deps::resolve_from_chain(canvas, target)?)
    }
}

/// The set of declared-variable names any block in `chain` actually
/// references via `env=`, `interpreter=` or artifact paths — the union
/// across the whole chain plus output-path variables needed for producer discovery. Used to scope
/// resolution/prompting to only what a specific run needs (see
/// `vars::resolve_block_env`/`vars::map_block_env`).
pub fn env_var_names_for_chain(
    canvas: &Canvas,
    chain: &[BlockAddr],
) -> std::collections::HashSet<String> {
    let mut needed = std::collections::HashSet::new();
    for addr in chain {
        if let Ok(block) = deps::find_block(canvas, addr) {
            needed.extend(direct_var_seed(&block));
            for cleanup in block.defers() {
                if let Ok(cleanup) =
                    deps::find_block(canvas, &deps::resolve_ref(&addr.node_id, &cleanup))
                {
                    needed.extend(direct_var_seed(&cleanup));
                }
            }
            if block.attrs.contains_key("inputs") {
                needed.extend(output_path_var_names(canvas));
            }
        }
    }
    // Not just the names literally in each block's own env= -- a var
    // referenced only indirectly, through another (directly-referenced)
    // var's own `default_var`/`choices_var`, still needs to be resolved
    // (and, if `from=`-computed, its own source block still needs to
    // run) for that other var's dynamic default/choices to ever be
    // materialized. A malformed declaration here degrades to "no
    // closure, just the literal names" rather than erroring -- the same
    // graceful-degradation posture `vars::resolve` itself takes; a real
    // parse error is `meshfox validate`'s job to report, not this one's.
    let decls = vars::declared_vars(canvas).unwrap_or_default();
    vars::close_over_var_refs(&decls, needed.iter().map(String::as_str))
}

/// Global variables needed to compare a consumer against every output path.
/// Local producer arguments are captures, not canvas-variable dependencies.
pub(crate) fn output_path_var_names(canvas: &Canvas) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    for node in &canvas.nodes {
        if node.plain_markdown_include {
            continue;
        }
        let signatures = crate::args::scan_node_signatures(node).unwrap_or_default();
        for mut producer in node.runnable_blocks() {
            producer.attrs.remove("inputs");
            let local: std::collections::HashSet<_> = signatures
                .iter()
                .filter(|sig| sig.block.span == producer.span)
                .flat_map(|sig| sig.args.iter().map(|arg| arg.name.as_str()))
                .collect();
            names.extend(
                artifacts::var_refs(&producer)
                    .into_iter()
                    .filter(|name| !local.contains(name.as_str())),
            );
        }
    }
    names
}

/// [`env_var_names_for_chain`] for `target`'s whole dependency chain — which
/// variables' values feed [`closure_fingerprint`] of it.
pub fn run_chain_var_names(
    canvas: &Canvas,
    target: &BlockAddr,
) -> Result<std::collections::HashSet<String>, DepsError> {
    let chain = deps::resolve_chain(canvas, target.clone())?;
    Ok(env_var_names_for_chain(canvas, &chain))
}

/// Every declared-variable name `block` itself directly references, via
/// `env=`, `interpreter=` or `inputs=`/`outputs=` paths — the
/// *seed* a closure over `default_var=`/`choices_var=` (`vars::
/// close_over_var_refs`) starts from. Shared by `env_var_names_for_chain`
/// (which unions this across a whole chain) and
/// `autorun_blocks_for_changed_vars` (which needs it per block, to decide
/// whether *this one* block cares about a variable that just changed).
fn direct_var_seed(block: &CodeBlock) -> Vec<String> {
    let mut names: Vec<String> = block.env.iter().map(|e| e.var_name.clone()).collect();
    if let Some(spec) = &block.interpreter {
        names.extend(exec::interpreter_var_refs(spec));
    }
    names.extend(artifacts::var_refs(block));
    names.extend(args::dependency_refs(block));
    names.retain(|name| !block.arguments.contains_key(name));
    names.extend(args::selected_env_var_names(block));
    names
}

/// Every `autorun`-flagged block anywhere in `canvas` whose own variable
/// closure (`env=`/`interpreter=`, transitively through `default_var=`/
/// `choices_var=` — see `direct_var_seed`/`vars::close_over_var_refs`)
/// intersects `changed` — the addresses a live session (the web server,
/// the TUI) should re-run for real, unprompted, right after committing a
/// new resolved value for one or more of `changed`'s names (typically a
/// `form` fence's own Send — see SPEC.md's "Form fences"). This only
/// decides *which* blocks to re-run, not *how*: the caller still goes
/// through the ordinary `deps::resolve_chain`/`compute_forced_reruns`
/// machinery for each one, exactly as a manually-triggered "run chain"
/// already would — `autorun` changes when a run starts, never what
/// running it does. A malformed `meshfox:var` declaration anywhere in the
/// document degrades to "no closure beyond the literal names", same
/// graceful-degradation posture `env_var_names_for_chain` already takes,
/// rather than failing this lookup entirely.
pub fn autorun_blocks_for_changed_vars(
    canvas: &Canvas,
    changed: &std::collections::HashSet<String>,
) -> Vec<BlockAddr> {
    let decls = vars::declared_vars(canvas).unwrap_or_default();
    let mut out = Vec::new();
    for node in &canvas.nodes {
        for block in node.runnable_blocks() {
            if !block.autorun {
                continue;
            }
            let Some(name) = &block.name else { continue };
            let bound;
            let block = if block.env.iter().any(|env| env.var_name.contains("${")) {
                let Ok(selected) = args::bind_node_block(node, name, &canvas.artifact_values)
                else {
                    continue;
                };
                bound = selected;
                &bound
            } else {
                &block
            };
            let seed = direct_var_seed(block);
            let closure = vars::close_over_var_refs(&decls, seed.iter().map(String::as_str));
            if closure.iter().any(|n| changed.contains(n)) {
                out.push(BlockAddr::new(node.id.clone(), name.clone()));
            }
        }
    }
    out
}

/// Resolves `path` + `block_name` to the block to actually address: tries
/// `block_name` literally, inside the node `path` resolves to (today's
/// only behavior); if that's not a runnable block there, falls back to
/// treating `block_name` as *one more path segment* — letting a node
/// addressed that way stand in for its own `default` block (see
/// `fence::default_block`: the sole implicitly- or explicitly-self-named
/// block, or one explicitly flagged `default`), so a trailing block-name
/// argument that would just repeat the node's own id can be omitted
/// entirely. Only ever takes the fallback when the literal address doesn't
/// already work, so this is fully backward compatible with every address
/// that resolved before it existed.
pub fn resolve_target(
    canvas: &Canvas,
    path: &[&str],
    block_name: &str,
) -> Result<BlockAddr, RunError> {
    let node = canvas.resolve_path(path)?;
    if block_name.contains('[')
        || crate::args::scan_node_signatures(node)
            .map_err(|e| DepsError::Arguments(e.to_string()))?
            .iter()
            .any(|s| s.block.name.as_deref() == Some(block_name))
    {
        return Ok(BlockAddr::new(&node.id, block_name));
    }
    if has_runnable_block(canvas, &node.id, block_name) {
        return Ok(BlockAddr::new(node.id.clone(), block_name.to_string()));
    }

    let mut extended: Vec<&str> = path.to_vec();
    extended.push(block_name);
    if let Ok(child) = canvas.resolve_path(&extended) {
        if let Some(name) = default_block_name(canvas, &child.id) {
            return Ok(BlockAddr::new(child.id.clone(), name));
        }
    }

    Err(RunError::BlockNotFound(
        block_name.to_string(),
        node.id.clone(),
    ))
}

fn has_runnable_block(canvas: &Canvas, node_id: &str, block_name: &str) -> bool {
    canvas.node(node_id).is_some_and(|n| {
        n.runnable_blocks()
            .iter()
            .any(|b| b.name.as_deref() == Some(block_name))
    })
}

/// The name of `node_id`'s default block, if it has exactly one (see
/// `fence::default_block`). `None` both when no block qualifies and when
/// more than one does — an ambiguous node just isn't eligible for the
/// shortcut, same as any other ambiguous case here; `meshfox validate`
/// (`deps::validate`) is what actually reports the conflict.
fn default_block_name(canvas: &Canvas, node_id: &str) -> Option<String> {
    let node = canvas.node(node_id)?;
    let blocks = node.runnable_blocks();
    fence::default_block(node_id, &blocks)
        .ok()
        .flatten()?
        .name
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str =
        "# Project\n\n## Tests\n<!-- meshfox:node -->\n\n```bash name=\"smoke\" cache\necho ok\n```\n";

    #[test]
    fn resolve_target_omits_the_trailing_name_when_it_would_just_repeat_the_node() {
        let doc = concat!(
            "# Project\n\n",
            "## Tests\n<!-- meshfox:node id=\"tests\" -->\n\n",
            "### Smoke\n<!-- meshfox:node id=\"smoke\" -->\n\n",
            "```bash\necho hi\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        // "smoke"'s sole fence has no name= — implicitly named "smoke".
        // `meshfox run tests smoke` (no separate trailing block name)
        // should still resolve it via the path alone.
        let addr = resolve_target(&canvas, &["tests"], "smoke").unwrap();
        assert_eq!(addr.node_id, "smoke");
        assert_eq!(addr.block_name, "smoke");
    }

    #[test]
    fn resolve_target_omits_the_trailing_name_for_an_explicit_default_flag() {
        let doc = concat!(
            "# Project\n\n",
            "## Tests\n<!-- meshfox:node id=\"tests\" -->\n\n",
            "### E2e\n<!-- meshfox:node id=\"e2e\" -->\n\n",
            "```bash name=\"prep\"\necho prep\n```\n\n",
            "```bash name=\"run\" default\necho ran\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        // "e2e"'s runnable block is named "run", not "e2e" — only the
        // explicit `default` flag makes `meshfox run tests e2e` resolve to
        // it without a trailing block-name argument.
        let addr = resolve_target(&canvas, &["tests"], "e2e").unwrap();
        assert_eq!(addr.node_id, "e2e");
        assert_eq!(addr.block_name, "run");
    }

    #[test]
    fn resolve_target_fallback_does_not_kick_in_when_the_node_has_no_default() {
        let doc = concat!(
            "# Project\n\n",
            "## Tests\n<!-- meshfox:node id=\"tests\" -->\n\n",
            "### E2e\n<!-- meshfox:node id=\"e2e\" -->\n\n",
            "```bash name=\"prep\"\necho prep\n```\n\n",
            "```bash name=\"run\"\necho ran\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        // Neither block is default (no flag, no name matching "e2e") — the
        // trailing block name is still required.
        assert!(resolve_target(&canvas, &["tests"], "e2e").is_err());
        let addr = resolve_target(&canvas, &["tests", "e2e"], "run").unwrap();
        assert_eq!(addr.node_id, "e2e");
        assert_eq!(addr.block_name, "run");
    }

    #[test]
    fn resolve_target_fallback_does_not_kick_in_for_an_unrelated_name() {
        let doc = concat!(
            "# Project\n\n",
            "## Tests\n<!-- meshfox:node id=\"tests\" -->\n\n",
            "### Smoke\n<!-- meshfox:node id=\"smoke\" -->\n\n",
            "```bash name=\"check\"\necho hi\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        // The sole block is explicitly named "check", not "smoke" — this
        // isn't the "name matches its own node" case, so no shortcut.
        assert!(resolve_target(&canvas, &["tests"], "smoke").is_err());
        // The real address still works, same as always.
        let addr = resolve_target(&canvas, &["tests", "smoke"], "check").unwrap();
        assert_eq!(addr.node_id, "smoke");
        assert_eq!(addr.block_name, "check");
    }

    #[test]
    fn resolve_run_chain_orders_deps_before_target() {
        let doc = concat!(
            "# Project\n\n## Tests\n<!-- meshfox:node -->\n\n",
            "```bash name=\"build\" cache\necho build\n```\n\n",
            "```bash name=\"test\" deps=\"build\"\necho test\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        let chain = resolve_run_chain(&canvas, &["tests"], "test", true).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("tests", "build"),
                BlockAddr::new("tests", "test")
            ]
        );
    }

    #[test]
    fn resolve_run_chain_with_deps_false_skips_the_chain() {
        let doc = concat!(
            "# Project\n\n## Tests\n<!-- meshfox:node -->\n\n",
            "```bash name=\"build\" cache\necho build\n```\n\n",
            "```bash name=\"test\" deps=\"build\"\necho test\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        let chain = resolve_run_chain(&canvas, &["tests"], "test", false).unwrap();
        assert_eq!(chain, vec![BlockAddr::new("tests", "test")]);
    }

    #[test]
    fn env_var_names_for_chain_is_empty_when_nothing_declares_env() {
        let doc = "# Project\n\n## Tests\n<!-- meshfox:node -->\n\n```bash name=\"build\"\necho build\n```\n";
        let canvas = Canvas::from_markdown(doc).unwrap();
        let chain = vec![BlockAddr::new("tests", "build")];
        assert!(env_var_names_for_chain(&canvas, &chain).is_empty());
    }

    #[test]
    fn env_var_names_for_chain_collects_the_union_across_blocks() {
        let doc = concat!(
            "# Project\n\n## Tests\n<!-- meshfox:node -->\n\n",
            "```bash name=\"a\" env=\"$X\"\necho a\n```\n\n",
            "```bash name=\"b\" env=\"LOCAL=$Y\"\necho b\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        let chain = vec![BlockAddr::new("tests", "a"), BlockAddr::new("tests", "b")];
        let needed = env_var_names_for_chain(&canvas, &chain);
        assert_eq!(
            needed,
            ["X".to_string(), "Y".to_string()].into_iter().collect()
        );
    }

    #[test]
    fn env_var_names_for_chain_includes_a_default_var_reference_not_in_any_env() {
        let doc = concat!(
            "# Project\n\n",
            "<!-- meshfox:var name=\"BASE\" default=\"1\" -->\n",
            "<!-- meshfox:var name=\"X\" default_var=\"BASE\" -->\n\n",
            "## Tests\n<!-- meshfox:node -->\n\n",
            "```bash name=\"build\" env=\"$X\"\necho build\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        let chain = vec![BlockAddr::new("tests", "build")];
        let needed = env_var_names_for_chain(&canvas, &chain);
        assert_eq!(
            needed,
            ["X".to_string(), "BASE".to_string()].into_iter().collect()
        );
    }

    #[test]
    fn autorun_blocks_for_changed_vars_finds_a_block_that_autorun_references_the_changed_var() {
        let doc = concat!(
            "# Project\n\n## Tests\n<!-- meshfox:node -->\n\n",
            "```bash name=\"build\" env=\"$X\" autorun\necho build\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        let changed = ["X".to_string()].into_iter().collect();
        assert_eq!(
            autorun_blocks_for_changed_vars(&canvas, &changed),
            vec![BlockAddr::new("tests", "build")]
        );
    }

    #[test]
    fn autorun_blocks_for_changed_vars_skips_a_non_autorun_block() {
        let doc = concat!(
            "# Project\n\n## Tests\n<!-- meshfox:node -->\n\n",
            "```bash name=\"build\" env=\"$X\"\necho build\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        let changed = ["X".to_string()].into_iter().collect();
        assert!(autorun_blocks_for_changed_vars(&canvas, &changed).is_empty());
    }

    #[test]
    fn autorun_blocks_for_changed_vars_skips_an_autorun_block_that_does_not_reference_it() {
        let doc = concat!(
            "# Project\n\n## Tests\n<!-- meshfox:node -->\n\n",
            "```bash name=\"build\" env=\"$Y\" autorun\necho build\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        let changed = ["X".to_string()].into_iter().collect();
        assert!(autorun_blocks_for_changed_vars(&canvas, &changed).is_empty());
    }

    #[test]
    fn autorun_blocks_for_changed_vars_finds_a_reference_reached_only_through_default_var() {
        let doc = concat!(
            "# Project\n\n",
            "<!-- meshfox:var name=\"BASE\" default=\"1\" -->\n",
            "<!-- meshfox:var name=\"X\" default_var=\"BASE\" -->\n\n",
            "## Tests\n<!-- meshfox:node -->\n\n",
            "```bash name=\"build\" env=\"$X\" autorun\necho build\n```\n",
        );
        let canvas = Canvas::from_markdown(doc).unwrap();
        let changed = ["BASE".to_string()].into_iter().collect();
        assert_eq!(
            autorun_blocks_for_changed_vars(&canvas, &changed),
            vec![BlockAddr::new("tests", "build")]
        );
    }

    // TODO.canvas.md: "Ошибка при неизвестных параметрах в validate" —
    // `validate_known_attrs` just chains each construct's own
    // `unknown_*_attr` check; these confirm it actually reaches every one
    // of them, not just node/edge.
    #[test]
    fn validate_known_attrs_is_ok_for_a_document_using_only_known_attrs() {
        assert_eq!(validate_known_attrs(DOC), Ok(()));
    }

    #[test]
    fn validate_known_attrs_catches_an_unknown_var_attribute_even_with_clean_node_attrs() {
        let doc = "# Project\n<!-- meshfox:var name=\"X\" defualt=\"1\" -->\n\nbody\n";
        let err = validate_known_attrs(doc).unwrap_err();
        assert_eq!(err.attr, "defualt");
    }

    #[test]
    fn validate_known_attrs_catches_an_unknown_option_attribute() {
        let doc = "# Project\n<!-- meshfox:option nme=\"unfold\" -->\n\nbody\n";
        let err = validate_known_attrs(doc).unwrap_err();
        assert_eq!(err.attr, "nme");
    }

    #[test]
    fn validate_known_attrs_catches_an_unknown_fence_attribute() {
        let doc = "# Project\n\nbody\n\n```bash name=\"build\" cach\ncargo build\n```\n";
        let err = validate_known_attrs(doc).unwrap_err();
        assert_eq!(err.attr, "cach");
    }
}
