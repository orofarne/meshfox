//! Document-scoped configuration variables (`<!-- meshfox:var ... -->`) —
//! the `INSTALL_PATH`-style values a canvas wants from whoever runs it,
//! asked for once and then remembered. See SPEC.md's "Variables" section
//! for the full writeup; `crate::varcache` is where an answer actually gets
//! persisted between runs.
//!
//! Declaration and resolution are deliberately split: this module only
//! ever reads (never prompts) — `meshfox configure`/`run`'s interactive
//! terminal prompt, and the server's HTTP form round-trip, are both callers
//! layered on top, not something this module knows about.

use crate::attrs::parse_var_comment;
use crate::canvas::Canvas;
use std::collections::{HashMap, HashSet};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarType {
    String,
    Int,
    Bool,
    Select,
    /// A directory the canvas may read files from (SPEC.md, "Directory
    /// variables"): the value, once supplied or confirmed by the user (or
    /// created by the worker, `@tmp`), becomes a trusted root.
    Dir,
    /// A single file path (SPEC.md, "File variables"): the value, once
    /// supplied or confirmed, becomes a trusted root consisting of exactly
    /// that file (never its directory) for `file` nodes.
    File,
    /// A calendar day, `YYYY-MM-DD` (SPEC.md, "Date and datetime variables").
    Date,
    /// An instant, RFC3339 with an offset (`2026-10-25T14:30:00+03:00`).
    DateTime,
    /// An ordered list of strings (SPEC.md, "List variables"). Stored as a
    /// JSON array; how it reads in a block's environment is chosen by the
    /// consumer (`env="NAME|format"`), never by the variable. `of=` types the
    /// items.
    List,
}

/// `mode=` of a `type="file"` variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMode {
    /// The file must already exist (an input).
    Open,
    /// The file is going to be produced (an output): only its parent
    /// directory has to exist.
    Save,
}

impl FileMode {
    fn parse(s: &str) -> Option<FileMode> {
        match s {
            "open" => Some(FileMode::Open),
            "save" => Some(FileMode::Save),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            FileMode::Open => "open",
            FileMode::Save => "save",
        }
    }
}

impl VarType {
    pub fn parse(s: &str) -> Option<VarType> {
        match s {
            "string" => Some(VarType::String),
            "int" => Some(VarType::Int),
            "bool" => Some(VarType::Bool),
            "select" => Some(VarType::Select),
            "dir" => Some(VarType::Dir),
            "file" => Some(VarType::File),
            "date" => Some(VarType::Date),
            "datetime" => Some(VarType::DateTime),
            "list" => Some(VarType::List),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            VarType::String => "string",
            VarType::Int => "int",
            VarType::Bool => "bool",
            VarType::Select => "select",
            VarType::Dir => "dir",
            VarType::File => "file",
            VarType::Date => "date",
            VarType::DateTime => "datetime",
            VarType::List => "list",
        }
    }
}

/// One `meshfox:var` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct VarDecl {
    pub name: String,
    pub var_type: VarType,
    /// Question text shown when prompting — defaults to `name` itself.
    pub prompt: String,
    pub default: Option<String>,
    /// Only non-empty for `Select`; `declared_vars`/`scan_var_decls` reject
    /// a `select` with none.
    pub choices: Vec<String>,
    /// Never *automatically* persisted to the on-disk cache the way a
    /// plain declaration's answer is — normally only `--set`/the process
    /// environment can supply one without an interactive prompt. A caller
    /// can still explicitly opt a specific answer into being cached anyway
    /// (in plaintext — no encryption yet), e.g. the web UI's "save
    /// (plaintext)" checkbox (`RunRequest::save_secrets`/`TtyRunQuery::
    /// save_secrets` in `meshfox-server`); once that's happened, `resolve`
    /// *does* read it back from the cache like any other declaration —
    /// otherwise persisting it in the first place would be pointless. See
    /// `crate::varcache`.
    pub secret: bool,
    /// Forces an interactive confirmation the first time this variable is
    /// needed, even when `default` would otherwise resolve it silently —
    /// `resolve`/`resolve_block_env` skip the `default` fallback for a
    /// `required` declaration, so it lands in `missing` (with `default`
    /// still attached, for the caller to offer as the prompt's pre-filled
    /// suggestion) until an override/the environment/the cache actually
    /// supplies a value. Once answered, the non-secret answer is cached
    /// same as any other, so later runs resolve it from there without
    /// asking again — this only affects the *first* confirmation, not
    /// every run.
    pub required: bool,
    /// `from="node-id/block-name"` — makes this a *computed* variable:
    /// instead of being prompted/defaulted/cached, its value comes from
    /// running the named block and reading back what it wrote to its own
    /// `crate::varout::VARS_OUT_ENV` file (see `crate::varout`). Mutually
    /// exclusive with `default`/`required`/`secret` (`build_var_decl`
    /// rejects combining them) — none of those mean anything for a value
    /// that's never cached, defaulted, or prompted for. A bare
    /// `from="block-name"` (no `node-id/`) means a block in the root
    /// node — `declared_vars` normalizes it to the root's own id, so by
    /// the time a `VarDecl` reaches any other code, `from`'s `node_id` is
    /// always `Some`.
    pub from: Option<crate::fence::BlockRef>,
    /// The value lives for one run only: nothing is remembered and nothing
    /// is configured for it, so only the run itself (`--var`, a prompt, a
    /// form step), shared config and `default` can supply it. This is about
    /// lifetime, not confidentiality (see `secret`). Spelled `ephemeral`;
    /// `session` is the deprecated former name. Mutually exclusive with
    /// `from=` (a computed value is already never stored).
    pub ephemeral: bool,
    /// Declared outside the root node (set by `declared_vars`, never by the
    /// comment itself): visible to that node's subtree only, not offered by
    /// `configure`, and its remembered answer is forgotten by
    /// `meshfox session reset`.
    pub scoped: bool,
    /// `nullable`: the variable may hold "no value", written `@null` in every
    /// textual channel (see [`crate::nullable`]) and delivered to a block as
    /// an unset environment variable.
    pub nullable: bool,
    /// `default_var="OTHER_NAME"` -- this declaration's own `default`
    /// comes from another declared variable's resolved value instead of a
    /// literal string. Mutually exclusive with a literal `default=` and
    /// with `from=`. See `resolve`'s doc comment for how substitution
    /// works.
    pub default_var: Option<String>,
    /// `choices_var="OTHER_NAME"` -- same idea as `default_var`, but for
    /// `choices` (the referenced variable's resolved value is split the
    /// same comma-separated way a literal `choices=` already is).
    /// Mutually exclusive with a literal `choices=` and with `from=`;
    /// requires `type="select"`, same as a literal `choices=` does.
    pub choices_var: Option<String>,
    /// `suggest="a,b,c"` -- completion candidates for a `type="string"`
    /// variable. Unlike `choices` they are only offered: any text is still
    /// a valid answer, so nothing validates a value against them.
    pub suggest: Vec<String>,
    /// `suggest_var="OTHER_NAME"` -- `suggest` taken from another declared
    /// variable's resolved value (split like `choices_var`). Display-only,
    /// so unlike `choices_var` an unresolved source never defers this
    /// variable: it just has no suggestions yet. Mutually exclusive with a
    /// literal `suggest=`, with `from=` and with `content=`; requires
    /// `type="string"`.
    pub suggest_var: Option<String>,
    /// The `|format` pipes of `default_var=`/`choices_var=`/`suggest_var=`
    /// (`choices_var="BRANCHES|lines"`); the attributes above hold only the
    /// variable name. See [`crate::cast`].
    pub casts: crate::cast::RefCasts,
    /// `mode="open"|"save"` — only `Some` for `type="file"` (`open` when
    /// the attribute is omitted).
    pub file_mode: Option<FileMode>,
    /// `ext="mp4,mkv"` — a hint for a file picker's filter (lowercase, no
    /// leading dot). Never validated against a value. Only meaningful for
    /// `type="file"`.
    pub ext: Vec<String>,
    /// `of="int"` — the item type of a `type="list"` variable (`None` means
    /// plain strings). Only `Some` for a list.
    pub of: Option<VarType>,
    /// `content="node-id/block-name"` -- the value is the text of that
    /// fence (see [`VarContent`]). Never prompted for, defaulted, cached or
    /// supplied from outside, and the block is never run.
    pub content: Option<VarContent>,
}

/// The `content=` source of a variable: which fence, and its text as of the
/// canvas the declaration was read from (`declared_vars` fills it in, so an
/// edit to the fence is a new value on the next read).
#[derive(Debug, Clone, PartialEq)]
pub struct VarContent {
    /// Always fully qualified (`node_id` is `Some`) once it leaves `declared_vars`.
    pub block: crate::fence::BlockRef,
    /// `None` when no fence of that name exists in the node.
    pub text: Option<String>,
}

