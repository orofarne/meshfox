//! Dependency graph over runnable code blocks (`deps=` on a fence).
//!
//! Independent of the node tree — a block can depend on any other block in
//! the document, not just ones in the same or a related node (see
//! `crate::fence::BlockRef`). Running a block automatically runs its full
//! transitive dependency chain first, in dependency order; see
//! `resolve_chain`.
//!
//! A block's own `env=` can also pull in an extra, *implicit* dependency:
//! any declared variable it references (directly, or indirectly through
//! another var's `default_var`/`choices_var` — see
//! `crate::vars::close_over_var_refs`) that's `from=`-computed (see
//! `crate::vars::VarDecl::from`) needs its source block to have already
//! run — `visit` folds that in as just another edge, right alongside
//! `deps=`, so cycle detection covers it for free. A `tty` block may be a
//! dependency (explicit or implicit) of any other block, `tty` or not —
//! each runner already hands the terminal/pty over at exactly that point
//! in the chain and continues once it exits.

use crate::canvas::Canvas;
use crate::fence::BlockRef;
use crate::vars::VarDecl;
use std::collections::{HashMap, HashSet};
use thiserror::Error;

/// Fully resolved address of a runnable block: which node it lives in, and
/// its `name` within that node.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlockAddr {
    pub node_id: String,
    pub block_name: String,
}

impl BlockAddr {
    pub fn new(node_id: impl Into<String>, block_name: impl Into<String>) -> Self {
        BlockAddr {
            node_id: node_id.into(),
            block_name: block_name.into(),
        }
    }

    fn key(&self) -> String {
        format!("{}::{}", self.node_id, self.block_name)
    }
}

#[derive(Debug, Error, PartialEq)]
pub enum DepsError {
    #[error("Starlark render in node {0:?}: {1}")]
    StarlarkRender(String, String),
    #[error("application graph exceeds its limit ({0})")]
    ExpansionLimit(&'static str),
    #[error("service configuration: {0}")]
    ServiceConfig(String),
    #[error("canvas call: {0}")]
    CanvasCall(String),
    #[error("block arguments: {0}")]
    Arguments(String),
    #[error("node {0:?} block {1:?}: `deps=` condition: {2}")]
    Condition(String, String, String),
    #[error("artifact dependency: {0}")]
    Artifacts(String),
    #[error("no runnable block named {1:?} in node {0:?}")]
    BlockNotFound(String, String),
    #[error("dependency cycle: {}", .0.iter().map(|a| format!("{}/{}", a.node_id, a.block_name)).collect::<Vec<_>>().join(" -> "))]
    Cycle(Vec<BlockAddr>),
    #[error("node {0:?} has more than one default block ({1:?}) — only one block per node may be `default` (or named after the node's own id)")]
    MultipleDefaults(String, Vec<String>),
    #[error("node {0:?} block {1:?}: `tty` and `cache` are mutually exclusive — an interactive session isn't the kind of deterministic exit-code-plus-text `cache` can save/replay")]
    CacheTtyConflict(String, String),
    #[error("node {0:?} block {1:?}: `autoclose` only means anything on a `tty` block")]
    AutocloseWithoutTty(String, String),
    #[error("node {0:?} block {1:?}: `service` and `tty` are mutually exclusive — a service is a non-interactive background process, not something handed a real terminal")]
    ServiceTtyConflict(String, String),
    #[error("node {0:?} block {1:?}: `service` and `cache` are mutually exclusive — a service never exits under normal operation, so there's no completed output for `cache` to freeze")]
    ServiceCacheConflict(String, String),
    #[error("node {0:?} block {1:?}: a `button` fence can't also carry `{2}` — it has no real code of its own to run under it")]
    ButtonAttrConflict(String, String, &'static str),
    #[error("node {0:?} block {1:?}: a `form` fence can't also carry `{2}` — it has no real code of its own to run under it, and no \"done\" state for a dependency/dependent edge to mean anything")]
    FormAttrConflict(String, String, &'static str),
    #[error("node {0:?} block {1:?}: `tangle` needs an `interpreter=` — without one the code runs under `bash -c` and never becomes a file to place")]
    TangleWithoutInterpreter(String, String),
    #[error("node {0:?} block {1:?}: {2}")]
    Extends(String, String, String),
    #[error("node {0:?}: `{1}` isn't supported on a file node's block (it runs its target file directly)")]
    FileNodeUnsupportedAttr(String, &'static str),
    #[error("node {0:?} block {1:?}: `send=` only means anything on a `form` fence")]
    SendWithoutForm(String, String),
    #[error("node {0:?} block {1:?}: `reset` only means anything on a `form` fence")]
    ResetWithoutForm(String, String),
    #[error("node {0:?} block {1:?}: `cancel=` only means anything on a `form` fence")]
    CancelWithoutForm(String, String),
    #[error("node {0:?} block {1:?}: `output-attrs=` only means anything with `output=\"image\"`")]
    OutputAttrsWithoutImage(String, String),
    #[error("node {0:?} block {1:?}: invalid output-attrs={2:?} — expected the image-attribute grammar, e.g. `width=50% bg=#fff` (`width=`/`height=` an integer or integer%, `bg=` `#rgb`/`#rrggbb`/`transparent`)")]
    InvalidOutputAttrs(String, String, String),
    #[error("node {0:?} block {1:?}: unknown render={2:?} — known kinds are {3:?}")]
    UnknownRenderKind(String, String, String, &'static [&'static str]),
    #[error(transparent)]
    Vars(#[from] crate::vars::VarsError),
    #[error(transparent)]
    Form(#[from] crate::form::FormError),
}

pub fn resolve_ref(owner_node_id: &str, r: &BlockRef) -> BlockAddr {
    BlockAddr {
        node_id: r
            .node_id
            .clone()
            .unwrap_or_else(|| owner_node_id.to_string()),
        block_name: r.block_name.clone(),
    }
}

/// Topologically-sorted list of blocks to run so that every (transitive)
/// dependency of `target` runs before it, with no duplicates — the last
/// entry is always `target` itself. Includes both `deps=` edges and
/// implicit `from=` edges (see the module doc comment). Errors on a
/// reference to a block that doesn't exist, or a dependency cycle.
pub fn resolve_chain(canvas: &Canvas, target: BlockAddr) -> Result<Vec<BlockAddr>, DepsError> {
    let decls = crate::vars::declared_vars(canvas)?;
    let mut order = Vec::new();
    let mut visited = std::collections::HashSet::new();
    let mut stack: Vec<BlockAddr> = Vec::new();
    visit(
        canvas,
        target,
        &decls,
        true,
        &mut order,
        &mut visited,
        &mut stack,
        &mut |_, _| Ok(None),
    )?;
    Ok(order)
}

/// Same as `resolve_chain`, but ignoring `deps=` entirely — only `target`'s
/// transitive `from=` sources. For the `--no-deps`/`with_deps=false` case
/// (see `resolve_run_chain` in `crate::lib`): unlike a `deps=` dependency,
/// which might already have fresh cached output (a legitimate reason to
/// skip rerunning it), a `from=`-declared variable has no value at all
/// until its source block has run — skipping that edge is never a valid
/// choice, so it's included even when the caller opted out of `deps=`.
pub fn resolve_from_chain(canvas: &Canvas, target: BlockAddr) -> Result<Vec<BlockAddr>, DepsError> {
    let decls = crate::vars::declared_vars(canvas)?;
    let mut order = Vec::new();
    let mut visited = std::collections::HashSet::new();
    let mut stack: Vec<BlockAddr> = Vec::new();
    visit(
        canvas,
        target,
        &decls,
        false,
        &mut order,
        &mut visited,
        &mut stack,
        &mut |_, _| Ok(None),
    )?;
    Ok(order)
}

/// The ordinary dependency walk, with demand-driven value preparation before
/// binding each application and discovering its artifact producers. The hook
/// returns an updated graph view; no block is executed by this walk.
pub(crate) fn resolve_chain_preparing(
    canvas: &Canvas,
    target: BlockAddr,
    follow_deps: bool,
    prepare: &mut dyn FnMut(&Canvas, &BlockAddr) -> Result<Option<Canvas>, DepsError>,
) -> Result<Vec<BlockAddr>, DepsError> {
    let decls = crate::vars::declared_vars(canvas)?;
    let mut order = Vec::new();
    visit(
        canvas,
        target,
        &decls,
        follow_deps,
        &mut order,
        &mut HashSet::new(),
        &mut Vec::new(),
        prepare,
    )?;
    Ok(order)
}

/// Fetches the `CodeBlock` `addr` addresses, owned — used by `visit` for
/// the node currently being expanded.
pub fn find_block(canvas: &Canvas, addr: &BlockAddr) -> Result<crate::fence::CodeBlock, DepsError> {
    find_block_with_values(canvas, addr, &canvas.artifact_values)
}

fn find_block_with_values(
    canvas: &Canvas,
    addr: &BlockAddr,
    values: &HashMap<String, String>,
) -> Result<crate::fence::CodeBlock, DepsError> {
    let node = canvas
        .node(&addr.node_id)
        .ok_or_else(|| DepsError::BlockNotFound(addr.node_id.clone(), addr.block_name.clone()))?;
    let app = crate::args::Application::parse(&addr.block_name).map_err(DepsError::Arguments)?;
    if !node
        .runnable_blocks()
        .iter()
        .any(|b| b.name.as_deref() == Some(app.definition.as_str()))
    {
        return Err(DepsError::BlockNotFound(
            addr.node_id.clone(),
            addr.block_name.clone(),
        ));
    }
    let block = crate::args::bind_node_block(node, &addr.block_name, values)
        .map_err(DepsError::Arguments)?;
    if let Some(error) = node.extends_error(&app.definition) {
        return Err(DepsError::Extends(
            addr.node_id.clone(),
            app.definition.clone(),
            error.into(),
        ));
    }
    crate::vars::validate_selected_env(canvas, &addr.node_id, &block)?;
    Ok(block)
}

const MAX_APPLICATION_DEPTH: usize = 128;
const MAX_APPLICATIONS: usize = 4096;

fn check_expansion(depth: usize, applications: usize) -> Result<(), DepsError> {
    if depth >= MAX_APPLICATION_DEPTH {
        return Err(DepsError::ExpansionLimit("128 nested applications"));
    }
    if applications >= MAX_APPLICATIONS {
        return Err(DepsError::ExpansionLimit("4096 applications"));
    }
    Ok(())
}

/// Resolve one edge in the caller's lexical scope. A computed global whose
/// source has not been observed leaves the edge pending; the runner replans
/// after that source completes. All other missing references remain errors.
pub fn application_ref(
    canvas: &Canvas,
    node_id: &str,
    owner: &crate::fence::CodeBlock,
    dep: &BlockRef,
    values: &HashMap<String, String>,
    decls: &[VarDecl],
) -> Result<Option<BlockAddr>, DepsError> {
    let app = crate::args::Application::parse(&resolve_ref(node_id, dep).block_name)
        .map_err(DepsError::Arguments)?;
    if app.has_spread() {
        return Err(DepsError::Arguments(format!(
            "{:?}: `name=*$LIST` fans out a deps= edge; lease= and defer= take a single application",
            dep.block_name
        )));
    }
    Ok(
        application_refs(canvas, node_id, owner, dep, values, decls)?
            .into_iter()
            .next(),
    )
}

/// Like [`application_ref`], for an edge that may fan out (`name=*$LIST`):
/// every application the entry names for these values — empty when the edge
/// is inactive, still pending, or spreads an empty list.
pub fn application_refs(
    canvas: &Canvas,
    node_id: &str,
    owner: &crate::fence::CodeBlock,
    dep: &BlockRef,
    values: &HashMap<String, String>,
    decls: &[VarDecl],
) -> Result<Vec<BlockAddr>, DepsError> {
    let mut scope = canvas.artifact_values.clone();
    scope.extend(values.clone());
    scope.extend(owner.arguments.iter().map(|(k, v)| (k.clone(), v.clone())));
    if let Some(condition) = &dep.condition {
        // An inactive edge contributes nothing: no block, no fingerprint
        // part, no cascade. A computed variable not yet observed leaves the
        // edge pending, exactly like an unresolved binding below: its `from=`
        // source is already an implicit dependency (`dependency_refs`), and
        // the runner replans once that source has produced a value. A value
        // that is simply unknown (nothing resolved it yet) keeps the edge, so
        // static views and cycle checks see the superset.
        if !condition_allows(canvas, node_id, owner, condition, &scope, decls) {
            validate_dep_condition(canvas, node_id, owner, dep, decls)?;
            return Ok(Vec::new());
        }
    }
    bind_refs(canvas, node_id, owner, dep, &scope, decls)
}

/// Whether `condition` lets its edge exist for the values in `scope`. A value
/// nobody has resolved yet keeps the edge (static views show the superset); a
/// computed variable that has not been observed yet does not (pending).
fn condition_allows(
    canvas: &Canvas,
    node_id: &str,
    owner: &crate::fence::CodeBlock,
    condition: &crate::fence::DepCondition,
    scope: &HashMap<String, String>,
    decls: &[VarDecl],
) -> bool {
    match scope.get(&condition.var) {
        Some(value) => {
            let var_type = argument_decl(canvas, node_id, owner, &condition.var)
                .map(|arg| arg.var_type)
                .or_else(|| {
                    decls
                        .iter()
                        .find(|decl| decl.name == condition.var)
                        .map(|decl| decl.var_type)
                });
            let is_bool = var_type.is_none_or(|t| t == crate::vars::VarType::Bool);
            condition.holds(value, is_bool)
        }
        None => !decls
            .iter()
            .any(|decl| decl.name == condition.var && decl.from.is_some()),
    }
}

/// The `meshfox:arg` declaration called `name` of the block `owner`.
fn argument_decl(
    canvas: &Canvas,
    node_id: &str,
    owner: &crate::fence::CodeBlock,
    name: &str,
) -> Option<crate::args::ArgDecl> {
    canvas
        .node(node_id)
        .and_then(|node| crate::args::scan_node_signatures(node).ok())?
        .into_iter()
        .filter(|sig| sig.block.span == owner.span)
        .flat_map(|sig| sig.args)
        .find(|arg| arg.name == name)
}

/// The dependencies a `deps=` entry names for the given scope, ignoring its
/// condition: one for an ordinary entry, one per element for a `name=*$LIST`
/// spread, none while an argument binding or a spread list still waits for a
/// computed value (or when a spread list is empty).
fn bind_refs(
    canvas: &Canvas,
    node_id: &str,
    owner: &crate::fence::CodeBlock,
    dep: &BlockRef,
    scope: &HashMap<String, String>,
    decls: &[VarDecl],
) -> Result<Vec<BlockAddr>, DepsError> {
    let addr = resolve_ref(node_id, dep);
    let app = crate::args::Application::parse(&addr.block_name).map_err(DepsError::Arguments)?;
    let pending = |name: &str| {
        !scope.contains_key(name)
            && decls
                .iter()
                .any(|decl| decl.name == name && decl.from.is_some())
    };
    if app.has_spread() {
        // Schema validation catches unknown arguments, a spread over
        // something that is not a list, and mismatched item types.
        validate_application_ref(canvas, node_id, owner, dep, decls)?;
        let expanded = app.expand(scope).map_err(DepsError::Arguments)?;
        let Some(expanded) = expanded else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for app in expanded {
            if let Some(bound) = bind_application(canvas, &addr.node_id, &app, scope, &pending)? {
                out.push(bound);
            }
        }
        return Ok(out);
    }
    if app.bindings.values().any(|binding| match binding {
        crate::args::Binding::Reference(name) => pending(name),
        _ => false,
    }) {
        // Schema validation still catches unknown/missing arguments and bad literals.
        validate_application_ref(canvas, node_id, owner, dep, decls)?;
        return Ok(Vec::new());
    }
    let bound = find_block_with_values(canvas, &addr, scope)?;
    Ok(vec![BlockAddr::new(addr.node_id, bound.name.unwrap())])
}

/// Binds one concrete (spread-free) application, `None` while it still waits
/// for a computed value.
fn bind_application(
    canvas: &Canvas,
    node_id: &str,
    app: &crate::args::Application,
    scope: &HashMap<String, String>,
    pending: &dyn Fn(&str) -> bool,
) -> Result<Option<BlockAddr>, DepsError> {
    if app.bindings.values().any(|binding| match binding {
        crate::args::Binding::Reference(name) => pending(name),
        _ => false,
    }) {
        return Ok(None);
    }
    let addr = BlockAddr::new(node_id, app.render());
    let bound = find_block_with_values(canvas, &addr, scope)?;
    Ok(Some(BlockAddr::new(addr.node_id, bound.name.unwrap())))
}

/// Blocks `owner` depends on only through conditional `deps=` entries that are
/// off (or pending) right now. A conditional entry governs the whole pair, so
/// the implicit reasons for the same dependency — a file producer matched
/// through `inputs=`/`outputs=`, a `from=` source behind an `env=` variable —
/// are switched off with it. A dependency that also has an active or
/// unconditional entry is never gated.
pub(crate) fn gated_targets(
    canvas: &Canvas,
    node_id: &str,
    owner: &crate::fence::CodeBlock,
    values: &HashMap<String, String>,
    decls: &[VarDecl],
) -> Result<HashSet<BlockAddr>, DepsError> {
    let deps = owner.dependencies();
    if deps.iter().all(|dep| dep.condition.is_none()) {
        return Ok(HashSet::new());
    }
    let mut scope = canvas.artifact_values.clone();
    scope.extend(values.clone());
    scope.extend(owner.arguments.iter().map(|(k, v)| (k.clone(), v.clone())));
    let mut off = HashSet::new();
    let mut on = HashSet::new();
    for dep in &deps {
        let allowed = match &dep.condition {
            Some(condition) => condition_allows(canvas, node_id, owner, condition, &scope, decls),
            None => true,
        };
        for target in bind_refs(canvas, node_id, owner, dep, &scope, decls)? {
            if allowed {
                on.insert(target);
            } else {
                off.insert(target);
            }
        }
    }
    Ok(off.difference(&on).cloned().collect())
}

/// Names of the declared variables that `owner`'s conditional `deps=` entries
/// switch off: those computed (`from=`) by a gated source. They are left out of
/// the block's environment and never required, because their source does not
/// run (see [`gated_targets`]).
pub fn gated_variables(
    canvas: &Canvas,
    node_id: &str,
    owner: &crate::fence::CodeBlock,
    values: &HashMap<String, String>,
) -> Result<HashSet<String>, DepsError> {
    if owner
        .dependencies()
        .iter()
        .all(|dep| dep.condition.is_none())
    {
        return Ok(HashSet::new());
    }
    let decls = crate::vars::declared_vars(canvas)?;
    let gated = gated_targets(canvas, node_id, owner, values, &decls)?;
    Ok(decls
        .iter()
        .filter(|decl| {
            decl.from
                .as_ref()
                .is_some_and(|from| gated.contains(&resolve_ref(node_id, from)))
        })
        .map(|decl| decl.name.clone())
        .collect())
}

/// A conditional `deps=` entry governs every reason this block depends on its
/// target, so a variable computed by such a target can only reach the block
/// through `env=` (where it is simply left out while the edge is off). Any
/// other use — `interpreter=`, an artifact path, an application argument or a
/// condition — needs the value unconditionally.
fn validate_conditional_sources(
    node_id: &str,
    block: &crate::fence::CodeBlock,
    decls: &[VarDecl],
) -> Result<(), DepsError> {
    let deps = block.dependencies();
    if deps.iter().all(|dep| dep.condition.is_none()) {
        return Ok(());
    }
    let key = |r: &BlockRef| {
        let addr = resolve_ref(node_id, r);
        let definition = crate::args::Application::parse(&addr.block_name)
            .map(|app| app.definition)
            .unwrap_or_else(|_| addr.block_name.clone());
        (addr.node_id, definition)
    };
    let conditional: HashSet<_> = deps
        .iter()
        .filter(|dep| dep.condition.is_some())
        .map(key)
        .collect();
    let unconditional: HashSet<_> = deps
        .iter()
        .filter(|dep| dep.condition.is_none())
        .map(key)
        .collect();
    let gated: HashSet<_> = conditional.difference(&unconditional).cloned().collect();
    let mut names: Vec<String> = block
        .interpreter
        .as_deref()
        .map(crate::exec::interpreter_var_refs)
        .unwrap_or_default();
    names.extend(crate::artifacts::var_refs(block));
    names.extend(crate::args::dependency_refs(block));
    names.retain(|name| !block.arguments.contains_key(name));
    for name in crate::vars::close_over_var_refs(decls, names.iter().map(String::as_str)) {
        let Some(from) = decls
            .iter()
            .find(|decl| decl.name == name)
            .and_then(|decl| decl.from.as_ref())
        else {
            continue;
        };
        if gated.contains(&key(from)) {
            return Err(DepsError::Condition(
                node_id.to_string(),
                block.name.clone().unwrap_or_default(),
                format!(
                    "variable {name:?} is computed by {:?}, which this block depends on only conditionally; a conditional dependency can only provide variables through `env=`",
                    from.block_name
                ),
            ));
        }
    }
    Ok(())
}

/// Checks the `?COND` of one `deps=` entry against what it can refer to: a
/// declared variable or one of the owner's own arguments. Without `=value`
/// the name must be a `bool`; with it, the value must be acceptable for the
/// name's type (a `select` only takes one of its choices).
fn validate_dep_condition(
    canvas: &Canvas,
    node_id: &str,
    owner: &crate::fence::CodeBlock,
    dep: &BlockRef,
    decls: &[VarDecl],
) -> Result<(), DepsError> {
    use crate::vars::VarType;
    let Some(condition) = &dep.condition else {
        return Ok(());
    };
    let block_name = owner.name.clone().unwrap_or_default();
    let fail = |message: String| {
        Err(DepsError::Condition(
            node_id.to_string(),
            block_name.clone(),
            message,
        ))
    };
    if condition.var.is_empty() {
        return fail(format!("{:?} has `?` with no variable name", dep.render()));
    }
    let local = argument_decl(canvas, node_id, owner, &condition.var);
    let (var_type, choices, nullable) =
        match (local, decls.iter().find(|d| d.name == condition.var)) {
            (Some(arg), _) => (arg.var_type, arg.choices, arg.nullable),
            (None, Some(decl)) => (decl.var_type, decl.choices.clone(), decl.nullable),
            (None, None) => {
                return fail(format!(
            "{:?} names {:?}, which is neither a declared variable nor an argument of this block",
            dep.render(),
            condition.var
        ))
            }
        };
    match &condition.equals {
        None if var_type == VarType::Bool && nullable => fail(format!(
            "{:?} uses the nullable `bool` {:?} as a bare condition; say which value you mean (`?{}=true`, `?{}=false` or `?{}=@null`)",
            dep.render(),
            condition.var,
            condition.var,
            condition.var,
            condition.var
        )),
        None if var_type != VarType::Bool && !nullable => fail(format!(
            "{:?} uses {:?} as a bare condition, which must be a `bool` (it is {}); compare it with `?{}=value` instead",
            dep.render(),
            condition.var,
            var_type.as_str(),
            condition.var
        )),
        None => Ok(()),
        Some(value) if crate::nullable::is_null(value) => {
            if nullable {
                Ok(())
            } else {
                fail(format!(
                    "{:?} compares {:?} with @null, but it isn't nullable",
                    dep.render(),
                    condition.var
                ))
            }
        }
        Some(value) => {
            let value = crate::nullable::decode(value).unwrap_or_default().to_string();
            let value = &value;
            let acceptable = match var_type {
                VarType::Bool => value == "true" || value == "false",
                VarType::Int => value.parse::<i64>().is_ok(),
                VarType::Select => choices.is_empty() || choices.contains(value),
                _ => true,
            };
            if acceptable {
                Ok(())
            } else {
                fail(format!(
                    "{:?} compares {:?} ({}) with {value:?}, which is not a valid value for it",
                    dep.render(),
                    condition.var,
                    var_type.as_str()
                ))
            }
        }
    }
}

/// Validate a function's edge without inventing values for its mandatory args.
fn validate_application_ref(
    canvas: &Canvas,
    node_id: &str,
    owner: &crate::fence::CodeBlock,
    dep: &BlockRef,
    decls: &[VarDecl],
) -> Result<crate::fence::CodeBlock, DepsError> {
    let addr = resolve_ref(node_id, dep);
    let app = crate::args::Application::parse(&addr.block_name).map_err(DepsError::Arguments)?;
    let node = canvas
        .node(&addr.node_id)
        .ok_or_else(|| DepsError::BlockNotFound(addr.node_id.clone(), app.definition.clone()))?;
    let block = node
        .runnable_blocks()
        .into_iter()
        .find(|block| block.name.as_deref() == Some(&app.definition))
        .ok_or_else(|| DepsError::BlockNotFound(addr.node_id.clone(), app.definition.clone()))?;
    let signatures =
        crate::args::scan_node_signatures(node).map_err(|e| DepsError::Arguments(e.to_string()))?;
    let args = signatures
        .iter()
        .find(|sig| sig.block.span == block.span)
        .map(|sig| sig.args.as_slice())
        .unwrap_or_default();
    let owner_node = canvas.node(node_id).unwrap();
    let local: HashSet<_> = crate::args::scan_node_signatures(owner_node)
        .map_err(|e| DepsError::Arguments(e.to_string()))?
        .into_iter()
        .filter(|sig| sig.block.span == owner.span)
        .flat_map(|sig| sig.args.into_iter().map(|arg| arg.name))
        .collect();
    for (name, binding) in &app.bindings {
        let arg = args.iter().find(|arg| arg.name == *name).ok_or_else(|| {
            DepsError::Arguments(format!(
                "unknown argument {name:?} for {:?}",
                app.definition
            ))
        })?;
        match binding {
            crate::args::Binding::Literal(value) => {
                crate::args::canonical_value(arg, value).map_err(DepsError::Arguments)?;
            }
            crate::args::Binding::Reference(name) => {
                if !local.contains(name) && !decls.iter().any(|decl| decl.name == *name) {
                    return Err(DepsError::Arguments(format!(
                        "unknown argument reference ${name} in {node_id}/{}",
                        owner.name.as_deref().unwrap_or("")
                    )));
                }
                if let Some(decl) = decls.iter().find(|decl| decl.name == *name) {
                    if decl.var_type == crate::vars::VarType::List && !local.contains(name) {
                        return Err(DepsError::Arguments(format!(
                            "argument {} is bound to the list ${name}; write {}=*${name} to run one application per element",
                            arg.name, arg.name
                        )));
                    }
                }
            }
            crate::args::Binding::Spread(list) => {
                let Some(decl) = decls.iter().find(|decl| decl.name == *list) else {
                    return Err(DepsError::Arguments(format!(
                        "unknown list *${list} in {node_id}/{}",
                        owner.name.as_deref().unwrap_or("")
                    )));
                };
                if decl.var_type != crate::vars::VarType::List {
                    return Err(DepsError::Arguments(format!(
                        "*${list} spreads a list, but {list:?} is type={}",
                        decl.var_type.as_str()
                    )));
                }
                if let Some(item) = decl.of {
                    if arg.var_type != crate::vars::VarType::String && item != arg.var_type {
                        return Err(DepsError::Arguments(format!(
                            "argument {:?} is type={}, but *${list} holds {} elements",
                            arg.name,
                            arg.var_type.as_str(),
                            item.as_str()
                        )));
                    }
                }
            }
        }
    }
    for arg in args {
        if arg.is_required() && !app.bindings.contains_key(&arg.name) {
            return Err(DepsError::Arguments(format!(
                "missing required argument {:?} for {:?}",
                arg.name, app.definition
            )));
        }
    }
    Ok(block)
}

/// Implicit `from=` dependency addresses `block` (living in node `node_id`)
/// picks up through its own `env=`/`interpreter=` — not just the names
/// literally in `block.env`: a var referenced only indirectly, through
/// another (directly-referenced) var's own `default_var`/`choices_var`,
/// still needs its `from=` source to have run first, or that other var's
/// dynamic default/choices could never be materialized (see
/// `vars::close_over_var_refs`). A block's own `interpreter=` can reference
/// a declared variable too (`$NAME` — see `crate::exec::interpreter_var_refs`)
/// and needs exactly the same treatment: running the block at all requires
/// knowing what to spawn, so a `from=`-computed interpreter path is just as
/// much an implicit dependency as one referenced via `env=`. Shared by
/// `visit` (which also walks `deps=`, gated by its own `follow_deps`) and
/// artifact path variable references.
fn implicit_from_deps(
    node_id: &str,
    block: &crate::fence::CodeBlock,
    decls: &[VarDecl],
    gated: &HashSet<BlockAddr>,
) -> Vec<BlockAddr> {
    let interpreter_names = block
        .interpreter
        .as_deref()
        .map(crate::exec::interpreter_var_refs)
        .unwrap_or_default();
    let artifact_names = crate::artifacts::var_refs(block);
    let dependency_names = crate::args::dependency_refs(block);
    let env_names = block
        .env
        .iter()
        .map(|e| e.var_name.as_str())
        .chain(interpreter_names.iter().map(String::as_str))
        .chain(artifact_names.iter().map(String::as_str))
        .chain(dependency_names.iter().map(String::as_str));
    let selected = crate::args::selected_env_var_names(block);
    crate::vars::close_over_var_refs(
        decls,
        env_names
            .filter(|name| !block.arguments.contains_key(*name))
            .chain(selected.iter().map(String::as_str)),
    )
    .into_iter()
    .filter_map(|name| {
        decls
            .iter()
            .find(|d| d.name == name)
            .and_then(|d| d.from.as_ref())
            .map(|from| resolve_ref(node_id, from))
    })
    .filter(|source| !gated.contains(source))
    .collect()
}

/// `follow_deps` gates whether `block.deps` (`deps=`) edges are walked;
/// implicit `from=` edges (any declared variable `block.env` references
/// whose `VarDecl::from` is set) are always walked regardless — see
/// `resolve_chain`/`resolve_from_chain`.
fn visit(
    canvas: &Canvas,
    addr: BlockAddr,
    decls: &[VarDecl],
    follow_deps: bool,
    order: &mut Vec<BlockAddr>,
    visited: &mut std::collections::HashSet<String>,
    stack: &mut Vec<BlockAddr>,
    prepare: &mut dyn FnMut(&Canvas, &BlockAddr) -> Result<Option<Canvas>, DepsError>,
) -> Result<(), DepsError> {
    let prepared = prepare(canvas, &addr)?;
    let canvas = prepared.as_ref().unwrap_or(canvas);
    let block = find_block(canvas, &addr)?;
    let addr = BlockAddr::new(&addr.node_id, block.name.as_deref().unwrap());
    let key = addr.key();
    if visited.contains(&key) {
        return Ok(());
    }
    if let Some(pos) = stack.iter().position(|a| a.key() == key) {
        let mut cycle = stack[pos..].to_vec();
        cycle.push(addr);
        return Err(DepsError::Cycle(cycle));
    }

    check_expansion(stack.len(), visited.len() + stack.len())?;
    stack.push(addr.clone());

    // Observe computed values before action dependencies, especially `!`
    // preparations whose necessity depends on those values.
    let gated = gated_targets(
        canvas,
        &addr.node_id,
        &block,
        &canvas.artifact_values,
        decls,
    )?;
    let mut dep_addrs = implicit_from_deps(&addr.node_id, &block, decls, &gated);
    for cleanup in block.defers() {
        if let Some(cleanup) = application_ref(
            canvas,
            &addr.node_id,
            &block,
            &cleanup,
            &canvas.artifact_values,
            decls,
        )? {
            let cleanup_block = find_block(canvas, &cleanup)?;
            dep_addrs.extend(implicit_from_deps(
                &cleanup.node_id,
                &cleanup_block,
                decls,
                &HashSet::new(),
            ));
        }
    }
    dep_addrs.extend(crate::artifacts::producer_deps(canvas, &addr, &block)?);
    if follow_deps {
        for dep in &block.dependencies() {
            dep_addrs.extend(application_refs(
                canvas,
                &addr.node_id,
                &block,
                dep,
                &canvas.artifact_values,
                decls,
            )?);
        }
    }

    for dep_addr in dep_addrs {
        visit(
            canvas,
            dep_addr,
            decls,
            follow_deps,
            order,
            visited,
            stack,
            prepare,
        )?;
    }
    stack.pop();

    visited.insert(key);
    order.push(addr);
    Ok(())
}

/// Concrete cleanup applications, without adding their bodies to execution order.
pub fn cleanup_blocks(canvas: &Canvas, chain: &[BlockAddr]) -> Result<Vec<BlockAddr>, DepsError> {
    let decls = crate::vars::declared_vars(canvas)?;
    let mut result = Vec::new();
    for addr in chain {
        let owner = find_block(canvas, addr)?;
        for cleanup in owner.defers() {
            if let Some(target) = application_ref(
                canvas,
                &addr.node_id,
                &owner,
                &cleanup,
                &canvas.artifact_values,
                &decls,
            )? {
                let block = find_block(canvas, &target)?;
                if block.service
                    || block.tty
                    || crate::exec::is_form(&block.lang)
                    || !block.defers().is_empty()
                {
                    return Err(DepsError::ServiceConfig(
                        "defer requires a non-interactive cleanup block without nested defer"
                            .into(),
                    ));
                }
                result.push(target);
            }
        }
    }
    Ok(result)
}

pub fn lease_targets(
    canvas: &Canvas,
    chain: &[BlockAddr],
) -> Result<HashSet<BlockAddr>, DepsError> {
    let decls = crate::vars::declared_vars(canvas)?;
    let mut result = HashSet::new();
    for addr in chain {
        let owner = find_block(canvas, addr)?;
        for lease in owner.leases() {
            if let Some(target) = application_ref(
                canvas,
                &addr.node_id,
                &owner,
                &lease,
                &canvas.artifact_values,
                &decls,
            )? {
                if !find_block(canvas, &target)?.service {
                    return Err(DepsError::ServiceConfig(
                        "lease target must be a service".into(),
                    ));
                }
                result.insert(target);
            }
        }
    }
    Ok(result)
}

/// Plan required runs using known values. Execution cascades only along explicit
/// `deps=` edges; implicit `from=` edges provide values, not dirty propagation.
/// Cached produced values are provisional until a source has actually run.
/// Runners must re-plan after sources complete, with their actual values and
/// the set of steps already executed, before deciding whether to skip a step.
pub fn compute_forced_reruns(
    canvas: &Canvas,
    chain: &[BlockAddr],
    fingerprint_vars: impl FnMut(
        &crate::fence::CodeBlock,
        &HashMap<String, String>,
    ) -> HashMap<String, String>,
    cached_run: impl Fn(&BlockAddr) -> Option<(String, HashMap<String, String>)>,
) -> Result<HashSet<BlockAddr>, DepsError> {
    compute_forced_reruns_after(canvas, chain, fingerprint_vars, cached_run, &HashSet::new())
}

/// Re-plan with actual execution facts. Already executed explicit dependencies
/// still force consumers even after their freshness records have been updated.
pub fn compute_forced_reruns_after(
    canvas: &Canvas,
    chain: &[BlockAddr],
    fingerprint_vars: impl FnMut(
        &crate::fence::CodeBlock,
        &HashMap<String, String>,
    ) -> HashMap<String, String>,
    cached_run: impl Fn(&BlockAddr) -> Option<(String, HashMap<String, String>)>,
    executed: &HashSet<BlockAddr>,
) -> Result<HashSet<BlockAddr>, DepsError> {
    compute_forced_reruns_planned(canvas, chain, fingerprint_vars, cached_run, executed, false)
}

/// [`compute_forced_reruns_after`], plus the one decision it otherwise
/// hard-codes: with `skip_fresh_target` the chain's last entry (the block
/// actually requested) is judged like any pulled-in dependency — forced only
/// if it's `always`, has no matching freshness record, or something it
/// explicitly depends on is itself forced — instead of unconditionally.
pub fn compute_forced_reruns_planned(
    canvas: &Canvas,
    chain: &[BlockAddr],
    mut fingerprint_vars: impl FnMut(
        &crate::fence::CodeBlock,
        &HashMap<String, String>,
    ) -> HashMap<String, String>,
    cached_run: impl Fn(&BlockAddr) -> Option<(String, HashMap<String, String>)>,
    executed: &HashSet<BlockAddr>,
    skip_fresh_target: bool,
) -> Result<HashSet<BlockAddr>, DepsError> {
    let decls = crate::vars::declared_vars(canvas)?;
    let target = chain.last();
    let mut forced: HashSet<BlockAddr> = HashSet::new();
    let mut sim_computed: HashMap<String, String> = HashMap::new();
    let mut resolved_edges: HashMap<BlockAddr, Vec<(BlockAddr, bool)>> = HashMap::new();

    for addr in chain {
        let block = find_block(canvas, addr)?;
        let mut values = canvas.artifact_values.clone();
        values.extend(fingerprint_vars(&block, &sim_computed));
        let mut cascaded = false;
        let mut edges = Vec::new();
        for dep in &block.dependencies() {
            for resolved in application_refs(canvas, &addr.node_id, &block, dep, &values, &decls)? {
                cascaded |= forced.contains(&resolved);
                edges.push((resolved, dep.sync));
            }
        }
        resolved_edges.insert(addr.clone(), edges);
        let live_fingerprint = closure_fingerprint_with(canvas, &decls, addr, &values)?;
        let cached = cached_run(addr);
        let run_for_real = executed.contains(addr)
            || (Some(addr) == target && !skip_fresh_target)
            || block.always
            || cascaded
            || !cached
                .as_ref()
                .is_some_and(|(fp, _)| *fp == live_fingerprint);
        if run_for_real {
            forced.insert(addr.clone());
        }
        // Keep prior values as predictions, including for always sources.
        // Actual values supplied by the runner must take precedence.
        if let Some((_, produced)) = cached {
            sim_computed.extend(produced);
        }
    }

    // Reverse (dependent-before-dependency) pass so a `!` edge sees its
    // declaring block's *final* decision, including anything that block
    // itself only picked up via a `!` edge from an even later consumer —
    // chained sync edges propagate transitively in one pass this way.
    for addr in chain.iter().rev() {
        if !forced.contains(addr) {
            continue;
        }
        for (dep, sync) in &resolved_edges[addr] {
            if *sync {
                forced.insert(dep.clone());
            }
        }
    }

    Ok(forced)
}

/// Fingerprint of `target` *and everything it depends on* — the one
/// fingerprint that answers "is a result recorded for this block still
/// valid?", both for skipping an already-run dependency
/// (`compute_forced_reruns`, the server's per-step check) and for deciding
/// whether a stored run still describes the document (`meshfox-server`'s
/// run history). Built from [`crate::fence::session_fingerprint`] of the
/// block itself (its own code, interpreter, `env=`/`deps=` references, and
/// the values in `values` of the variables it references) folded with the
/// closure fingerprints of its explicit `deps=` dependencies, recursively —
/// so editing a dependency's code, or a
/// variable value a dependency references, changes the fingerprint of every
/// block above it, which a block's own fingerprint doesn't (it only names
/// its `deps=`, not their content).
///
/// `values` is the map of variable values to fold in (only the names a
/// block references are read). The caller decides which belong: the per-step
/// skip check passes everything resolved for this run, secrets included; a
/// stored run's fingerprint is better computed only from values that can be
/// reproduced later, so it doesn't look stale the moment it ends.
///
/// `fingerprint`/`session_fingerprint` underneath stay as they are —
/// `fingerprint` is mirrored byte-for-byte in the web UI and embedded in
/// on-disk output markers. What *doesn't* fold in here is a rerun forced by
/// something a fingerprint can't see (`always`, a `!` edge): that stays
/// `compute_forced_reruns`'s cascade.
pub fn closure_fingerprint(
    canvas: &Canvas,
    target: &BlockAddr,
    values: &HashMap<String, String>,
) -> Result<String, DepsError> {
    let decls = crate::vars::declared_vars(canvas)?;
    closure_fingerprint_with(canvas, &decls, target, values)
}

/// Internal runtime value used to bind readiness results to a live service instance.
/// The NUL prefix cannot collide with an authored environment variable name.
pub fn service_generation_key(addr: &BlockAddr) -> String {
    format!("\0service:{}", addr.key())
}

/// [`closure_fingerprint`] for a caller that already has the canvas's
/// variable declarations (`crate::vars::declared_vars`).
pub fn closure_fingerprint_with(
    canvas: &Canvas,
    decls: &[VarDecl],
    target: &BlockAddr,
    values: &HashMap<String, String>,
) -> Result<String, DepsError> {
    fn go(
        canvas: &Canvas,
        decls: &[VarDecl],
        addr: &BlockAddr,
        values: &HashMap<String, String>,
        memo: &mut HashMap<String, String>,
        stack: &mut Vec<BlockAddr>,
    ) -> Result<String, DepsError> {
        let mut scope = canvas.artifact_values.clone();
        scope.extend(values.clone());
        let block = find_block_with_values(canvas, addr, &scope)?;
        let canonical = BlockAddr::new(&addr.node_id, block.name.as_deref().unwrap());
        let addr = &canonical;
        let key = addr.key();
        if let Some(done) = memo.get(&key) {
            return Ok(done.clone());
        }
        if let Some(pos) = stack.iter().position(|a| a.key() == key) {
            let mut cycle = stack[pos..].to_vec();
            cycle.push(addr.clone());
            return Err(DepsError::Cycle(cycle));
        }
        check_expansion(stack.len(), memo.len() + stack.len())?;
        let mut deps = Vec::new();
        for dep in &block.dependencies() {
            deps.extend(application_refs(
                canvas,
                &addr.node_id,
                &block,
                dep,
                values,
                decls,
            )?);
        }
        deps.sort_by_key(BlockAddr::key);
        deps.dedup();
        stack.push(addr.clone());
        let mut parts = vec![
            key.clone(),
            crate::builtin_interpreter::execution_fingerprint(
                &block,
                values,
                &canvas
                    .node(&addr.node_id)
                    .expect("block owner exists")
                    .cwd(&canvas.artifact_root),
            ),
        ];
        if block.service {
            parts.push(
                values
                    .get(&service_generation_key(addr))
                    .cloned()
                    .unwrap_or_else(|| "not-running".to_string()),
            );
        }
        let mut has_artifacts =
            block.attrs.contains_key("inputs") || block.attrs.contains_key("outputs");
        for attr in ["inputs", "outputs"] {
            if block.attrs.contains_key(attr) {
                parts.push(crate::artifacts::fingerprint(
                    canvas, addr, &block, values, attr, false,
                )?);
            }
        }
        for dep in &deps {
            let fingerprint = go(canvas, decls, dep, values, memo, stack)?;
            has_artifacts |= fingerprint.len() == 64;
            parts.push(fingerprint);
        }
        stack.pop();
        let fp = if has_artifacts {
            // Preserve the full content-digest strength through explicit closures.
            let mut hash = blake3::Hasher::new();
            for part in parts {
                hash.update(&(part.len() as u64).to_le_bytes());
                hash.update(part.as_bytes());
            }
            hash.finalize().to_hex().to_string()
        } else {
            crate::fence::combine_fingerprints(parts)
        };
        memo.insert(key, fp.clone());
        Ok(fp)
    }
    go(
        canvas,
        decls,
        target,
        values,
        &mut HashMap::new(),
        &mut Vec::new(),
    )
}

/// Validates every `deps=` reference in the whole canvas resolves to a real
/// block, that the graph has no cycles, and that no node has more than one
/// `default` block (see `crate::fence::default_block`) — used by `meshfox
/// check`.
pub fn validate(canvas: &Canvas) -> Result<(), DepsError> {
    crate::artifacts::validate(canvas)?;
    let decls = crate::vars::declared_vars(canvas)?;
    // A `meshfox:var from=` is an implicit dependency edge too: a dangling
    // one (e.g. left behind by a rename) must not pass validation.
    for decl in &decls {
        if let Some(from) = &decl.from {
            if let Some(node_id) = &from.node_id {
                find_block(
                    canvas,
                    &BlockAddr::new(node_id.clone(), from.block_name.clone()),
                )?;
            }
        }
    }
    // Likewise a `content=` reference to a fence that no longer exists.
    for decl in &decls {
        if let Some(content) = &decl.content {
            if content.text.is_none() {
                return Err(crate::vars::VarsError::ContentBlockNotFound(
                    decl.name.clone(),
                    content.block.node_id.clone().unwrap_or_default(),
                    content.block.block_name.clone(),
                )
                .into());
            }
        }
    }
    for node in &canvas.nodes {
        for block in crate::fence::scan_render_blocks(node.own_text()) {
            if let Some(error) = block.error {
                return Err(DepsError::StarlarkRender(node.id.clone(), error));
            }
        }
        let blocks = node.runnable_blocks();
        if let Err(names) = crate::fence::default_block(&node.id, &blocks) {
            return Err(DepsError::MultipleDefaults(node.id.clone(), names));
        }
        for block in &blocks {
            let Some(name) = &block.name else { continue };
            if block.tty && block.cache {
                return Err(DepsError::CacheTtyConflict(node.id.clone(), name.clone()));
            }
            if block.autoclose && !block.tty {
                return Err(DepsError::AutocloseWithoutTty(
                    node.id.clone(),
                    name.clone(),
                ));
            }
            if block.lang == "meshfox" {
                crate::canvas_call::CanvasCall::parse(&block.code)
                    .map_err(DepsError::CanvasCall)?;
                if block.interpreter.is_some()
                    || block.tty
                    || block.service
                    || block.tangle()
                    || !block.env.is_empty()
                {
                    return Err(DepsError::CanvasCall("meshfox blocks use their native executor; interpreter, tty, service, tangle and env are not allowed; use YAML set for child variables".into()));
                }
            }
            if block.interpreter.as_deref() == Some("@service") {
                crate::service::ServiceConfig::parse(&block.code)
                    .map_err(|e| DepsError::ServiceConfig(e.to_string()))?;
            }
            if block.attrs.get("autostop").is_some_and(|v| v != "false") && !block.service {
                return Err(DepsError::ServiceConfig(
                    "autostop requires a service block".into(),
                ));
            }
            if block.service && block.tty {
                return Err(DepsError::ServiceTtyConflict(node.id.clone(), name.clone()));
            }
            if block.service && block.cache {
                return Err(DepsError::ServiceCacheConflict(
                    node.id.clone(),
                    name.clone(),
                ));
            }
            if block.attrs.contains_key("send") && !crate::exec::is_form(&block.lang) {
                return Err(DepsError::SendWithoutForm(node.id.clone(), name.clone()));
            }
            if block.attrs.contains_key("cancel") && !crate::exec::is_form(&block.lang) {
                return Err(DepsError::CancelWithoutForm(node.id.clone(), name.clone()));
            }
            if block.attrs.contains_key("reset") && !crate::exec::is_form(&block.lang) {
                return Err(DepsError::ResetWithoutForm(node.id.clone(), name.clone()));
            }
            if let Some(attrs) = block.attrs.get("output-attrs") {
                if block.attrs.get("output").map(String::as_str) != Some("image") {
                    return Err(DepsError::OutputAttrsWithoutImage(
                        node.id.clone(),
                        name.clone(),
                    ));
                }
                if crate::image_attrs::parse_inner(attrs).is_none() {
                    return Err(DepsError::InvalidOutputAttrs(
                        node.id.clone(),
                        name.clone(),
                        attrs.clone(),
                    ));
                }
            }
            if let Some(kind) = &block.render {
                if !crate::fence::RENDER_KINDS.contains(&kind.as_str()) {
                    return Err(DepsError::UnknownRenderKind(
                        node.id.clone(),
                        name.clone(),
                        kind.clone(),
                        crate::fence::RENDER_KINDS,
                    ));
                }
            }
            if crate::exec::is_button(&block.lang) {
                let conflict = if block.interpreter.is_some() {
                    Some("interpreter")
                } else if block.cache {
                    Some("cache")
                } else if !block.env.is_empty() {
                    Some("env")
                } else if block.tty {
                    Some("tty")
                } else if block.service {
                    Some("service")
                } else if block.autorun {
                    Some("autorun")
                } else {
                    None
                };
                if let Some(attr) = conflict {
                    return Err(DepsError::ButtonAttrConflict(
                        node.id.clone(),
                        name.clone(),
                        attr,
                    ));
                }
            }
            if crate::exec::is_form(&block.lang) {
                let conflict = if block.interpreter.is_some() {
                    Some("interpreter")
                } else if block.cache {
                    Some("cache")
                } else if !block.env.is_empty() {
                    Some("env")
                } else if block.tty {
                    Some("tty")
                } else if block.service {
                    Some("service")
                } else if block.autorun {
                    Some("autorun")
                } else {
                    None
                };
                if let Some(attr) = conflict {
                    return Err(DepsError::FormAttrConflict(
                        node.id.clone(),
                        name.clone(),
                        attr,
                    ));
                }
                crate::form::form_block(block)?;
            }
            if node.is_runnable_file() {
                for (unsupported, present) in [
                    ("tty", block.tty),
                    ("service", block.service),
                    ("tangle", block.tangle()),
                ] {
                    if present {
                        return Err(DepsError::FileNodeUnsupportedAttr(
                            node.id.clone(),
                            unsupported,
                        ));
                    }
                }
            }
            if !block.extends.is_empty() {
                if matches!(block.lang.as_str(), "meshfox" | "form" | "button")
                    || block.service
                    || node.is_runnable_file()
                {
                    return Err(DepsError::Extends(
                        node.id.clone(),
                        name.clone(),
                        "`extends=` needs a block with inline code (not a file node, service, form, button or meshfox block)".into(),
                    ));
                }
                if block.interpreter.is_none() && !matches!(block.lang.as_str(), "bash" | "sh") {
                    return Err(DepsError::Extends(
                        node.id.clone(),
                        name.clone(),
                        format!(
                            "a {:?} block needs an `interpreter=`, its own or one inherited from an extended block",
                            block.lang
                        ),
                    ));
                }
                if block.cache {
                    return Err(DepsError::Extends(
                        node.id.clone(),
                        name.clone(),
                        "`extends=` can't be combined with `cache`: the cached output would not notice a change in the extended code".into(),
                    ));
                }
                if let Some(error) = node.extends_error(name) {
                    return Err(DepsError::Extends(
                        node.id.clone(),
                        name.clone(),
                        error.into(),
                    ));
                }
            }
            if block.tangle() && block.interpreter.is_none() {
                return Err(DepsError::TangleWithoutInterpreter(
                    node.id.clone(),
                    name.clone(),
                ));
            }
            for dep in &block.dependencies() {
                validate_dep_condition(canvas, &node.id, block, dep, &decls)?;
                validate_conditional_sources(&node.id, block, &decls)?;
                validate_application_ref(canvas, &node.id, block, dep, &decls)?;
            }
            for edge in block.leases().iter().chain(block.defers().iter()) {
                if edge.condition.is_some() {
                    return Err(DepsError::Condition(
                        node.id.clone(),
                        name.clone(),
                        format!(
                            "{:?}: `?` conditions are only supported in `deps=`, not `lease=` or `defer=`",
                            edge.render()
                        ),
                    ));
                }
            }
            for lease in block.leases() {
                let service = validate_application_ref(canvas, &node.id, block, &lease, &decls)?;
                if !service.service {
                    return Err(DepsError::ServiceConfig(
                        "lease target must be a service".into(),
                    ));
                }
            }
            for cleanup in block.defers() {
                let cleanup = validate_application_ref(canvas, &node.id, block, &cleanup, &decls)?;
                if cleanup.service
                    || cleanup.tty
                    || crate::exec::is_form(&cleanup.lang)
                    || !cleanup.defers().is_empty()
                {
                    return Err(DepsError::ServiceConfig(
                        "defer requires a non-interactive cleanup block without nested defer"
                            .into(),
                    ));
                }
            }
            // Parameterized definitions are not applications; mandatory arguments
            // are checked when a concrete application is requested.
            let has_unbound_refs = block.dependencies().iter().any(|dep| {
                crate::args::Application::parse(&dep.block_name).is_ok_and(|app| {
                    app.bindings.values().any(|binding| matches!(binding, crate::args::Binding::Reference(name) if !canvas.artifact_values.contains_key(name)))
                })
            });
            if !has_unbound_refs
                && !crate::args::scan_node_signatures(node)
                    .map_err(|e| DepsError::Arguments(e.to_string()))?
                    .iter()
                    .any(|sig| {
                        sig.block.span == block.span && sig.args.iter().any(|arg| arg.is_required())
                    })
            {
                resolve_chain(canvas, BlockAddr::new(node.id.clone(), name.clone()))?;
            }
        }
    }
    Ok(())
}

/// Authored confirmation gates for the complete resolved application chain.
/// Check before executing any step, including steps that precede the gated one.
pub fn confirmation_blocks(canvas: &Canvas, chain: &[BlockAddr]) -> Vec<String> {
    let mut all = chain.to_vec();
    if let Ok(cleanups) = cleanup_blocks(canvas, chain) {
        all.extend(cleanups);
    }
    all.iter()
        .filter_map(|addr| {
            find_block(canvas, addr)
                .ok()
                .filter(|b| b.requires_confirmation())
                .map(|_| format!("{}/{}", addr.node_id, addr.block_name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leases_dedupe_with_dependencies_and_reject_nonservices() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n```bash name=db service\nsleep 60\n```\n```bash name=check lease=db\ntrue\n```\n```bash name=work deps=check lease=db defer=cleanup\ntrue\n```\n```bash name=cleanup\ntrue\n```\n");
        validate(&c).unwrap();
        let chain = resolve_chain(&c, BlockAddr::new("root", "work")).unwrap();
        assert_eq!(
            chain
                .iter()
                .map(|a| a.block_name.as_str())
                .collect::<Vec<_>>(),
            ["db", "check", "work"]
        );
        assert_eq!(lease_targets(&c, &chain).unwrap().len(), 1);
        assert_eq!(
            cleanup_blocks(&c, &chain).unwrap(),
            [BlockAddr::new("root", "cleanup")]
        );
        let invalid = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n```bash name=plain\ntrue\n```\n```bash name=work lease=plain\ntrue\n```\n");
        assert!(validate(&invalid).is_err());
    }

    #[test]
    fn service_generations_invalidate_only_their_dependency_closure() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n```sh name=\"server\" service\nsleep 30\n```\n\n```sh name=\"wait\" deps=\"server\"\necho ready\n```\n\n```sh name=\"consumer\" deps=\"wait\"\necho result\n```\n\n```sh name=\"independent\"\necho other\n```\n");
        let server = BlockAddr::new("root", "server");
        let mut values = HashMap::new();
        values.insert(service_generation_key(&server), "first".into());
        let before: Vec<_> = ["server", "wait", "consumer", "independent"]
            .iter()
            .map(|name| closure_fingerprint(&c, &BlockAddr::new("root", *name), &values).unwrap())
            .collect();
        for generation in [Some("second"), None] {
            match generation {
                Some(generation) => {
                    values.insert(service_generation_key(&server), generation.into());
                }
                None => {
                    values.remove(&service_generation_key(&server));
                }
            }
            for (index, name) in ["server", "wait", "consumer", "independent"]
                .iter()
                .enumerate()
            {
                let after =
                    closure_fingerprint(&c, &BlockAddr::new("root", *name), &values).unwrap();
                assert_eq!(before[index] == after, *name == "independent", "{name}");
            }
        }
    }

    fn canvas(md: &str) -> Canvas {
        Canvas::from_markdown(md).unwrap()
    }

    fn conditional_doc(deps: &str) -> String {
        format!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n<!-- meshfox:var name=\"USE_AGENT\" type=\"bool\" default=\"false\" -->\n<!-- meshfox:var name=\"PROVIDER\" type=\"select\" choices=\"claude,codex\" default=\"claude\" -->\n```sh name=\"fix\"\ntrue\n```\n```sh name=\"convert\" deps=\"{deps}\"\ntrue\n```\n"
        )
    }

    fn chain_with(md: &str, values: &[(&str, &str)]) -> Vec<String> {
        let mut c = canvas(md);
        for (k, v) in values {
            c.artifact_values.insert((*k).into(), (*v).into());
        }
        resolve_chain(&c, BlockAddr::new("root", "convert"))
            .unwrap()
            .into_iter()
            .map(|a| a.block_name)
            .collect()
    }

    #[test]
    fn a_conditional_edge_is_present_only_while_its_condition_holds() {
        let md = conditional_doc("fix?USE_AGENT");
        assert_eq!(
            chain_with(&md, &[("USE_AGENT", "true")]),
            ["fix", "convert"]
        );
        assert_eq!(chain_with(&md, &[("USE_AGENT", "false")]), ["convert"]);
        // Nothing resolved the value yet: static views see the superset.
        assert_eq!(chain_with(&md, &[]), ["fix", "convert"]);

        let negated = conditional_doc("fix?!USE_AGENT");
        assert_eq!(chain_with(&negated, &[("USE_AGENT", "true")]), ["convert"]);
        assert_eq!(
            chain_with(&negated, &[("USE_AGENT", "false")]),
            ["fix", "convert"]
        );

        let compared = conditional_doc("fix?PROVIDER=codex");
        assert_eq!(
            chain_with(&compared, &[("PROVIDER", "claude")]),
            ["convert"]
        );
        assert_eq!(
            chain_with(&compared, &[("PROVIDER", "codex")]),
            ["fix", "convert"]
        );
        let not_compared = conditional_doc("fix?!PROVIDER=codex");
        assert_eq!(
            chain_with(&not_compared, &[("PROVIDER", "claude")]),
            ["fix", "convert"]
        );
    }

    #[test]
    fn an_unconditional_edge_keeps_a_block_a_false_condition_would_drop() {
        let md = conditional_doc("fix?USE_AGENT,fix");
        assert_eq!(
            chain_with(&md, &[("USE_AGENT", "false")]),
            ["fix", "convert"]
        );
    }

    #[test]
    fn a_condition_on_a_computed_variable_waits_for_its_source_then_decides() {
        let md = "# Root\n<!-- meshfox:node id=\"root\" -->\n\n<!-- meshfox:var name=\"USE_AGENT\" type=\"bool\" from=\"probe\" -->\n```sh name=\"probe\"\ntrue\n```\n```sh name=\"fix\"\ntrue\n```\n```sh name=\"convert\" deps=\"fix?USE_AGENT\"\ntrue\n```\n";
        // The source runs first; the edge itself stays pending until it has.
        assert_eq!(chain_with(md, &[]), ["probe", "convert"]);
        assert_eq!(
            chain_with(md, &[("USE_AGENT", "true")]),
            ["probe", "fix", "convert"]
        );
        assert_eq!(
            chain_with(md, &[("USE_AGENT", "false")]),
            ["probe", "convert"]
        );
    }

    #[test]
    fn a_condition_may_name_an_argument_of_its_own_block() {
        let md = "# Root\n<!-- meshfox:node id=\"root\" -->\n\n```sh name=\"fix\"\ntrue\n```\n<!-- meshfox:arg name=\"polish\" type=\"bool\" default=\"false\" -->\n```sh name=\"build\" deps=\"fix?polish\"\ntrue\n```\n";
        let chain = |target: &str| {
            resolve_chain(&canvas(md), BlockAddr::new("root", target))
                .unwrap()
                .into_iter()
                .map(|a| a.block_name)
                .collect::<Vec<_>>()
        };
        assert_eq!(chain("build[polish=true]"), ["fix", "build[polish=true]"]);
        assert_eq!(chain("build[polish=false]"), ["build[polish=false]"]);
        validate(&canvas(md)).unwrap();
        let wrong = md.replace(
            "type=\"bool\" default=\"false\"",
            "type=\"int\" default=\"1\"",
        );
        assert!(validate(&canvas(&wrong))
            .unwrap_err()
            .to_string()
            .contains("must be a `bool`"));
    }

    fn computed_doc(consumer_attrs: &str) -> String {
        format!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n<!-- meshfox:var name=\"USE_AGENT\" type=\"bool\" default=\"false\" -->\n<!-- meshfox:var name=\"RESULT\" from=\"fix\" -->\n```sh name=\"fix\"\ntrue\n```\n```sh name=\"convert\" {consumer_attrs}\ntrue\n```\n"
        )
    }

    #[test]
    fn a_conditional_deps_entry_governs_the_from_source_of_the_same_dependency() {
        let plain = computed_doc("env=\"RESULT\"");
        assert_eq!(
            chain_with(&plain, &[("USE_AGENT", "false")]),
            ["fix", "convert"]
        );

        let md = computed_doc("env=\"RESULT\" deps=\"fix?USE_AGENT\"");
        assert_eq!(chain_with(&md, &[("USE_AGENT", "false")]), ["convert"]);
        assert_eq!(
            chain_with(&md, &[("USE_AGENT", "true")]),
            ["fix", "convert"]
        );
        validate(&canvas(&md)).unwrap();
    }

    #[test]
    fn gated_variables_name_the_computed_values_of_a_switched_off_source() {
        let md = computed_doc("env=\"RESULT\" deps=\"fix?USE_AGENT\"");
        let names = |flag: &str| {
            let c = canvas(&md);
            let addr = BlockAddr::new("root", "convert");
            let block = find_block(&c, &addr).unwrap();
            let values = HashMap::from([("USE_AGENT".to_string(), flag.to_string())]);
            gated_variables(&c, "root", &block, &values).unwrap()
        };
        assert_eq!(names("false"), HashSet::from(["RESULT".to_string()]));
        assert!(names("true").is_empty());
    }

    #[test]
    fn a_gated_computed_variable_may_only_be_used_through_env() {
        let md = computed_doc("interpreter=\"$RESULT\" deps=\"fix?USE_AGENT\"");
        let error = validate(&canvas(&md)).unwrap_err().to_string();
        assert!(
            error.contains("only provide variables through `env=`"),
            "{error}"
        );
        // An unconditional edge to the same block lifts the restriction.
        let md = computed_doc("interpreter=\"$RESULT\" deps=\"fix?USE_AGENT,fix\"");
        validate(&canvas(&md)).unwrap();
    }

    #[test]
    fn the_closure_fingerprint_follows_which_conditional_edges_are_active() {
        let c = canvas(&conditional_doc("fix?USE_AGENT"));
        let addr = BlockAddr::new("root", "convert");
        let fp = |flag: &str| {
            let values = HashMap::from([("USE_AGENT".to_string(), flag.to_string())]);
            closure_fingerprint(&c, &addr, &values).unwrap()
        };
        assert_ne!(fp("true"), fp("false"));
        assert_eq!(fp("false"), fp("false"));
    }

    #[test]
    fn validate_rejects_bad_conditions() {
        let err = |deps: &str| {
            validate(&canvas(&conditional_doc(deps)))
                .unwrap_err()
                .to_string()
        };
        assert!(validate(&canvas(&conditional_doc("fix?USE_AGENT"))).is_ok());
        assert!(validate(&canvas(&conditional_doc("fix?!PROVIDER=claude"))).is_ok());
        assert!(err("fix?").contains("no variable name"));
        assert!(err("fix?MISSING").contains("neither a declared variable"));
        assert!(err("fix?PROVIDER").contains("must be a `bool`"));
        assert!(err("fix?PROVIDER=gemini").contains("not a valid value"));
        assert!(err("fix?USE_AGENT=maybe").contains("not a valid value"));
    }

    #[test]
    fn validate_rejects_conditions_on_lease_and_defer() {
        let md = "# Root\n<!-- meshfox:node id=\"root\" -->\n\n<!-- meshfox:var name=\"F\" type=\"bool\" default=\"true\" -->\n```sh name=\"svc\" service\nsleep 1\n```\n```sh name=\"user\" lease=\"svc?F\"\ntrue\n```\n";
        assert!(validate(&canvas(md))
            .unwrap_err()
            .to_string()
            .contains("only supported in `deps=`"));
    }

    #[test]
    fn closure_fingerprint_changes_when_a_dependency_or_a_referenced_value_does() {
        let doc = |dep_code: &str| {
            format!(
                "# P\n\n## T\n<!-- meshfox:node id=\"t\" -->\n\n```bash name=\"build\"\n{dep_code}\n```\n\n```bash name=\"test\" deps=\"build\" env=\"$X\"\necho test\n```\n"
            )
        };
        let addr = BlockAddr::new("t", "test");
        let fp = |d: &str, x: &str| {
            let canvas = Canvas::from_markdown(&doc(d)).unwrap();
            let values = HashMap::from([("X".to_string(), x.to_string())]);
            closure_fingerprint(&canvas, &addr, &values).unwrap()
        };
        let base = fp("echo a", "1");
        assert_eq!(base, fp("echo a", "1"));
        assert_ne!(base, fp("echo b", "1"), "a dependency's code must count");
        assert_ne!(
            base,
            fp("echo a", "2"),
            "a referenced variable's value must count"
        );
    }

    #[test]
    fn chain_orders_dependencies_before_dependent() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" cache\necho build\n```\n\n",
            "```bash name=\"test\" deps=\"build\"\necho test\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "test")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("root", "build"),
                BlockAddr::new("root", "test")
            ]
        );
    }

    #[test]
    fn chain_resolves_deps_on_an_implicitly_named_block() {
        // build-node's sole fence has no name= — implicitly named after
        // its own node id. Referencing it cross-node still needs the full
        // `node-id/block-name` form (bare/same-node deps syntax is
        // unaffected by this) — here that's "build-node/build-node".
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Build\n<!-- meshfox:node id=\"build-node\" -->\n\n",
            "```bash cache\necho build\n```\n\n",
            "## Deploy\n<!-- meshfox:node id=\"deploy-node\" -->\n\n",
            "```bash name=\"deploy\" deps=\"build-node/build-node\"\necho deploy\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("deploy-node", "deploy")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("build-node", "build-node"),
                BlockAddr::new("deploy-node", "deploy"),
            ]
        );
    }