#[derive(Debug, Error, PartialEq)]
pub enum VarsError {
    #[error("node {0:?} block {1:?}: {2}")]
    EnvNameTemplate(String, String, String),
    #[error("a meshfox:var comment is missing its required name= attribute")]
    MissingName,
    #[error("meshfox:var {0:?} has unknown type={1:?} (expected string, int, bool, select, dir, file, date, datetime, or list)")]
    UnknownType(String, String),
    #[error("meshfox:var {0:?} has mode= or ext= but type={1:?} (expected file)")]
    FileAttrRequiresFile(String, String),
    #[error("meshfox:var {0:?} has unknown mode={1:?} (expected open or save)")]
    UnknownFileMode(String, String),
    #[error("meshfox:var {0:?} has of= but type={1:?} (expected list)")]
    OfRequiresList(String, String),
    #[error("meshfox:var {0:?} has unknown of={1:?} (expected string, int, bool, dir, file, date, or datetime)")]
    UnknownListItemType(String, String),
    #[error("meshfox:var {0:?} has default=@null but isn't nullable")]
    NullDefaultNotNullable(String),
    #[error("meshfox:var {0:?}: {1}={2:?} may be null, so {0:?} must be nullable too")]
    NullableRefIntoNonNullable(String, &'static str, String),
    #[error("node {0:?} block {1:?} uses nullable variable {2:?} via {3}=, where there is nothing to substitute for no value")]
    NullableSubstitution(String, String, String, &'static str),
    #[error("meshfox:var {0:?}: a list can't be secret")]
    ListSecret(String),
    #[error("node {0:?} block {1:?}: unknown env format |{2} (expected one of {})", crate::listvars::ListFormat::NAMES.join(", "))]
    UnknownEnvFormat(String, String, String),
    #[error("node {0:?} block {1:?}: env=\"{2}|{3}\" — a format only applies to a `list` variable, and {2:?} is {4}")]
    EnvFormatOnNonList(String, String, String, String, String),
    #[error("meshfox:var {0:?} has type=select but no choices= attribute")]
    SelectMissingChoices(String),
    #[error("duplicate meshfox:var name {0:?}")]
    DuplicateName(String),
    #[error("node {0:?} block {1:?} references undeclared variable {2:?} via {3}=")]
    UndeclaredEnvVar(String, String, String, &'static str),
    #[error("node {0:?} block {1:?} references variable {2:?} via {4}=, but it's declared in node {3:?} — a node-scoped meshfox:var (see declared_vars) is only visible to its own subtree")]
    VarOutOfScope(String, String, String, String, &'static str),
    #[error("node {0:?} target references variable {1:?}, but it's declared in node {2:?} — a node-scoped meshfox:var is only visible to its own subtree")]
    TargetVarOutOfScope(String, String, String),
    #[error("meshfox:var {0:?} has an empty from= target")]
    EmptyFrom(String),
    #[error("meshfox:var {0:?} has a `?` condition in from=, which only deps= supports")]
    FromCondition(String),
    #[error(
        "meshfox:var {0:?} combines from= with {1}=, which isn't allowed for a computed variable"
    )]
    FromConflict(String, &'static str),
    #[error("meshfox:var {0:?} has an empty content= target")]
    EmptyContent(String),
    #[error("meshfox:var {0:?} has a `?` condition in content=, which only deps= supports")]
    ContentCondition(String),
    #[error("meshfox:var {0:?} combines content= with {1}=, which isn't allowed for a variable whose value is a block's text")]
    ContentConflict(String, &'static str),
    #[error("node {0:?} form {1:?} has a `field var=\"{2}\"`, but {2:?} is content=-bound — a form field can't target it, its value is always the block's own text")]
    FormFieldTargetsContentVar(String, String, String),
    #[error("meshfox:var {0:?} has content=\"{1}/{2}\", but node {1:?} has no fence named {2:?}")]
    ContentBlockNotFound(String, String, String),
    #[error("meshfox:var {0:?} combines default= with default_var=, only one may be given")]
    DefaultConflict(String),
    #[error("meshfox:var {0:?} combines choices= with choices_var=, only one may be given")]
    ChoicesConflict(String),
    #[error("meshfox:var {0:?} has choices_var= but type={1:?} (expected select)")]
    ChoicesVarRequiresSelect(String, String),
    #[error("meshfox:var {0:?} combines suggest= with suggest_var=, only one may be given")]
    SuggestConflict(String),
    #[error("meshfox:var {0:?} has suggest= or suggest_var= but type={1:?} (expected string)")]
    SuggestRequiresString(String, String),
    #[error("meshfox:var {0:?} references undeclared variable {1:?} via {2}=")]
    UndeclaredVarRef(String, String, &'static str),
    #[error("meshfox:var {0:?}: unknown format |{2} in {1}= (expected one of {})", crate::listvars::ListFormat::NAMES.join(", "))]
    UnknownRefFormat(String, &'static str, String),
    #[error("meshfox:var {0:?}: |{2} on {1}= does nothing: {3}")]
    RefPipeMeaningless(String, &'static str, String, &'static str),
    #[error("cycle in default_var=/choices_var=/suggest_var= references: {}", .0.join(" -> "))]
    VarRefCycle(Vec<String>),
    #[error("node {0:?} form {1:?} has a `field var=\"{2}\"`, but {2:?} is from=-computed — a form field can't target a computed variable, that would let a submitted value impersonate one its source block never produced")]
    FormFieldTargetsComputedVar(String, String, String),
}

/// Splits a comma-separated `choices=`-style string into trimmed,
/// non-empty tokens -- shared by `build_var_decl` (a literal `choices=`)
/// and `resolve` (a `choices_var=`-referenced variable's resolved value),
/// so both end up with lists shaped the same way.
pub fn split_choices(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// The declared type of the variable `name` (a plain string when it is not
/// declared) -- what a cast needs to know about the *source* of a reference.
pub fn source_type(decls: &[VarDecl], name: &str) -> VarType {
    decls
        .iter()
        .find(|d| d.name == name)
        .map_or(VarType::String, |d| d.var_type)
}

/// Substitutes the values of `default_var=`/`choices_var=`/`suggest_var=`
/// into an already-built declaration, casting from each source's declared
/// type (see [`crate::cast`]). A source with no value leaves the field as is.
pub fn substitute_refs(decl: &mut VarDecl, values: &HashMap<String, String>, decls: &[VarDecl]) {
    if let Some(v) = decl.default_var.as_ref().and_then(|n| values.get(n)) {
        let source = decl.default_var.as_deref().unwrap_or_default();
        decl.default = Some(crate::cast::to_target(
            v,
            source_type(decls, source),
            decl.var_type,
            decl.casts.default,
        ));
    }
    if let Some(v) = decl.choices_var.as_ref().and_then(|n| values.get(n)) {
        let source = decl.choices_var.as_deref().unwrap_or_default();
        decl.choices = crate::cast::to_list(v, source_type(decls, source), decl.casts.choices);
        // A null source offers no choices at all -- not "still waiting".
        if crate::nullable::is_null(v) {
            decl.choices_var = None;
        }
    }
    if let Some(v) = decl.suggest_var.as_ref().and_then(|n| values.get(n)) {
        let source = decl.suggest_var.as_deref().unwrap_or_default();
        decl.suggest = crate::cast::to_list(v, source_type(decls, source), decl.casts.suggest);
    }
}

/// A `select` that is still waiting for its choices: they come from the
/// `choices_var=` variable `var`, which has no value. `reason` says why when
/// something tried to compute it and failed (or was not allowed to run).
/// The one shape every status payload (variables, form fields, block
/// arguments) uses, so every front end explains an empty list the same way.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChoicesPending {
    pub var: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Indices into `choices` of the entries that contain `query`, ignoring
/// case — the one filter every front end's `select` picker uses (the TUI
/// picker, the CLI prompt, the web combobox repeat the same rule), so typing
/// the same text narrows the same list everywhere. An empty `query` keeps
/// every entry; the order is the declared one.
pub fn filter_choices(choices: &[String], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    choices
        .iter()
        .enumerate()
        .filter(|(_, c)| c.to_lowercase().contains(&query))
        .map(|(i, _)| i)
        .collect()
}

/// The variable a `select` is still waiting on for its choices: set when the
/// declaration takes them from `choices_var=` but the list is empty (the
/// source variable was not computed). `None` for a `select` with choices, and
/// for any other kind of variable.
pub fn pending_choices_source(decl: &VarDecl) -> Option<&str> {
    (decl.var_type == VarType::Select && decl.choices.is_empty())
        .then_some(decl.choices_var.as_deref())
        .flatten()
}

/// Every attribute name `build_var_decl` actually reads off a
/// `meshfox:var` comment — the vocabulary `unknown_var_attr` (below,
/// `meshfox validate`-only, see `attrs::UnknownAttrError`'s own doc
/// comment) diffs a declaration's own attribute keys against.
const VAR_ATTRS: &[&str] = &[
    "name",
    "type",
    "choices",
    "choices_var",
    "suggest",
    "suggest_var",
    "secret",
    "required",
    "ephemeral",
    "session",
    "nullable",
    "prompt",
    "default",
    "default_var",
    "from",
    "content",
    "mode",
    "ext",
    "of",
];

pub(crate) fn build_var_decl(attrs: HashMap<String, String>) -> Result<VarDecl, VarsError> {
    let name = attrs.get("name").cloned().ok_or(VarsError::MissingName)?;
    let var_type = match attrs.get("type") {
        None => VarType::String,
        Some(t) => {
            VarType::parse(t).ok_or_else(|| VarsError::UnknownType(name.clone(), t.clone()))?
        }
    };
    let choices: Vec<String> = attrs
        .get("choices")
        .map(|v| split_choices(v))
        .unwrap_or_default();
    let mut casts = crate::cast::RefCasts::default();
    let mut ref_attr = |key: &'static str| -> Result<Option<String>, VarsError> {
        let Some(raw) = attrs.get(key) else {
            return Ok(None);
        };
        let (target, format) = crate::cast::split_ref(raw)
            .map_err(|bad| VarsError::UnknownRefFormat(name.clone(), key, bad))?;
        match key {
            "default_var" => casts.default = format,
            "choices_var" => casts.choices = format,
            _ => casts.suggest = format,
        }
        Ok(Some(target))
    };
    let choices_var = ref_attr("choices_var")?;
    let suggest_var = ref_attr("suggest_var")?;
    let default_var = ref_attr("default_var")?;
    if !choices.is_empty() && choices_var.is_some() {
        return Err(VarsError::ChoicesConflict(name));
    }
    if choices_var.is_some() && var_type != VarType::Select {
        return Err(VarsError::ChoicesVarRequiresSelect(
            name,
            var_type.as_str().to_string(),
        ));
    }
    let suggest: Vec<String> = attrs
        .get("suggest")
        .map(|v| split_choices(v))
        .unwrap_or_default();
    if !suggest.is_empty() && suggest_var.is_some() {
        return Err(VarsError::SuggestConflict(name));
    }
    if (attrs.contains_key("suggest") || suggest_var.is_some()) && var_type != VarType::String {
        return Err(VarsError::SuggestRequiresString(
            name,
            var_type.as_str().to_string(),
        ));
    }
    // A select needs *some* way to know its own choices -- either
    // literal, or deferred to whatever `choices_var` resolves to.
    if var_type == VarType::Select && choices.is_empty() && choices_var.is_none() {
        return Err(VarsError::SelectMissingChoices(name));
    }
    let file_mode = match attrs.get("mode") {
        None => None,
        Some(m) => Some(
            FileMode::parse(m)
                .ok_or_else(|| VarsError::UnknownFileMode(name.clone(), m.clone()))?,
        ),
    };
    let ext: Vec<String> = attrs
        .get("ext")
        .map(|v| {
            split_choices(v)
                .into_iter()
                .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
                .filter(|e| !e.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if var_type != VarType::File && (file_mode.is_some() || attrs.contains_key("ext")) {
        return Err(VarsError::FileAttrRequiresFile(
            name,
            var_type.as_str().to_string(),
        ));
    }
    let file_mode = (var_type == VarType::File).then(|| file_mode.unwrap_or(FileMode::Open));
    let of = match attrs.get("of") {
        None => None,
        Some(_) if var_type != VarType::List => {
            return Err(VarsError::OfRequiresList(
                name,
                var_type.as_str().to_string(),
            ))
        }
        Some(t) => match VarType::parse(t) {
            Some(item) if !matches!(item, VarType::List | VarType::Select) => Some(item),
            _ => return Err(VarsError::UnknownListItemType(name, t.clone())),
        },
    };
    let secret = attrs.get("secret").map(|v| v != "false").unwrap_or(false);
    if secret && var_type == VarType::List {
        return Err(VarsError::ListSecret(name));
    }
    let required = attrs.get("required").map(|v| v != "false").unwrap_or(false);
    let flag = |key: &str| attrs.get(key).map(|v| v != "false").unwrap_or(false);
    let ephemeral = flag("ephemeral") || flag("session");
    let nullable = attrs.get("nullable").map(|v| v != "false").unwrap_or(false);
    let prompt = attrs.get("prompt").cloned().unwrap_or_else(|| name.clone());
    let default = attrs.get("default").cloned();
    if !nullable && default.as_deref().is_some_and(crate::nullable::is_null) {
        return Err(VarsError::NullDefaultNotNullable(name));
    }
    if default.is_some() && default_var.is_some() {
        return Err(VarsError::DefaultConflict(name));
    }
    let from = match attrs.get("from") {
        None => None,
        Some(s) if s.trim().is_empty() => return Err(VarsError::EmptyFrom(name)),
        Some(s) => {
            let from = crate::fence::parse_block_ref(s.trim());
            if from.condition.is_some() {
                return Err(VarsError::FromCondition(name));
            }
            Some(from)
        }
    };
    if from.is_some() {
        if default.is_some() {
            return Err(VarsError::FromConflict(name, "default"));
        }
        if required {
            return Err(VarsError::FromConflict(name, "required"));
        }
        if secret {
            return Err(VarsError::FromConflict(name, "secret"));
        }
        if ephemeral {
            return Err(VarsError::FromConflict(name, "ephemeral"));
        }
        if default_var.is_some() {
            return Err(VarsError::FromConflict(name, "default_var"));
        }
        if choices_var.is_some() {
            return Err(VarsError::FromConflict(name, "choices_var"));
        }
        if !suggest.is_empty() {
            return Err(VarsError::FromConflict(name, "suggest"));
        }
        if suggest_var.is_some() {
            return Err(VarsError::FromConflict(name, "suggest_var"));
        }
    }
    let content = match attrs.get("content") {
        None => None,
        Some(s) if s.trim().is_empty() => return Err(VarsError::EmptyContent(name)),
        Some(s) => {
            let block = crate::fence::parse_block_ref(s.trim());
            if block.condition.is_some() {
                return Err(VarsError::ContentCondition(name));
            }
            Some(VarContent { block, text: None })
        }
    };
    if content.is_some() {
        let conflict = [
            (from.is_some(), "from"),
            (default.is_some(), "default"),
            (default_var.is_some(), "default_var"),
            (required, "required"),
            (secret, "secret"),
            (ephemeral, "ephemeral"),
            (nullable, "nullable"),
            (choices_var.is_some(), "choices_var"),
            (!choices.is_empty(), "choices"),
            (!suggest.is_empty(), "suggest"),
            (suggest_var.is_some(), "suggest_var"),
            (var_type != VarType::String, "type"),
        ]
        .into_iter()
        .find_map(|(set, what)| set.then_some(what));
        if let Some(what) = conflict {
            return Err(VarsError::ContentConflict(name, what));
        }
    }
    Ok(VarDecl {
        content,
        of,
        name,
        var_type,
        prompt,
        default,
        choices,
        secret,
        required,
        from,
        ephemeral,
        scoped: false,
        nullable,
        default_var,
        choices_var,
        suggest,
        suggest_var,
        casts,
        file_mode,
        ext,
    })
}

/// Whether `value` is an acceptable *fresh* answer for `decl`'s own
/// `type` — `string` accepts anything; `int` must parse as a (signed)
/// integer; `bool` must be exactly `"true"` or `"false"`, the canonical
/// form every control that actually constrains a `bool` field already
/// produces (the TUI's left/right toggle, the web `VarsForm`'s checkbox,
/// the CLI prompt's own y/n handling); `select` must be exactly one of
/// `choices`.
///
/// Called at every point a value enters: a new answer (an interactive
/// prompt, `--set`, a submitted form/API request) before it is saved —
/// catching a bypass of a UI's own control (a `select` answered via a raw
/// `--set REGION=mars` or a direct API call, say) — and, in `resolve`, on
/// every supplied value (override, process environment, cache, shared
/// config), so a value that predates a stricter declaration fails loudly
/// (`ResolvedVars::invalid`) instead of reaching a block. A `from=` value is
/// checked when its source block's output is read back.
/// A `dir` value is `@tmp`, `@tmp/...`, `~`/`~/...`, or an absolute or
/// canvas-relative path. `@tmp/..` is rejected outright; an existing
/// non-directory is rejected, a missing path is fine (a block may create it).
fn validate_dir_value(name: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!(
            "{name:?} expects a directory path, got an empty value"
        ));
    }
    if let Some(rest) = value.strip_prefix("@tmp") {
        if rest.is_empty() || rest.starts_with('/') {
            if rest.split('/').any(|c| c == "..") {
                return Err(format!("{name:?}: {value:?} escapes @tmp"));
            }
            return Ok(());
        }
    }
    let p = std::path::Path::new(value);
    if p.exists() && !p.is_dir() {
        return Err(format!("{name:?}: {value:?} exists and is not a directory"));
    }
    Ok(())
}

/// A `file` value is `@tmp/...`, `~/...`, or an absolute or canvas-relative
/// path. `@tmp` itself, a trailing `/` and `@tmp/..` are rejected. Anything
/// that can be checked without the canvas path (an absolute or `~` path)
/// is: an existing directory is always rejected (a file value must never
/// become a directory root, see `dirvars::FileAccess`), and `mode="open"`
/// additionally requires the file to exist. A relative path or `@tmp`
/// reference is accepted as written — the picker always answers with an
/// absolute path.
fn validate_file_value(decl: &VarDecl, value: &str) -> Result<(), String> {
    let name = &decl.name;
    if value.is_empty() {
        return Err(format!("{name:?} expects a file path, got an empty value"));
    }
    if value.ends_with('/') {
        return Err(format!("{name:?}: {value:?} names a directory, not a file"));
    }
    if let Some(rest) = value.strip_prefix("@tmp") {
        if rest.is_empty() || rest.starts_with('/') {
            if rest.is_empty() {
                return Err(format!("{name:?}: @tmp is a directory, not a file"));
            }
            if rest.split('/').any(|c| c == "..") {
                return Err(format!("{name:?}: {value:?} escapes @tmp"));
            }
            return Ok(());
        }
    }
    let expanded = if value == "~" || value.starts_with("~/") {
        match std::env::var_os("HOME") {
            Some(h) => {
                std::path::Path::new(&h).join(value.trim_start_matches('~').trim_start_matches('/'))
            }
            None => return Ok(()),
        }
    } else {
        std::path::PathBuf::from(value)
    };
    if !expanded.is_absolute() {
        return Ok(());
    }
    if expanded.is_dir() {
        return Err(format!("{name:?}: {value:?} is a directory, not a file"));
    }
    if decl.file_mode != Some(FileMode::Save) && !expanded.is_file() {
        return Err(format!("{name:?}: {value:?} does not exist"));
    }
    Ok(())
}

/// A list value is a JSON array; every element must satisfy the item type
/// (`of=`), and be one of `choices=` when the list declares any.
fn validate_list_value(decl: &VarDecl, value: &str) -> Result<(), String> {
    let items = crate::listvars::parse_list(value)
        .map_err(|e| format!("{:?} {e}, got {value:?}", decl.name))?;
    let item_decl = VarDecl {
        content: None,
        var_type: decl.of.unwrap_or(VarType::String),
        of: None,
        nullable: false,
        choices: Vec::new(),
        choices_var: None,
        suggest: Vec::new(),
        suggest_var: None,
        casts: Default::default(),
        default: None,
        default_var: None,
        ..decl.clone()
    };
    for item in &items {
        if crate::nullable::is_null(item) {
            return Err(format!("{:?}: a list element can't be @null", decl.name));
        }
        if !decl.choices.is_empty() && !decl.choices.contains(item) {
            return Err(format!(
                "{:?}: {item:?} is not one of {}",
                decl.name,
                decl.choices.join(", ")
            ));
        }
        // Elements are literal strings, not the nullable encoding.
        validate_literal(&item_decl, item)?;
    }
    Ok(())
}

pub fn validate_value(decl: &VarDecl, value: &str) -> Result<(), String> {
    match crate::nullable::decode(value) {
        Some(literal) => validate_literal(decl, literal),
        None if decl.nullable => Ok(()),
        None => Err(format!("{:?} isn't nullable, got @null", decl.name)),
    }
}

/// A block's computed value in canonical spelling: `True`/`FALSE` and the
/// like (what a language prints for a boolean) become `true`/`false`.
pub fn canonical_output(decl: &VarDecl, value: &str) -> String {
    let boolean = |v: &str| {
        ["true", "false"]
            .iter()
            .find(|b| v.eq_ignore_ascii_case(b))
            .copied()
            .unwrap_or(v)
            .to_string()
    };
    match decl.var_type {
        VarType::Bool => boolean(value),
        VarType::List if decl.of == Some(VarType::Bool) => {
            match crate::listvars::parse_list(value) {
                Ok(items) => {
                    crate::listvars::to_json(&items.iter().map(|i| boolean(i)).collect::<Vec<_>>())
                }
                Err(_) => value.to_string(),
            }
        }
        _ => value.to_string(),
    }
}

/// [`validate_value`] for an already decoded value.
fn validate_literal(decl: &VarDecl, value: &str) -> Result<(), String> {
    match decl.var_type {
        VarType::String => Ok(()),
        VarType::Dir => validate_dir_value(&decl.name, value),
        VarType::File => validate_file_value(decl, value),
        VarType::Int => value
            .parse::<i64>()
            .map(|_| ())
            .map_err(|_| format!("{:?} expects an integer, got {value:?}", decl.name)),
        VarType::Date => crate::datevars::parse_date(value)
            .map(|_| ())
            .ok_or_else(|| {
                format!(
                    "{:?} expects a date as YYYY-MM-DD, got {value:?}",
                    decl.name
                )
            }),
        VarType::DateTime => crate::datevars::parse_datetime(value)
            .map(|_| ())
            .ok_or_else(|| {
                format!(
                    "{:?} expects a date and time with an offset (RFC3339, e.g. 2026-10-25T14:30:00+03:00), got {value:?}",
                    decl.name
                )
            }),
        VarType::Bool => {
            if value == "true" || value == "false" {
                Ok(())
            } else {
                Err(format!(
                    "{:?} expects true or false, got {value:?}",
                    decl.name
                ))
            }
        }
        VarType::List => validate_list_value(decl, value),
        VarType::Select => {
            if decl.choices.is_empty() && decl.choices_var.is_some() {
                // A `choices_var`-declared select's real choices only
                // exist once `resolve` has substituted them in -- a
                // `decl` handed to this function straight from
                // `declared_vars` (e.g. eager `--set` validation, before
                // any run has actually resolved anything) has nothing
                // real to check membership against yet, so there's
                // nothing to reject here.
                return Ok(());
            }
            if decl.choices.iter().any(|c| c == value) {
                Ok(())
            } else {
                Err(format!(
                    "{:?} expects one of [{}], got {value:?}",
                    decl.name,
                    decl.choices.join(", ")
                ))
            }
        }
    }
}

/// Scans `markdown` (a node's own body text) for `meshfox:var` comments,
/// fence-aware — a line inside a code fence (e.g. a worked example showing
/// off the syntax itself) is never mistaken for a real declaration, same
/// convention `mdcanvas::scan`/`fence::candidate_fences` already use — and
/// output-region-aware (`fence::in_output_region`), same reasoning as
/// `options::scan_option_decls`'s own doc comment.
pub fn scan_var_decls(markdown: &str) -> Result<Vec<VarDecl>, VarsError> {
    let fence_ranges = crate::fence::fenced_byte_ranges(markdown);
    let output_ranges = crate::output::output_byte_ranges(markdown);
    let mut fi = 0;
    let mut decls = Vec::new();
    let mut offset = 0;
    for line in markdown.split('\n') {
        let start = offset;
        offset += line.len() + 1;
        while fi < fence_ranges.len() && fence_ranges[fi].end <= start {
            fi += 1;
        }
        if fi < fence_ranges.len() && fence_ranges[fi].start <= start {
            continue;
        }
        if crate::fence::in_output_region(&output_ranges, start) {
            continue;
        }
        if crate::attrs::is_indented_as_code(line) {
            continue;
        }
        if let Some(attrs) = parse_var_comment(line) {
            decls.push(build_var_decl(attrs)?);
        }
    }
    Ok(decls)
}

/// `meshfox validate`-only: the first `meshfox:var` comment attribute
/// anywhere in `markdown` that isn't in `VAR_ATTRS`. Same fence-and-output-
/// aware line scan as `scan_var_decls`, kept separate rather than folded
/// into it (or `build_var_decl`'s own `VarsError`) since every other reader
/// needs to keep silently accepting an attribute it doesn't recognize —
/// see `attrs::UnknownAttrError`'s own doc comment.
pub fn unknown_var_attr(markdown: &str) -> Option<crate::attrs::UnknownAttrError> {
    let fence_ranges = crate::fence::fenced_byte_ranges(markdown);
    let output_ranges = crate::output::output_byte_ranges(markdown);
    let mut fi = 0;
    let mut offset = 0;
    for line in markdown.split('\n') {
        let start = offset;
        offset += line.len() + 1;
        while fi < fence_ranges.len() && fence_ranges[fi].end <= start {
            fi += 1;
        }
        if fi < fence_ranges.len() && fence_ranges[fi].start <= start {
            continue;
        }
        if crate::fence::in_output_region(&output_ranges, start) {
            continue;
        }
        if crate::attrs::is_indented_as_code(line) {
            continue;
        }
        if let Some(attrs) = parse_var_comment(line) {
            if let Some(attr) = crate::attrs::first_unknown(&attrs, VAR_ATTRS) {
                let name = attrs
                    .get("name")
                    .cloned()
                    .unwrap_or_else(|| "<unnamed>".to_string());
                return Some(crate::attrs::UnknownAttrError {
                    context: format!("the meshfox:var comment for {name:?}"),
                    attr: attr.to_string(),
                });
            }
        }
    }
    None
}

/// Names of the declarations in `markdown` still spelled with the deprecated
/// `session` flag (now `ephemeral`), for `meshfox validate`'s warning. Same
/// fence- and output-aware line scan as `unknown_var_attr`.
pub(crate) fn deprecated_session_vars(markdown: &str) -> Vec<String> {
    let fence_ranges = crate::fence::fenced_byte_ranges(markdown);
    let output_ranges = crate::output::output_byte_ranges(markdown);
    let mut fi = 0;
    let mut offset = 0;
    let mut names = Vec::new();
    for line in markdown.split('\n') {
        let start = offset;
        offset += line.len() + 1;
        while fi < fence_ranges.len() && fence_ranges[fi].end <= start {
            fi += 1;
        }
        if (fi < fence_ranges.len() && fence_ranges[fi].start <= start)
            || crate::fence::in_output_region(&output_ranges, start)
            || crate::attrs::is_indented_as_code(line)
        {
            continue;
        }
        if let Some(attrs) = parse_var_comment(line) {
            if attrs.get("session").is_some_and(|v| v != "false") {
                if let Some(name) = attrs.get("name") {
                    names.push(name.clone());
                }
            }
        }
    }
    names
}

/// One `meshfox:var` declaration together with the node it was actually
/// written in — the "owner" that `declared_vars`'s implicit-`session`
/// forcing and `validate_var_scope`'s subtree check both key off of. Kept
/// as a private pairing rather than a new field on `VarDecl` itself: no
/// existing caller/test needs to know a var's owner, only the two things in
/// this module that key off it.
struct ScannedVar {
    owner_node: String,
    decl: VarDecl,
}

/// Scans every node in `canvas` (not just root — see `declared_vars`'s own
/// doc comment) for `meshfox:var` declarations, in document order.
fn scan_all_var_decls(canvas: &Canvas) -> Result<Vec<ScannedVar>, VarsError> {
    let mut out = Vec::new();
    for node in &canvas.nodes {
        let is_root = node.parent.is_none();
        for mut decl in scan_var_decls(node.own_text())? {
            decl.scoped = !is_root;
            // A bare `from="block-name"` (no `node-id/`) means a block in
            // the *same node this var is declared in* — same convention
            // `deps=`'s bare form already uses. Root-declared vars keep
            // exactly their old behavior (root's own id); this only changes
            // what a non-root declaration's bare `from=` resolves to.
            if let Some(from) = &mut decl.from {
                if from.node_id.is_none() {
                    from.node_id = Some(node.id.clone());
                }
            }
            if let Some(content) = &mut decl.content {
                if content.block.node_id.is_none() {
                    content.block.node_id = Some(node.id.clone());
                }
            }
            out.push(ScannedVar {
                owner_node: node.id.clone(),
                decl,
            });
        }
    }
    for scanned in &mut out {
        if let Some(content) = &mut scanned.decl.content {
            content.text = content
                .block
                .node_id
                .as_deref()
                .and_then(|id| canvas.node(id))
                .and_then(|n| {
                    crate::fence::named_fence_text(n.own_text(), &content.block.block_name)
                });
        }
    }
    Ok(out)
}

/// Every variable `canvas` declares, in document order. A `meshfox:var` may
/// be declared in any node, not just root — one declared outside root is
/// scoped to that node's own subtree (see `validate_var_scope`) and
/// marked `scoped` (see `scan_all_var_decls`), the shape a
/// node-specific, never-cached, never-in-general-`configure` value like a
/// one-block query parameter wants. Also rejects a repeated `name` anywhere
/// in the document — variable names stay a single flat namespace regardless
/// of which node declares them, since resolution (`resolve`) keys purely by
/// name.
pub fn declared_vars(canvas: &Canvas) -> Result<Vec<VarDecl>, VarsError> {
    let scanned = scan_all_var_decls(canvas)?;
    let mut seen = HashSet::new();
    for s in &scanned {
        if !seen.insert(s.decl.name.clone()) {
            return Err(VarsError::DuplicateName(s.decl.name.clone()));
        }
    }
    Ok(scanned.into_iter().map(|s| s.decl).collect())
}

/// The value of `decl` as a Starlark fence sees it: typed by the declaration
/// (`int` an integer, `bool` a boolean, `list` a list of its typed items),
/// otherwise the string. `None` for a value that doesn't fit the type, which
/// `resolve` has already reported as invalid anyway.
fn script_value(
    value: &str,
    var_type: VarType,
    of: Option<VarType>,
) -> Option<meshfox_model::script_vars::ScriptValue> {
    use meshfox_model::script_vars::ScriptValue;
    let Some(value) = crate::nullable::decode(value) else {
        return Some(ScriptValue::Null);
    };
    Some(match var_type {
        VarType::Int => ScriptValue::Int(value.trim().parse().ok()?),
        VarType::Bool => ScriptValue::Bool(match value {
            "true" => true,
            "false" => false,
            _ => return None,
        }),
        VarType::List => ScriptValue::List(
            crate::listvars::parse_list(value)
                .ok()?
                .into_iter()
                .map(|item| {
                    let item = crate::nullable::escape(&item);
                    script_value(&item, of.unwrap_or(VarType::String), None)
                })
                .collect::<Option<Vec<_>>>()?,
        ),
        _ => ScriptValue::Str(value.to_string()),
    })
}

/// What a Starlark fence reads as `vars` (SPEC.md, "Variables in Starlark"):
/// every declared, non-secret variable that has a value without asking
/// anyone -- from `overrides`, the environment, `cache`, `shared`, its
/// default, a `content=` fence or `computed` -- typed by its declaration. A
/// variable with no such value is simply absent; a secret never appears.
pub fn script_vars_with(
    canvas: &Canvas,
    overrides: &HashMap<String, String>,
    cache: &crate::varcache::VarCache,
    computed: &HashMap<String, String>,
    shared: &crate::shared_env::SharedEnv,
) -> meshfox_model::script_vars::ScriptVars {
    let scanned = scan_all_var_decls(canvas).unwrap_or_default();
    let decls: Vec<VarDecl> = scanned
        .iter()
        .filter(|s| !s.decl.secret)
        .map(|s| s.decl.clone())
        .collect();
    let resolved = preview_with_shared(&decls, overrides, cache, computed, shared);
    let mut out = meshfox_model::script_vars::ScriptVars::new();
    for s in scanned.iter().filter(|s| !s.decl.secret) {
        let Some(value) = resolved.values.get(&s.decl.name) else {
            continue;
        };
        if let Some(value) = script_value(value, s.decl.var_type, s.decl.of) {
            out.insert(&s.decl.name, &s.owner_node, value);
        }
    }
    out
}

/// [`script_vars_with`] for a caller with no live session state (`meshfox
/// check`, a plain page load): the process environment, the on-disk answer
/// cache, shared config and defaults only. A `from=`-computed variable needs
/// a run's output and is absent.
pub fn script_vars_for_canvas_path(
    canvas: &Canvas,
    canvas_path: &std::path::Path,
) -> meshfox_model::script_vars::ScriptVars {
    let (cache, shared) = crate::dirvars::read_only_var_state(canvas_path);
    script_vars_with(canvas, &HashMap::new(), &cache, &HashMap::new(), &shared)
}

/// True if `node_id` is `ancestor_id` itself or a (transitive) descendant of
/// it, by document nesting (`Node::parent`) — same walk-up-the-parent-chain
/// shape `Canvas::resolve_absolute_position` already uses for group offsets,
/// just testing membership instead of accumulating a position.
fn is_within_subtree(canvas: &Canvas, node_id: &str, ancestor_id: &str) -> bool {
    if node_id == ancestor_id {
        return true;
    }
    let mut current = canvas.node(node_id).and_then(|n| n.parent.as_deref());
    while let Some(id) = current {
        if id == ancestor_id {
            return true;
        }
        current = canvas.node(id).and_then(|n| n.parent.as_deref());
    }
    false
}

/// Enforce declaration/scope for concretely selected template refs before execution.
pub fn validate_selected_env(
    canvas: &Canvas,
    node_id: &str,
    block: &crate::CodeBlock,
) -> Result<(), VarsError> {
    let Some(raw) = block.attrs.get("env").filter(|raw| raw.contains("${")) else {
        return Ok(());
    };
    let scanned = scan_all_var_decls(canvas)?;
    for (source, selected) in crate::fence::parse_env_list(raw).iter().zip(&block.env) {
        if !source.var_name.contains('$') {
            continue;
        }
        let decl = scanned
            .iter()
            .find(|decl| decl.decl.name == selected.var_name)
            .ok_or_else(|| {
                VarsError::UndeclaredEnvVar(
                    node_id.into(),
                    block.name.clone().unwrap_or_default(),
                    selected.var_name.clone(),
                    "env",
                )
            })?;
        if !is_within_subtree(canvas, node_id, &decl.owner_node) {
            return Err(VarsError::VarOutOfScope(
                node_id.into(),
                block.name.clone().unwrap_or_default(),
                selected.var_name.clone(),
                decl.owner_node.clone(),
                "env",
            ));
        }
    }
    Ok(())
}

fn static_block_env_names(
    node: &crate::canvas::Node,
    block: &crate::CodeBlock,
) -> Result<Vec<String>, VarsError> {
    let node_id = node.id.as_str();
    let signatures = crate::args::scan_node_signatures(node).map_err(|e| {
        VarsError::EnvNameTemplate(
            node_id.into(),
            block.name.clone().unwrap_or_default(),
            e.to_string(),
        )
    })?;
    let args = signatures
        .iter()
        .find(|s| s.block.span == block.span)
        .map(|s| s.args.as_slice())
        .unwrap_or_default();
    crate::args::static_env_names(block, args).map_err(|e| {
        VarsError::EnvNameTemplate(node_id.into(), block.name.clone().unwrap_or_default(), e)
    })
}

/// Validates that no file target or block's variable reference reaches outside a node-scoped
/// `meshfox:var`'s own subtree (a root-declared var has no such
/// restriction — its subtree is the whole document). `meshfox validate`-only
/// (see `validate_env_refs`'s own doc comment for why this stays out of
/// `resolve`/`resolve_block_env` themselves): a document written for an
/// older meshfox that didn't have node-scoped vars at all has nothing to
/// violate here, and a scope mistake degrading to "resolves anyway" rather
/// than breaking `run`/`view` outright matches every other lenient-at-
/// runtime, strict-at-`validate` check in this codebase.
pub fn validate_var_scope(canvas: &Canvas) -> Result<(), VarsError> {
    let scanned = scan_all_var_decls(canvas)?;
    let owners: HashMap<&str, &str> = scanned
        .iter()
        .map(|s| (s.decl.name.as_str(), s.owner_node.as_str()))
        .collect();
    let decls_by_name: HashMap<&str, &VarDecl> = scanned
        .iter()
        .map(|s| (s.decl.name.as_str(), &s.decl))
        .collect();
    for node in &canvas.nodes {
        if let Some(target) = &node.target {
            for scanned in &scanned {
                let decl = &scanned.decl;
                if !matches!(decl.var_type, VarType::Dir | VarType::File) {
                    continue;
                }
                // Use the runtime target expander so braced names, name
                // boundaries and literal dollar signs have identical semantics.
                let references = crate::dirvars::expand_target(
                    target,
                    &HashMap::from([(decl.name.clone(), String::new())]),
                    None,
                ) != *target;
                if references && !is_within_subtree(canvas, &node.id, &scanned.owner_node) {
                    return Err(VarsError::TargetVarOutOfScope(
                        node.id.clone(),
                        decl.name.clone(),
                        scanned.owner_node.clone(),
                    ));
                }
            }
        }
        for block in node.runnable_blocks() {
            let mut refs: Vec<(String, &'static str)> = static_block_env_names(node, &block)?
                .into_iter()
                .map(|name| (name, "env"))
                .chain(
                    interpreter_refs(&block)
                        .into_iter()
                        .map(|n| (n, "interpreter")),
                )
                .chain(
                    crate::args::dependency_refs(&block)
                        .into_iter()
                        .map(|n| (n, "deps")),
                )
                .collect();
            // A `form` fence's own `field var=` is just as much a
            // reference to a declared variable as `env=`/`interpreter=`
            // are — same node-subtree scoping rule applies. An invalid
            // form (bad body syntax) is skipped here rather than erroring
            // — `crate::deps::validate`'s own `form_block` call is what
            // surfaces that, this pass only cares about already-valid
            // field references.
            if crate::exec::is_form(&block.lang) {
                if let Ok(form) = crate::form::form_block(&block) {
                    refs.extend(form.fields.into_iter().map(|f| (f.var, "field")));
                }
            }
            let argument_names: std::collections::HashSet<_> =
                crate::args::scan_node_signatures(node)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|sig| sig.block.span == block.span)
                    .flat_map(|sig| sig.args.into_iter().map(|arg| arg.name))
                    .collect();
            for (var_name, via) in refs {
                if argument_names.contains(&var_name) {
                    continue;
                }
                if let Some(owner) = owners.get(var_name.as_str()) {
                    if !is_within_subtree(canvas, &node.id, owner) {
                        return Err(VarsError::VarOutOfScope(
                            node.id.clone(),
                            block.name.clone().unwrap_or_default(),
                            var_name,
                            (*owner).to_string(),
                            via,
                        ));
                    }
                }
                if via == "field" {
                    if let Some(decl) = decls_by_name.get(var_name.as_str()) {
                        if decl.from.is_some() {
                            return Err(VarsError::FormFieldTargetsComputedVar(
                                node.id.clone(),
                                block.name.clone().unwrap_or_default(),
                                var_name,
                            ));
                        }
                        if decl.content.is_some() {
                            return Err(VarsError::FormFieldTargetsContentVar(
                                node.id.clone(),
                                block.name.clone().unwrap_or_default(),
                                var_name,
                            ));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// A runnable fence's own `interpreter=` variable references (see
/// `crate::exec::interpreter_var_refs`), as owned `String`s — small
/// convenience wrapper shared by `validate_var_scope`/`validate_env_refs`,
/// which both need this alongside `block.env` for the same "every
/// variable reference this fence has, regardless of which attribute it's
/// written under" checks.
fn interpreter_refs(block: &crate::fence::CodeBlock) -> Vec<String> {
    let mut refs = block
        .interpreter
        .as_deref()
        .map(crate::exec::interpreter_var_refs)
        .unwrap_or_default();
    refs.extend(crate::artifacts::var_refs(block));
    refs
}

/// The variables a block substitutes into a command or a path, with the
/// attribute that does it -- places where "no value" has no spelling.
fn interpreter_refs_by_attr(block: &crate::fence::CodeBlock) -> Vec<(String, &'static str)> {
    let interpreter = block
        .interpreter
        .as_deref()
        .map(crate::exec::interpreter_var_refs)
        .unwrap_or_default();
    interpreter
        .into_iter()
        .map(|name| (name, "interpreter"))
        .chain(
            crate::artifacts::var_refs(block)
                .into_iter()
                .map(|name| (name, "inputs/outputs")),
        )
        .collect()
}

/// Validates that every runnable fence's `env=` (see `crate::fence::EnvRef`)
/// and `interpreter=` (see `crate::exec::interpreter_var_refs`) only ever
/// reference a variable this document actually declares — `meshfox
/// validate`'s counterpart to `deps::validate` catching a `deps=` reference
/// to a block that doesn't exist. A block's `env=`/`interpreter=` is what
/// scopes variable resolution to just what it needs (see
/// `resolve_block_env`), so a typo here would otherwise just silently
/// resolve to nothing instead of failing loudly.
pub fn validate_env_refs(canvas: &Canvas) -> Result<(), VarsError> {
    let decls = declared_vars(canvas)?;
    let declared: HashSet<&str> = decls.iter().map(|d| d.name.as_str()).collect();
    for node in &canvas.nodes {
        for block in node.runnable_blocks() {
            let refs: Vec<(String, &'static str)> = static_block_env_names(node, &block)?
                .into_iter()
                .map(|name| (name, "env"))
                .chain(
                    interpreter_refs(&block)
                        .into_iter()
                        .map(|n| (n, "interpreter")),
                )
                .chain(
                    crate::args::dependency_refs(&block)
                        .into_iter()
                        .map(|n| (n, "deps")),
                )
                .collect();
            for (var_name, via) in interpreter_refs_by_attr(&block) {
                if decls.iter().any(|d| d.name == var_name && d.nullable) {
                    return Err(VarsError::NullableSubstitution(
                        node.id.clone(),
                        block.name.clone().unwrap_or_default(),
                        var_name,
                        via,
                    ));
                }
            }
            for er in &block.env {
                let Some(format) = &er.format else { continue };
                let block_name = block.name.clone().unwrap_or_default();
                if crate::listvars::ListFormat::parse(format).is_none() {
                    return Err(VarsError::UnknownEnvFormat(
                        node.id.clone(),
                        block_name,
                        format.clone(),
                    ));
                }
                if er.var_name.contains("${") {
                    continue;
                }
                if let Some(decl) = decls.iter().find(|d| d.name == er.var_name) {
                    if decl.var_type != VarType::List {
                        return Err(VarsError::EnvFormatOnNonList(
                            node.id.clone(),
                            block_name,
                            er.var_name.clone(),
                            format.clone(),
                            format!("type={}", decl.var_type.as_str()),
                        ));
                    }
                }
            }
            let argument_names: std::collections::HashSet<_> =
                crate::args::scan_node_signatures(node)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|sig| sig.block.span == block.span)
                    .flat_map(|sig| sig.args.into_iter().map(|arg| arg.name))
                    .collect();
            for (var_name, via) in refs {
                if argument_names.contains(&var_name) {
                    continue;
                }
                if !declared.contains(var_name.as_str()) {
                    return Err(VarsError::UndeclaredEnvVar(
                        node.id.clone(),
                        block.name.clone().unwrap_or_default(),
                        var_name,
                        via,
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Validates that every `default_var`/`choices_var` in `canvas` names an
/// actually-declared variable, and that the reference graph has no
/// cycles -- `meshfox validate`'s counterpart to `validate_env_refs`,
/// catching a typo'd or circular reference before it silently degrades
/// into `resolve`'s own graceful "just don't substitute this round"
/// fallback.
pub fn validate_var_refs(canvas: &Canvas) -> Result<(), VarsError> {
    let decls = declared_vars(canvas)?;
    let declared: HashSet<&str> = decls.iter().map(|d| d.name.as_str()).collect();
    for decl in &decls {
        check_ref_targets(decl, &decls, &declared)?;
        check_ref_pipes(decl, &decls)?;
    }
    check_arg_refs(canvas, &declared)?;

    let by_name: HashMap<&str, &VarDecl> = decls.iter().map(|d| (d.name.as_str(), d)).collect();
    let mut visited = HashSet::new();
    for decl in &decls {
        let mut stack = Vec::new();
        if let Some(cycle) = find_var_ref_cycle(decl, &by_name, &mut visited, &mut stack) {
            return Err(VarsError::VarRefCycle(cycle));
        }
    }
    Ok(())
}

/// Each `default_var`/`choices_var`/`suggest_var` of `decl` names a declared
/// variable, and does not let null into a variable that has none.
fn check_ref_targets(
    decl: &VarDecl,
    decls: &[VarDecl],
    declared: &HashSet<&str>,
) -> Result<(), VarsError> {
    for (reference, attr) in [
        (&decl.default_var, "default_var"),
        (&decl.choices_var, "choices_var"),
        (&decl.suggest_var, "suggest_var"),
    ] {
        if let Some(name) = reference {
            if !declared.contains(name.as_str()) {
                return Err(VarsError::UndeclaredVarRef(
                    decl.name.clone(),
                    name.clone(),
                    attr,
                ));
            }
            // Suggestions are only a hint: none is a fine answer.
            if attr != "suggest_var"
                && !decl.nullable
                && decls.iter().any(|d| &d.name == name && d.nullable)
            {
                return Err(VarsError::NullableRefIntoNonNullable(
                    decl.name.clone(),
                    attr,
                    name.clone(),
                ));
            }
        }
    }
    Ok(())
}

/// No reference of `decl` carries a pipe that would do nothing.
fn check_ref_pipes(decl: &VarDecl, decls: &[VarDecl]) -> Result<(), VarsError> {
    // A pipe only means something when the reference crosses the
    // list/string boundary; elsewhere it is a mistake worth reporting.
    for (reference, attr, format, target) in [
        (
            &decl.default_var,
            "default_var",
            decl.casts.default,
            decl.var_type,
        ),
        (
            &decl.choices_var,
            "choices_var",
            decl.casts.choices,
            VarType::List,
        ),
        (
            &decl.suggest_var,
            "suggest_var",
            decl.casts.suggest,
            VarType::List,
        ),
    ] {
        let (Some(name), Some(format)) = (reference, format) else {
            continue;
        };
        if let Some(why) = crate::cast::meaningless_pipe(source_type(decls, name), target) {
            return Err(VarsError::RefPipeMeaningless(
                decl.name.clone(),
                attr,
                format.name().to_string(),
                why,
            ));
        }
    }
    Ok(())
}

/// A block argument's `choices_var` must name a declared variable too.
fn check_arg_refs(canvas: &Canvas, declared: &HashSet<&str>) -> Result<(), VarsError> {
    for node in &canvas.nodes {
        let Ok(signatures) = crate::args::scan_node_signatures(node) else {
            continue; // reported by `args::validate`
        };
        for arg in signatures.iter().flat_map(|s| &s.args) {
            if let Some(name) = &arg.choices_var {
                if !declared.contains(name.as_str()) {
                    return Err(VarsError::UndeclaredVarRef(
                        arg.name.clone(),
                        name.clone(),
                        "choices_var",
                    ));
                }
            }
        }
    }
    Ok(())
}

fn find_var_ref_cycle(
    decl: &VarDecl,
    by_name: &HashMap<&str, &VarDecl>,
    visited: &mut HashSet<String>,
    stack: &mut Vec<String>,
) -> Option<Vec<String>> {
    if visited.contains(&decl.name) {
        return None;
    }
    if let Some(pos) = stack.iter().position(|n| n == &decl.name) {
        let mut cycle = stack[pos..].to_vec();
        cycle.push(decl.name.clone());
        return Some(cycle);
    }
    stack.push(decl.name.clone());
    for reference in [&decl.default_var, &decl.choices_var, &decl.suggest_var]
        .into_iter()
        .flatten()
    {
        if let Some(referenced) = by_name.get(reference.as_str()) {
            if let Some(cycle) = find_var_ref_cycle(referenced, by_name, visited, stack) {
                return Some(cycle);
            }
        }
    }
    stack.pop();
    visited.insert(decl.name.clone());
    None
}

/// Every variable name transitively reachable from `seed` by following
/// `default_var`/`choices_var` references (each seed name is always
/// included, whether or not it's actually declared) -- i.e. every var
/// whose own resolved value might be needed to materialize some var in
/// `seed`'s own `default`/`choices`. Used everywhere "which vars does X
/// actually need" is computed for a *scoped* subset of a document's
/// declarations (`resolve_block_env`'s own relevant-decls filter,
/// `deps::visit`'s implicit `from=` edges, `env_var_names_for_chain`) so a
/// var referenced only indirectly -- never in anyone's literal `env=` --
/// is still resolved (and, if it's itself `from=`-computed, still run)
/// wherever it matters.
pub fn close_over_var_refs<'a>(
    decls: &[VarDecl],
    seed: impl IntoIterator<Item = &'a str>,
) -> HashSet<String> {
    close_over(decls, seed, false)
}

/// `close_over_var_refs` that also follows `suggest_var=`. For what a
/// *displayed* field needs (a form, `configure`): a suggestion source is
/// never needed to run a block, so the run-time closure must not pull it in
/// (that would execute its `from=` block on every run just to offer a hint).
pub fn close_over_display_refs<'a>(
    decls: &[VarDecl],
    seed: impl IntoIterator<Item = &'a str>,
) -> HashSet<String> {
    close_over(decls, seed, true)
}

fn close_over<'a>(
    decls: &[VarDecl],
    seed: impl IntoIterator<Item = &'a str>,
    with_suggestions: bool,
) -> HashSet<String> {
    let by_name: HashMap<&str, &VarDecl> = decls.iter().map(|d| (d.name.as_str(), d)).collect();
    let mut closure: HashSet<String> = HashSet::new();
    let mut frontier: Vec<String> = seed.into_iter().map(String::from).collect();
    while let Some(name) = frontier.pop() {
        if !closure.insert(name.clone()) {
            continue;
        }
        if let Some(decl) = by_name.get(name.as_str()) {
            let suggestion = with_suggestions.then_some(&decl.suggest_var);
            for reference in [&decl.default_var, &decl.choices_var]
                .into_iter()
                .chain(suggestion)
                .flatten()
            {
                if !closure.contains(reference) {
                    frontier.push(reference.clone());
                }
            }
        }
    }
    closure
}

/// Result of resolving a set of declared variables — see `resolve`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedVars {
    /// name -> value, ready to inject into a spawned block's environment.
    pub values: HashMap<String, String>,
    /// Declarations that still need interactive input, in declaration
    /// order — however the caller prompts (terminal, HTTP form, ...).
    /// Never contains a `from`-declared one — see `unresolved_from`.
    pub missing: Vec<VarDecl>,
    /// `from`-declared declarations whose source block hasn't (yet, or
    /// ever, if it failed) produced a value in `computed` — see `resolve`.
    /// A caller must never prompt for one of these; it's a hard error
    /// (the run's chain resolution should have run the source block first,
    /// so a non-empty list here means either it failed, or it didn't write
    /// this name to its own output — either way, nothing to ask a human).
    pub unresolved_from: Vec<VarDecl>,
    /// Keyed by decl name — present only for a name whose winning value in
    /// `values` actually came from the shared/global tier (see
    /// `resolve_with_shared`), never for one resolved by an override,
    /// process env, the document cache, or a plain `default`, and never
    /// for a `from`-declared one. A caller (web form, TUI) uses this to
    /// show "inherited from shared config" next to a field. A decl that
    /// only *indirectly* picks up a shared value through another decl's
    /// `default_var=`/`choices_var=` does not itself get an entry here —
    /// this tracks direct shared resolution only, not transitively.
    pub origins: HashMap<String, crate::shared_env::SharedOrigin>,
    /// name -> why the secret store couldn't be read for a `secret` decl
    /// that ended up without a value from any earlier tier (locked
    /// keychain, access denied, ...). Resolution carries on as if there were
    /// no stored value; this is so the caller can say why it's asking again.
    pub secret_errors: HashMap<String, String>,
    /// Values that were supplied (an override, the process environment, the
    /// cache, shared config) but do not satisfy the declaration's `type=`.
    /// They are left out of `values` and are not offered for re-entry: a
    /// caller must treat a non-empty list as a hard error — see
    /// [`invalid_vars_error`].
    pub invalid: Vec<InvalidVar>,
}

/// Where a variable's value came from, for error messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueSource {
    Override,
    /// A remembered prompt or form answer.
    Answer,
    Cache,
    Shared,
    /// The `content=` fence of the declaration itself.
    Content,
}

impl ValueSource {
    pub fn describe(&self) -> &'static str {
        match self {
            ValueSource::Override => "--var or the submitted request",
            ValueSource::Answer => "a remembered answer",
            ValueSource::Cache => "the variable cache",
            ValueSource::Shared => "shared config",
            ValueSource::Content => "its content= block",
        }
    }
}

/// One supplied value that failed `validate_value` — see
/// `ResolvedVars::invalid`.
#[derive(Debug, Clone, PartialEq)]
pub struct InvalidVar {
    pub name: String,
    pub source: ValueSource,
    pub message: String,
}

/// The one error a caller reports for a non-empty `invalid` list: names each
/// variable, where its bad value came from, and how to correct it.
pub fn invalid_vars_error(invalid: &[InvalidVar]) -> String {
    let lines: Vec<String> = invalid
        .iter()
        .map(|i| {
            let fix = match i.source {
                ValueSource::Cache => {
                    " — set it again in configure, or fix/remove it in the .meshfox cache file"
                }
                ValueSource::Answer => " — reset the form, or set it again in configure",
                ValueSource::Shared => " — fix it in the shared config",
                ValueSource::Override => "",
                ValueSource::Content => " — fix the content= reference or add the fence",
            };
            format!("{} (from {}){fix}", i.message, i.source.describe())
        })
        .collect();
    match lines.as_slice() {
        [one] => format!("invalid variable value: {one}"),
        _ => format!("invalid variable values:\n  {}", lines.join("\n  ")),
    }
}

/// Resolves `decls` against, in priority order: `overrides` (explicit
/// `--set`/a submitted web form), the current process environment, the
/// on-disk cache (this function only ever reads `cache`, never writes it —
/// see the `secret`/`session` handling inline below for what's actually
/// eligible to be read from it), and finally each declaration's own
/// `default` — except for a `required` declaration, which skips that last
/// step: with nothing else supplying a value, it lands in `missing` (still
/// carrying `default`, for the caller to offer as the prompt's pre-filled
/// suggestion) rather than silently taking the default. This is only a
/// one-time confirmation, not a standing "always ask" — once answered, a
/// caller typically writes a non-secret answer to `cache` (a `secret`
/// answer only if the caller explicitly opts it in, e.g. the web UI's
/// "save (plaintext)" checkbox), so the very next lookup finds it there and
/// resolves without prompting again. Whatever isn't resolved ends up in
/// `missing`, for the caller to prompt for and resolve again — a
/// variable's own type/`choices` drive that prompt. A value that was
/// *supplied* (override, process environment, cache, shared config) is
/// validated against them (`validate_value`): one that does not fit is left
/// out of `values` and reported in `invalid`, for the caller to fail on.
/// Defaults are taken as declared.
///
/// A `from`-declared decl is never touched by any of the four steps
/// above — not even `overrides` — since letting `--set`/a submitted form
/// answer a computed variable would let it silently impersonate a value
/// the source block never actually produced. It's resolved exclusively
/// from `computed`: the name -> value map a runner has already populated
/// by running that decl's `from=` block and reading back what it wrote to
/// its own `crate::varout::VARS_OUT_ENV` file. Absent from `computed`, it
/// lands in `unresolved_from`, never `missing` — see `ResolvedVars`.
///
/// `decls` is processed in *topological* order over `default_var`/
/// `choices_var` edges (see `topo_order`) rather than the given order, so
/// that by the time a decl referencing another one is reached, the
/// referenced decl (if resolvable at all) has already landed in `values`.
/// A decl whose `default_var`/`choices_var` reference isn't resolvable
/// this round (the referenced decl is itself `missing`/`unresolved_from`,
/// or -- defensively -- isn't present in this particular `decls` slice at
/// all) is skipped entirely: it lands in neither `values` nor `missing`
/// this call, deferred to a later one (e.g. once the referenced var has
/// been answered elsewhere in the same run). This never happens for the
/// expected pattern of referencing a `from=` variable, since chain
/// resolution (`deps::visit`) already guarantees that one's source block
/// has run -- and so it's already in `computed` -- before anything that
/// needs it via `default_var`/`choices_var` is resolved; see
/// `close_over_var_refs`. A genuinely unresolvable reference (a cycle, or
/// a name nothing declares) is what `validate_var_refs` catches as a real
/// `meshfox validate` error -- `resolve` itself stays infallible and just
/// degrades gracefully.
pub fn resolve(
    decls: &[VarDecl],
    overrides: &HashMap<String, String>,
    cache: &crate::varcache::VarCache,
    computed: &HashMap<String, String>,
) -> ResolvedVars {
    resolve_with_shared(
        decls,
        overrides,
        cache,
        computed,
        &crate::shared_env::SharedEnv::new(),
    )
}

/// Resolve values for display and background graph checks without contacting a
/// secret store. Explicit overrides, process environment and plaintext cache
/// values retain their ordinary precedence.
pub fn preview_with_shared(
    decls: &[VarDecl],
    overrides: &HashMap<String, String>,
    cache: &crate::varcache::VarCache,
    computed: &HashMap<String, String>,
    shared: &crate::shared_env::SharedEnv,
) -> ResolvedVars {
    resolve_with_shared(
        decls,
        overrides,
        &cache.without_secret_reads(),
        computed,
        &shared.without_secret_reads(),
    )
}

/// Same as `resolve`, but additionally consults `shared` (see
/// `crate::shared_env::load`) as a tier between the configured value and a
/// declaration's own `default`. It applies to every declaration, `ephemeral`
/// ones included: shared config is live input, not a remembered answer.
pub fn resolve_with_shared(
    decls: &[VarDecl],
    overrides: &HashMap<String, String>,
    cache: &crate::varcache::VarCache,
    computed: &HashMap<String, String>,
    shared: &crate::shared_env::SharedEnv,
) -> ResolvedVars {
    let mut values = HashMap::new();
    let mut missing = Vec::new();
    let mut unresolved_from = Vec::new();
    let mut origins = HashMap::new();
    let mut secret_errors = HashMap::new();
    let mut invalid = Vec::new();
    for decl in topo_order(decls) {
        // A `content=` variable is the text of a fence: nothing outside the
        // canvas (not `--set`, the environment, the cache, shared config)
        // can supply it, and it is never missing -- a dangling reference is
        // reported as invalid instead, so the run fails with the reason.
        if let Some(content) = &decl.content {
            match &content.text {
                Some(text) => {
                    // A fence's text is literal, never "no value".
                    values.insert(
                        decl.name.clone(),
                        crate::nullable::escape(text).into_owned(),
                    );
                }
                None => invalid.push(InvalidVar {
                    name: decl.name.clone(),
                    source: ValueSource::Content,
                    message: format!(
                        "{}: node {:?} has no fence named {:?}",
                        decl.name,
                        content.block.node_id.as_deref().unwrap_or_default(),
                        content.block.block_name
                    ),
                }),
            }
            continue;
        }
        if decl.from.is_some() {
            match computed.get(&decl.name) {
                Some(v) => {
                    values.insert(decl.name.clone(), v.clone());
                }
                None => unresolved_from.push(decl.clone()),
            }
            continue;
        }

        // run value -> remembered answer -> configured value -> shared
        // config. None of these need `default_var`/`choices_var`
        // substitution, since they already supply a final answer. Checking
        // them before touching `default_var`/`choices_var` lets an
        // already-known answer resolve even when the referenced variable
        // can't be (e.g. a client supplying `REGION` directly before
        // `REGIONS_LIST`'s own `from=` source has ever run).
        //
        // The process environment is deliberately not a source: a client
        // that wants an environment value reads it itself and passes it as
        // a run value (`--var-from-env`).
        let mut shared_origin: Option<crate::shared_env::SharedOrigin> = None;
        let mut source = ValueSource::Override;
        let mut already_resolved: Option<String> = overrides.get(&decl.name).cloned();
        if already_resolved.is_none() && !decl.ephemeral {
            if let Some(v) = cache.answer(&decl.name) {
                source = ValueSource::Answer;
                already_resolved = Some(v.to_string());
            }
        }
        // Only a root declaration that is remembered can be configured. A
        // `secret` may be here too: `configure` and the prompt's own save
        // checkbox write it, and a hand-written cache value beats the
        // secret store (the user's explicit choice).
        if already_resolved.is_none() && !decl.ephemeral && !decl.scoped {
            source = ValueSource::Cache;
            already_resolved = cache.get(&decl.name).map(str::to_string).or_else(|| {
                decl.secret
                    .then(|| cache.try_get_secret(&decl.name))
                    .and_then(|r| match r {
                        Ok(v) => v,
                        Err(e) => {
                            secret_errors.insert(decl.name.clone(), e.to_string());
                            None
                        }
                    })
            });
        }
        if already_resolved.is_none() {
            if let Some(sv) = shared.get(&decl.name) {
                source = ValueSource::Shared;
                shared_origin = Some(sv.origin.clone());
                already_resolved = Some(sv.value.clone());
            }
        }
        if already_resolved.is_none() {
            if let Some(e) = shared.secret_error(&decl.name) {
                secret_errors.insert(decl.name.clone(), e.to_string());
            }
        }
        if let Some(v) = already_resolved {
            secret_errors.remove(&decl.name);
            if let Err(message) = validate_supplied(decl, &v, &values, decls) {
                invalid.push(InvalidVar {
                    name: decl.name.clone(),
                    source,
                    message,
                });
                continue;
            }
            if let Some(origin) = shared_origin {
                origins.insert(decl.name.clone(), origin);
            }
            values.insert(decl.name.clone(), v);
            continue;
        }

        // Not resolved yet -- only *now* do we need the effective
        // default/choices (substituted from `default_var`/`choices_var`
        // when set), either to silently take the default (a non-required
        // decl) or to build the prompt's own fields (`missing`).
        let effective_default = match &decl.default_var {
            Some(ref_name) => match values.get(ref_name) {
                Some(v) => Some(crate::cast::to_target(
                    v,
                    source_type(decls, ref_name),
                    decl.var_type,
                    decl.casts.default,
                )),
                None => continue, // referenced var not resolvable yet -- defer
            },
            None => decl.default.clone(),
        };
        let mut choices_are_null = false;
        let effective_choices = match &decl.choices_var {
            Some(ref_name) => match values.get(ref_name) {
                Some(v) => {
                    choices_are_null = crate::nullable::is_null(v);
                    crate::cast::to_list(v, source_type(decls, ref_name), decl.casts.choices)
                }
                None => continue, // referenced var not resolvable yet -- defer
            },
            None => decl.choices.clone(),
        };

        // A secret whose store read failed is asked for again (with the
        // error shown) rather than silently taking its `default` — the user
        // would otherwise get the default with no hint that a stored value
        // exists but couldn't be read.
        // A `dir` default is taken silently only when it is `@tmp[/...]`
        // (a directory the worker creates); any other path is the canvas
        // text asking for access outside itself, so it needs the same
        // one-time confirmation `required` does (SPEC.md, "Directory
        // variables").
        let needs_confirmation = decl.required
            || (matches!(decl.var_type, VarType::Dir | VarType::File)
                && effective_default.as_deref().is_some_and(|d| {
                    !crate::nullable::is_null(d) && !crate::dirvars::is_tmp_ref(d)
                }));
        if !needs_confirmation && !secret_errors.contains_key(&decl.name) {
            if let Some(v) = effective_default.clone() {
                values.insert(decl.name.clone(), v);
                continue;
            }
        }

        // The `missing` entry carries the *substituted* default/choices,
        // not the decl's own (possibly absent) literal ones -- this is
        // the only place that ever needs to know `default_var`/
        // `choices_var` exist; every consumer of `missing` (a terminal
        // prompt, a form) just reads `default`/`choices` off whatever
        // `VarDecl` it's handed.
        let mut missing_decl = decl.clone();
        missing_decl.default = effective_default;
        missing_decl.choices = effective_choices;
        if choices_are_null {
            missing_decl.choices_var = None;
        }
        // Display-only: an unresolved source leaves the list empty instead
        // of deferring the variable, since nothing depends on it.
        if let Some(list) = decl.suggest_var.as_ref().and_then(|n| values.get(n)) {
            let source = decl.suggest_var.as_deref().unwrap_or_default();
            missing_decl.suggest =
                crate::cast::to_list(list, source_type(decls, source), decl.casts.suggest);
        }
        missing.push(missing_decl);
    }
    // A `dir` value is written the way a human wrote it (`@tmp/x`, `~/d`,
    // a relative path) but consumed as a real path -- expand it once here
    // so every caller (env injection, fingerprints, `FileAccess`) sees the
    // same thing. The cache keeps the literal form.
    for decl in decls.iter().filter(|d| d.var_type == VarType::Dir) {
        if let Some(v) = values.get_mut(&decl.name) {
            if let Some(path) = crate::nullable::decode(v) {
                *v = crate::nullable::escape(&crate::dirvars::expand_dir_value(
                    path,
                    cache.canvas_path(),
                ))
                .into_owned();
            }
        }
    }
    // Same for a `file` value; `@tmp/a/b.mp4` must not be created as a
    // directory, only its parent is.
    for decl in decls.iter().filter(|d| d.var_type == VarType::File) {
        if let Some(v) = values.get_mut(&decl.name) {
            if let Some(path) = crate::nullable::decode(v) {
                *v = crate::nullable::escape(&crate::dirvars::expand_file_value(
                    path,
                    cache.canvas_path(),
                ))
                .into_owned();
            }
        }
    }
    ResolvedVars {
        values,
        missing,
        unresolved_from,
        origins,
        secret_errors,
        invalid,
    }
}

/// `validate_value` for a value that arrived from outside the declaration. A
/// `choices_var` select is checked against the choices its referenced
/// variable resolved to (skipped while that is unknown), and a secret's
/// value is never echoed into the message.
fn validate_supplied(
    decl: &VarDecl,
    value: &str,
    resolved: &HashMap<String, String>,
    decls: &[VarDecl],
) -> Result<(), String> {
    let result = match &decl.choices_var {
        Some(reference) => match resolved.get(reference) {
            Some(list) => {
                let mut with_choices = decl.clone();
                with_choices.choices =
                    crate::cast::to_list(list, source_type(decls, reference), decl.casts.choices);
                validate_value(&with_choices, value)
            }
            None => return Ok(()),
        },
        None => validate_value(decl, value),
    };
    result.map_err(|e| {
        if decl.secret {
            format!(
                "{:?} does not satisfy its type {}",
                decl.name,
                decl.var_type.as_str()
            )
        } else {
            e
        }
    })
}

/// Orders `decls` so that any decl named by another's `default_var`/
/// `choices_var` comes first -- a small DFS-based topological sort,
/// deliberately infallible (see `resolve`'s own doc comment for why): a
/// cycle just stops recursing at the point it's detected (that decl still
/// gets visited later, from the top-level loop, in whatever order it
/// naturally comes up), and a reference to a name not present in `decls`
/// simply has nothing to visit.
fn topo_order(decls: &[VarDecl]) -> Vec<&VarDecl> {
    let by_name: HashMap<&str, &VarDecl> = decls.iter().map(|d| (d.name.as_str(), d)).collect();
    let mut order = Vec::with_capacity(decls.len());
    let mut visited = HashSet::new();
    let mut stack = HashSet::new();
    for decl in decls {
        visit_for_topo_order(decl, &by_name, &mut order, &mut visited, &mut stack);
    }
    order
}

fn visit_for_topo_order<'a>(
    decl: &'a VarDecl,
    by_name: &HashMap<&str, &'a VarDecl>,
    order: &mut Vec<&'a VarDecl>,
    visited: &mut HashSet<String>,
    stack: &mut HashSet<String>,
) {
    if visited.contains(&decl.name) || stack.contains(&decl.name) {
        return;
    }
    stack.insert(decl.name.clone());
    for reference in [&decl.default_var, &decl.choices_var, &decl.suggest_var]
        .into_iter()
        .flatten()
    {
        if let Some(referenced) = by_name.get(reference.as_str()) {
            visit_for_topo_order(referenced, by_name, order, visited, stack);
        }
    }
    stack.remove(&decl.name);
    visited.insert(decl.name.clone());
    order.push(decl);
}

/// One block's own resolved environment — see `resolve_block_env`.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockEnvResolution {
    /// local env var name -> value, ready to inject into this block's
    /// spawned process — exactly (and only) what its own `env=` asked
    /// for, under whatever local names it asked for them as.
    pub env: HashMap<String, String>,
    /// Declared variables (by their *own* name, not any block-local
    /// rename) still needing interactive input, in `env_refs` order.
    /// Never contains a `from`-declared one — see `unresolved_from`.
    pub missing: Vec<VarDecl>,
    /// `from`-declared variables this block's `env=` references whose
    /// source block hasn't produced a value yet — see
    /// `ResolvedVars::unresolved_from`. A caller must treat this as a hard
    /// error, never a prompt.
    pub unresolved_from: Vec<VarDecl>,
    /// Keyed by the declared variable's own name (not its block-local
    /// `env=` rename) — see `ResolvedVars::origins`.
    pub origins: HashMap<String, crate::shared_env::SharedOrigin>,
    /// See `ResolvedVars::secret_errors`.
    pub secret_errors: HashMap<String, String>,
    /// See `ResolvedVars::invalid`; a caller must fail on a non-empty list.
    pub invalid: Vec<InvalidVar>,
}

/// Resolves *only* the declared variables a single block's own `env=`
/// references (`env_refs`) — a subset of `decls`, not every variable the
/// document declares — against `overrides`/the process environment/the
/// on-disk `cache`/each declaration's own `default`/`computed` (for a
/// `from`-declared one), same precedence as `resolve`. This is what keeps
/// running a block that doesn't use `env=` at all from ever resolving (or
/// prompting for) *any* declared variable — see SPEC.md's "Variables".
pub fn resolve_block_env(
    env_refs: &[crate::fence::EnvRef],
    decls: &[VarDecl],
    overrides: &HashMap<String, String>,
    cache: &crate::varcache::VarCache,
    computed: &HashMap<String, String>,
) -> BlockEnvResolution {
    resolve_block_env_with_shared(
        env_refs,
        decls,
        overrides,
        cache,
        computed,
        &crate::shared_env::SharedEnv::new(),
    )
}

/// Same as `resolve_block_env`, but additionally consults `shared` — see
/// `resolve_with_shared`.
pub fn resolve_block_env_with_shared(
    env_refs: &[crate::fence::EnvRef],
    decls: &[VarDecl],
    overrides: &HashMap<String, String>,
    cache: &crate::varcache::VarCache,
    computed: &HashMap<String, String>,
    shared: &crate::shared_env::SharedEnv,
) -> BlockEnvResolution {
    // The closure, not just the literal names in `env_refs`: a var
    // referenced only via another (directly-needed) var's `default_var`/
    // `choices_var` still has to be resolved here too, or that other
    // var's dynamic default/choices could never be substituted. See
    // `close_over_var_refs`.
    let needed = close_over_var_refs(decls, env_refs.iter().map(|e| e.var_name.as_str()));
    let relevant: Vec<VarDecl> = decls
        .iter()
        .filter(|d| needed.contains(d.name.as_str()))
        .cloned()
        .collect();
    let resolved = resolve_with_shared(&relevant, overrides, cache, computed, shared);
    BlockEnvResolution {
        env: map_block_env(env_refs, &resolved.values),
        missing: resolved.missing,
        unresolved_from: resolved.unresolved_from,
        origins: resolved.origins,
        secret_errors: resolved.secret_errors,
        invalid: resolved.invalid,
    }
}

/// Projects already-resolved declared-variable values (keyed by their own
/// name, e.g. from `resolve`'s `values`) down to one block's own `env=`
/// list — local name -> value, only for whichever references actually
/// resolved. Split out from `resolve_block_env` so a caller that already
/// resolved a whole run chain's worth of variables at once (e.g. the
/// server, before streaming any output) doesn't need to re-run `resolve`
/// per block just to relabel them.
/// A `list` variable's value as one block asked for it (`env="IDS|space"`);
/// anything that is not a list, or has no (valid) format, is passed through.
fn render_env_value(er: &crate::fence::EnvRef, value: &str) -> String {
    match er
        .format
        .as_deref()
        .and_then(crate::listvars::ListFormat::parse)
        .filter(|_| !crate::nullable::is_null(value))
    {
        Some(format) => crate::cast::to_text(value, VarType::List, Some(format)),
        None => value.to_string(),
    }
}

pub fn map_block_env(
    env_refs: &[crate::fence::EnvRef],
    resolved_values: &HashMap<String, String>,
) -> HashMap<String, String> {
    env_refs
        .iter()
        .filter_map(|er| {
            resolved_values
                .get(&er.var_name)
                .map(|v| (er.local_name.clone(), render_env_value(er, v)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::varcache::VarCache;

    fn canvas(md: &str) -> Canvas {
        Canvas::from_markdown(md).unwrap()
    }

    /// The same table runs in `web/src/choiceFilter.test.ts`: a `select`
    /// narrows to the same entries in the TUI, the CLI and the browser.
    #[test]
    fn filter_choices_matches_the_shared_table() {
        let table: serde_json::Value =
            serde_json::from_str(include_str!("../testdata/choice_filter.json")).unwrap();
        let choices: Vec<String> = table["choices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_string())
            .collect();
        for case in table["cases"].as_array().unwrap() {
            let expect: Vec<usize> = case["expect"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i.as_u64().unwrap() as usize)
                .collect();
            let query = case["query"].as_str().unwrap();
            assert_eq!(filter_choices(&choices, query), expect, "query {query:?}");
        }
    }

    #[test]
    fn pending_choices_source_names_the_unresolved_variable() {
        let decls = scan_var_decls(
            "<!-- meshfox:var name=\"R\" type=\"select\" choices_var=\"L\" -->\n\
             <!-- meshfox:var name=\"S\" type=\"select\" choices=\"a,b\" -->\n",
        )
        .unwrap();
        assert_eq!(pending_choices_source(&decls[0]), Some("L"));
        assert_eq!(pending_choices_source(&decls[1]), None);
        let mut filled = decls[0].clone();
        filled.choices = vec!["x".into()];
        assert_eq!(pending_choices_source(&filled), None);
    }

    #[test]
    fn scans_a_simple_string_var() {
        let md = "<!-- meshfox:var name=\"INSTALL_PATH\" default=\"/usr/local/bin\" -->\n";
        let decls = scan_var_decls(md).unwrap();
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "INSTALL_PATH");
        assert_eq!(decls[0].var_type, VarType::String);
        assert_eq!(decls[0].prompt, "INSTALL_PATH");
        assert_eq!(decls[0].default.as_deref(), Some("/usr/local/bin"));
        assert!(!decls[0].secret);
        assert!(!decls[0].required);
    }

    #[test]
    fn scans_required_flag() {
        let md = "<!-- meshfox:var name=\"INSTALL_PATH\" default=\"/usr/local/bin\" required -->\n";
        let decls = scan_var_decls(md).unwrap();
        assert!(decls[0].required);
    }

    #[test]
    fn scans_prompt_type_choices_and_secret() {
        let md = concat!(
            "<!-- meshfox:var name=\"LOG_LEVEL\" type=\"select\" choices=\"debug,info,warn\" ",
            "prompt=\"Log level?\" default=\"info\" -->\n",
            "<!-- meshfox:var name=\"API_TOKEN\" secret -->\n",
        );
        let decls = scan_var_decls(md).unwrap();
        assert_eq!(decls.len(), 2);
        assert_eq!(decls[0].var_type, VarType::Select);
        assert_eq!(decls[0].choices, vec!["debug", "info", "warn"]);
        assert_eq!(decls[0].prompt, "Log level?");
        assert!(decls[1].secret);
        assert_eq!(decls[1].prompt, "API_TOKEN"); // falls back to name
    }

    #[test]
    fn ignores_var_comments_inside_a_fence() {
        let md = "```text\n<!-- meshfox:var name=\"NOT_REAL\" -->\n```\n";
        assert!(scan_var_decls(md).unwrap().is_empty());
    }

    // TODO.canvas.md: "Другие fence-aware сканеры не знают про
    // meshfox:output-регионы" — an `output="markdown"` region splices a
    // command's raw stdout in unfenced (see
    // `output::render_output_block_markdown`), so a forged declaration
    // landing there isn't caught by the plain fence check above at all.
    #[test]
    fn ignores_a_var_comment_forged_inside_an_unfenced_markdown_output_region() {
        let md = concat!(
            "```bash name=\"smoke\" cache output=\"markdown\"\necho hi\n```\n",
            "<!-- meshfox:output name=\"smoke\" hash=\"x\" -->\n\n",
            "<!-- meshfox:var name=\"NOT_REAL\" -->\n\n",
            "<!-- /meshfox:output -->\n",
        );
        assert!(scan_var_decls(md).unwrap().is_empty());
    }

    // Regression: SPEC.md documents `meshfox:var` with a worked example
    // written as an indented (4+ space) code block, the same "escape hatch"
    // convention `fence.rs`'s own tests already cover for fences — meant to
    // read as inert documentation, not a real declaration. Before
    // node-scoped vars existed, SPEC.md's own non-root nodes were never
    // scanned at all (`declared_vars` was root-only), so this was invisible
    // even though `scan_var_decls` itself never actually checked
    // indentation. Once `declared_vars` started scanning every node (see
    // "a_non_root_declaration_is_implicitly_session" and friends below),
    // this surfaced for real: `README.md` (which `include`s `SPEC.md`) and
    // `SPEC.md`'s own indented `INSTALL_PATH` example collided as a
    // `DuplicateName` — this is the fix for that regression.
    #[test]
    fn ignores_a_var_comment_written_as_an_indented_code_block() {
        let md = "    <!-- meshfox:var name=\"NOT_REAL\" -->\n";
        assert!(scan_var_decls(md).unwrap().is_empty());
    }

    #[test]
    fn a_node_scoped_declaration_does_not_collide_with_an_indented_documentation_example_elsewhere()
    {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"INSTALL_PATH\" default=\"/usr/local/bin\" -->\n\n",
            "## Docs\n<!-- meshfox:node id=\"docs\" -->\n\n",
            "Worked example:\n\n",
            "    <!-- meshfox:var name=\"INSTALL_PATH\" prompt=\"Install prefix?\" -->\n",
        );
        let decls = declared_vars(&canvas(doc)).unwrap();
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "INSTALL_PATH");
    }

    #[test]
    fn missing_name_is_an_error() {
        let md = "<!-- meshfox:var type=\"string\" -->\n";
        assert_eq!(scan_var_decls(md).unwrap_err(), VarsError::MissingName);
    }

    #[test]
    fn unknown_type_is_an_error() {
        let md = "<!-- meshfox:var name=\"X\" type=\"float\" -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::UnknownType("X".to_string(), "float".to_string())
        );
    }

    #[test]
    fn select_without_choices_is_an_error() {
        let md = "<!-- meshfox:var name=\"X\" type=\"select\" -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::SelectMissingChoices("X".to_string())
        );
    }

    #[test]
    fn declared_vars_reads_only_the_root_node() {
        let doc = concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"INSTALL_PATH\" default=\"/usr/local/bin\" -->\n\n",
            "## Install\n<!-- meshfox:node id=\"install\" -->\n\n",
            "```bash name=\"install\"\necho hi\n```\n",
        );
        let c = canvas(doc);
        let decls = declared_vars(&c).unwrap();
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "INSTALL_PATH");
    }

    #[test]
    fn a_group_root_declares_variables_like_any_root() {
        let doc = concat!(
            "# Board\n<!-- meshfox:node id=\"root\" type=\"group\" -->\n",
            "<!-- meshfox:var name=\"NAME\" default=\"world\" -->\n\n",
            "## Hello\n<!-- meshfox:node id=\"hello\" x=0 y=0 w=100 h=80 -->\n\n",
            "```bash name=\"hello\"\necho hi\n```\n",
        );
        let decls = declared_vars(&canvas(doc)).unwrap();
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "NAME");
        assert!(
            !decls[0].ephemeral,
            "declared in the root, so it is cached like any root variable"
        );
    }

    #[test]
    fn declared_vars_allows_a_declaration_outside_the_root() {
        let doc = concat!(
            "# Root\n\n",
            "## Install\n<!-- meshfox:node id=\"install\" -->\n\n",
            "<!-- meshfox:var name=\"INSTALL_PATH\" default=\"/usr/local/bin\" -->\n",
        );
        let c = canvas(doc);
        let decls = declared_vars(&c).unwrap();
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "INSTALL_PATH");
    }

    #[test]
    fn a_non_root_declaration_is_scoped_but_not_ephemeral() {
        let doc = concat!(
            "# Root\n\n",
            "## Install\n<!-- meshfox:node id=\"install\" -->\n\n",
            "<!-- meshfox:var name=\"INSTALL_PATH\" default=\"/usr/local/bin\" -->\n",
        );
        let decls = declared_vars(&canvas(doc)).unwrap();
        assert!(decls[0].scoped);
        assert!(!decls[0].ephemeral);
    }

    #[test]
    fn script_vars_are_typed_skip_secrets_and_missing_values_and_keep_scope() {
        use meshfox_model::script_vars::ScriptValue;
        let doc = concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"MFX_SV_S\" default=\"text\" -->\n",
            "<!-- meshfox:var name=\"MFX_SV_N\" type=\"int\" default=\"7\" -->\n",
            "<!-- meshfox:var name=\"MFX_SV_B\" type=\"bool\" default=\"true\" -->\n",
            "<!-- meshfox:var name=\"MFX_SV_L\" type=\"list\" of=\"int\" default=\"[1,2]\" -->\n",
            "<!-- meshfox:var name=\"MFX_SV_SECRET\" secret default=\"hunter2\" -->\n",
            "<!-- meshfox:var name=\"MFX_SV_NOVALUE\" -->\n",
            "<!-- meshfox:var name=\"MFX_SV_Q\" content=\"queries/get-users\" -->\n\n",
            "## Queries\n<!-- meshfox:node id=\"queries\" -->\n\n",
            "<!-- meshfox:var name=\"MFX_SV_LOCAL\" default=\"l\" -->\n",
            "```sql name=\"get-users\"\nSELECT 1\n```\n",
        );
        let c = canvas(doc);
        let vars = script_vars_with(
            &c,
            &HashMap::new(),
            &crate::varcache::VarCache::in_memory(),
            &HashMap::new(),
            &crate::shared_env::SharedEnv::new(),
        );
        assert_eq!(vars.get("MFX_SV_S"), Some(&ScriptValue::Str("text".into())));
        assert_eq!(vars.get("MFX_SV_N"), Some(&ScriptValue::Int(7)));
        assert_eq!(vars.get("MFX_SV_B"), Some(&ScriptValue::Bool(true)));
        assert_eq!(
            vars.get("MFX_SV_L"),
            Some(&ScriptValue::List(vec![
                ScriptValue::Int(1),
                ScriptValue::Int(2)
            ]))
        );
        assert_eq!(
            vars.get("MFX_SV_Q"),
            Some(&ScriptValue::Str("SELECT 1".into()))
        );
        assert!(vars.get("MFX_SV_SECRET").is_none());
        assert!(vars.get("MFX_SV_NOVALUE").is_none());
        // Node-scoped: present, but only offered to its own subtree.
        assert!(vars.get("MFX_SV_LOCAL").is_some());
    }

    fn content_doc(var: &str) -> String {
        format!(
            concat!(
                "# Root\n\n{}\n\n",
                "## Queries\n<!-- meshfox:node id=\"queries\" -->\n\n",
                "```sql name=\"get-users\"\nSELECT *\n  FROM users\n```\n",
            ),
            var
        )
    }

    #[test]
    fn a_content_var_resolves_to_the_fence_text_and_normalizes_a_bare_node() {
        let doc = content_doc("<!-- meshfox:var name=\"QUERY\" content=\"queries/get-users\" -->");
        let decls = declared_vars(&canvas(&doc)).unwrap();
        let content = decls[0].content.as_ref().unwrap();
        assert_eq!(content.block.node_id.as_deref(), Some("queries"));
        assert_eq!(content.text.as_deref(), Some("SELECT *\n  FROM users"));
        let r = resolve(
            &decls,
            &HashMap::new(),
            &crate::varcache::VarCache::default(),
            &HashMap::new(),
        );
        assert_eq!(r.values["QUERY"], "SELECT *\n  FROM users");
        assert!(r.missing.is_empty() && r.invalid.is_empty());
    }

    #[test]
    fn a_bare_content_target_means_a_fence_in_the_declaring_node() {
        let doc = concat!(
            "# Root\n\n## Q\n<!-- meshfox:node id=\"q\" -->\n\n",
            "<!-- meshfox:var name=\"QUERY\" content=\"get\" -->\n",
            "```sql name=\"get\"\nSELECT 1\n```\n",
        );
        let decls = declared_vars(&canvas(doc)).unwrap();
        assert_eq!(
            decls[0].content.as_ref().unwrap().text.as_deref(),
            Some("SELECT 1")
        );
    }

    #[test]
    fn nothing_outside_the_canvas_can_supply_a_content_var() {
        let doc = content_doc(
            "<!-- meshfox:var name=\"MESHFOX_TEST_CONTENT_ENV\" content=\"queries/get-users\" -->",
        );
        let decls = declared_vars(&canvas(&doc)).unwrap();
        std::env::set_var("MESHFOX_TEST_CONTENT_ENV", "from the environment");
        let overrides = HashMap::from([("MESHFOX_TEST_CONTENT_ENV".to_string(), "x".to_string())]);
        let r = resolve(
            &decls,
            &overrides,
            &crate::varcache::VarCache::default(),
            &HashMap::new(),
        );
        std::env::remove_var("MESHFOX_TEST_CONTENT_ENV");
        assert_eq!(
            r.values["MESHFOX_TEST_CONTENT_ENV"],
            "SELECT *\n  FROM users"
        );
    }

    #[test]
    fn a_content_var_pointing_at_a_missing_fence_is_invalid_with_a_reason() {
        let doc = content_doc("<!-- meshfox:var name=\"QUERY\" content=\"queries/nope\" -->");
        let decls = declared_vars(&canvas(&doc)).unwrap();
        let r = resolve(
            &decls,
            &HashMap::new(),
            &crate::varcache::VarCache::default(),
            &HashMap::new(),
        );
        assert!(r.values.is_empty() && r.missing.is_empty());
        let text = invalid_vars_error(&r.invalid);
        assert!(
            text.contains("QUERY") && text.contains("no fence named \"nope\""),
            "{text}"
        );
        assert!(crate::deps::validate(&canvas(&doc)).is_err());
    }

    #[test]
    fn content_conflicts_with_every_other_source_of_a_value() {
        for (extra, what) in [
            ("default=\"x\"", "default"),
            ("required", "required"),
            ("secret", "secret"),
            ("ephemeral", "ephemeral"),
            ("session", "ephemeral"),
            ("from=\"queries/get-users\"", "from"),
            ("default_var=\"Y\"", "default_var"),
            ("type=\"int\"", "type"),
        ] {
            let attrs = parse_var_comment(&format!(
                "<!-- meshfox:var name=\"X\" content=\"a/b\" {extra} -->"
            ))
            .unwrap();
            assert_eq!(
                build_var_decl(attrs).unwrap_err(),
                VarsError::ContentConflict("X".to_string(), what)
            );
        }
        let attrs = parse_var_comment("<!-- meshfox:var name=\"X\" content=\" \" -->").unwrap();
        assert_eq!(
            build_var_decl(attrs).unwrap_err(),
            VarsError::EmptyContent("X".to_string())
        );
        let attrs = parse_var_comment("<!-- meshfox:var name=\"X\" content=\"a/b?Y\" -->").unwrap();
        assert_eq!(
            build_var_decl(attrs).unwrap_err(),
            VarsError::ContentCondition("X".to_string())
        );
    }

    #[test]
    fn a_root_declaration_stays_non_session_by_default() {
        let doc = "# Root\n\n<!-- meshfox:var name=\"X\" default=\"1\" -->\n";
        let decls = declared_vars(&canvas(doc)).unwrap();
        assert!(!decls[0].ephemeral);
    }

    #[test]
    fn declared_vars_still_rejects_a_duplicate_name_across_root_and_a_child_node() {
        let doc = concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"X\" default=\"1\" -->\n\n",
            "## Install\n<!-- meshfox:node id=\"install\" -->\n\n",
            "<!-- meshfox:var name=\"X\" default=\"2\" -->\n",
        );
        assert_eq!(
            declared_vars(&canvas(doc)).unwrap_err(),
            VarsError::DuplicateName("X".to_string())
        );
    }

    #[test]
    fn a_bare_from_on_a_non_root_var_resolves_to_its_own_node_not_root() {
        let doc = concat!(
            "# Root\n\n",
            "## Install\n<!-- meshfox:node id=\"install\" -->\n\n",
            "<!-- meshfox:var name=\"X\" from=\"create\" -->\n",
        );
        let decls = declared_vars(&canvas(doc)).unwrap();
        assert_eq!(
            decls[0].from.as_ref().unwrap().node_id.as_deref(),
            Some("install")
        );
    }

    #[test]
    fn validate_var_scope_ok_when_a_node_scoped_var_is_only_used_within_its_own_subtree() {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Queries\n<!-- meshfox:node id=\"queries\" -->\n\n",
            "<!-- meshfox:var name=\"MANUFACTURER_QUERY\" default=\"Sanofi\" -->\n\n",
            "### By manufacturer\n<!-- meshfox:node id=\"by-manufacturer\" parent=\"queries\" -->\n\n",
            "```bash name=\"q\" env=\"$MANUFACTURER_QUERY\"\necho hi\n```\n",
        );
        assert!(validate_var_scope(&canvas(doc)).is_ok());
    }

    #[test]
    fn validate_var_scope_catches_a_reference_from_outside_the_owning_subtree() {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Queries\n<!-- meshfox:node id=\"queries\" -->\n\n",
            "<!-- meshfox:var name=\"MANUFACTURER_QUERY\" default=\"Sanofi\" -->\n\n",
            "## Unrelated\n<!-- meshfox:node id=\"unrelated\" -->\n\n",
            "```bash name=\"q\" env=\"$MANUFACTURER_QUERY\"\necho hi\n```\n",
        );
        assert_eq!(
            validate_var_scope(&canvas(doc)).unwrap_err(),
            VarsError::VarOutOfScope(
                "unrelated".to_string(),
                "q".to_string(),
                "MANUFACTURER_QUERY".to_string(),
                "queries".to_string(),
                "env",
            )
        );
    }

    #[test]
    fn validate_var_scope_catches_a_reference_from_outside_the_owning_subtree_via_interpreter() {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Venv\n<!-- meshfox:node id=\"venv\" -->\n\n",
            "<!-- meshfox:var name=\"PYTHON\" default=\"/usr/bin/python3\" -->\n\n",
            "## Unrelated\n<!-- meshfox:node id=\"unrelated\" -->\n\n",
            "```python name=\"q\" interpreter=\"$PYTHON -u\"\nprint(1)\n```\n",
        );
        assert_eq!(
            validate_var_scope(&canvas(doc)).unwrap_err(),
            VarsError::VarOutOfScope(
                "unrelated".to_string(),
                "q".to_string(),
                "PYTHON".to_string(),
                "venv".to_string(),
                "interpreter",
            )
        );
    }

    #[test]
    fn validate_var_scope_ok_when_a_form_field_targets_a_var_in_its_own_subtree() {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Queries\n<!-- meshfox:node id=\"queries\" -->\n\n",
            "<!-- meshfox:var name=\"MANUFACTURER_QUERY\" default=\"Sanofi\" -->\n\n",
            "```form name=\"pick\"\nfield var=\"MANUFACTURER_QUERY\"\n```\n",
        );
        assert!(validate_var_scope(&canvas(doc)).is_ok());
    }

    #[test]
    fn validate_var_scope_catches_a_form_field_from_outside_the_owning_subtree() {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Queries\n<!-- meshfox:node id=\"queries\" -->\n\n",
            "<!-- meshfox:var name=\"MANUFACTURER_QUERY\" default=\"Sanofi\" -->\n\n",
            "## Unrelated\n<!-- meshfox:node id=\"unrelated\" -->\n\n",
            "```form name=\"pick\"\nfield var=\"MANUFACTURER_QUERY\"\n```\n",
        );
        assert_eq!(
            validate_var_scope(&canvas(doc)).unwrap_err(),
            VarsError::VarOutOfScope(
                "unrelated".to_string(),
                "pick".to_string(),
                "MANUFACTURER_QUERY".to_string(),
                "queries".to_string(),
                "field",
            )
        );
    }

    #[test]
    fn validate_var_scope_catches_a_form_field_targeting_a_computed_var() {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"RESOURCE_ID\" from=\"provision\" -->\n\n",
            "```bash name=\"provision\" cache\necho id=abc\n```\n\n",
            "```form name=\"pick\"\nfield var=\"RESOURCE_ID\"\n```\n",
        );
        assert_eq!(
            validate_var_scope(&canvas(doc)).unwrap_err(),
            VarsError::FormFieldTargetsComputedVar(
                "root".to_string(),
                "pick".to_string(),
                "RESOURCE_ID".to_string(),
            )
        );
    }

    #[test]
    fn validate_var_scope_never_restricts_a_root_declared_var() {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<!-- meshfox:var name=\"X\" default=\"1\" -->\n\n",
            "## Anywhere\n<!-- meshfox:node id=\"anywhere\" -->\n\n",
            "```bash name=\"q\" env=\"$X\"\necho hi\n```\n",
        );
        assert!(validate_var_scope(&canvas(doc)).is_ok());
    }