    #[test]
    fn chain_resolves_cross_node_deps() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Build\n<!-- meshfox:node id=\"build-node\" -->\n\n",
            "```bash name=\"build\" cache\necho build\n```\n\n",
            "## Deploy\n<!-- meshfox:node id=\"deploy-node\" -->\n\n",
            "```bash name=\"deploy\" deps=\"build-node/build\"\necho deploy\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("deploy-node", "deploy")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("build-node", "build"),
                BlockAddr::new("deploy-node", "deploy"),
            ]
        );
    }

    #[test]
    fn chain_dedupes_diamond_dependencies() {
        // c depends on a and b, both of which depend on base — base must
        // appear exactly once, before everything that needs it.
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"base\" cache\necho base\n```\n\n",
            "```bash name=\"a\" deps=\"base\"\necho a\n```\n\n",
            "```bash name=\"b\" deps=\"base\"\necho b\n```\n\n",
            "```bash name=\"c\" deps=\"a,b\"\necho c\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "c")).unwrap();
        assert_eq!(chain.len(), 4);
        assert_eq!(chain.last(), Some(&BlockAddr::new("root", "c")));
        let pos = |name: &str| chain.iter().position(|a| a.block_name == name).unwrap();
        assert!(pos("base") < pos("a"));
        assert!(pos("base") < pos("b"));
        assert!(pos("a") < pos("c"));
        assert!(pos("b") < pos("c"));
    }

    #[test]
    fn detects_direct_cycle() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"a\" deps=\"b\"\necho a\n```\n\n",
            "```bash name=\"b\" deps=\"a\"\necho b\n```\n",
        ));
        let err = resolve_chain(&c, BlockAddr::new("root", "a")).unwrap_err();
        assert!(matches!(err, DepsError::Cycle(_)));
    }

    #[test]
    fn detects_missing_dependency() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"a\" deps=\"nope\"\necho a\n```\n",
        ));
        assert_eq!(
            resolve_chain(&c, BlockAddr::new("root", "a")).unwrap_err(),
            DepsError::BlockNotFound("root".to_string(), "nope".to_string())
        );
    }

    #[test]
    fn validate_ok_for_clean_graph() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" cache\necho build\n```\n\n",
            "```bash name=\"test\" deps=\"build\"\necho test\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn validate_catches_more_than_one_default_block_in_a_node() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"root\"\necho a\n```\n\n",
            "```bash name=\"other\" default\necho b\n```\n",
        ));
        assert!(
            matches!(validate(&c), Err(DepsError::MultipleDefaults(node, _)) if node == "root")
        );
    }

    #[test]
    fn validate_catches_cache_and_tty_on_the_same_block() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"shell\" tty cache\nbash\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::CacheTtyConflict("root".to_string(), "shell".to_string())
        );
    }

    #[test]
    fn validate_ok_for_a_plain_button_fence() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" cache\necho build\n```\n\n",
            "```button name=\"full-import\" default deps=\"build\"\nRun everything\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    fn extended(body: &str) -> Canvas {
        let mut c = canvas(&format!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n{body}"
        ));
        c.resolve_extends();
        c
    }

    fn source_of(c: &Canvas, name: &str) -> String {
        c.node("root")
            .unwrap()
            .runnable_blocks()
            .into_iter()
            .find(|b| b.name.as_deref() == Some(name))
            .unwrap()
            .source()
            .into_owned()
    }

    #[test]
    fn extends_puts_the_parents_code_in_front_in_order_once() {
        let c = extended(concat!(
            "```sh name=\"base\"\nbase() { :; }\n```\n",
            "```sh name=\"mid\" extends=\"base\"\nmid() { :; }\n```\n",
            "```sh name=\"other\"\nother() { :; }\n```\n",
            "```sh name=\"top\" extends=\"mid,other,base\"\ntop\n```\n",
        ));
        assert!(validate(&c).is_ok());
        assert_eq!(
            source_of(&c, "top"),
            "base() { :; }\nmid() { :; }\nother() { :; }\ntop"
        );
        // the parents themselves are unchanged, the fence still holds only its own code
        assert_eq!(source_of(&c, "mid"), "base() { :; }\nmid() { :; }");
        assert_eq!(c.node("root").unwrap().runnable_blocks()[3].code, "top");
    }

    #[test]
    fn extends_inherits_the_interpreter_and_merges_env() {
        let c = extended(concat!(
            "<!-- meshfox:var name=\"A\" default=\"1\" -->\n<!-- meshfox:var name=\"B\" default=\"2\" -->\n",
            "```python name=\"defs\" interpreter=\"python3 -u\" env=\"A\"\ndef f(): pass\n```\n",
            "```python name=\"test\" env=\"B\" extends=\"defs\"\nf()\n```\n",
        ));
        assert!(validate(&c).is_ok());
        let block = c.node("root").unwrap().runnable_blocks().remove(1);
        assert_eq!(block.interpreter.as_deref(), Some("python3 -u"));
        let env: Vec<_> = block.env.iter().map(|e| e.var_name.as_str()).collect();
        assert_eq!(env, ["B", "A"]);
    }

    #[test]
    fn extends_changes_the_fingerprint_with_the_parent_code() {
        let a = extended("```sh name=\"b\"\none\n```\n```sh name=\"t\" extends=\"b\"\nx\n```\n");
        let b = extended("```sh name=\"b\"\ntwo\n```\n```sh name=\"t\" extends=\"b\"\nx\n```\n");
        let fp =
            |c: &Canvas| crate::fence::fingerprint(&c.node("root").unwrap().runnable_blocks()[1]);
        assert_ne!(fp(&a), fp(&b));
    }

    #[test]
    fn extends_errors_are_reported_by_validate_and_by_find_block() {
        let cases = [
            ("```sh name=\"t\" extends=\"nope\"\nx\n```\n", "no runnable block"),
            (
                "```sh name=\"a\" extends=\"b\"\nx\n```\n```sh name=\"b\" extends=\"a\"\ny\n```\n",
                "cycle",
            ),
            (
                "```python name=\"p\" interpreter=\"python3\"\nx\n```\n```sh name=\"t\" extends=\"p\"\ny\n```\n",
                "is \"python\"",
            ),
            (
                "```sh name=\"p\" interpreter=\"bash\"\nx\n```\n```sh name=\"t\" interpreter=\"zsh\" extends=\"p\"\ny\n```\n",
                "runs under",
            ),
            (
                "```python name=\"t\" extends=\"p\"\ny\n```\n```sh name=\"p\"\nx\n```\n",
                "needs an `interpreter=`",
            ),
            (
                "```sh name=\"p\" outputs=\"f\"\nx\n```\n```sh name=\"t\" extends=\"p\"\ny\n```\n",
                "definitions only",
            ),
            (
                "```sh name=\"p\"\nx\n```\n```sh name=\"t\" extends=\"p!\"\ny\n```\n",
                "only a block name",
            ),
            (
                "```sh name=\"p\"\nx\n```\n```sh name=\"t\" cache extends=\"p\"\ny\n```\n",
                "cache",
            ),
        ];
        for (body, needle) in cases {
            let c = extended(body);
            let message = validate(&c).unwrap_err().to_string();
            assert!(message.contains(needle), "{needle:?} not in {message:?}");
        }
        let c = extended("```sh name=\"t\" extends=\"nope\"\nx\n```\n");
        let addr = BlockAddr::new("root".to_string(), "t".to_string());
        assert!(find_block(&c, &addr).is_err());
    }

    #[test]
    fn validate_accepts_tangle_with_an_interpreter_and_rejects_it_without() {
        let ok = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```python name=\"go\" interpreter=\"python3\" tangle\nprint(1)\n```\n",
        ));
        assert!(validate(&ok).is_ok());

        let bare = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"go\" tangle\necho 1\n```\n",
        ));
        assert_eq!(
            validate(&bare).unwrap_err(),
            DepsError::TangleWithoutInterpreter("root".to_string(), "go".to_string())
        );
    }

    #[test]
    fn validate_catches_button_with_interpreter() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```button name=\"go\" interpreter=\"python3\"\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::ButtonAttrConflict("root".to_string(), "go".to_string(), "interpreter")
        );
    }

    #[test]
    fn validate_catches_button_with_cache() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```button name=\"go\" cache\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::ButtonAttrConflict("root".to_string(), "go".to_string(), "cache")
        );
    }

    #[test]
    fn validate_catches_button_with_env() {
        let c = canvas(concat!(
            "<!-- meshfox:var name=\"X\" default=\"1\" -->\n",
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```button name=\"go\" env=\"X\"\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::ButtonAttrConflict("root".to_string(), "go".to_string(), "env")
        );
    }

    #[test]
    fn validate_catches_button_with_tty() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```button name=\"go\" tty\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::ButtonAttrConflict("root".to_string(), "go".to_string(), "tty")
        );
    }

    #[test]
    fn validate_catches_service_and_tty_on_the_same_block() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"srv\" service tty\nnpm run start\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::ServiceTtyConflict("root".to_string(), "srv".to_string())
        );
    }

    #[test]
    fn validate_catches_service_and_cache_on_the_same_block() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"srv\" service cache\nnpm run start\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::ServiceCacheConflict("root".to_string(), "srv".to_string())
        );
    }

    #[test]
    fn validate_catches_service_and_autoclose_on_the_same_block_via_the_autoclose_check() {
        // No dedicated service+autoclose error: `autoclose` on a non-`tty`
        // block is already rejected unconditionally, and `service` can
        // never validly carry `tty` (ServiceTtyConflict) — so this
        // combination is already unreachable without tripping one of those
        // two existing checks first.
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"srv\" service autoclose\nnpm run start\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::AutocloseWithoutTty("root".to_string(), "srv".to_string())
        );
    }

    #[test]
    fn validate_catches_button_with_service() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```button name=\"go\" service\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::ButtonAttrConflict("root".to_string(), "go".to_string(), "service")
        );
    }

    #[test]
    fn validate_ok_for_a_plain_service_block() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"srv\" service\nnpm run start\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn service_block_may_be_a_deps_target_and_have_its_own_deps() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"install\" cache\nnpm install\n```\n\n",
            "```bash name=\"srv\" service deps=\"install\"\nnpm run start\n```\n\n",
            "```bash name=\"smoke\" deps=\"srv\"\ncurl localhost\n```\n",
        ));
        assert!(validate(&c).is_ok());
        let chain = resolve_chain(&c, BlockAddr::new("root", "smoke")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("root", "install"),
                BlockAddr::new("root", "srv"),
                BlockAddr::new("root", "smoke"),
            ]
        );
    }

    #[test]
    fn validate_catches_autoclose_on_a_non_tty_block() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" autoclose\necho hi\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::AutocloseWithoutTty("root".to_string(), "build".to_string())
        );
    }

    #[test]
    fn validate_allows_autoclose_on_a_tty_block() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"shell\" tty autoclose\nbash\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn validate_allows_interpreter_on_a_tty_block() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```python name=\"shell\" tty interpreter=\"python3\"\npass\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn a_non_tty_block_may_depend_on_a_tty_block() {
        // Each runner already hands the terminal/pty over at exactly this
        // point in the chain and continues once it exits -- there's
        // nothing left this restriction was actually protecting against.
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"shell\" tty\nbash\n```\n\n",
            "```bash name=\"build\" deps=\"shell\"\necho build\n```\n",
        ));
        assert!(validate(&c).is_ok());
        let chain = resolve_chain(&c, BlockAddr::new("root", "build")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("root", "shell"),
                BlockAddr::new("root", "build")
            ]
        );
    }

    #[test]
    fn resolve_chain_allows_a_tty_block_to_depend_on_another_tty_block() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"a\" tty\nbash\n```\n\n",
            "```bash name=\"b\" tty deps=\"a\"\nbash\n```\n",
        ));
        assert!(validate(&c).is_ok());
        let chain = resolve_chain(&c, BlockAddr::new("root", "b")).unwrap();
        assert_eq!(
            chain,
            vec![BlockAddr::new("root", "a"), BlockAddr::new("root", "b")]
        );
    }

    #[test]
    fn validate_catches_cycle_even_if_never_directly_targeted() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"a\" deps=\"b\"\necho a\n```\n\n",
            "```bash name=\"b\" deps=\"a\"\necho b\n```\n",
        ));
        assert!(validate(&c).is_err());
    }

    #[test]
    fn chain_includes_a_from_source_as_an_implicit_dependency() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"RESOURCE_ID\" from=\"provision\" -->\n\n",
            "```bash name=\"provision\" cache\necho id=abc\n```\n\n",
            "```bash name=\"deploy\" env=\"$RESOURCE_ID\"\necho deploy\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "deploy")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("root", "provision"),
                BlockAddr::new("root", "deploy"),
            ]
        );
    }

    #[test]
    fn chain_includes_a_from_source_reached_only_through_interpreter() {
        // `run`'s own `env=` never mentions PYTHON at all -- it's only
        // referenced via `interpreter="$PYTHON -u"` -- but `setup`'s
        // computed value is still needed before `run` can even be spawned.
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"PYTHON\" from=\"setup\" -->\n\n",
            "```bash name=\"setup\" cache\necho PYTHON=/usr/bin/python3\n```\n\n",
            "```python name=\"run\" interpreter=\"$PYTHON -u\"\nprint('hi')\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "run")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("root", "setup"),
                BlockAddr::new("root", "run"),
            ]
        );
    }

    #[test]
    fn chain_includes_a_from_source_reached_only_through_choices_var() {
        // `deploy`'s own env= only names REGION -- REGIONS_LIST is only
        // reachable via REGION's own choices_var, but its `from=` source
        // still has to run before `deploy` does, or REGION could never
        // get its choices materialized.
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"REGIONS_LIST\" from=\"list-regions\" -->\n",
            "<!-- meshfox:var name=\"REGION\" type=\"select\" choices_var=\"REGIONS_LIST\" -->\n\n",
            "```bash name=\"list-regions\" cache\necho us,eu\n```\n\n",
            "```bash name=\"deploy\" env=\"$REGION\"\necho deploy\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "deploy")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("root", "list-regions"),
                BlockAddr::new("root", "deploy"),
            ]
        );
    }

    #[test]
    fn chain_only_pulls_in_a_from_source_when_env_actually_references_it() {
        // `provision` is a `from=` target for RESOURCE_ID, but this block
        // never references RESOURCE_ID via its own env= — so it must not
        // gain an implicit dependency on it.
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"RESOURCE_ID\" from=\"provision\" -->\n\n",
            "```bash name=\"provision\" cache\necho id=abc\n```\n\n",
            "```bash name=\"unrelated\"\necho hi\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "unrelated")).unwrap();
        assert_eq!(chain, vec![BlockAddr::new("root", "unrelated")]);
    }

    #[test]
    fn chain_dedupes_a_from_source_shared_with_an_explicit_dep() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"RESOURCE_ID\" from=\"provision\" -->\n\n",
            "```bash name=\"provision\" cache\necho id=abc\n```\n\n",
            "```bash name=\"deploy\" deps=\"provision\" env=\"$RESOURCE_ID\"\necho deploy\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "deploy")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("root", "provision"),
                BlockAddr::new("root", "deploy"),
            ]
        );
    }

    #[test]
    fn detects_a_cycle_through_a_from_edge() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"X\" from=\"a\" -->\n\n",
            "```bash name=\"a\" env=\"$X\"\necho a\n```\n",
        ));
        let err = resolve_chain(&c, BlockAddr::new("root", "a")).unwrap_err();
        assert!(matches!(err, DepsError::Cycle(_)));
    }

    #[test]
    fn validate_catches_a_from_target_that_does_not_exist() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"X\" from=\"nope\" -->\n\n",
            "```bash name=\"a\" env=\"$X\"\necho a\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::BlockNotFound("root".to_string(), "nope".to_string())
        );
    }

    #[test]
    fn resolve_from_chain_ignores_deps_but_still_includes_from_sources() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"RESOURCE_ID\" from=\"provision\" -->\n\n",
            "```bash name=\"build\" cache\necho build\n```\n\n",
            "```bash name=\"provision\" cache\necho id=abc\n```\n\n",
            "```bash name=\"deploy\" deps=\"build\" env=\"$RESOURCE_ID\"\necho deploy\n```\n",
        ));
        let chain = resolve_from_chain(&c, BlockAddr::new("root", "deploy")).unwrap();
        // `build` (a plain deps= dependency) is skipped, but `provision`
        // (a from= source) is not — it's the only way RESOURCE_ID could
        // ever get a value.
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("root", "provision"),
                BlockAddr::new("root", "deploy"),
            ]
        );
    }

    #[test]
    fn resolve_from_chain_is_just_the_target_when_it_has_no_from_refs() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" cache\necho build\n```\n\n",
            "```bash name=\"deploy\" deps=\"build\"\necho deploy\n```\n",
        ));
        let chain = resolve_from_chain(&c, BlockAddr::new("root", "deploy")).unwrap();
        assert_eq!(chain, vec![BlockAddr::new("root", "deploy")]);
    }

    /// `migrate` <-`!`- `load` <- `validate`, all fully "fresh" (every
    /// cached fingerprint matches what a dry run would compute) — nothing
    /// but the requested target (`validate`) should be forced, in
    /// particular *not* `migrate`: its declaring block (`load`) isn't
    /// itself running for real, so the `!` edge has nothing to propagate.
    #[test]
    fn compute_forced_reruns_does_not_force_a_sync_dep_when_its_declaring_block_is_skipped() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"migrate\"\necho migrate\n```\n\n",
            "```bash name=\"load\" deps=\"migrate!\"\necho load\n```\n\n",
            "```bash name=\"validate\" deps=\"load\"\necho validate\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "validate")).unwrap();
        let vars = HashMap::new();
        let mut cached: HashMap<BlockAddr, (String, HashMap<String, String>)> = HashMap::new();
        for addr in &chain {
            let fp = closure_fingerprint(&c, addr, &vars).unwrap();
            cached.insert(addr.clone(), (fp, HashMap::new()));
        }
        let forced = compute_forced_reruns(
            &c,
            &chain,
            |_block, _computed| vars.clone(),
            |addr| cached.get(addr).cloned(),
        )
        .unwrap();
        assert_eq!(forced, HashSet::from([BlockAddr::new("root", "validate")]));
    }

    /// Same chain, but `load` itself has no session-freshness record yet
    /// (so it must run for real) — its `!` edge now forces `migrate` too,
    /// even though `migrate`'s own cached fingerprint still matches.
    #[test]
    fn compute_forced_reruns_forces_a_sync_dep_when_its_declaring_block_runs_for_real() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"migrate\"\necho migrate\n```\n\n",
            "```bash name=\"load\" deps=\"migrate!\"\necho load\n```\n\n",
            "```bash name=\"validate\" deps=\"load\"\necho validate\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "validate")).unwrap();
        let vars = HashMap::new();
        let migrate_addr = BlockAddr::new("root", "migrate");
        let migrate_fp = closure_fingerprint(&c, &migrate_addr, &vars).unwrap();
        let mut cached: HashMap<BlockAddr, (String, HashMap<String, String>)> = HashMap::new();
        cached.insert(migrate_addr.clone(), (migrate_fp, HashMap::new()));
        // No entry for `load` at all — never run this session yet.

        let forced = compute_forced_reruns(
            &c,
            &chain,
            |_block, _computed| vars.clone(),
            |addr| cached.get(addr).cloned(),
        )
        .unwrap();
        assert_eq!(
            forced,
            HashSet::from([
                migrate_addr,
                BlockAddr::new("root", "load"),
                BlockAddr::new("root", "validate"),
            ])
        );
    }

    /// No `!` anywhere — `migrate` is plain `always`, `load` has a plain
    /// (unmarked) `deps="migrate"`. Every block's own fingerprint matches
    /// its cache, so without the forward cascade `load` would be wrongly
    /// skipped even though `migrate` just reran for real underneath it —
    /// this is the general "cascading dirtiness" case (`TODO.canvas.md`),
    /// as opposed to the two tests above, which are the narrower `!` case.
    #[test]
    fn compute_forced_reruns_cascades_forward_from_an_always_dependency_to_a_plain_consumer() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"migrate\" always\necho migrate\n```\n\n",
            "```bash name=\"load\" deps=\"migrate\"\necho load\n```\n\n",
            "```bash name=\"validate\" deps=\"load\"\necho validate\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "validate")).unwrap();
        let vars = HashMap::new();
        let mut cached: HashMap<BlockAddr, (String, HashMap<String, String>)> = HashMap::new();
        for addr in &chain {
            let fp = closure_fingerprint(&c, addr, &vars).unwrap();
            cached.insert(addr.clone(), (fp, HashMap::new()));
        }
        let forced = compute_forced_reruns(
            &c,
            &chain,
            |_block, _computed| vars.clone(),
            |addr| cached.get(addr).cloned(),
        )
        .unwrap();
        assert_eq!(
            forced,
            HashSet::from([
                BlockAddr::new("root", "migrate"),
                BlockAddr::new("root", "load"),
                BlockAddr::new("root", "validate"),
            ])
        );
    }

    /// The forward cascade only follows real edges — a sibling dependency
    /// of the same consumer that doesn't itself depend on the `always`
    /// block must stay skippable.
    #[test]
    fn compute_forced_reruns_does_not_cascade_to_an_unrelated_sibling_dependency() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"migrate\" always\necho migrate\n```\n\n",
            "```bash name=\"other\"\necho other\n```\n\n",
            "```bash name=\"validate\" deps=\"migrate,other\"\necho validate\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "validate")).unwrap();
        let vars = HashMap::new();
        let mut cached: HashMap<BlockAddr, (String, HashMap<String, String>)> = HashMap::new();
        for addr in &chain {
            let fp = closure_fingerprint(&c, addr, &vars).unwrap();
            cached.insert(addr.clone(), (fp, HashMap::new()));
        }
        let forced = compute_forced_reruns(
            &c,
            &chain,
            |_block, _computed| vars.clone(),
            |addr| cached.get(addr).cloned(),
        )
        .unwrap();
        assert_eq!(
            forced,
            HashSet::from([
                BlockAddr::new("root", "migrate"),
                BlockAddr::new("root", "validate"),
            ])
        );
    }

    /// Rechecking a computed value does not force a fresh consumer.
    #[test]
    fn compute_forced_reruns_does_not_cascade_through_an_implicit_from_edge() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"X\" from=\"provision\" -->\n\n",
            "```bash name=\"provision\" always\necho id=abc\n```\n\n",
            "```bash name=\"deploy\" env=\"$X\"\necho deploy\n```\n\n",
            "```bash name=\"validate\" deps=\"deploy\"\necho validate\n```\n",
        ));
        let chain = resolve_chain(&c, BlockAddr::new("root", "validate")).unwrap();
        let mut vars = HashMap::new();
        vars.insert("X".to_string(), "abc".to_string());
        let mut cached: HashMap<BlockAddr, (String, HashMap<String, String>)> = HashMap::new();
        for addr in &chain {
            let fp = closure_fingerprint(&c, addr, &vars).unwrap();
            cached.insert(addr.clone(), (fp, HashMap::new()));
        }
        let forced = compute_forced_reruns(
            &c,
            &chain,
            |_block, _computed| vars.clone(),
            |addr| cached.get(addr).cloned(),
        )
        .unwrap();
        assert_eq!(
            forced,
            HashSet::from([
                BlockAddr::new("root", "provision"),
                BlockAddr::new("root", "validate"),
            ])
        );
    }

    #[test]
    fn validate_ok_for_autorun_and_tty_on_the_same_block() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"shell\" tty autorun\nbash\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn validate_ok_for_an_autorun_block_with_no_tty() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"X\" default=\"1\" -->\n\n",
            "```bash name=\"build\" env=\"$X\" autorun\necho build\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn validate_catches_reset_on_a_non_form_fence() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" reset\necho build\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::ResetWithoutForm("root".to_string(), "build".to_string())
        );
    }

    #[test]
    fn validate_accepts_reset_on_a_form_fence() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"X\" default=\"1\" -->\n\n",
            "```form name=\"pick\" reset\nfield var=\"X\" keep\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn validate_catches_send_on_a_non_form_fence() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" send=\"Go\"\necho build\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::SendWithoutForm("root".to_string(), "build".to_string())
        );
    }

    #[test]
    fn validate_ok_for_a_known_render_kind() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" render=\"form\"\necho build\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn validate_catches_an_unknown_render_kind() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" render=\"chart\"\necho build\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::UnknownRenderKind(
                "root".to_string(),
                "build".to_string(),
                "chart".to_string(),
                crate::fence::RENDER_KINDS,
            )
        );
    }

    #[test]
    fn validate_catches_output_attrs_without_output_image() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"d\" cache output-attrs=\"bg=#fff\"\necho hi\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::OutputAttrsWithoutImage("root".to_string(), "d".to_string())
        );
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"d\" cache output=\"markdown\" output-attrs=\"bg=#fff\"\necho hi\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::OutputAttrsWithoutImage("root".to_string(), "d".to_string())
        );
    }

    #[test]
    fn validate_catches_invalid_output_attrs_and_accepts_valid_ones() {
        let bad = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"d\" cache output=\"image\" output-attrs=\"bg=white\"\necho hi\n```\n",
        ));
        assert_eq!(
            validate(&bad).unwrap_err(),
            DepsError::InvalidOutputAttrs(
                "root".to_string(),
                "d".to_string(),
                "bg=white".to_string()
            )
        );
        let good = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"d\" cache output=\"image\" output-attrs=\"width=50% bg=transparent\"\necho hi\n```\n",
        ));
        assert!(validate(&good).is_ok());
    }

    #[test]
    fn validate_ok_for_a_plain_form_fence() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"X\" default=\"1\" -->\n\n",
            "```form name=\"pick\" send=\"Go\"\nfield var=\"X\"\n```\n",
        ));
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn validate_catches_form_with_env() {
        let c = canvas(concat!(
            "<!-- meshfox:var name=\"X\" default=\"1\" -->\n",
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```form name=\"pick\" env=\"X\"\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::FormAttrConflict("root".to_string(), "pick".to_string(), "env")
        );
    }

    #[test]
    fn validate_catches_form_with_cache() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```form name=\"pick\" cache\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::FormAttrConflict("root".to_string(), "pick".to_string(), "cache")
        );
    }

    #[test]
    fn validate_catches_form_with_tty() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```form name=\"pick\" tty\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::FormAttrConflict("root".to_string(), "pick".to_string(), "tty")
        );
    }

    #[test]
    fn validate_catches_form_with_service() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```form name=\"pick\" service\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::FormAttrConflict("root".to_string(), "pick".to_string(), "service")
        );
    }

    #[test]
    fn validate_catches_form_with_autorun() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```form name=\"pick\" autorun\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::FormAttrConflict("root".to_string(), "pick".to_string(), "autorun")
        );
    }

    #[test]
    fn a_form_may_have_its_own_deps() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\"\necho build\n```\n\n",
            "```form name=\"pick\" deps=\"build\"\n```\n",
        ));
        assert_eq!(validate(&c), Ok(()));
    }

    #[test]
    fn validate_catches_form_with_interpreter() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```form name=\"pick\" interpreter=\"python3\"\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::FormAttrConflict("root".to_string(), "pick".to_string(), "interpreter")
        );
    }

    #[test]
    fn a_form_fence_may_be_someone_elses_deps_target() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```form name=\"pick\"\n```\n\n",
            "```bash name=\"build\" deps=\"pick\"\necho build\n```\n",
        ));
        assert_eq!(validate(&c), Ok(()));
        let chain = resolve_chain(&c, BlockAddr::new("root", "build")).unwrap();
        assert_eq!(
            chain,
            vec![
                BlockAddr::new("root", "pick"),
                BlockAddr::new("root", "build")
            ]
        );
    }

    #[test]
    fn cancel_is_only_meaningful_on_a_form() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```bash name=\"build\" cancel=\"x\"\necho build\n```\n",
        ));
        assert_eq!(
            validate(&c).unwrap_err(),
            DepsError::CancelWithoutForm("root".to_string(), "build".to_string())
        );
    }

    #[test]
    fn validate_catches_a_form_field_with_a_bad_body_line() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```form name=\"pick\"\nnot a field line\n```\n",
        ));
        assert!(matches!(validate(&c).unwrap_err(), DepsError::Form(_)));
    }
}

#[cfg(test)]
mod application_graph_tests {
    use super::*;

    fn doc(extra: &str) -> Canvas {
        Canvas::from_markdown(&format!(
            r#"# Root
<!-- meshfox:node id="root" -->
<!-- meshfox:arg name="lang" type="select" choices="en,hy" -->
<!-- meshfox:arg name="n" type="int" default="1" -->
```bash name="download"
echo download
```
<!-- meshfox:arg name="lang" type="select" choices="en,hy" -->
```bash name="extract" deps="download[n=01,lang=$lang]"
echo extract
```
{extra}
"#
        ))
        .unwrap()
    }

    fn names(chain: &[BlockAddr]) -> Vec<&str> {
        chain.iter().map(|addr| addr.block_name.as_str()).collect()
    }

    #[test]
    fn named_edges_forward_locals_and_share_canonical_applications() {
        let canvas = doc(
            r#"```bash name="merge" deps="extract[lang=en],extract[lang=hy],download[lang=en,n=1]"
echo merge
```"#,
        );
        validate(&canvas).unwrap();
        let chain = resolve_chain(&canvas, BlockAddr::new("root", "merge")).unwrap();
        assert_eq!(
            names(&chain),
            [
                "download[lang=en,n=1]",
                "extract[lang=en]",
                "download[lang=hy,n=1]",
                "extract[lang=hy]",
                "merge"
            ]
        );
        let no_deps =
            resolve_from_chain(&canvas, BlockAddr::new("root", "extract[lang=en]")).unwrap();
        assert_eq!(names(&no_deps), ["extract[lang=en]"]);
    }

    #[test]
    fn closure_fingerprint_tracks_forwarded_arguments_and_child_code() {
        let forwarded = doc("");
        let mut literal = forwarded.clone();
        literal
            .nodes
            .iter_mut()
            .find(|n| n.id == "root")
            .unwrap()
            .text = literal
            .node("root")
            .unwrap()
            .text
            .replace("lang=$lang", "lang=hy");
        let target = BlockAddr::new("root", "extract[lang=hy]");
        // Own metadata differs, but the forwarded child's code participates.
        let before = closure_fingerprint(&forwarded, &target, &HashMap::new()).unwrap();
        assert_ne!(
            before,
            closure_fingerprint(&literal, &target, &HashMap::new()).unwrap()
        );
        let node = literal.nodes.iter_mut().find(|n| n.id == "root").unwrap();
        node.text = node.text.replace("echo download", "echo changed");
        assert_ne!(
            before,
            closure_fingerprint(&literal, &target, &HashMap::new()).unwrap()
        );
        assert_ne!(
            before,
            closure_fingerprint(
                &forwarded,
                &BlockAddr::new("root", "extract[lang=en]"),
                &HashMap::new()
            )
            .unwrap()
        );
    }

    #[test]
    fn validation_checks_uninstantiated_functions_without_placeholder_values() {
        for dep in [
            "download[lang=$TYPO]",
            "download[lang=fr]",
            "download",
            "download[lang=$lang,n=no]",
            "download[lang=$lang,wrong=1]",
        ] {
            let mut canvas = doc("");
            let node = canvas.nodes.iter_mut().find(|n| n.id == "root").unwrap();
            node.text = node.text.replace("download[n=01,lang=$lang]", dep);
            assert!(validate(&canvas).is_err(), "accepted {dep}");
        }
    }

    #[test]
    fn cycle_detection_uses_canonical_applications() {
        let canvas = Canvas::from_markdown(
            r#"# Root
<!-- meshfox:node id="root" -->
<!-- meshfox:arg name="n" type="int" -->
```bash name="x" deps="y[n=$n]"
echo x
```
<!-- meshfox:arg name="n" type="int" -->
```bash name="y" deps="x[n=01]"
echo y
```
"#,
        )
        .unwrap();
        let error = resolve_chain(&canvas, BlockAddr::new("root", "x[n=1]")).unwrap_err();
        assert_eq!(
            error,
            DepsError::Cycle(vec![
                BlockAddr::new("root", "x[n=1]"),
                BlockAddr::new("root", "y[n=1]"),
                BlockAddr::new("root", "x[n=1]")
            ])
        );
        assert!(matches!(
            closure_fingerprint(&canvas, &BlockAddr::new("root", "x[n=1]"), &HashMap::new()),
            Err(DepsError::Cycle(_))
        ));
    }

    #[test]
    fn sync_and_execution_cascade_follow_the_resolved_application() {
        let canvas = doc(r#"```bash name="target" deps="extract[lang=hy]!"
echo target
```"#);
        let chain = resolve_chain(&canvas, BlockAddr::new("root", "target")).unwrap();
        let cached: HashMap<_, _> = chain
            .iter()
            .map(|addr| {
                (
                    addr.clone(),
                    closure_fingerprint(&canvas, addr, &HashMap::new()).unwrap(),
                )
            })
            .collect();
        let cache = |addr: &BlockAddr| cached.get(addr).map(|fp| (fp.clone(), HashMap::new()));
        let forced = compute_forced_reruns(&canvas, &chain, |_, _| HashMap::new(), cache).unwrap();
        assert!(forced.contains(&BlockAddr::new("root", "extract[lang=hy]")));
        assert!(!forced.contains(&BlockAddr::new("root", "download[lang=hy,n=1]")));
        let executed = HashSet::from([BlockAddr::new("root", "download[lang=hy,n=1]")]);
        let forced =
            compute_forced_reruns_after(&canvas, &chain, |_, _| HashMap::new(), cache, &executed)
                .unwrap();
        assert!(forced.contains(&BlockAddr::new("root", "extract[lang=hy]")));
    }

    const SPREAD: &str = r#"<!-- meshfox:var name="PAGES" type="list" of="int" -->
```bash name="pick"
echo pick
```
<!-- meshfox:arg name="page" type="int" -->
<!-- meshfox:arg name="side" type="select" choices="l,r" default="l" -->
```bash name="cut" deps="pick"
echo cut
```
```bash name="merge" deps='cut[page=*$PAGES]'
echo merge
```"#;

    fn with_pages(extra: &str, pages: Option<&str>) -> Canvas {
        let mut canvas = doc(&format!("{SPREAD}\n{extra}"));
        if let Some(pages) = pages {
            canvas.artifact_values.insert("PAGES".into(), pages.into());
        }
        canvas
    }

    #[test]
    fn a_spread_edge_fans_out_one_application_per_element() {
        let canvas = with_pages("", Some(r#"["3","1","2","1"]"#));
        validate(&canvas).unwrap();
        let chain = resolve_chain(&canvas, BlockAddr::new("root", "merge")).unwrap();
        // Elements keep their order, repeats collapse into one application,
        // and the shared dependency runs once.
        assert_eq!(
            names(&chain),
            [
                "pick",
                "cut[page=3,side=l]",
                "cut[page=1,side=l]",
                "cut[page=2,side=l]",
                "merge"
            ]
        );
    }

    #[test]
    fn validate_accepts_a_spread_over_a_list_with_no_known_value() {
        // `meshfox validate` has no resolved values: it must neither fail nor
        // invent elements.
        let canvas = with_pages("", None);
        validate(&canvas).unwrap();
    }

    #[test]
    fn an_empty_list_removes_the_edge() {
        let canvas = with_pages("", Some("[]"));
        let chain = resolve_chain(&canvas, BlockAddr::new("root", "merge")).unwrap();
        assert_eq!(names(&chain), ["merge"]);
    }

    #[test]
    fn several_spreads_make_a_cartesian_product() {
        let canvas = with_pages(
            r#"<!-- meshfox:var name="SIDES" type="list" -->
```bash name="both" deps='cut[page=*$PAGES,side=*$SIDES]'
echo both
```"#,
            Some(r#"["1","2"]"#),
        );
        let mut canvas = canvas;
        canvas
            .artifact_values
            .insert("SIDES".into(), r#"["l","r"]"#.into());
        let chain = resolve_chain(&canvas, BlockAddr::new("root", "both")).unwrap();
        assert_eq!(
            names(&chain),
            [
                "pick",
                "cut[page=1,side=l]",
                "cut[page=1,side=r]",
                "cut[page=2,side=l]",
                "cut[page=2,side=r]",
                "both"
            ]
        );
    }

    #[test]
    fn a_computed_list_keeps_the_edge_pending_until_observed() {
        let mut canvas = doc(&format!(
            r#"<!-- meshfox:var name="PAGES" type="list" from="listing" -->
```bash name="listing"
echo 'PAGES[]=1' >> "$MESHFOX_VARS_OUT"
```
<!-- meshfox:arg name="page" type="int" -->
```bash name="cut"
echo cut
```
```bash name="merge" deps='cut[page=*$PAGES]'
echo merge
```{}"#,
            ""
        ));
        validate(&canvas).unwrap();
        let merge = BlockAddr::new("root", "merge");
        assert_eq!(
            names(&resolve_chain(&canvas, merge.clone()).unwrap()),
            ["listing", "merge"]
        );
        canvas
            .artifact_values
            .insert("PAGES".into(), r#"["1","2"]"#.into());
        assert_eq!(
            names(&resolve_chain(&canvas, merge).unwrap()),
            ["listing", "cut[page=1]", "cut[page=2]", "merge"]
        );
    }

    #[test]
    fn spreading_something_that_is_not_a_list_is_an_error() {
        let canvas = doc(r#"<!-- meshfox:var name="ONE" -->
<!-- meshfox:arg name="n2" type="int" -->
```bash name="t" deps='download[n=*$ONE]'
echo t
```"#);
        let err = validate(&canvas).unwrap_err().to_string();
        assert!(err.contains("spreads a list"), "{err}");
    }

    #[test]
    fn binding_a_list_without_a_star_is_an_error_that_says_what_to_write() {
        let canvas = doc(r#"<!-- meshfox:var name="PAGES" type="list" -->
```bash name="t" deps='download[n=$PAGES]'
echo t
```"#);
        let err = validate(&canvas).unwrap_err().to_string();
        assert!(err.contains("n=*$PAGES"), "{err}");
    }

    #[test]
    fn a_spread_needs_a_declared_list_and_matching_item_types() {
        let undeclared = doc("```bash name=\"t\" deps='download[n=*$NOPE]'\necho t\n```");
        assert!(validate(&undeclared)
            .unwrap_err()
            .to_string()
            .contains("unknown list"));
        let mismatch = doc(r#"<!-- meshfox:var name="WORDS" type="list" of="bool" -->
```bash name="t" deps='download[n=*$WORDS]'
echo t
```"#);
        let err = validate(&mismatch).unwrap_err().to_string();
        assert!(err.contains("bool"), "{err}");
    }

    #[test]
    fn computed_bindings_observe_the_source_before_expanding_the_edge() {
        let mut canvas = doc(r#"<!-- meshfox:var name="LANG" from="observe" -->
```bash name="observe"
echo LANG=hy > "$MESHFOX_VARS_OUT"
```
```bash name="target" deps="extract[lang=$LANG]"
echo target
```"#);
        validate(&canvas).unwrap();
        let target = BlockAddr::new("root", "target");
        assert_eq!(
            names(&resolve_chain(&canvas, target.clone()).unwrap()),
            ["observe", "target"]
        );
        let needed = crate::run_chain_var_names(&canvas, &target).unwrap();
        assert!(needed.contains("LANG"));
        canvas.artifact_values.insert("LANG".into(), "hy".into());
        assert_eq!(
            names(&resolve_chain(&canvas, target.clone()).unwrap()),
            [
                "observe",
                "download[lang=hy,n=1]",
                "extract[lang=hy]",
                "target"
            ]
        );
        // Fingerprinting accepts the actual observed values even with an unseeded canvas.
        canvas.artifact_values.clear();
        let hy = closure_fingerprint(
            &canvas,
            &target,
            &HashMap::from([("LANG".into(), "hy".into())]),
        )
        .unwrap();
        let en = closure_fingerprint(
            &canvas,
            &target,
            &HashMap::from([("LANG".into(), "en".into())]),
        )
        .unwrap();
        assert_ne!(hy, en);
    }

    #[test]
    fn expansion_limits_return_errors_instead_of_overflowing_the_stack() {
        let mut md = String::from("# Root\n<!-- meshfox:node id=\"root\" -->\n");
        for n in 0..=MAX_APPLICATION_DEPTH {
            let dep = if n < MAX_APPLICATION_DEPTH {
                format!(" deps=\"n{}/x\"", n + 1)
            } else {
                String::new()
            };
            md.push_str(&format!("## Node {n}\n<!-- meshfox:node id=\"n{n}\" -->\n```bash name=\"x\"{dep}\necho x\n```\n"));
        }
        let canvas = Canvas::from_markdown(&md).unwrap();
        let target = BlockAddr::new("n0", "x");
        assert!(matches!(
            resolve_chain(&canvas, target.clone()),
            Err(DepsError::ExpansionLimit(_))
        ));
        assert!(matches!(
            closure_fingerprint(&canvas, &target, &HashMap::new()),
            Err(DepsError::ExpansionLimit(_))
        ));
        assert!(matches!(
            check_expansion(0, MAX_APPLICATIONS),
            Err(DepsError::ExpansionLimit(_))
        ));
    }
}