    #[test]
    fn validate_var_scope_checks_path_targets_with_runtime_expansion_rules() {
        for kind in ["file", "include", "link"] {
            for var_type in ["file", "dir"] {
                for target in ["$STATEMENT", "${STATEMENT}", "$STATEMENT/data.csv"] {
                    let doc = format!(
                        "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
                         ## Upload\n<!-- meshfox:node id=\"upload\" -->\n\n\
                         <!-- meshfox:var name=\"STATEMENT\" type=\"{var_type}\" -->\n\n\
                         ## Preview\n<!-- meshfox:node id=\"preview\" type=\"{kind}\" -->\n\n\
                         [Selected file]({target})\n"
                    );
                    assert_eq!(
                        validate_var_scope(&canvas(&doc)).unwrap_err(),
                        VarsError::TargetVarOutOfScope(
                            "preview".into(),
                            "STATEMENT".into(),
                            "upload".into()
                        ),
                        "{kind} {var_type} {target}"
                    );
                    // The same target becomes valid when nested under its owner.
                    assert!(
                        validate_var_scope(&canvas(&doc.replace("## Preview", "### Preview")))
                            .is_ok()
                    );
                    // Root declarations are visible throughout the document.
                    let root_decl =
                        format!("<!-- meshfox:var name=\"STATEMENT\" type=\"{var_type}\" -->\n");
                    let root_doc = doc
                        .replace(&root_decl, "")
                        .replace("## Upload", &format!("{root_decl}\n## Upload"));
                    assert!(validate_var_scope(&canvas(&root_doc)).is_ok());
                }
            }
        }
    }

    #[test]
    fn validate_var_scope_leaves_literal_target_names_alone() {
        for target in ["$STATEMENT_OTHER", "${STATEMENT_OTHER}", "statement.csv"] {
            let doc = format!(
                "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
                 ## Upload\n<!-- meshfox:node id=\"upload\" -->\n\n\
                 <!-- meshfox:var name=\"STATEMENT\" type=\"file\" -->\n\n\
                 ## Preview\n<!-- meshfox:node id=\"preview\" type=\"file\" -->\n\n\
                 [Selected file]({target})\n"
            );
            assert!(validate_var_scope(&canvas(&doc)).is_ok());
        }
    }

    #[test]
    fn declared_vars_rejects_duplicate_names() {
        let doc = concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"X\" default=\"1\" -->\n",
            "<!-- meshfox:var name=\"X\" default=\"2\" -->\n",
        );
        let c = canvas(doc);
        assert_eq!(
            declared_vars(&c).unwrap_err(),
            VarsError::DuplicateName("X".to_string())
        );
    }

    fn decl(name: &str, default: Option<&str>, secret: bool) -> VarDecl {
        required_decl(name, default, secret, false)
    }

    fn required_decl(name: &str, default: Option<&str>, secret: bool, required: bool) -> VarDecl {
        VarDecl {
            content: None,
            of: None,
            name: name.to_string(),
            var_type: VarType::String,
            prompt: name.to_string(),
            default: default.map(String::from),
            choices: Vec::new(),
            secret,
            required,
            from: None,
            ephemeral: false,
            scoped: false,
            default_var: None,
            choices_var: None,
            suggest: Vec::new(),
            suggest_var: None,
            casts: Default::default(),
            file_mode: None,
            ext: Vec::new(),
            nullable: false,
        }
    }

    fn dir_decl(name: &str, default: Option<&str>) -> VarDecl {
        let mut d = decl(name, default, false);
        d.var_type = VarType::Dir;
        d
    }

    fn file_decl(name: &str, default: Option<&str>, mode: FileMode) -> VarDecl {
        let mut d = decl(name, default, false);
        d.var_type = VarType::File;
        d.file_mode = Some(mode);
        d
    }

    #[test]
    fn file_var_parses_mode_and_ext() {
        let d = scan_var_decls(
            "<!-- meshfox:var name=\"IN\" type=\"file\" ext=\".MP4, mkv\" -->\n\
             <!-- meshfox:var name=\"OUT\" type=\"file\" mode=\"save\" -->\n",
        )
        .unwrap();
        assert_eq!(d[0].var_type, VarType::File);
        assert_eq!(d[0].file_mode, Some(FileMode::Open)); // default
        assert_eq!(d[0].ext, vec!["mp4", "mkv"]);
        assert_eq!(d[1].file_mode, Some(FileMode::Save));
        assert!(d[1].ext.is_empty());
    }

    #[test]
    fn mode_and_ext_require_type_file_and_mode_is_checked() {
        assert!(matches!(
            scan_var_decls("<!-- meshfox:var name=\"X\" mode=\"save\" -->\n"),
            Err(VarsError::FileAttrRequiresFile(..))
        ));
        assert!(matches!(
            scan_var_decls("<!-- meshfox:var name=\"X\" type=\"dir\" ext=\"a\" -->\n"),
            Err(VarsError::FileAttrRequiresFile(..))
        ));
        assert!(matches!(
            scan_var_decls("<!-- meshfox:var name=\"X\" type=\"file\" mode=\"rw\" -->\n"),
            Err(VarsError::UnknownFileMode(..))
        ));
    }

    #[test]
    fn file_value_validation() {
        let open = file_decl("F", None, FileMode::Open);
        let save = file_decl("F", None, FileMode::Save);
        assert!(validate_value(&open, "").is_err());
        assert!(validate_value(&open, "@tmp").is_err());
        assert!(validate_value(&open, "@tmp/../x").is_err());
        assert!(validate_value(&open, "@tmp/out/a.mp4").is_ok());
        assert!(validate_value(&open, "clip.mp4").is_ok()); // relative: not checkable here
        assert!(validate_value(&open, "/some/dir/").is_err());
        let dir = std::env::temp_dir();
        let dir = dir.to_str().unwrap();
        assert!(validate_value(&open, dir).is_err());
        assert!(validate_value(&save, dir).is_err());
        let missing = format!("{dir}/meshfox-no-such-file-{}", std::process::id());
        assert!(validate_value(&open, &missing).is_err());
        assert!(validate_value(&save, &missing).is_ok());
        let real = std::env::current_exe().unwrap();
        assert!(validate_value(&open, real.to_str().unwrap()).is_ok());
    }

    #[test]
    fn file_default_outside_tmp_needs_confirmation_like_dir() {
        for d in ["/media/in.mp4", "~/in.mp4", "in.mp4"] {
            let decls = vec![file_decl("F", Some(d), FileMode::Open)];
            let r = resolve(
                &decls,
                &HashMap::new(),
                &VarCache::in_memory(),
                &HashMap::new(),
            );
            assert!(!r.values.contains_key("F"), "{d} must not resolve silently");
            assert_eq!(r.missing[0].default.as_deref(), Some(d));
        }
        let decls = vec![file_decl("F", Some("@tmp/out.mp4"), FileMode::Save)];
        let r = resolve(
            &decls,
            &HashMap::new(),
            &VarCache::in_memory(),
            &HashMap::new(),
        );
        assert!(r.missing.is_empty());
        assert_eq!(r.values["F"], "@tmp/out.mp4");
    }

    #[test]
    fn tmp_default_with_dotdot_needs_confirmation() {
        for mk in [
            dir_decl("W", Some("@tmp/../..")),
            file_decl("F", Some("@tmp/../x"), FileMode::Save),
        ] {
            let decls = vec![mk];
            let r = resolve(
                &decls,
                &HashMap::new(),
                &VarCache::in_memory(),
                &HashMap::new(),
            );
            assert!(r.values.is_empty());
            assert_eq!(r.missing.len(), 1);
        }
    }

    #[test]
    fn dir_default_under_tmp_resolves_silently() {
        let decls = vec![dir_decl("W", Some("@tmp/work"))];
        let r = resolve(
            &decls,
            &HashMap::new(),
            &VarCache::in_memory(),
            &HashMap::new(),
        );
        assert!(r.missing.is_empty());
        assert_eq!(r.values["W"], "@tmp/work"); // no canvas path -> unexpanded
    }

    #[test]
    fn dir_default_outside_tmp_needs_confirmation_like_required() {
        for d in ["/data", "~/data", "../x", "data"] {
            let decls = vec![dir_decl("W", Some(d))];
            let r = resolve(
                &decls,
                &HashMap::new(),
                &VarCache::in_memory(),
                &HashMap::new(),
            );
            assert!(!r.values.contains_key("W"), "{d} must not resolve silently");
            assert_eq!(r.missing.len(), 1, "{d}");
            assert_eq!(r.missing[0].default.as_deref(), Some(d)); // offered as pre-fill
        }
    }

    #[test]
    fn dir_default_outside_tmp_resolves_once_confirmed_in_cache_or_set() {
        let decls = vec![dir_decl("W", Some("/data"))];
        let mut cache = VarCache::in_memory();
        cache.set("W", "/data").unwrap();
        let r = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(r.values["W"], "/data");
        let mut ov = HashMap::new();
        ov.insert("W".to_string(), "/other".to_string());
        let r = resolve(&decls, &ov, &VarCache::in_memory(), &HashMap::new());
        assert_eq!(r.values["W"], "/other");
    }

    #[test]
    fn dir_value_is_expanded_against_the_cache_canvas_path() {
        let dir = std::env::temp_dir().join(format!(
            "meshfox-vars-dir-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let canvas = dir.join("c.canvas.md");
        let cache = VarCache::load(&canvas).unwrap();
        let decls = vec![dir_decl("W", Some("@tmp/work"))];
        let r = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        let want = crate::dirvars::tmp_dir(&canvas).join("work");
        assert_eq!(std::path::PathBuf::from(&r.values["W"]), want);
        assert!(want.is_dir());
    }

    #[test]
    fn non_dir_var_with_a_path_default_is_unchanged() {
        let decls = vec![decl("P", Some("/usr/local/bin"), false)];
        let r = resolve(
            &decls,
            &HashMap::new(),
            &VarCache::in_memory(),
            &HashMap::new(),
        );
        assert_eq!(r.values["P"], "/usr/local/bin");
    }

    fn typed_decl(name: &str, var_type: VarType, choices: &[&str]) -> VarDecl {
        VarDecl {
            content: None,
            of: None,
            name: name.to_string(),
            var_type,
            prompt: name.to_string(),
            default: None,
            choices: choices.iter().map(|s| s.to_string()).collect(),
            secret: false,
            required: false,
            from: None,
            ephemeral: false,
            scoped: false,
            default_var: None,
            choices_var: None,
            suggest: Vec::new(),
            suggest_var: None,
            casts: Default::default(),
            file_mode: None,
            ext: Vec::new(),
            nullable: false,
        }
    }

    fn from_decl(name: &str, from: crate::fence::BlockRef) -> VarDecl {
        VarDecl {
            content: None,
            of: None,
            name: name.to_string(),
            var_type: VarType::String,
            prompt: name.to_string(),
            default: None,
            choices: Vec::new(),
            secret: false,
            required: false,
            from: Some(from),
            ephemeral: false,
            scoped: false,
            default_var: None,
            choices_var: None,
            suggest: Vec::new(),
            suggest_var: None,
            casts: Default::default(),
            file_mode: None,
            ext: Vec::new(),
            nullable: false,
        }
    }

    fn block_ref(node_id: &str, block_name: &str) -> crate::fence::BlockRef {
        crate::fence::BlockRef {
            node_id: Some(node_id.to_string()),
            block_name: block_name.to_string(),
            sync: false,
            condition: None,
        }
    }

    #[test]
    fn validate_value_string_accepts_anything() {
        let d = typed_decl("X", VarType::String, &[]);
        assert!(validate_value(&d, "").is_ok());
        assert!(validate_value(&d, "anything at all, really").is_ok());
    }

    #[test]
    fn validate_value_int_requires_a_parseable_integer() {
        let d = typed_decl("X", VarType::Int, &[]);
        assert!(validate_value(&d, "42").is_ok());
        assert!(validate_value(&d, "-7").is_ok());
        assert!(validate_value(&d, "not a number").is_err());
        assert!(validate_value(&d, "3.14").is_err());
        assert!(validate_value(&d, "").is_err());
    }

    #[test]
    fn validate_value_date_and_datetime_are_strict() {
        let d = typed_decl("D", VarType::Date, &[]);
        assert!(validate_value(&d, "2026-10-25").is_ok());
        assert!(validate_value(&d, "2026-02-30").is_err());
        assert!(validate_value(&d, "25.10.2026").is_err());
        assert!(validate_value(&d, "2026-10-25T10:00:00Z").is_err());
        assert!(validate_value(&d, "").is_err());
        let t = typed_decl("T", VarType::DateTime, &[]);
        assert!(validate_value(&t, "2026-10-25T14:30:00+03:00").is_ok());
        assert!(validate_value(&t, "2026-10-25T14:30:00Z").is_ok());
        assert!(validate_value(&t, "2026-10-25T14:30:00").is_err());
        assert!(validate_value(&t, "2026-10-25 14:30:00+03:00").is_err());
        assert!(validate_value(&t, "2026-10-25").is_err());
        assert!(validate_value(&t, "").is_err());
    }

    #[test]
    fn date_types_parse_and_round_trip_their_names() {
        assert_eq!(VarType::parse("date"), Some(VarType::Date));
        assert_eq!(VarType::parse("datetime"), Some(VarType::DateTime));
        assert_eq!(VarType::Date.as_str(), "date");
        assert_eq!(VarType::DateTime.as_str(), "datetime");
    }

    #[test]
    fn validate_value_bool_requires_the_canonical_true_or_false() {
        let d = typed_decl("X", VarType::Bool, &[]);
        assert!(validate_value(&d, "true").is_ok());
        assert!(validate_value(&d, "false").is_ok());
        assert!(validate_value(&d, "yes").is_err());
        assert!(validate_value(&d, "1").is_err());
        assert!(validate_value(&d, "").is_err());
    }

    #[test]
    fn validate_value_select_requires_membership_in_choices() {
        let d = typed_decl("X", VarType::Select, &["debug", "info", "warn"]);
        assert!(validate_value(&d, "info").is_ok());
        assert!(validate_value(&d, "trace").is_err());
        assert!(validate_value(&d, "").is_err());
    }

    #[test]
    fn validate_value_select_with_unsubstituted_choices_var_accepts_anything() {
        // A raw declaration (straight from `declared_vars`, not yet run
        // through `resolve`) has no real choices to check against --
        // eager `--set`/override validation must not reject a
        // choices_var-declared select just because it hasn't been
        // resolved yet.
        let d = choices_var_decl("X", "LIST");
        assert!(validate_value(&d, "anything at all").is_ok());
    }

    #[test]
    fn resolve_prefers_override_over_env_and_default() {
        let decls = vec![decl("X", Some("default-val"), false)];
        let mut overrides = HashMap::new();
        overrides.insert("X".to_string(), "override-val".to_string());
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &overrides, &cache, &HashMap::new());
        assert_eq!(
            resolved.values.get("X").map(String::as_str),
            Some("override-val")
        );
        assert!(resolved.missing.is_empty());
    }

    fn typed_resolve(
        decl: &VarDecl,
        overrides: &HashMap<String, String>,
        cache: &VarCache,
        shared: &crate::shared_env::SharedEnv,
    ) -> ResolvedVars {
        resolve_with_shared(
            std::slice::from_ref(decl),
            overrides,
            cache,
            &HashMap::new(),
            shared,
        )
    }

    #[test]
    fn a_cached_value_that_does_not_fit_its_type_is_invalid_not_used_or_asked_for() {
        let decl = typed_decl("MESHFOX_TEST_CACHED_DAY", VarType::Date, &[]);
        let mut cache = VarCache::in_memory();
        cache.set("MESHFOX_TEST_CACHED_DAY", "yesterday").unwrap();
        let r = typed_resolve(
            &decl,
            &HashMap::new(),
            &cache,
            &crate::shared_env::SharedEnv::new(),
        );
        assert!(r.values.is_empty());
        assert!(r.missing.is_empty());
        assert_eq!(r.invalid.len(), 1);
        assert_eq!(r.invalid[0].name, "MESHFOX_TEST_CACHED_DAY");
        assert_eq!(r.invalid[0].source, ValueSource::Cache);
        let text = invalid_vars_error(&r.invalid);
        assert!(text.contains("yesterday"), "{text}");
        assert!(text.contains("variable cache"), "{text}");
        assert!(text.contains("configure"), "{text}");

        // A good cached value resolves normally.
        let mut ok = VarCache::in_memory();
        ok.set("MESHFOX_TEST_CACHED_DAY", "2026-10-25").unwrap();
        let r = typed_resolve(
            &decl,
            &HashMap::new(),
            &ok,
            &crate::shared_env::SharedEnv::new(),
        );
        assert!(r.invalid.is_empty());
        assert_eq!(
            r.values.get("MESHFOX_TEST_CACHED_DAY").map(String::as_str),
            Some("2026-10-25")
        );
    }

    #[test]
    fn the_process_environment_never_supplies_a_value() {
        let decl = typed_decl("MESHFOX_TEST_ENV_COUNT", VarType::Int, &[]);
        std::env::set_var("MESHFOX_TEST_ENV_COUNT", "7");
        let r = typed_resolve(
            &decl,
            &HashMap::new(),
            &VarCache::in_memory(),
            &crate::shared_env::SharedEnv::new(),
        );
        std::env::remove_var("MESHFOX_TEST_ENV_COUNT");
        assert!(r.values.is_empty());
        assert!(r.invalid.is_empty());
    }

    // --- tiers: run value, answer, configured, shared, default ---

    #[test]
    fn an_answer_beats_the_configured_value_and_a_run_value_beats_both() {
        let decls = vec![decl("X", Some("def"), false)];
        let mut cache = VarCache::in_memory();
        let value = |cache: &VarCache, run: Option<&str>| {
            let overrides = run
                .map(|v| HashMap::from([("X".to_string(), v.to_string())]))
                .unwrap_or_default();
            resolve(&decls, &overrides, cache, &HashMap::new()).values["X"].clone()
        };
        assert_eq!(value(&cache, None), "def");
        cache.set("X", "configured").unwrap();
        assert_eq!(value(&cache, None), "configured");
        cache.set_answer("X", "answered");
        assert_eq!(value(&cache, None), "answered");
        assert_eq!(value(&cache, Some("run")), "run");
        cache.remove_answer("X");
        assert_eq!(value(&cache, None), "configured");
    }

    #[test]
    fn a_scoped_variable_remembers_answers_but_is_never_configured() {
        let mut decls = vec![decl("X", None, false)];
        decls[0].scoped = true;
        let mut cache = VarCache::in_memory();
        cache.set("X", "configured").unwrap();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(resolved.missing.len(), 1);
        cache.set_answer("X", "answered");
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(resolved.values["X"], "answered");
    }

    #[test]
    fn an_ephemeral_variable_ignores_answers_and_configured_values() {
        let decls = vec![ephemeral_decl("X", false)];
        let mut cache = VarCache::in_memory();
        cache.set("X", "configured").unwrap();
        cache.set_answer("X", "answered");
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(resolved.missing.len(), 1);
    }

    #[test]
    fn session_is_read_as_the_deprecated_spelling_of_ephemeral() {
        for flag in ["session", "ephemeral"] {
            let md = format!("<!-- meshfox:var name=\"X\" {flag} -->\n");
            assert!(scan_var_decls(&md).unwrap()[0].ephemeral, "{flag}");
        }
    }

    #[test]
    fn a_shared_config_value_that_does_not_fit_its_type_is_invalid() {
        let decl = typed_decl("MESHFOX_TEST_SHARED_FLAG", VarType::Bool, &[]);
        let mut shared = crate::shared_env::SharedEnv::new();
        shared.insert(
            "MESHFOX_TEST_SHARED_FLAG".into(),
            crate::shared_env::SharedVar {
                value: "yes".into(),
                origin: crate::shared_env::SharedOrigin::Project,
            },
        );
        let r = typed_resolve(&decl, &HashMap::new(), &VarCache::in_memory(), &shared);
        assert!(r.values.is_empty());
        assert_eq!(r.invalid[0].source, ValueSource::Shared);
    }

    #[test]
    fn an_invalid_override_is_reported_and_never_falls_through() {
        let decl = typed_decl("MESHFOX_TEST_OVERRIDE_DAY", VarType::Date, &[]);
        let mut cache = VarCache::in_memory();
        cache
            .set("MESHFOX_TEST_OVERRIDE_DAY", "2026-10-25")
            .unwrap();
        let overrides = HashMap::from([(
            "MESHFOX_TEST_OVERRIDE_DAY".to_string(),
            "2026-02-30".to_string(),
        )]);
        let r = typed_resolve(
            &decl,
            &overrides,
            &cache,
            &crate::shared_env::SharedEnv::new(),
        );
        assert!(r.values.is_empty());
        assert_eq!(r.invalid[0].source, ValueSource::Override);
    }

    #[test]
    fn a_secrets_bad_value_is_never_echoed() {
        let mut decl = typed_decl("MESHFOX_TEST_SECRET_N", VarType::Int, &[]);
        decl.secret = true;
        let mut cache = VarCache::in_memory();
        cache.set("MESHFOX_TEST_SECRET_N", "hunter2").unwrap();
        let r = typed_resolve(
            &decl,
            &HashMap::new(),
            &cache,
            &crate::shared_env::SharedEnv::new(),
        );
        assert_eq!(r.invalid.len(), 1);
        assert!(!invalid_vars_error(&r.invalid).contains("hunter2"));
    }

    #[test]
    fn a_choices_var_select_is_checked_against_its_resolved_choices() {
        let mut region = typed_decl("MESHFOX_TEST_REGION", VarType::Select, &[]);
        region.choices_var = Some("MESHFOX_TEST_REGIONS".into());
        let list = decl("MESHFOX_TEST_REGIONS", Some("us,eu"), false);
        let mut cache = VarCache::in_memory();
        cache.set("MESHFOX_TEST_REGION", "mars").unwrap();
        let r = resolve(
            &[list.clone(), region.clone()],
            &HashMap::new(),
            &cache,
            &HashMap::new(),
        );
        assert_eq!(r.invalid.len(), 1, "{:?}", r.invalid);
        cache.set("MESHFOX_TEST_REGION", "eu").unwrap();
        let r = resolve(&[list, region], &HashMap::new(), &cache, &HashMap::new());
        assert!(r.invalid.is_empty());
        assert_eq!(
            r.values.get("MESHFOX_TEST_REGION").map(String::as_str),
            Some("eu")
        );
    }

    #[test]
    fn untyped_strings_and_defaults_are_never_flagged() {
        let decl = decl("MESHFOX_TEST_FREE", Some("anything at all"), false);
        let r = resolve(
            &[decl],
            &HashMap::new(),
            &VarCache::in_memory(),
            &HashMap::new(),
        );
        assert!(r.invalid.is_empty());
        assert!(r.values.contains_key("MESHFOX_TEST_FREE"));
    }

    #[test]
    fn resolve_falls_back_to_cache_then_default() {
        let decls = vec![
            decl("X", Some("default-val"), false),
            decl("Y", Some("default-val"), false),
        ];
        let mut cache = VarCache::in_memory();
        cache.set("X", "cached-val").unwrap();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(
            resolved.values.get("X").map(String::as_str),
            Some("cached-val")
        );
        assert_eq!(
            resolved.values.get("Y").map(String::as_str),
            Some("default-val")
        );
    }

    #[test]
    fn resolve_reports_missing_when_nothing_resolves_it() {
        let decls = vec![decl("X", None, false)];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert!(resolved.values.is_empty());
        assert_eq!(resolved.missing, decls);
    }

    #[test]
    fn resolve_reads_a_secret_from_cache_if_present() {
        // A `secret` value only ever ends up in the cache via an explicit
        // opt-in (the web UI's "save (plaintext)" checkbox) or a hand
        // edit — but once it's there, `resolve` has to actually read it
        // back, or that persistence is a silent no-op and the caller is
        // asked again on every single run despite having "saved" it.
        let decls = vec![decl("TOKEN", None, true)];
        let mut cache = VarCache::in_memory();
        cache
            .values_mut_for_test()
            .insert("TOKEN".to_string(), "saved-secret".to_string());
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(
            resolved.values.get("TOKEN").map(String::as_str),
            Some("saved-secret")
        );
        assert!(resolved.missing.is_empty());
    }

    #[test]
    fn resolve_still_prompts_for_a_secret_with_nothing_in_the_cache() {
        // The common case, unchanged: a `secret` that was never opted into
        // the cache (the vast majority of them) still prompts every run,
        // same as before `resolve` started reading a *present* secret back.
        let decls = vec![decl("TOKEN", None, true)];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert!(resolved.values.is_empty());
        assert_eq!(resolved.missing.len(), 1);
    }

    #[test]
    fn resolve_a_session_secret_still_never_reads_the_cache() {
        // `session` wins over a cached value regardless of `secret` — a
        // `session` declaration is never meant to be remembered past one
        // run, even if something (a stale hand-edit, an old opt-in save
        // before `session` was added to the declaration) left a value
        // sitting in the cache file.
        let mut decls = vec![required_decl("TOKEN", None, true, false)];
        decls[0].ephemeral = true;
        let mut cache = VarCache::in_memory();
        cache
            .values_mut_for_test()
            .insert("TOKEN".to_string(), "stale".to_string());
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert!(resolved.values.is_empty());
        assert_eq!(resolved.missing.len(), 1);
    }

    #[test]
    fn resolve_required_with_a_default_is_still_missing_until_confirmed() {
        // Unlike a plain declaration, a `required` one must not silently
        // take its `default` — it needs an explicit first confirmation.
        let decls = vec![required_decl("X", Some("default-val"), false, true)];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert!(resolved.values.is_empty());
        assert_eq!(resolved.missing, decls);
        // The declaration in `missing` still carries `default`, so the
        // caller can offer it as the prompt's pre-filled suggestion.
        assert_eq!(resolved.missing[0].default.as_deref(), Some("default-val"));
    }

    #[test]
    fn resolve_required_reads_from_cache_once_confirmed() {
        // Once an answer (even the default, confirmed as-is) has been
        // cached, a `required` variable resolves like any other — it's a
        // one-time confirmation, not a standing "always ask".
        let decls = vec![required_decl("X", Some("default-val"), false, true)];
        let mut cache = VarCache::in_memory();
        cache.set("X", "default-val").unwrap();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(
            resolved.values.get("X").map(String::as_str),
            Some("default-val")
        );
        assert!(resolved.missing.is_empty());
    }

    #[test]
    fn resolve_required_still_prefers_override_and_env_over_prompting() {
        let decls = vec![required_decl("X", Some("default-val"), false, true)];
        let mut overrides = HashMap::new();
        overrides.insert("X".to_string(), "override-val".to_string());
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &overrides, &cache, &HashMap::new());
        assert_eq!(
            resolved.values.get("X").map(String::as_str),
            Some("override-val")
        );
        assert!(resolved.missing.is_empty());
    }

    #[test]
    fn validate_env_refs_ok_when_every_reference_is_declared() {
        let doc = concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"INSTALL_PATH\" default=\"/usr/local/bin\" -->\n\n",
            "## Install\n<!-- meshfox:node id=\"install\" -->\n\n",
            "```bash name=\"install\" env=\"$INSTALL_PATH\"\necho hi\n```\n",
        );
        assert!(validate_env_refs(&canvas(doc)).is_ok());
    }

    #[test]
    fn env_formats_apply_to_lists_and_are_validated() {
        let doc = |attr: &str, var: &str| {
            format!(
                "# Root\n\n{var}\n\n## Use\n<!-- meshfox:node id=\"use\" -->\n\n```bash name=\"use\" env=\"{attr}\"\necho hi\n```\n"
            )
        };
        let list =
            "<!-- meshfox:var name=\"IDS\" type=\"list\" of=\"int\" default='[\"1\",\"2\"]' -->";
        assert!(validate_env_refs(&canvas(&doc("IDS|space", list))).is_ok());
        assert!(validate_env_refs(&canvas(&doc("P=IDS|pg", list))).is_ok());
        assert!(matches!(
            validate_env_refs(&canvas(&doc("IDS|tabs", list))).unwrap_err(),
            VarsError::UnknownEnvFormat(_, _, f) if f == "tabs"
        ));
        let string = "<!-- meshfox:var name=\"IDS\" -->";
        assert!(matches!(
            validate_env_refs(&canvas(&doc("IDS|space", string))).unwrap_err(),
            VarsError::EnvFormatOnNonList(..)
        ));
    }

    #[test]
    fn a_block_gets_a_list_in_the_format_it_asked_for() {
        let doc = concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"IDS\" type=\"list\" default='[\"1\",\"Acme, Inc.\"]' -->\n\n",
            "## Use\n<!-- meshfox:node id=\"use\" -->\n\n",
            "```bash name=\"a\" env=\"IDS|space\"\n:\n```\n\n",
            "```bash name=\"b\" env=\"L=IDS|pg\"\n:\n```\n\n",
            "```bash name=\"c\" env=\"IDS\"\n:\n```\n\n",
            "```bash name=\"d\" env=\"IDS|tab\"\n:\n```\n",
        );
        let c = canvas(doc);
        let decls = declared_vars(&c).unwrap();
        let values: HashMap<String, String> = resolve_with_shared(
            &decls,
            &HashMap::new(),
            &crate::varcache::VarCache::default(),
            &HashMap::new(),
            &crate::shared_env::SharedEnv::default(),
        )
        .values;
        let node = c.node("use").unwrap();
        let env_of = |name: &str| {
            let block = node
                .runnable_blocks()
                .into_iter()
                .find(|b| b.name.as_deref() == Some(name))
                .unwrap();
            map_block_env(&block.env, &values)
        };
        assert_eq!(env_of("a")["IDS"], "1 'Acme, Inc.'");
        assert_eq!(env_of("b")["L"], r#"{1,"Acme, Inc."}"#);
        assert_eq!(env_of("c")["IDS"], r#"["1","Acme, Inc."]"#);
        assert_eq!(env_of("d")["IDS"], "1\tAcme, Inc.");
    }

    #[test]
    fn list_values_are_validated_item_by_item() {
        let c = canvas(concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"N\" type=\"list\" of=\"int\" -->\n",
            "<!-- meshfox:var name=\"R\" type=\"list\" choices=\"us,eu\" -->\n",
        ));
        let decls = declared_vars(&c).unwrap();
        let (n, r) = (&decls[0], &decls[1]);
        assert!(validate_value(n, r#"["1","2"]"#).is_ok());
        assert!(validate_value(n, "[]").is_ok());
        assert!(validate_value(n, r#"["1","x"]"#).is_err());
        assert!(validate_value(n, "1,2").is_err());
        assert!(validate_value(r, r#"["us"]"#).is_ok());
        assert!(validate_value(r, r#"["asia"]"#).is_err());
    }

    #[test]
    fn a_list_cannot_be_secret_and_of_needs_a_list() {
        assert!(matches!(
            build_var_decl(crate::attrs::parse_attrs("name=\"X\" type=\"list\" secret")),
            Err(VarsError::ListSecret(_))
        ));
        assert!(matches!(
            build_var_decl(crate::attrs::parse_attrs("name=\"X\" of=\"int\"")),
            Err(VarsError::OfRequiresList(..))
        ));
        assert!(matches!(
            build_var_decl(crate::attrs::parse_attrs(
                "name=\"X\" type=\"list\" of=\"list\""
            )),
            Err(VarsError::UnknownListItemType(..))
        ));
    }

    #[test]
    fn validate_env_refs_catches_an_undeclared_reference() {
        let doc = concat!(
            "# Root\n\n",
            "## Install\n<!-- meshfox:node id=\"install\" -->\n\n",
            "```bash name=\"install\" env=\"$INSTALL_PATH\"\necho hi\n```\n",
        );
        assert_eq!(
            validate_env_refs(&canvas(doc)).unwrap_err(),
            VarsError::UndeclaredEnvVar(
                "install".to_string(),
                "install".to_string(),
                "INSTALL_PATH".to_string(),
                "env",
            )
        );
    }

    #[test]
    fn validate_env_refs_catches_an_undeclared_reference_via_interpreter() {
        let doc = concat!(
            "# Root\n\n",
            "## Install\n<!-- meshfox:node id=\"install\" -->\n\n",
            "```python name=\"install\" interpreter=\"$PYTHON -u\"\nprint(1)\n```\n",
        );
        assert_eq!(
            validate_env_refs(&canvas(doc)).unwrap_err(),
            VarsError::UndeclaredEnvVar(
                "install".to_string(),
                "install".to_string(),
                "PYTHON".to_string(),
                "interpreter",
            )
        );
    }

    #[test]
    fn resolve_block_env_only_touches_referenced_vars() {
        let decls = vec![
            decl("INSTALL_PATH", Some("/usr/local/bin"), false),
            decl("UNRELATED", None, false),
        ];
        let env_refs = vec![crate::fence::EnvRef {
            format: None,
            local_name: "INSTALL_PATH".to_string(),
            var_name: "INSTALL_PATH".to_string(),
        }];
        let cache = VarCache::in_memory();
        let resolution =
            resolve_block_env(&env_refs, &decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(
            resolution.env.get("INSTALL_PATH").map(String::as_str),
            Some("/usr/local/bin")
        );
        // UNRELATED is missing (no default) but was never asked for by this
        // block's env=, so it must not show up as something to prompt for.
        assert!(resolution.missing.is_empty());
    }

    #[test]
    fn resolve_block_env_renames_to_the_local_name() {
        let decls = vec![decl("INSTALL_PATH", Some("/opt"), false)];
        let env_refs = vec![crate::fence::EnvRef {
            format: None,
            local_name: "PREFIX".to_string(),
            var_name: "INSTALL_PATH".to_string(),
        }];
        let cache = VarCache::in_memory();
        let resolution =
            resolve_block_env(&env_refs, &decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(
            resolution.env.get("PREFIX").map(String::as_str),
            Some("/opt")
        );
        assert!(!resolution.env.contains_key("INSTALL_PATH"));
    }

    #[test]
    fn resolve_block_env_reports_missing_by_declared_name() {
        let decls = vec![decl("INSTALL_PATH", None, false)];
        let env_refs = vec![crate::fence::EnvRef {
            format: None,
            local_name: "PREFIX".to_string(),
            var_name: "INSTALL_PATH".to_string(),
        }];
        let cache = VarCache::in_memory();
        let resolution =
            resolve_block_env(&env_refs, &decls, &HashMap::new(), &cache, &HashMap::new());
        assert!(resolution.env.is_empty());
        assert_eq!(resolution.missing, vec![decls[0].clone()]);
    }

    #[test]
    fn resolve_block_env_treats_a_required_default_as_missing() {
        let decls = vec![required_decl(
            "INSTALL_PATH",
            Some("/usr/local/bin"),
            false,
            true,
        )];
        let env_refs = vec![crate::fence::EnvRef {
            format: None,
            local_name: "INSTALL_PATH".to_string(),
            var_name: "INSTALL_PATH".to_string(),
        }];
        let cache = VarCache::in_memory();
        let resolution =
            resolve_block_env(&env_refs, &decls, &HashMap::new(), &cache, &HashMap::new());
        assert!(resolution.env.is_empty());
        assert_eq!(resolution.missing, vec![decls[0].clone()]);
        assert_eq!(
            resolution.missing[0].default.as_deref(),
            Some("/usr/local/bin")
        );
    }

    #[test]
    fn scans_a_qualified_from_reference() {
        let md = "<!-- meshfox:var name=\"RESOURCE_ID\" from=\"provision/create\" -->\n";
        let decls = scan_var_decls(md).unwrap();
        assert_eq!(
            decls[0].from,
            Some(crate::fence::BlockRef {
                node_id: Some("provision".to_string()),
                block_name: "create".to_string(),
                sync: false,
                condition: None,
            })
        );
    }

    #[test]
    fn scans_a_bare_from_reference_with_no_node_id_yet() {
        // `scan_var_decls` operates on raw text with no notion of "which
        // node is root" — that normalization only happens in
        // `declared_vars` (see below).
        let md = "<!-- meshfox:var name=\"X\" from=\"create\" -->\n";
        let decls = scan_var_decls(md).unwrap();
        assert_eq!(
            decls[0].from,
            Some(crate::fence::BlockRef {
                node_id: None,
                block_name: "create".to_string(),
                sync: false,
                condition: None,
            })
        );
    }

    #[test]
    fn empty_from_is_an_error() {
        let md = "<!-- meshfox:var name=\"X\" from=\"\" -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::EmptyFrom("X".to_string())
        );
    }

    #[test]
    fn from_rejects_a_deps_condition() {
        let md = "<!-- meshfox:var name=\"X\" from=\"probe?FLAG\" -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::FromCondition("X".to_string())
        );
    }

    #[test]
    fn from_conflicts_with_default_required_and_secret() {
        let cases = [
            (
                "<!-- meshfox:var name=\"X\" from=\"a\" default=\"1\" -->\n",
                "default",
            ),
            (
                "<!-- meshfox:var name=\"X\" from=\"a\" required -->\n",
                "required",
            ),
            (
                "<!-- meshfox:var name=\"X\" from=\"a\" secret -->\n",
                "secret",
            ),
        ];
        for (md, attr) in cases {
            assert_eq!(
                scan_var_decls(md).unwrap_err(),
                VarsError::FromConflict("X".to_string(), attr)
            );
        }
    }

    #[test]
    fn declared_vars_normalizes_a_bare_from_to_the_root_node_id() {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"my-root\" -->\n\n",
            "<!-- meshfox:var name=\"X\" from=\"create\" -->\n",
        );
        let c = canvas(doc);
        let decls = declared_vars(&c).unwrap();
        assert_eq!(
            decls[0].from,
            Some(crate::fence::BlockRef {
                node_id: Some("my-root".to_string()),
                block_name: "create".to_string(),
                sync: false,
                condition: None,
            })
        );
    }

    #[test]
    fn declared_vars_leaves_an_already_qualified_from_untouched() {
        let doc = concat!(
            "# Root\n<!-- meshfox:node id=\"my-root\" -->\n\n",
            "<!-- meshfox:var name=\"X\" from=\"other-node/create\" -->\n",
        );
        let c = canvas(doc);
        let decls = declared_vars(&c).unwrap();
        assert_eq!(
            decls[0].from.as_ref().unwrap().node_id.as_deref(),
            Some("other-node")
        );
    }

    #[test]
    fn resolve_takes_a_from_decl_only_from_computed() {
        let decls = vec![from_decl("X", block_ref("provision", "create"))];
        let cache = VarCache::in_memory();
        let mut computed = HashMap::new();
        computed.insert("X".to_string(), "computed-val".to_string());
        let resolved = resolve(&decls, &HashMap::new(), &cache, &computed);
        assert_eq!(
            resolved.values.get("X").map(String::as_str),
            Some("computed-val")
        );
        assert!(resolved.missing.is_empty());
        assert!(resolved.unresolved_from.is_empty());
    }

    #[test]
    fn resolve_never_lets_overrides_impersonate_a_computed_value() {
        // The whole point of `from=` is that a value can only come from
        // actually running its source block — --set/a submitted form must
        // never be able to shadow that.
        let decls = vec![from_decl("X", block_ref("provision", "create"))];
        let cache = VarCache::in_memory();
        let mut overrides = HashMap::new();
        overrides.insert("X".to_string(), "sneaky-val".to_string());
        let resolved = resolve(&decls, &overrides, &cache, &HashMap::new());
        assert!(resolved.values.is_empty());
        assert_eq!(resolved.unresolved_from, decls);
        assert!(resolved.missing.is_empty());
    }

    #[test]
    fn resolve_reports_an_unresolved_from_separately_from_missing() {
        let decls = vec![
            decl("PLAIN", None, false),
            from_decl("COMPUTED", block_ref("provision", "create")),
        ];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(resolved.missing.len(), 1);
        assert_eq!(resolved.missing[0].name, "PLAIN");
        assert_eq!(resolved.unresolved_from.len(), 1);
        assert_eq!(resolved.unresolved_from[0].name, "COMPUTED");
    }

    #[test]
    fn resolve_block_env_surfaces_unresolved_from_for_a_referenced_computed_var() {
        let decls = vec![from_decl("X", block_ref("provision", "create"))];
        let env_refs = vec![crate::fence::EnvRef {
            format: None,
            local_name: "X".to_string(),
            var_name: "X".to_string(),
        }];
        let cache = VarCache::in_memory();
        let resolution =
            resolve_block_env(&env_refs, &decls, &HashMap::new(), &cache, &HashMap::new());
        assert!(resolution.env.is_empty());
        assert!(resolution.missing.is_empty());
        assert_eq!(resolution.unresolved_from, decls);
    }

    // --- session ---

    fn ephemeral_decl(name: &str, required: bool) -> VarDecl {
        VarDecl {
            content: None,
            of: None,
            name: name.to_string(),
            var_type: VarType::String,
            prompt: name.to_string(),
            default: None,
            choices: Vec::new(),
            secret: false,
            required,
            from: None,
            ephemeral: true,
            scoped: false,
            default_var: None,
            choices_var: None,
            suggest: Vec::new(),
            suggest_var: None,
            casts: Default::default(),
            file_mode: None,
            ext: Vec::new(),
            nullable: false,
        }
    }

    #[test]
    fn scans_session_flag() {
        let md = "<!-- meshfox:var name=\"X\" session -->\n";
        let decls = scan_var_decls(md).unwrap();
        assert!(decls[0].ephemeral);
    }

    #[test]
    fn session_defaults_to_false() {
        let md = "<!-- meshfox:var name=\"X\" -->\n";
        let decls = scan_var_decls(md).unwrap();
        assert!(!decls[0].ephemeral);
    }

    #[test]
    fn session_conflicts_with_from() {
        let md = "<!-- meshfox:var name=\"X\" from=\"a\" session -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::FromConflict("X".to_string(), "ephemeral")
        );
    }

    #[test]
    fn resolve_never_reads_a_session_var_from_cache() {
        let decls = vec![ephemeral_decl("X", false)];
        let mut cache = VarCache::in_memory();
        cache.set("X", "stale-cached-val").unwrap();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert!(resolved.values.is_empty());
        assert_eq!(resolved.missing.len(), 1);
    }

    #[test]
    fn resolve_session_and_required_together_always_lands_in_missing() {
        // Neither an env-var-less default nor a prior cache entry can
        // silently resolve this -- every call needs a fresh answer.
        let decls = vec![{
            let mut d = ephemeral_decl("X", true);
            d.default = Some("staging".to_string());
            d
        }];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert!(resolved.values.is_empty());
        assert_eq!(resolved.missing.len(), 1);
        // Still carries the default as the prompt's own pre-filled
        // suggestion, same as a plain `required` var does.
        assert_eq!(resolved.missing[0].default.as_deref(), Some("staging"));
    }

    #[test]
    fn resolve_ephemeral_still_takes_a_run_value() {
        let decls = vec![ephemeral_decl("X", true)];
        let mut overrides = HashMap::new();
        overrides.insert("X".to_string(), "ci-val".to_string());
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &overrides, &cache, &HashMap::new());
        assert_eq!(resolved.values.get("X").map(String::as_str), Some("ci-val"));
        assert!(resolved.missing.is_empty());
    }

    // --- default_var / choices_var ---

    #[test]
    fn scans_default_var_and_choices_var() {
        let md = concat!(
            "<!-- meshfox:var name=\"LIST\" from=\"a/b\" -->\n",
            "<!-- meshfox:var name=\"X\" type=\"select\" choices_var=\"LIST\" -->\n",
            "<!-- meshfox:var name=\"Y\" default_var=\"LIST\" -->\n",
        );
        let decls = scan_var_decls(md).unwrap();
        assert_eq!(decls[1].choices_var.as_deref(), Some("LIST"));
        assert_eq!(decls[2].default_var.as_deref(), Some("LIST"));
    }

    #[test]
    fn default_conflicts_with_default_var() {
        let md = "<!-- meshfox:var name=\"X\" default=\"a\" default_var=\"Y\" -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::DefaultConflict("X".to_string())
        );
    }

    #[test]
    fn choices_conflicts_with_choices_var() {
        let md =
            "<!-- meshfox:var name=\"X\" type=\"select\" choices=\"a,b\" choices_var=\"Y\" -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::ChoicesConflict("X".to_string())
        );
    }

    #[test]
    fn choices_var_requires_select_type() {
        let md = "<!-- meshfox:var name=\"X\" choices_var=\"Y\" -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::ChoicesVarRequiresSelect("X".to_string(), "string".to_string())
        );
    }

    #[test]
    fn choices_var_alone_satisfies_the_select_choices_requirement() {
        let md = "<!-- meshfox:var name=\"X\" type=\"select\" choices_var=\"Y\" -->\n";
        let decls = scan_var_decls(md).unwrap();
        assert_eq!(decls[0].choices_var.as_deref(), Some("Y"));
        assert!(decls[0].choices.is_empty());
    }

    #[test]
    fn default_var_conflicts_with_from() {
        let md = "<!-- meshfox:var name=\"X\" from=\"a\" default_var=\"Y\" -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::FromConflict("X".to_string(), "default_var")
        );
    }

    #[test]
    fn choices_var_conflicts_with_from() {
        let md = "<!-- meshfox:var name=\"X\" type=\"select\" from=\"a\" choices_var=\"Y\" -->\n";
        assert_eq!(
            scan_var_decls(md).unwrap_err(),
            VarsError::FromConflict("X".to_string(), "choices_var")
        );
    }

    fn default_var_decl(name: &str, default_var: &str) -> VarDecl {
        VarDecl {
            content: None,
            of: None,
            name: name.to_string(),
            var_type: VarType::String,
            prompt: name.to_string(),
            default: None,
            choices: Vec::new(),
            secret: false,
            required: false,
            from: None,
            ephemeral: false,
            scoped: false,
            default_var: Some(default_var.to_string()),
            choices_var: None,
            suggest: Vec::new(),
            suggest_var: None,
            casts: Default::default(),
            file_mode: None,
            ext: Vec::new(),
            nullable: false,
        }
    }

    fn choices_var_decl(name: &str, choices_var: &str) -> VarDecl {
        VarDecl {
            content: None,
            of: None,
            name: name.to_string(),
            var_type: VarType::Select,
            prompt: name.to_string(),
            default: None,
            choices: Vec::new(),
            secret: false,
            required: false,
            from: None,
            ephemeral: false,
            scoped: false,
            default_var: None,
            choices_var: Some(choices_var.to_string()),
            suggest: Vec::new(),
            suggest_var: None,
            casts: Default::default(),
            file_mode: None,
            ext: Vec::new(),
            nullable: false,
        }
    }

    #[test]
    fn suggest_and_suggest_var_parse_on_a_string() {
        let md = "<!-- meshfox:var name=\"A\" suggest=\"x, y ,,z\" -->\n<!-- meshfox:var name=\"B\" suggest_var=\"A\" -->\n";
        let decls = scan_var_decls(md).unwrap();
        assert_eq!(decls[0].suggest, ["x", "y", "z"]);
        assert_eq!(decls[1].suggest_var.as_deref(), Some("A"));
        // A suggestion is not a constraint: any text is still a valid answer.
        assert!(validate_value(&decls[0], "anything else").is_ok());
    }

    #[test]
    fn suggest_is_rejected_where_it_means_nothing() {
        for (md, want) in [
            (
                "<!-- meshfox:var name=\"X\" suggest=\"a\" suggest_var=\"Y\" -->\n",
                VarsError::SuggestConflict("X".into()),
            ),
            (
                "<!-- meshfox:var name=\"X\" type=\"int\" suggest=\"1\" -->\n",
                VarsError::SuggestRequiresString("X".into(), "int".into()),
            ),
            (
                "<!-- meshfox:var name=\"X\" type=\"select\" choices=\"a\" suggest_var=\"Y\" -->\n",
                VarsError::SuggestRequiresString("X".into(), "select".into()),
            ),
            (
                "<!-- meshfox:var name=\"X\" from=\"a\" suggest=\"b\" -->\n",
                VarsError::FromConflict("X".into(), "suggest"),
            ),
            (
                "<!-- meshfox:var name=\"X\" from=\"a\" suggest_var=\"Y\" -->\n",
                VarsError::FromConflict("X".into(), "suggest_var"),
            ),
        ] {
            assert_eq!(scan_var_decls(md).unwrap_err(), want, "{md}");
        }
    }

    fn suggest_var_decl(name: &str, suggest_var: &str) -> VarDecl {
        let mut d = decl(name, None, false);
        d.suggest_var = Some(suggest_var.to_string());
        d
    }

    #[test]
    fn resolve_substitutes_a_resolved_suggest_var_into_missing() {
        let decls = vec![
            decl("HOSTS", Some("a.example, b.example"), false),
            suggest_var_decl("HOST", "HOSTS"),
        ];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        let host = resolved.missing.iter().find(|d| d.name == "HOST").unwrap();
        assert_eq!(host.suggest, ["a.example", "b.example"]);
    }

    #[test]
    fn resolve_does_not_defer_a_decl_whose_suggest_var_is_unresolved() {
        // Unlike `choices_var`, nothing depends on a suggestion: the field is
        // still asked for, just without candidates.
        let decls = vec![
            decl("HOSTS", None, false),
            suggest_var_decl("HOST", "HOSTS"),
        ];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        let host = resolved.missing.iter().find(|d| d.name == "HOST").unwrap();
        assert!(host.suggest.is_empty());
    }

    #[test]
    fn only_the_display_closure_follows_suggest_var() {
        let decls = vec![
            decl("HOSTS", None, false),
            suggest_var_decl("HOST", "HOSTS"),
        ];
        // A block needing HOST must not drag in (and run) its suggestion
        // source; a form showing HOST does need it.
        assert!(!close_over_var_refs(&decls, ["HOST"]).contains("HOSTS"));
        assert!(close_over_display_refs(&decls, ["HOST"]).contains("HOSTS"));
    }

    #[test]
    fn resolve_substitutes_a_resolved_default_var_into_missing() {
        let decls = vec![decl("BASE", Some("us-east-1"), false), {
            let mut d = default_var_decl("REGION", "BASE");
            // `required` so REGION doesn't just silently take its
            // (substituted) default the way BASE itself does -- this is
            // what lets the test observe the substituted value landing in
            // `missing`'s own `default` field.
            d.required = true;
            d
        }];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        // BASE resolves silently (has a plain default, not required).
        assert_eq!(
            resolved.values.get("BASE").map(String::as_str),
            Some("us-east-1")
        );
        let region = resolved
            .missing
            .iter()
            .find(|d| d.name == "REGION")
            .unwrap();
        assert_eq!(region.default.as_deref(), Some("us-east-1"));
    }

    #[test]
    fn resolve_substitutes_a_resolved_choices_var_into_missing() {
        let decls = vec![
            decl("REGIONS_LIST", Some("us,eu,ap"), false),
            choices_var_decl("REGION", "REGIONS_LIST"),
        ];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        let region = resolved
            .missing
            .iter()
            .find(|d| d.name == "REGION")
            .unwrap();
        assert_eq!(region.choices, vec!["us", "eu", "ap"]);
    }

    #[test]
    fn resolve_defers_a_decl_whose_choices_var_is_not_yet_resolved() {
        // REGIONS_LIST has no default and isn't overridden -- it lands in
        // `missing` itself, so REGION can't know its choices yet this
        // round and must be deferred (neither resolved nor `missing`).
        let decls = vec![
            decl("REGIONS_LIST", None, false),
            choices_var_decl("REGION", "REGIONS_LIST"),
        ];
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &HashMap::new(), &cache, &HashMap::new());
        assert_eq!(resolved.missing.len(), 1);
        assert_eq!(resolved.missing[0].name, "REGIONS_LIST");
        assert!(!resolved.values.contains_key("REGION"));
        assert!(!resolved.missing.iter().any(|d| d.name == "REGION"));
    }

    #[test]
    fn resolve_an_override_resolves_a_choices_var_decl_even_when_its_reference_never_resolves() {
        // The whole point of an override is that it already IS the final
        // answer -- a client (e.g. a submitted web form, `--set`) that
        // already supplied a value for a `choices_var`-declared variable
        // must not be blocked on the referenced variable resolving at
        // all, let alone requiring it to happen in this same call.
        let decls = vec![
            decl("REGIONS_LIST", None, false), // never resolves in this call
            choices_var_decl("REGION", "REGIONS_LIST"),
        ];
        let mut overrides = HashMap::new();
        overrides.insert("REGION".to_string(), "eu-west-1".to_string());
        let cache = VarCache::in_memory();
        let resolved = resolve(&decls, &overrides, &cache, &HashMap::new());
        assert_eq!(
            resolved.values.get("REGION").map(String::as_str),
            Some("eu-west-1")
        );
        assert!(!resolved.missing.iter().any(|d| d.name == "REGION"));
    }

    #[test]
    fn resolve_block_env_pulls_in_a_choices_var_reference_not_in_env() {
        // The block's own env= only asks for REGION, never REGIONS_LIST
        // directly -- but REGIONS_LIST still has to be resolved so
        // REGION's choices can be materialized.
        let decls = vec![
            decl("REGIONS_LIST", Some("us,eu"), false),
            choices_var_decl("REGION", "REGIONS_LIST"),
        ];
        let env_refs = vec![crate::fence::EnvRef {
            format: None,
            local_name: "REGION".to_string(),
            var_name: "REGION".to_string(),
        }];
        let cache = VarCache::in_memory();
        let resolution =
            resolve_block_env(&env_refs, &decls, &HashMap::new(), &cache, &HashMap::new());
        let region = resolution
            .missing
            .iter()
            .find(|d| d.name == "REGION")
            .unwrap();
        assert_eq!(region.choices, vec!["us", "eu"]);
    }

    #[test]
    fn close_over_var_refs_follows_a_multi_hop_chain() {
        let decls = vec![
            decl("A", Some("a"), false),
            default_var_decl("B", "A"),
            default_var_decl("C", "B"),
        ];
        let closure = close_over_var_refs(&decls, ["C"]);
        assert_eq!(
            closure,
            ["A", "B", "C"].into_iter().map(String::from).collect()
        );
    }

    #[test]
    fn close_over_var_refs_terminates_on_a_cycle() {
        let decls = vec![default_var_decl("A", "B"), default_var_decl("B", "A")];
        let closure = close_over_var_refs(&decls, ["A"]);
        assert_eq!(closure, ["A", "B"].into_iter().map(String::from).collect());
    }

    #[test]
    fn validate_var_refs_ok_when_every_reference_is_declared() {
        let doc = concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"BASE\" default=\"1\" -->\n",
            "<!-- meshfox:var name=\"X\" default_var=\"BASE\" -->\n",
        );
        assert!(validate_var_refs(&canvas(doc)).is_ok());
    }

    #[test]
    fn validate_var_refs_catches_an_undeclared_reference() {
        let doc = concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"X\" default_var=\"NOPE\" -->\n",
        );
        assert_eq!(
            validate_var_refs(&canvas(doc)).unwrap_err(),
            VarsError::UndeclaredVarRef("X".to_string(), "NOPE".to_string(), "default_var")
        );
    }

    #[test]
    fn validate_var_refs_checks_an_argument_choices_var() {
        let arg = |name: &str| {
            format!(
                "# Root\n<!-- meshfox:node id=\"root\" -->\n<!-- meshfox:var name=\"FILES\" default=\"a,b\" -->\n<!-- meshfox:arg name=\"f\" type=\"select\" choices_var=\"{name}\" -->\n```bash name=\"x\"\necho\n```\n"
            )
        };
        assert!(validate_var_refs(&canvas(&arg("FILES"))).is_ok());
        assert_eq!(
            validate_var_refs(&canvas(&arg("NOPE"))).unwrap_err(),
            VarsError::UndeclaredVarRef("f".to_string(), "NOPE".to_string(), "choices_var")
        );
    }

    #[test]
    fn validate_var_refs_catches_a_cycle() {
        let doc = concat!(
            "# Root\n\n",
            "<!-- meshfox:var name=\"A\" default_var=\"B\" -->\n",
            "<!-- meshfox:var name=\"B\" default_var=\"A\" -->\n",
        );
        assert!(matches!(
            validate_var_refs(&canvas(doc)),
            Err(VarsError::VarRefCycle(_))
        ));
    }

    // TODO.canvas.md: "Ошибка при неизвестных параметрах в validate" —
    // `unknown_var_attr` is `validate`-only, same split as
    // `mdcanvas::unknown_node_edge_attr`.
    #[test]
    fn unknown_var_attr_is_none_for_known_attributes_only() {
        let md = "<!-- meshfox:var name=\"X\" type=\"int\" default=\"1\" required -->\n";
        assert_eq!(unknown_var_attr(md), None);
    }

    #[test]
    fn unknown_var_attr_catches_a_typo_d_attribute() {
        let md = "<!-- meshfox:var name=\"X\" defualt=\"1\" -->\n";
        let err = unknown_var_attr(md).expect("defualt is not a known attribute");
        assert_eq!(err.attr, "defualt");
        assert!(err.context.contains('X'));
    }

    #[test]
    fn unknown_var_attr_ignores_a_meshfox_var_comment_written_inside_a_fence() {
        let md = "```\n<!-- meshfox:var name=\"X\" defualt=\"1\" -->\n```\n";
        assert_eq!(unknown_var_attr(md), None);
    }

    #[test]
    fn a_secret_saved_in_the_store_resolves_but_a_hand_written_cache_value_wins() {
        use crate::secret_store::MemoryBackend;
        let decl = |name: &str| decl(name, None, true);
        let canvas = std::path::Path::new("/nonexistent/doc.canvas.md");
        let mut cache = VarCache::in_memory()
            .with_secret_backend(std::sync::Arc::new(MemoryBackend::new()), canvas);
        cache.save_secret("TOKEN", "from-store").unwrap();
        cache.save_secret("BOTH", "from-store").unwrap();
        cache.set("BOTH", "by-hand").unwrap();

        let r = resolve(
            &[decl("TOKEN"), decl("BOTH"), decl("NONE")],
            &HashMap::new(),
            &cache,
            &HashMap::new(),
        );
        assert_eq!(
            r.values.get("TOKEN").map(String::as_str),
            Some("from-store")
        );
        assert_eq!(r.values.get("BOTH").map(String::as_str), Some("by-hand"));
        assert_eq!(r.missing.len(), 1);
        assert_eq!(r.missing[0].name, "NONE");
    }

    #[test]
    fn a_failing_secret_store_is_reported_and_the_var_is_still_asked_for() {
        #[derive(Debug)]
        struct Locked;
        impl crate::secret_store::SecretBackend for Locked {
            fn get(&self, _: &str) -> std::io::Result<Option<String>> {
                Err(std::io::Error::other("keychain is locked"))
            }
            fn set(&self, _: &str, _: &str) -> std::io::Result<()> {
                Ok(())
            }
            fn delete(&self, _: &str) -> std::io::Result<bool> {
                Ok(false)
            }
        }
        let canvas = std::path::Path::new("/nonexistent/doc.canvas.md");
        let cache = VarCache::in_memory().with_secret_backend(std::sync::Arc::new(Locked), canvas);
        let r = resolve(
            &[decl("TOKEN", None, true)],
            &HashMap::new(),
            &cache,
            &HashMap::new(),
        );
        assert_eq!(r.missing.len(), 1);
        assert!(r.secret_errors["TOKEN"].contains("locked"));

        // A value from a higher tier makes the error moot.
        let mut overrides = HashMap::new();
        overrides.insert("TOKEN".to_string(), "x".to_string());
        let r = resolve(
            &[decl("TOKEN", None, true)],
            &overrides,
            &cache,
            &HashMap::new(),
        );
        assert!(r.secret_errors.is_empty());
    }

    #[test]
    fn a_secret_with_a_default_is_not_silently_defaulted_when_the_store_cannot_be_read() {
        #[derive(Debug)]
        struct Locked;
        impl crate::secret_store::SecretBackend for Locked {
            fn get(&self, _: &str) -> std::io::Result<Option<String>> {
                Err(std::io::Error::other("keychain is locked"))
            }
            fn set(&self, _: &str, _: &str) -> std::io::Result<()> {
                Ok(())
            }
            fn delete(&self, _: &str) -> std::io::Result<bool> {
                Ok(false)
            }
        }
        let canvas = std::path::Path::new("/nonexistent/doc.canvas.md");
        let locked = VarCache::in_memory().with_secret_backend(std::sync::Arc::new(Locked), canvas);
        let with_default = decl("TOKEN", Some("fallback"), true);

        let r = resolve(
            std::slice::from_ref(&with_default),
            &HashMap::new(),
            &locked,
            &HashMap::new(),
        );
        assert!(
            r.values.is_empty(),
            "must not take the default: {:?}",
            r.values
        );
        assert_eq!(r.missing.len(), 1);
        assert_eq!(
            r.missing[0].default.as_deref(),
            Some("fallback"),
            "still offered as the prefill"
        );
        assert!(r.secret_errors.contains_key("TOKEN"));

        // A readable (empty) store, or no store at all, keeps the old behaviour.
        let r = resolve(
            &[with_default],
            &HashMap::new(),
            &VarCache::in_memory(),
            &HashMap::new(),
        );
        assert_eq!(r.values.get("TOKEN").map(String::as_str), Some("fallback"));
    }

    // --- casts between list and string references ---

    const CAST_CANVAS: &str = concat!(
        "# R\n\n<!-- meshfox:var name=\"LST\" type=\"list\" default=\"[\\\"a\\\",\\\"b\\\"]\" -->\n",
        "<!-- meshfox:var name=\"TXT\" default=\"x\\ny z\" -->\n",
    );

    fn cast_decls(extra: &str) -> Vec<VarDecl> {
        declared_vars(&canvas(&format!("{CAST_CANVAS}{extra}"))).unwrap()
    }

    #[test]
    fn a_reference_pipe_is_split_off_the_variable_name() {
        let decls = cast_decls(
            "<!-- meshfox:var name=\"C\" type=\"select\" choices_var=\"TXT|lines\" -->\n",
        );
        let c = decls.iter().find(|d| d.name == "C").unwrap();
        assert_eq!(c.choices_var.as_deref(), Some("TXT"));
        assert_eq!(c.casts.choices, Some(crate::listvars::ListFormat::Lines));
        let err = declared_vars(&canvas(
            "# R\n\n<!-- meshfox:var name=\"C\" suggest_var=\"X|bogus\" -->\n",
        ))
        .unwrap_err();
        assert!(
            matches!(err, VarsError::UnknownRefFormat(_, "suggest_var", _)),
            "{err}"
        );
    }

    #[test]
    fn substitution_casts_by_consumer_and_source_type() {
        let decls = cast_decls(concat!(
            "<!-- meshfox:var name=\"C\" type=\"select\" choices_var=\"TXT|lines\" -->\n",
            "<!-- meshfox:var name=\"S\" suggest_var=\"LST\" -->\n",
            "<!-- meshfox:var name=\"D\" default_var=\"LST|comma\" -->\n",
            "<!-- meshfox:var name=\"E\" default_var=\"LST\" -->\n",
            "<!-- meshfox:var name=\"L\" type=\"list\" default_var=\"TXT|lines\" -->\n",
        ));
        let values: HashMap<String, String> = [("LST", "[\"a\",\"b\"]"), ("TXT", "x\ny z")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let get = |n: &str| {
            let mut d = decls.iter().find(|d| d.name == n).unwrap().clone();
            substitute_refs(&mut d, &values, &decls);
            d
        };
        assert_eq!(get("C").choices, ["x", "y z"]);
        assert_eq!(get("S").suggest, ["a", "b"]);
        assert_eq!(get("D").default.as_deref(), Some("a,b"));
        assert_eq!(get("E").default.as_deref(), Some("[\"a\",\"b\"]"));
        assert_eq!(get("L").default.as_deref(), Some("[\"x\",\"y z\"]"));
    }

    #[test]
    fn validate_rejects_a_pipe_that_has_nothing_to_convert() {
        for (extra, attr) in [
            (
                "<!-- meshfox:var name=\"C\" type=\"select\" choices_var=\"LST|lines\" -->\n",
                "choices_var",
            ),
            (
                "<!-- meshfox:var name=\"S\" suggest_var=\"LST|lines\" -->\n",
                "suggest_var",
            ),
            (
                "<!-- meshfox:var name=\"D\" default_var=\"TXT|comma\" -->\n",
                "default_var",
            ),
        ] {
            let c = canvas(&format!("{CAST_CANVAS}{extra}"));
            let err = validate_var_refs(&c).unwrap_err();
            assert!(
                matches!(&err, VarsError::RefPipeMeaningless(_, a, _, _) if *a == attr),
                "{attr}: {err}"
            );
        }
        let ok = canvas(&format!(
            "{CAST_CANVAS}<!-- meshfox:var name=\"D\" default_var=\"LST|comma\" -->\n"
        ));
        validate_var_refs(&ok).unwrap();
    }

    #[test]
    fn resolve_casts_a_default_var_and_a_supplied_choice() {
        let decls = cast_decls(
            "<!-- meshfox:var name=\"C\" type=\"select\" choices_var=\"TXT|lines\" -->\n",
        );
        let overrides: HashMap<String, String> = [
            ("C".to_string(), "y z".to_string()),
            ("TXT".to_string(), "x\ny z".to_string()),
        ]
        .into_iter()
        .collect();
        let r = resolve(&decls, &overrides, &VarCache::default(), &HashMap::new());
        assert_eq!(
            r.values.get("C").map(String::as_str),
            Some("y z"),
            "{:?}",
            r.invalid
        );
        assert!(r.invalid.is_empty(), "{:?}", r.invalid);
    }
}
