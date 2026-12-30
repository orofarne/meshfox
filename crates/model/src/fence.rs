//! Scanning Markdown for meshfox's runnable-code-fence convention.
//!
//! A fenced code block is runnable if its info string carries a `name`
//! attribute: `` ```bash name="build" cache `` — see README.md for the
//! full convention.

use std::collections::HashMap;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq)]
pub struct CodeBlock {
    /// Effective immutable arguments of this application; empty on definitions.
    pub arguments: std::collections::BTreeMap<String, String>,
    /// Each argument's declared `type=`, by name.
    pub argument_types: std::collections::BTreeMap<String, String>,
    pub lang: String,
    pub name: Option<String>,
    pub cache: bool,
    /// Explicit `default` flag (`default` or `default=true`) — see
    /// `is_default`/`default_block`. A block whose `name` already equals
    /// its owning node's own id counts as default too, without needing
    /// this flag set — this field only tracks the *explicit* marker.
    pub default: bool,
    /// Explicit `tty` flag (`tty` or `tty="true"`) — this block wants a
    /// real interactive terminal instead of captured/streamed output. See
    /// SPEC.md's "Runnable code fences": mutually exclusive with `cache`,
    /// and only allowed as a `deps=` target of another `tty` block — both
    /// enforced by `crate::deps::validate`, not here.
    pub tty: bool,
    /// Explicit `autoclose` flag (`autoclose` or `autoclose="true"`) —
    /// only meaningful on a `tty` block (`crate::deps::validate` rejects it
    /// otherwise): once the interactive process exits, hand control back to
    /// the canvas immediately, rather than the default of leaving its exit
    /// code (and whatever it last printed) on screen until a deliberate
    /// keypress. See SPEC.md's "Interactive (`tty`) blocks".
    pub autoclose: bool,
    /// Explicit `service` flag (`service` or `service="true"`) —
    /// **experimental**, see SPEC.md's "Service blocks (experimental)".
    /// This block starts a long-lived background process instead of one
    /// that runs to completion: a `deps=` chain treats *spawning* it (not
    /// its eventual exit) as "done" and continues immediately, and the
    /// process keeps running, tracked/observable/stoppable/restartable
    /// separately, until explicitly stopped or its owning meshfox process
    /// exits. Mutually exclusive with `tty`/`cache` and with a `button`
    /// fence — enforced by `crate::deps::validate`, not here. (`autoclose`
    /// is transitively excluded too: it's already rejected on any non-`tty`
    /// block, and `service` can never validly carry `tty`.)
    /// A `service` block may freely appear in another block's `deps=`, or
    /// have its own `deps=` — the chain-walk semantics already generalize,
    /// since "done" is just defined as "spawned" instead of "exited 0".
    pub service: bool,
    /// Explicit `always` flag (`always` or `always="true"`) — opts this
    /// block out of the webui/TUI session-freshness skip entirely (see
    /// `AppState::session_runs`/`App::session_runs`): even when it's
    /// unchanged and already ran successfully earlier in the same
    /// long-lived session, a "⛓ run chain" that pulls it in as a
    /// dependency still runs it for real every time, same as the block
    /// actually requested always does. For a step whose side effect isn't
    /// captured by "looks unchanged" — a migration that always drops and
    /// recreates a table, say, where re-running is the whole point even
    /// though the migration script itself never changes. Meaningless (but
    /// harmless) on a block nothing ever reaches as a *pulled-in*
    /// dependency — the block actually requested already always runs for
    /// real regardless. See SPEC.md's "Runnable code fences".
    pub always: bool,
    /// Explicit `autorun` flag (`autorun` or `autorun="true"`) — in a live
    /// session (`meshfox view`/`meshfox tui`, never one-shot `meshfox run`),
    /// re-runs this block's full chain automatically whenever the *resolved
    /// value* of a variable it references (via `env=`/`interpreter=`,
    /// transitively through `from=`/`default_var=`/`choices_var=`) changes —
    /// instead of waiting for a manual run. Doesn't change what running the
    /// block does, only when it's triggered, so (like `cache`/`tty`/
    /// `default`/`always`) it's deliberately left out of `fingerprint`. See
    /// `crate::autorun_blocks_for_changed_vars` for the actual trigger,
    /// and SPEC.md's "Runnable code fences". Compatible with `tty`: the
    /// session is started by the server and any connected client attaches
    /// to it (SPEC.md's "Interactive (`tty`) blocks").
    pub autorun: bool,
    /// `render="..."` — swaps this block's default display from "code +
    /// run controls" to a custom widget for the named kind, with the raw
    /// fence source reachable only via an explicit edit toggle. Parsed
    /// leniently (any string, including one this version doesn't recognize
    /// — same posture as `output=`'s own string handling) so a future
    /// meshfox version can add a new kind without an older one choking on
    /// it; `crate::deps::validate` is what actually checks the value against
    /// the known-kind registry (`RENDER_KINDS`). See SPEC.md's "Runnable
    /// code fences".
    pub render: Option<String>,
    /// Explicit `fold` flag (`fold` or `fold="true"`) — a per-*block*
    /// authored default (deliberately not a document-wide `meshfox:option`
    /// — a block whose own result is the point, like a `form`/`autorun`
    /// pair producing a live table, wants its own source out of the way
    /// regardless of what any other block in the document wants): this
    /// block's own source starts collapsed when its owning node is shown,
    /// one click away via the same fold toggle that already exists in its
    /// head. Never hides the block's own output — only its source; purely
    /// a display default, so (like `cache`/`tty`/`default`/`always`/
    /// `autorun`) it's deliberately left out of `fingerprint`. See
    /// SPEC.md's "Runnable code fences".
    pub fold: bool,
    /// Other blocks this one depends on (`deps="a,b"`) — run before this
    /// one, automatically, whenever this block runs. See `crate::deps`.
    pub deps: Vec<BlockRef>,
    /// Declared `meshfox:var`s this block wants in its own process
    /// environment (`env="$VAR,LOCAL=$OTHER"`) — see `crate::vars`. A
    /// block with no `env=` gets none of the document's declared
    /// variables injected at all (though it still inherits the ambient
    /// process environment normally, same as any child process); only
    /// variables named here are ever resolved/prompted for on its behalf.
    pub env: Vec<EnvRef>,
    /// `interpreter="..."` — a shebang-style command+flags string
    /// (`interpreter="python3 -u"`) to run this fence's code under instead
    /// of the implicit `bash`/`sh` executor. When set, `lang` no longer
    /// has to be `bash`/`sh` for the fence to count as runnable at all —
    /// see `candidate_fences`. See `crate::exec::split_interpreter` for how
    /// this string is parsed into a program + argument list.
    pub interpreter: Option<String>,
    pub attrs: HashMap<String, String>,
    pub code: String,
    /// `extends="a,b"` — blocks whose code is placed in front of this
    /// block's own (see `source`). Parsed leniently like `deps=`; the
    /// extends-specific rules are checked by `crate::deps::validate`.
    pub extends: Vec<BlockRef>,
    /// The already-expanded code of `extends` (parents' code, depth-first,
    /// each block once, in order), filled by `Canvas::resolve_extends` — a
    /// block parsed on its own has none. Never written back to the file.
    pub inherited: String,
    /// Extra command-line arguments for the interpreter, after the script
    /// path: `--name=value` per declared `meshfox:arg`, in declaration
    /// order. Filled by `crate::args` when the block is bound; empty for a
    /// block without arguments, with `argv="false"`, or without an
    /// `interpreter=` (a plain `bash` fence has no script argument to
    /// append to — it gets the environment only).
    pub argv: Vec<String>,
    /// `Some` for the implicit block of a runnable `file` node
    /// (`target_block`): its code is not inline but the target file, which
    /// is run as `interpreter <target>`; `code` stays empty. `None` for an
    /// ordinary fence.
    pub target: Option<BlockTarget>,
    /// Byte range of the whole fence (opening ` ``` ` line through the
    /// closing ` ``` ` line, inclusive) within the source Markdown.
    pub span: Range<usize>,
}

/// Where a `file` node's implicit block takes its code from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BlockTarget {
    /// The node's link target, exactly as authored (resolved and confined
    /// by whoever runs it, against the canvas's own directory).
    pub path: String,
    /// Digest of the target file's content, if the loader had file access
    /// (`Node::target_digest`); folded into `fingerprint`.
    pub digest: Option<String>,
}

impl CodeBlock {
    /// The text that actually runs: the inherited code of `extends=`
    /// followed by this block's own `code`. This is what an interpreter
    /// receives and what the fingerprint covers; `code` alone is what the
    /// fence holds and what an editor shows.
    pub fn source(&self) -> std::borrow::Cow<'_, str> {
        if self.inherited.is_empty() {
            std::borrow::Cow::Borrowed(&self.code)
        } else {
            std::borrow::Cow::Owned(format!("{}{}", self.inherited, self.code))
        }
    }

    /// Service dependencies held until the enclosing run (including cleanup) ends.
    pub fn leases(&self) -> Vec<BlockRef> {
        self.attrs
            .get("lease")
            .map(|s| parse_deps_list(s))
            .unwrap_or_default()
    }
    pub fn dependencies(&self) -> Vec<BlockRef> {
        self.deps.iter().cloned().chain(self.leases()).collect()
    }
    pub fn defers(&self) -> Vec<BlockRef> {
        self.attrs
            .get("defer")
            .map(|s| parse_deps_list(s))
            .unwrap_or_default()
    }

    /// Explicit `tangle` flag (`tangle` or `tangle="true"`): run this block's
    /// code from a stable hidden file in its working directory instead of a
    /// throwaway temp file — see `crate::tangle`. Needs an `interpreter=`
    /// (`crate::deps::validate` rejects it otherwise). Read off `attrs`
    /// rather than stored, so it is carried through a fence rewrite as the
    /// untyped attribute it is.
    pub fn tangle(&self) -> bool {
        self.attrs
            .get("tangle")
            .is_some_and(|value| value != "false")
    }

    /// Requires explicit approval for each invocation, including dependency runs.
    pub fn requires_confirmation(&self) -> bool {
        self.attrs
            .get("confirm")
            .is_some_and(|value| value != "false")
    }
}

/// True if `block` is its node's "default" block — the one `meshfox run
/// <path-to-node>` (with no trailing block name) addresses. A block
/// qualifies either by the explicit `default` flag, or because its `name`
/// already equals `node_id` (implicitly, via the sole unnamed fence, or
/// explicitly via `name="<node-id>"`) — see SPEC.md's "Runnable code
/// fences" and "CLI".
pub fn is_default(block: &CodeBlock, node_id: &str) -> bool {
    block.default || block.name.as_deref() == Some(node_id)
}

/// The one block in `blocks` (all belonging to the same node `node_id`)
/// that qualifies as default, if any — see `is_default`. `Ok(None)` if no
/// block qualifies. A node may have at most one default block: `Err` lists
/// the names of every block that qualifies when more than one does, so
/// callers can report the conflict (`meshfox validate`) or, for best-effort
/// resolution (`meshfox run`'s node-id shortcut), treat it the same as "no
/// default available" — same convention as any other ambiguous case here
/// (e.g. multiple unnamed fences).
pub fn default_block<'a>(
    node_id: &str,
    blocks: &'a [CodeBlock],
) -> Result<Option<&'a CodeBlock>, Vec<String>> {
    let defaults: Vec<&CodeBlock> = blocks.iter().filter(|b| is_default(b, node_id)).collect();
    match defaults.len() {
        0 => Ok(None),
        1 => Ok(Some(defaults[0])),
        _ => Err(defaults
            .iter()
            .map(|b| b.name.clone().unwrap_or_default())
            .collect()),
    }
}

/// One entry of a fence's `deps=` list: either a bare block name (a block
/// in the same node as the one declaring the dependency) or
/// `node-id/block-name` (a block in another node, addressed the same way
/// `meshfox:edge from=` addresses nodes). A trailing `!` (e.g.
/// `deps="build,schema/migrate!"`) sets `sync` — see its own doc comment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlockRef {
    pub node_id: Option<String>,
    pub block_name: String,
    /// Trailing `!` on this `deps=` entry: ties this dependency's own
    /// session-freshness decision to the block declaring the edge, instead
    /// of its own fingerprint. See `crate::deps::compute_forced_reruns`
    /// for the full semantics/rationale — in short, whenever the
    /// declaring block actually runs for real this pass (not skipped as
    /// "already fresh"), this dependency is forced to run for real too,
    /// regardless of its own fingerprint or `always` flag; when the
    /// declaring block is itself skipped, this dependency is left to its
    /// own normal freshness decision. For a setup step whose side effect
    /// (unlike `always`) should only recur alongside one specific
    /// consumer's own rerun — e.g. a migration that must drop/recreate a
    /// schema exactly when (and only when) the load step that repopulates
    /// it is about to run for real, not on every pulled-in reference.
    pub sync: bool,
    /// `?COND` after the block (and its `[...]` arguments) on a `deps=`
    /// entry: the edge exists only while the condition holds. A property of
    /// this *edge*, not of the target block — another block may depend on
    /// the same target unconditionally. See [`DepCondition`].
    pub condition: Option<DepCondition>,
}

/// The `?COND` part of a `deps=` entry: `?NAME` (a `bool` variable or local
/// argument is `true`), `?!NAME` (it is `false`), `?NAME=value` (its value
/// equals `value`) and `?!NAME=value` (it does not). A leading `$` before
/// the name is cosmetic, as in `env=`. Parsing never fails: an empty name
/// (`fix?`) is kept as-is and reported by `meshfox validate`, the same
/// lenient-parse/strict-validate split every other `deps=` problem uses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DepCondition {
    pub negate: bool,
    pub var: String,
    /// `Some` for the `NAME=value` comparison form; `None` means the
    /// variable must itself be a `bool`.
    pub equals: Option<String>,
}

impl DepCondition {
    /// Evaluates against a resolved variable value. `bool` conditions
    /// compare with the canonical `"true"`; anything else is `false` here —
    /// `meshfox validate` rejects non-`bool` variables without `=value`.
    ///
    /// `value` is in the nullable encoding (`crate::nullable`): no value
    /// equals nothing, and a bare condition on a variable that is not a
    /// `bool` (`is_bool`) asks whether it has a value at all.
    pub fn holds(&self, value: &str, is_bool: bool) -> bool {
        let value = crate::nullable::decode(value);
        let truth = match &self.equals {
            // `?X=@null` asks whether there is no value.
            Some(expected) => value == crate::nullable::decode(expected),
            None if is_bool => value == Some("true"),
            None => value.is_some(),
        };
        truth != self.negate
    }

    /// Source text of the part after `?`, the exact inverse of parsing.
    pub fn render(&self) -> String {
        let mut out = String::new();
        if self.negate {
            out.push('!');
        }
        out.push_str(&self.var);
        if let Some(value) = &self.equals {
            out.push('=');
            out.push_str(value);
        }
        out
    }
}

impl BlockRef {
    /// The `deps=` entry text for this reference — the inverse of
    /// [`parse_block_ref`]: `[node/]block[args][?COND][!]`.
    pub fn render(&self) -> String {
        let mut part = match &self.node_id {
            Some(n) => format!("{n}/{}", self.block_name),
            None => self.block_name.clone(),
        };
        if let Some(condition) = &self.condition {
            part.push('?');
            part.push_str(&condition.render());
        }
        if self.sync {
            part.push('!');
        }
        part
    }
}

/// Index of the `?` that starts an entry's condition: the first one outside
/// quotes and outside the `[...]` application arguments, so a `?` inside an
/// argument value (`child[q="a?b"]`) never counts.
fn condition_start(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escape = false;
    for (index, c) in s.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if quoted && c == '\\' {
            escape = true;
            continue;
        }
        if c == '"' {
            quoted = !quoted;
            continue;
        }
        if quoted {
            continue;
        }
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            '?' if depth == 0 => return Some(index),
            _ => (),
        }
    }
    None
}

fn parse_condition(s: &str) -> DepCondition {
    let s = s.trim();
    let (negate, s) = match s.strip_prefix('!') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, s),
    };
    let (var, equals) = match s.split_once('=') {
        Some((var, value)) => (var.trim(), Some(value.trim().to_string())),
        None => (s, None),
    };
    DepCondition {
        negate,
        var: strip_dollar(var).to_string(),
        equals,
    }
}

pub fn parse_block_ref(s: &str) -> BlockRef {
    let (s, sync) = match s.strip_suffix('!') {
        Some(rest) => (rest, true),
        None => (s, false),
    };
    let (s, condition) = match condition_start(s) {
        Some(at) => (&s[..at], Some(parse_condition(&s[at + 1..]))),
        None => (s, None),
    };
    let prefix_end = s.find('[').unwrap_or(s.len());
    match s[..prefix_end].split_once('/') {
        Some((node_id, block_name)) => BlockRef {
            node_id: Some(node_id.to_string()),
            block_name: format!("{}{}", block_name, &s[prefix_end..]),
            sync,
            condition,
        },
        None => BlockRef {
            node_id: None,
            block_name: s.to_string(),
            sync,
            condition,
        },
    }
}

fn parse_deps(attrs: &HashMap<String, String>) -> Vec<BlockRef> {
    attrs
        .get("deps")
        .map(|v| parse_deps_list(v))
        .unwrap_or_default()
}

/// One entry of a fence's `env=` list: which declared `meshfox:var` to
/// pull a value from (`var_name`), and what to call it in this block's own
/// process environment (`local_name`) — see `crate::vars`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnvRef {
    pub local_name: String,
    pub var_name: String,
    /// `|format` after the variable (`env="IDS|space"`): how a `list` variable
    /// is rendered into this block's environment (`None` = JSON). Chosen by
    /// the consumer, never by the variable.
    pub format: Option<String>,
}

impl EnvRef {
    /// The variable side as written: `NAME` or `NAME|format`.
    pub fn source_text(&self) -> String {
        match &self.format {
            Some(format) => format!("{}|{format}", self.var_name),
            None => self.var_name.clone(),
        }
    }
}

/// A leading `$` is purely cosmetic — `env="$VAR"` and `env="VAR"` mean the
/// same thing, as do `env="NAME=$VAR"` and `env="NAME=VAR"`. Optional
/// rather than required so there's no new "malformed attribute" parse
/// failure to invent here: a typo'd variable name reads the same either
/// way, and is caught by `crate::vars::validate_env_refs` (via `meshfox
/// check`) — the same place a `deps=` reference to a block that doesn't
/// exist is already caught, not by the fence grammar itself.
fn strip_dollar(s: &str) -> &str {
    if s.starts_with("${") {
        s
    } else {
        s.strip_prefix('$').unwrap_or(s)
    }
}

fn parse_env_ref(s: &str) -> EnvRef {
    // `NAME`, `LOCAL=NAME`, either optionally followed by `|format`.
    let split_format = |value: &str| -> (String, Option<String>) {
        match value.split_once('|') {
            Some((name, format)) => (
                strip_dollar(name.trim()).to_string(),
                Some(format.trim().to_string()),
            ),
            None => (strip_dollar(value.trim()).to_string(), None),
        }
    };
    match s.split_once('=') {
        Some((local, value)) => {
            let (var_name, format) = split_format(value);
            EnvRef {
                local_name: local.trim().to_string(),
                var_name,
                format,
            }
        }
        None => {
            let (var_name, format) = split_format(s);
            EnvRef {
                local_name: var_name.clone(),
                var_name,
                format,
            }
        }
    }
}

fn parse_env(attrs: &HashMap<String, String>) -> Vec<EnvRef> {
    attrs
        .get("env")
        .map(|v| {
            v.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(parse_env_ref)
                .collect()
        })
        .unwrap_or_default()
}

/// Same splitting/trimming `parse_deps` does, but straight from a raw
/// `deps=`-shaped string rather than a whole fence's parsed attrs map —
/// what a caller building one from scratch (`node block --deps`) needs,
/// since it has no fence to have parsed one out of yet.
pub fn parse_deps_list(s: &str) -> Vec<BlockRef> {
    crate::block_refs::split_list(s)
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(parse_block_ref)
        .collect()
}

/// Same splitting/trimming `parse_env` does, but straight from a raw
/// `env=`-shaped string — see `parse_deps_list`'s own doc comment.
pub fn parse_env_list(s: &str) -> Vec<EnvRef> {
    s.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(parse_env_ref)
        .collect()
}

/// A top-level fenced block, found the way CommonMark actually specifies:
/// an opening run of 3+ identical `` ` `` or `~` characters, closed only by
/// a line consisting of a run of the *same* character that is *at least as
/// long*. A shorter (or differently-charactered) run of the fence character
/// appearing inside — e.g. a demonstration snippet, or a command's captured
/// stdout that happens to contain some backticks — is just content, not a
/// close, exactly as it would be for any other Markdown renderer. This is
/// what makes nesting (`` ```` `` around `` ``` ``) and arbitrary cached
/// command output safe to embed.
#[derive(Debug, Clone, PartialEq)]
pub struct RawFence {
    pub delim_char: char,
    pub delim_len: usize,
    pub info: String,
    pub code: String,
    pub span: Range<usize>,
}

fn fence_open(line: &str) -> Option<(char, usize, &str)> {
    // CommonMark: 4+ spaces of indentation makes a line part of an
    // *indented* code block, not a fence — this is how SPEC.md "escapes"
    // its own illustrative fence examples (see e.g. "Constraint fences",
    // "Runnable code fences") so they read as inert documentation rather
    // than being picked up as real runnable/constraint blocks, including
    // once spliced into another document via `include` (a plain-Markdown
    // include target's body is scanned exactly like any other node's).
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent >= 4 {
        return None;
    }
    let trimmed = line.trim_start();
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|&c| c == ch).count();
    if len < 3 {
        return None;
    }
    let rest = &trimmed[len..];
    // Backtick fences can't have a backtick in the info string — that's how
    // CommonMark tells `` `x` `` (inline code) apart from a fence.
    if ch == '`' && rest.contains('`') {
        return None;
    }
    Some((ch, len, rest.trim()))
}

fn fence_close(line: &str, ch: char, min_len: usize) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && trimmed.chars().all(|c| c == ch) && trimmed.chars().count() >= min_len
}

/// All top-level fences in `markdown`, in document order. Content already
/// consumed by one fence is never rescanned, so fences don't nest in the
/// output — matching CommonMark, where what looks like a fence marker
/// inside another fence's content is inert unless it actually closes it.
pub fn scan_raw_fences(markdown: &str) -> Vec<RawFence> {
    let lines = lines_with_offsets(markdown);
    let mut fences = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let (start_off, line) = lines[i];
        if let Some((ch, len, info)) = fence_open(line) {
            let mut j = i + 1;
            let mut code_lines: Vec<&str> = Vec::new();
            let mut end_off = None;
            while j < lines.len() {
                let (off, l) = lines[j];
                if fence_close(l, ch, len) {
                    end_off = Some(off + l.len());
                    break;
                }
                code_lines.push(l);
                j += 1;
            }
            match end_off {
                Some(end_off) => {
                    fences.push(RawFence {
                        delim_char: ch,
                        delim_len: len,
                        info: info.to_string(),
                        code: code_lines.join("\n"),
                        span: start_off..end_off,
                    });
                    i = j + 1;
                }
                // Unclosed fence: per CommonMark it runs to the end of the
                // document, so there's nothing left outside it to scan.
                None => break,
            }
            continue;
        }
        i += 1;
    }
    fences
}

/// Byte ranges covered by top-level fences (opening delimiter line through
/// closing delimiter line, inclusive), in document order. Anything a
/// heading/structure scanner finds starting inside one of these ranges is
/// fence content, not real document structure.
pub fn fenced_byte_ranges(markdown: &str) -> Vec<Range<usize>> {
    scan_raw_fences(markdown)
        .into_iter()
        .map(|f| f.span)
        .collect()
}

/// All runnable code blocks (backtick fences with a `name` attribute) in
/// `markdown`, in document order. Fences with no `name` are not included —
/// use `scan_runnable_blocks` where a node's own id is available to also
/// pick up its (at most one) implicitly-named fence.
pub fn scan_code_blocks(markdown: &str) -> Vec<CodeBlock> {
    candidate_fences(markdown)
        .into_iter()
        .filter_map(|(f, lang, attrs)| {
            let name = attrs.get("name").cloned()?;
            Some(build_code_block(f, lang, attrs, name))
        })
        .collect()
}

/// The raw text of the backtick fence named `name` (`name="..."` in its info
/// string) in `markdown`: exactly the lines between the delimiters, with no
/// trailing newline. Unlike `scan_code_blocks` any language qualifies, since
/// a fence read only as text (`meshfox:var content=`) never has to be
/// runnable; a fence inside a cached-output region never counts. The first
/// match wins.
pub fn named_fence_text(markdown: &str, name: &str) -> Option<String> {
    let output_ranges = crate::output::output_byte_ranges(markdown);
    scan_raw_fences(markdown).into_iter().find_map(|f| {
        if f.delim_char != '`' || in_output_region(&output_ranges, f.span.start) {
            return None;
        }
        let (_, attrs) = parse_info_string(&f.info);
        (attrs.get("name").map(String::as_str) == Some(name)).then_some(f.code)
    })
}

/// Same as `scan_code_blocks`, but a node may have *one* fence with no
/// `name` at all — it's runnable too, implicitly named after `node_id`
/// (see SPEC.md's "Runnable code fences": this is what lets `meshfox
/// run`/`list` skip a redundant trailing block-name argument when a node
/// is really just "one thing to run"). If a node has *more than one*
/// unnamed fence, none of them get a name — genuinely ambiguous which one
/// would be "the" implicit block, so they're left non-runnable, same as
/// today's behavior for any unnamed fence.
pub fn scan_runnable_blocks(node_id: &str, markdown: &str) -> Vec<CodeBlock> {
    let candidates = candidate_fences(markdown);
    let unnamed_count = candidates
        .iter()
        .filter(|(_, _, attrs)| !attrs.contains_key("name"))
        .count();
    let solo_unnamed = unnamed_count == 1;

    candidates
        .into_iter()
        .filter_map(|(f, lang, attrs)| {
            let name = attrs
                .get("name")
                .cloned()
                .or_else(|| solo_unnamed.then(|| node_id.to_string()))?;
            Some(build_code_block(f, lang, attrs, name))
        })
        .collect()
}

/// Backtick fences with a non-empty info string, and either a language
/// `crate::exec` already knows how to run (`bash`/`sh`) or its own
/// `interpreter=` attribute naming one explicitly — the universe of fences
/// that *could* be runnable, named or not — parsed once so both scan
/// functions above share the work. Excluding a fence that's neither here
/// (not just downstream at execution time) means it never counts as
/// runnable at all, named or not — including for the "sole unnamed fence"
/// implicit-naming rule in `scan_runnable_blocks`, which is what keeps an
/// ordinary Markdown document's own example fences (a `yaml` config
/// sample, a `json` snippet, ...) from being mistaken for "the" runnable
/// block in a node that has no real meshfox structure of its own. A
/// cached-output block's own fence (always unnamed — see
/// `crate::output::render_output_block`, a plain ` ```text `) is excluded
/// here too, on top of `text` already not being a supported language —
/// belt and suspenders against ever growing a spurious implicit block out
/// of a node's own cached output.
pub(crate) fn candidate_fences(markdown: &str) -> Vec<(RawFence, String, HashMap<String, String>)> {
    let output_ranges = crate::output::output_byte_ranges(markdown);
    scan_raw_fences(markdown)
        .into_iter()
        .filter(|f| {
            f.delim_char == '`'
                && !f.info.is_empty()
                && !in_output_region(&output_ranges, f.span.start)
        })
        .map(|f| {
            let (lang, attrs) = parse_info_string(&f.info);
            (f, lang, attrs)
        })
        .filter(|(_, lang, attrs)| {
            // `norun`: an example to show, never to run — not a block at all
            // (so it does not make a sibling unnamed fence ambiguous either).
            !attrs.get("norun").is_some_and(|v| v != "false")
                && !(lang == "starlark"
                    && ["render", "constraint"]
                        .iter()
                        .any(|key| attrs.get(*key).is_some_and(|v| v != "false")))
                && (crate::block_refs::is_supported_lang(lang)
                    || attrs.contains_key("interpreter")
                    // takes its interpreter from the block it extends
                    || attrs.contains_key("extends"))
        })
        .collect()
}

/// True if `pos` falls inside one of `ranges` (each from
/// `crate::output::output_byte_ranges`) — i.e. inside a `<!--
/// meshfox:output ... --> ... <!-- /meshfox:output -->` region. A fence in
/// there is always cached output, never real source: the default
/// text-mode rendering wraps it in exactly one such fence right after the
/// marker line (`output::render_output_block`), and `output="markdown"`
/// mode can additionally splice a command's own raw stdout into the same
/// region, which could otherwise contain what *looks* like a real
/// `name=`/`cache` runnable fence (or a `starlark constraint` one, see
/// `scan_constraint_blocks`) forged by whatever the command printed —
/// belt and suspenders against ever growing a spurious/adversarial block
/// out of a node's own cached output. Also used, `pub(crate)`, by every
/// other root-only comment scanner (`comment::strip`,
/// `options::scan_option_decls`/`unknown_option_attr`,
/// `tag_colors::scan_tag_color_decls`/`unknown_tag_color_attr`,
/// `vars::scan_var_decls`/`unknown_var_attr`) for the same reason — see
/// TODO.canvas.md: "Другие fence-aware сканеры не знают про
/// meshfox:output-регионы".
pub fn in_output_region(ranges: &[Range<usize>], pos: usize) -> bool {
    ranges.iter().any(|r| r.start <= pos && pos < r.end)
}

/// Every attribute name `build_code_block` actually reads off a runnable
/// fence's own info string — the vocabulary `unknown_fence_attr` (below,
/// `meshfox validate`-only, see `attrs::UnknownAttrError`'s own doc
/// comment) diffs a fence's own attribute keys against. Also what
/// `crates/app/src/tui/source_editor.rs`'s `Ctrl-p` popup mirrors as
/// `FENCE_VALUE_ATTRS`/`FENCE_FLAG_ATTRS` (split there only because the
/// popup needs to know which shape to insert — irrelevant here, where
/// every key is just a key).
const FENCE_ATTRS: &[&str] = &[
    "name",
    "deps",
    "inputs",
    "outputs",
    "env",
    "cache",
    "tty",
    "autoclose",
    "service",
    "autostop",
    "lease",
    "defer",
    "always",
    "default",
    "interpreter",
    "output",
    "output-attrs",
    "autorun",
    "confirm",
    "norun",
    "render",
    "send",
    "cancel",
    "reset",
    "fold",
    "tangle",
    "argv",
    "extends",
];

/// Known `render=` values — see `CodeBlock::render`'s own doc comment and
/// SPEC.md's "Runnable code fences". Checked only by `crate::deps::validate`
/// (`meshfox validate`), never at parse time — parsing itself stays lenient
/// so an unrecognized kind never fails to *parse*, only to *validate*, the
/// same split `unknown_fence_attr` already draws for attribute names.
pub const RENDER_KINDS: &[&str] = &["form"];

/// `meshfox validate`-only: the first runnable fence anywhere in
/// `markdown` with an attribute not in `FENCE_ATTRS` — checked over every
/// *candidate* fence (`candidate_fences`, before `scan_code_blocks`'s own
/// `name=`-required filter), so a typo'd attribute on an otherwise-unnamed
/// fence still gets caught.
pub fn unknown_fence_attr(markdown: &str) -> Option<crate::attrs::UnknownAttrError> {
    for (_, _, attrs) in candidate_fences(markdown) {
        if let Some(attr) = crate::attrs::first_unknown(&attrs, FENCE_ATTRS) {
            let label = attrs
                .get("name")
                .cloned()
                .unwrap_or_else(|| "<unnamed>".to_string());
            return Some(crate::attrs::UnknownAttrError {
                context: format!("the runnable fence {label:?}"),
                attr: attr.to_string(),
            });
        }
    }
    None
}

fn build_code_block(
    f: RawFence,
    lang: String,
    attrs: HashMap<String, String>,
    name: String,
) -> CodeBlock {
    block_from_attrs(lang, attrs, name, f.code, None, f.span)
}

/// The one place a `CodeBlock` is assembled from an attribute map — shared
/// by real fences (`build_code_block`) and a `file` node's implicit block
/// (`target_block`), so both read `deps=`/`env=`/`cache`/... identically.
fn block_from_attrs(
    lang: String,
    attrs: HashMap<String, String>,
    name: String,
    code: String,
    target: Option<BlockTarget>,
    span: Range<usize>,
) -> CodeBlock {
    let cache = attrs.get("cache").map(|v| v != "false").unwrap_or(false);
    let default = attrs.get("default").map(|v| v != "false").unwrap_or(false);
    let tty = attrs.get("tty").map(|v| v != "false").unwrap_or(false);
    let autoclose = attrs
        .get("autoclose")
        .map(|v| v != "false")
        .unwrap_or(false);
    let service = attrs.get("service").map(|v| v != "false").unwrap_or(false)
        || attrs.get("interpreter").is_some_and(|s| s == "@service");
    let always = lang == "meshfox" || attrs.get("always").map(|v| v != "false").unwrap_or(false);
    let autorun = attrs.get("autorun").map(|v| v != "false").unwrap_or(false);
    let render = attrs.get("render").cloned();
    let fold = attrs.get("fold").map(|v| v != "false").unwrap_or(false);
    let deps = parse_deps(&attrs);
    let extends = attrs
        .get("extends")
        .map(|v| parse_deps_list(v))
        .unwrap_or_default();
    let env = parse_env(&attrs);
    let interpreter = attrs
        .get("interpreter")
        .cloned()
        .or_else(|| crate::block_refs::default_interpreter(&lang).map(str::to_string));
    CodeBlock {
        arguments: Default::default(),
        argument_types: Default::default(),
        lang,
        name: Some(name),
        cache,
        default,
        tty,
        autoclose,
        service,
        always,
        autorun,
        render,
        fold,
        deps,
        env,
        interpreter,
        attrs,
        code,
        extends,
        inherited: String::new(),
        argv: Vec::new(),
        target,
        span,
    }
}

/// The implicit block of a runnable `file` node (`Node::is_runnable_file`):
/// named after the node, configured by the fence-style attributes on its
/// `meshfox:node` line (`Node::block_attrs`) plus its `interpreter`, and
/// running the target file instead of inline code. Its `span` is empty —
/// there is no fence to point at; cached output goes after the node body
/// (`crate::output::write_node_output`).
pub fn target_block(node: &crate::canvas::Node) -> CodeBlock {
    let mut attrs: HashMap<String, String> = node
        .block_attrs
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    attrs.insert("name".to_string(), node.id.clone());
    if let Some(interpreter) = &node.interpreter {
        attrs.insert("interpreter".to_string(), interpreter.clone());
    }
    block_from_attrs(
        node.lang.clone().unwrap_or_else(|| "text".to_string()),
        attrs,
        node.id.clone(),
        String::new(),
        Some(BlockTarget {
            path: node.target.clone().unwrap_or_default(),
            digest: node.target_digest.clone(),
        }),
        link_line_span(&node.text),
    )
}

/// A runnable `file` node's body as the Markdown a fence-based renderer
/// expects: its link and caption, then — right under the `meshfox:arg`
/// lines it carries — the fence the node stands in for (its block
/// attributes and `interpreter` as the info string, `code` as the target's
/// content), then its cached-output region. Lets a renderer that only knows
/// fences (the TUI) draw the node's block exactly like a fence's, controls,
/// dependencies, arguments and output included. The fence starts folded
/// unless the node is `display="code"`.
///
/// The region's `hash=` was written from the node's fingerprint, which
/// covers the target file rather than the code text the renderer sees; when
/// it matches `node.block_fingerprint` it is rewritten to the fingerprint of
/// the fence built here, so such output is shown as current — and left
/// alone (stale) otherwise. `None` when the node is not a runnable file.
pub fn file_node_markdown(node: &crate::canvas::Node, code: &str) -> Option<String> {
    if !node.is_runnable_file() {
        return None;
    }
    let mut prose = Vec::new();
    let mut arg_lines = Vec::new();
    let mut region = String::new();
    let mut lines = node.text.lines();
    for line in lines.by_ref() {
        let trimmed = line.trim();
        if trimmed.starts_with(crate::output::START_PREFIX) {
            region.push_str(line);
            region.push('\n');
            break;
        }
        if trimmed.starts_with("<!-- meshfox:arg ") {
            arg_lines.push(trimmed.to_string());
        } else {
            prose.push(line);
        }
    }
    for line in lines {
        region.push_str(line);
        region.push('\n');
    }

    let mut info = vec![format!("name={}", quote_info_value(&node.id))];
    if let Some(interpreter) = &node.interpreter {
        info.push(format!("interpreter={}", quote_info_value(interpreter)));
    }
    for (key, value) in &node.block_attrs {
        info.push(format!("{key}={}", quote_info_value(value)));
    }
    if node.display != Some(crate::canvas::FileDisplay::Code) {
        info.push("fold".to_string());
    }
    let lang = node
        .lang
        .clone()
        .or_else(|| {
            std::path::Path::new(node.target.as_deref()?)
                .extension()
                .map(|e| e.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "text".to_string());
    let longest_run = code
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let ticks = "`".repeat((longest_run + 1).max(3));

    let mut out = prose.join("\n").trim_end().to_string();
    out.push_str("\n\n");
    for line in &arg_lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(&format!(
        "{ticks}{lang} {}\n{code}\n{ticks}\n",
        info.join(" ")
    ));

    if !region.is_empty() {
        if let Some(block) = scan_code_blocks(&out).into_iter().next() {
            let current = fingerprint(&block);
            let first = region.lines().next().unwrap_or_default();
            let hash = crate::attrs::parse_attrs(
                first
                    .trim()
                    .trim_start_matches("<!--")
                    .trim_end_matches("-->")
                    .trim()
                    .trim_start_matches("meshfox:output"),
            )
            .remove("hash");
            if let Some(old) = hash.as_ref().filter(|_| hash == node.block_fingerprint) {
                region = region.replacen(
                    &format!("hash=\"{old}\""),
                    &format!("hash=\"{current}\""),
                    1,
                );
            }
        }
        out.push_str(&region);
    }
    Some(out)
}

fn quote_info_value(value: &str) -> String {
    if value.contains('"') {
        format!("'{value}'")
    } else {
        format!("\"{value}\"")
    }
}

/// Byte range of the link line inside a `file` node's body — the line a
/// `meshfox:arg` signature must immediately precede, standing in for a
/// fence's opening line. Empty when there is none.
fn link_line_span(body: &str) -> Range<usize> {
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        if line.trim_start().starts_with('[') {
            return offset..offset + line.trim_end_matches('\n').len();
        }
        offset += line.len();
    }
    0..0
}

/// Digest of a target file's content for `BlockTarget::digest` — the same
/// FNV-1a the fingerprint itself uses.
pub fn content_digest(content: &[u8]) -> String {
    format!("{:08x}", fnv1a(content))
}

/// One ` ```starlark constraint ` fence found by `scan_constraint_blocks` —
/// a Starlark contract embedded in a node's body (see `crate::constraint`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConstraintBlock {
    /// Explicit `name="..."` attribute, if given — see
    /// `crate::constraint::evaluate` for how a block without one gets a
    /// default label.
    pub name: Option<String>,
    pub code: String,
    pub span: Range<usize>,
}

/// Every ` ```starlark constraint ` fence in `markdown`, in document order
/// — a node's embedded Starlark contracts (see `crate::constraint`). A
/// plain ` ```starlark ` fence without the bare `constraint` flag is left
/// alone (e.g. a documentation example showing Starlark syntax), the same
/// way an unnamed `bash` fence is left alone by `scan_code_blocks` unless
/// it opts in with `name=`.
pub fn scan_constraint_blocks(markdown: &str) -> Vec<ConstraintBlock> {
    let output_ranges = crate::output::output_byte_ranges(markdown);
    scan_raw_fences(markdown)
        .into_iter()
        .filter_map(|f| {
            if in_output_region(&output_ranges, f.span.start) {
                return None;
            }
            let (lang, attrs) = parse_info_string(&f.info);
            if lang != "starlark" {
                return None;
            }
            let is_constraint = attrs
                .get("constraint")
                .map(|v| v != "false")
                .unwrap_or(false);
            if !is_constraint || attrs.get("render").is_some_and(|v| v != "false") {
                return None;
            }
            Some(ConstraintBlock {
                name: attrs.get("name").cloned(),
                code: f.code.clone(),
                span: f.span.clone(),
            })
        })
        .collect()
}

/// A computed Starlark view, separate from runnable shell fences.
#[derive(Debug, Clone)]
pub struct RenderBlock {
    pub name: Option<String>,
    pub code: String,
    pub span: Range<usize>,
    pub error: Option<String>,
}

pub fn scan_render_blocks(markdown: &str) -> Vec<RenderBlock> {
    let output_ranges = crate::output::output_byte_ranges(markdown);
    scan_raw_fences(markdown)
        .into_iter()
        .filter_map(|f| {
            if in_output_region(&output_ranges, f.span.start) {
                return None;
            }
            let (lang, attrs) = parse_info_string(&f.info);
            if lang != "starlark" || !attrs.get("render").is_some_and(|v| v != "false") {
                return None;
            }
            let error = if attrs.get("constraint").is_some_and(|v| v != "false") {
                Some("starlark render and constraint are mutually exclusive".to_owned())
            } else if attrs.get("output").is_some_and(|v| v != "markdown") {
                Some("starlark render only supports output=\"markdown\"".to_owned())
            } else if attrs
                .get("render")
                .is_some_and(|v| v != "true" && !v.is_empty())
            {
                Some("starlark render is a bare flag".to_owned())
            } else {
                attrs
                    .keys()
                    .filter(|key| {
                        !["render", "constraint", "name", "output"].contains(&key.as_str())
                    })
                    .min()
                    .map(|key| format!("unsupported starlark render attribute: {key}"))
            };
            Some(RenderBlock {
                name: attrs.get("name").cloned(),
                code: f.code,
                span: f.span,
                error,
            })
        })
        .collect()
}

/// Rewrites every top-level fenced code block's info string down to just its
/// bare language token, dropping meshfox's own attributes (`name=`,
/// `cache`, `deps=`, ...) — for rendering a node's body as plain HTML (see
/// `crate::staticgen`), where those attributes would otherwise leak into the
/// rendered `class="language-..."`. Content outside fences, and each
/// fence's own code, is left byte-for-byte untouched; only the opening
/// delimiter line is rewritten.
pub fn strip_fence_attrs(markdown: &str) -> String {
    let fences = scan_raw_fences(markdown);
    if fences.is_empty() {
        return markdown.to_string();
    }
    let mut out = String::with_capacity(markdown.len());
    let mut cursor = 0;
    for fence in &fences {
        out.push_str(&markdown[cursor..fence.span.start]);
        let (lang, _attrs) = parse_info_string(&fence.info);
        let delim: String = std::iter::repeat_n(fence.delim_char, fence.delim_len).collect();
        out.push_str(&delim);
        out.push_str(&lang);
        out.push('\n');
        out.push_str(&fence.code);
        out.push('\n');
        out.push_str(&delim);
        cursor = fence.span.end;
    }
    out.push_str(&markdown[cursor..]);
    out
}

fn lines_with_offsets(s: &str) -> Vec<(usize, &str)> {
    let mut result = Vec::new();
    let mut offset = 0;
    for line in s.split('\n') {
        result.push((offset, line));
        offset += line.len() + 1;
    }
    result
}

const FNV1A_OFFSET: u32 = 0x811c_9dc5;
const FNV1A_PRIME: u32 = 0x0100_0193;

fn fnv1a(bytes: &[u8]) -> u32 {
    let mut hash = FNV1A_OFFSET;
    for &b in bytes {
        hash ^= b as u32;
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

/// A short, non-cryptographic fingerprint of everything about a runnable
/// fence that actually changes what running it does — its own code, lang,
/// interpreter, and its `env=`/`deps=` *references* (by name, not a
/// resolved value: a variable's value isn't known at parse time, and it
/// changing elsewhere shouldn't by itself mark this fence stale). Two
/// scans of the same fence (unchanged since) always agree; two different
/// fences *usually* don't (a 32-bit hash isn't collision-free, but a
/// collision here only ever costs an unnecessary rerun, never a wrongly
/// skipped one — nothing safety-critical depends on this being unique).
///
/// FNV-1a over UTF-8 bytes specifically because it's small enough to
/// hand-port byte-for-byte into the web UI's own TypeScript mirror
/// (`web/src/fence.ts`'s `fingerprint`) without either side pulling in a
/// hashing crate/package just for this — see `crate::output` (where this
/// is embedded in a cached-output marker to detect "the fence changed
/// since this ran") and `crate::deps` (where a session keeps its own
/// already-ran-this-fingerprint bookkeeping to skip an unchanged
/// dependency). Keep `web/src/fence.ts`'s `fingerprint` byte-for-byte in
/// sync by hand if this ever changes — there's no way to share the
/// implementation across the Rust/TS boundary, same tradeoff every other
/// two-sided grammar mirror in this codebase already accepts (see SPEC.md's
/// "Formal grammar" intro).
pub fn fingerprint(block: &CodeBlock) -> String {
    let mut parts: Vec<String> = vec![
        block.lang.clone(),
        block.code.clone(),
        block.interpreter.clone().unwrap_or_default(),
    ];
    // Inherited code is part of what runs; folded in only when present so a
    // block without `extends=` keeps the exact hash it always had.
    if !block.inherited.is_empty() {
        parts.push(format!("inherited\u{0}{}", block.inherited));
    }
    if let Some(target) = &block.target {
        // A file node's code is the file: both which file and what is in
        // it decide whether a recorded result is still valid.
        parts.push(format!(
            "target\u{0}{}\u{0}{}",
            target.path,
            target.digest.as_deref().unwrap_or_default()
        ));
    }
    // Bound applications keep the source fingerprint; selected names/values are
    // folded by session_fingerprint together with their arguments.
    let source_env;
    let env_refs = if block.attrs.get("env").is_some_and(|raw| raw.contains("${")) {
        source_env = parse_env(&block.attrs);
        &source_env
    } else {
        &block.env
    };
    for env in env_refs {
        // `source_text` adds `|format` only when one is given, so a block
        // without a format keeps the exact hash it always had.
        parts.push(format!("{}\u{0}{}", env.local_name, env.source_text()));
    }
    for dep in &block.deps {
        parts.push(dep.render());
    }
    for name in ["lease", "defer", "argv"] {
        if let Some(value) = block.attrs.get(name) {
            parts.push(format!("{name}={value}"));
        }
    }
    // `output-attrs=` is baked into the cached output's own image (see
    // `output::render_output_block_image`), so editing it must make the
    // cache stale. Only folded in when present: a fence without it keeps
    // the exact hash it always had, so existing cached output stays valid.
    if let Some(attrs) = block.attrs.get("output-attrs") {
        parts.push(format!("output-attrs\u{0}{attrs}"));
    }
    for name in ["inputs", "outputs"] {
        if let Some(value) = block.attrs.get(name) {
            parts.push(format!("{name}\u{0}{value}"));
        }
    }
    format!("{:08x}", fnv1a(parts.join("\u{0}").as_bytes()))
}

/// `fingerprint` plus the *resolved values* of the variables this block
/// actually references — only its own `env=` list and any `$NAME` its
/// `interpreter=` refers to (`crate::block_refs::interpreter_var_refs`), same
/// scoping `resolve_block_env` already applies. So a variable's *value*
/// changing (not just which variables the block declares) changes it too — a
/// re-answered `meshfox:var` prompt, a changed `--set`/env override, or an
/// upstream `from=` block now producing something different.
///
/// This is one block's own fingerprint. Anything that decides whether a
/// *recorded result* is still valid (session freshness, stored runs) uses
/// `crate::deps::closure_fingerprint`, which folds this together with the
/// same fingerprint of everything the block depends on.
///
/// Deliberately not part of `fingerprint` itself: that one also backs the
/// on-disk `<!-- meshfox:output ... hash="..." -->` cache
/// (`crate::output`), which has no notion of a "currently resolved"
/// variable value to fold in — a value is a purely session-scoped concept.
pub fn session_fingerprint(block: &CodeBlock, resolved_vars: &HashMap<String, String>) -> String {
    let mut names: Vec<String> = block.env.iter().map(|e| e.var_name.clone()).collect();
    if let Some(spec) = &block.interpreter {
        names.extend(crate::block_refs::interpreter_var_refs(spec));
    }
    names.extend(crate::block_refs::var_refs(block));
    names.retain(|name| !block.arguments.contains_key(name));
    names.extend(crate::block_refs::selected_env_var_names(block));
    names.sort();
    names.dedup();
    let base = fingerprint(block);
    if names.is_empty() && block.arguments.is_empty() {
        return base;
    }
    let mut parts = vec![base];
    for (name, value) in &block.arguments {
        parts.push(format!("arg:{name}\u{0}{value}"));
    }
    for name in names {
        let value = resolved_vars.get(&name).map(String::as_str).unwrap_or("");
        parts.push(format!("{name}\u{0}{value}"));
    }
    format!("{:08x}", fnv1a(parts.join("\u{0}").as_bytes()))
}

/// Folds already-computed fingerprints into one — order-sensitive, same
/// FNV-1a as [`fingerprint`]. For a caller that fingerprints a *set* of
/// blocks together (see `crate::deps::closure_fingerprint`); not mirrored in
/// the web UI, which never needs one.
pub fn combine_fingerprints<I: IntoIterator<Item = String>>(parts: I) -> String {
    let joined = parts.into_iter().collect::<Vec<_>>().join("\u{0}");
    format!("{:08x}", fnv1a(joined.as_bytes()))
}

pub fn parse_info_string(info: &str) -> (String, HashMap<String, String>) {
    let mut tokens = crate::attrs::tokenize(info).into_iter();
    let lang = tokens.next().unwrap_or_default();
    let attrs = crate::attrs::attrs_from_tokens(tokens);
    (lang, attrs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nushell_fences_run_under_nu_without_saying_so() {
        let md = "```nu name=\"a\"\n1\n```\n```nushell name=\"b\"\n2\n```\n```nu name=\"c\" interpreter=\"nu -n\"\n3\n```\n";
        let found: Vec<_> = scan_runnable_blocks("n", md)
            .into_iter()
            .map(|b| b.interpreter)
            .collect();
        assert_eq!(
            found,
            [Some("nu".into()), Some("nu".into()), Some("nu -n".into())]
        );
    }

    #[test]
    fn confirm_flag_parses_and_does_not_change_freshness() {
        let plain = scan_code_blocks("```bash name=x\necho hi\n```\n");
        for flag in ["confirm", "confirm=true", "confirm=\"true\""] {
            let blocks = scan_code_blocks(&format!("```bash name=x {flag}\necho hi\n```\n"));
            assert!(blocks[0].requires_confirmation());
            assert_eq!(fingerprint(&plain[0]), fingerprint(&blocks[0]));
            assert!(
                unknown_fence_attr(&format!("```bash name=x {flag}\necho hi\n```\n")).is_none()
            );
        }
        assert!(!plain[0].requires_confirmation());
        assert!(
            !scan_code_blocks("```bash name=x confirm=false\necho hi\n```\n")[0]
                .requires_confirmation()
        );
    }

    #[test]
    fn finds_named_runnable_block() {
        let md = "# Section\n\n```bash name=\"build\" cache\ncargo build\n```\n\ntail text\n";
        let blocks = scan_code_blocks(md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].lang, "bash");
        assert_eq!(blocks[0].name.as_deref(), Some("build"));
        assert!(blocks[0].cache);
        assert_eq!(blocks[0].code, "cargo build");
    }

    #[test]
    fn ignores_fences_without_name() {
        let md = "```bash\necho hi\n```\n";
        assert!(scan_code_blocks(md).is_empty());
    }

    #[test]
    fn ignores_a_four_space_indented_fence_as_an_indented_code_block_not_a_fence() {
        // Same trick SPEC.md itself uses to show a fence's literal syntax
        // as inert documentation (see "Constraint fences", "Runnable code
        // fences") rather than a real runnable/constraint block — must
        // stay inert even once that text is scanned as another node's own
        // body (e.g. spliced in via `include`).
        let md = "    ```bash name=\"build\" cache\n    echo hi\n    ```\n";
        assert!(scan_code_blocks(md).is_empty());
        assert!(
            scan_constraint_blocks("    ```starlark constraint\n    fail(\"x\")\n    ```\n")
                .is_empty()
        );
    }

    #[test]
    fn still_recognizes_a_fence_indented_by_up_to_three_spaces() {
        // e.g. nested one level under a Markdown list item — CommonMark's
        // indented-code-block rule only kicks in at 4+ spaces.
        let md = "  ```bash name=\"build\" cache\n  echo hi\n  ```\n";
        let blocks = scan_code_blocks(md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "  echo hi");
    }

    #[test]
    fn norun_keeps_a_fence_from_being_a_block_and_from_making_siblings_ambiguous() {
        let md = "```bash name=\"x\" norun\necho a\n```\n";
        assert!(scan_code_blocks(md).is_empty());
        assert!(scan_runnable_blocks("n", md).is_empty());
        // `norun=false` is the same as not writing it.
        let md = "```bash name=\"x\" norun=false\necho a\n```\n";
        assert_eq!(scan_code_blocks(md).len(), 1);
        // An example next to the one real unnamed fence leaves it implicit.
        let md = "```bash norun\nexample\n```\n\n```bash\nreal\n```\n";
        let blocks = scan_runnable_blocks("n", md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].name.as_deref(), Some("n"));
        assert_eq!(blocks[0].code, "real");
    }

    #[test]
    fn interpreter_defaults_to_none() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert_eq!(scan_code_blocks(md)[0].interpreter, None);
    }

    #[test]
    fn interpreter_attr_makes_a_non_bash_lang_runnable() {
        // `python` isn't `is_supported_lang`, but an explicit `interpreter=`
        // makes the fence a runnable candidate anyway.
        let md = "```python name=\"seed\" interpreter=\"python3 -u\"\nprint('hi')\n```\n";
        let blocks = scan_code_blocks(md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].interpreter.as_deref(), Some("python3 -u"));
    }

    #[test]
    fn button_body_is_kept_as_its_own_caption() {
        // A `button` fence has no `label=` attribute at all — its body
        // *is* the caption a UI renders on the button (see
        // `crate::exec::BUTTON_LANG`), same as any other fence's `code`.
        let md = "```button name=\"full-import\" deps=\"parsers/step-5\"\n🚀 Run everything\n```\n";
        let blocks = scan_code_blocks(md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "🚀 Run everything");
    }

    #[test]
    fn button_lang_is_runnable_with_no_interpreter() {
        // `button` is `is_supported_lang`, unlike `python` above — no
        // `interpreter=` needed for it to count as a runnable candidate.
        let md = "```button name=\"full-import\" deps=\"parsers/step-5\"\n```\n";
        let blocks = scan_code_blocks(md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].lang, "button");
    }

    #[test]
    fn scan_runnable_blocks_names_a_lone_unnamed_interpreter_fence_after_the_node() {
        let md = "```python interpreter=\"python3\"\nprint('hi')\n```\n";
        let blocks = scan_runnable_blocks("my-node", md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].name.as_deref(), Some("my-node"));
    }

    #[test]
    fn ignores_named_fence_in_an_unsupported_language() {
        // A `yaml`/`json`/... example fence some `name=` was still added
        // to (or copy-pasted from a bash one) never counts as runnable —
        // meshfox only knows how to execute bash/sh, see `crate::exec`.
        let md = "```yaml name=\"config\"\nkey: value\n```\n";
        assert!(scan_code_blocks(md).is_empty());
    }

    #[test]
    fn scan_runnable_blocks_ignores_the_lone_unnamed_fence_in_an_unsupported_language() {
        // The exact shape of an ordinary (non-canvas) Markdown README: one
        // unnamed `yaml` config example under a heading with no meshfox
        // structure of its own — must not be mistaken for "the" runnable
        // block of its enclosing node just because it's the only fence
        // with a non-empty info string.
        let md = "```yaml\nkey: value\n```\n";
        assert!(scan_runnable_blocks("my-node", md).is_empty());
    }

    #[test]
    fn scan_runnable_blocks_skips_an_unsupported_lang_fence_when_picking_the_lone_unnamed_one() {
        // A supported-language unnamed fence still gets implicitly named,
        // even alongside an unsupported-language one — the latter was
        // never a candidate to begin with, so it doesn't make the choice
        // "ambiguous".
        let md = "```yaml\nkey: value\n```\n\n```bash\necho hi\n```\n";
        let blocks = scan_runnable_blocks("my-node", md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].lang, "bash");
        assert_eq!(blocks[0].name.as_deref(), Some("my-node"));
    }

    #[test]
    fn scan_runnable_blocks_names_a_lone_unnamed_fence_after_the_node() {
        let md = "```bash\necho hi\n```\n";
        let blocks = scan_runnable_blocks("my-node", md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].name.as_deref(), Some("my-node"));
    }

    #[test]
    fn scan_runnable_blocks_never_mistakes_cached_output_for_the_implicit_block() {
        // A cached-output block is itself an unnamed ` ```text ` fence
        // (see output::render_output_block) — without excluding it, *every*
        // named+cached block would spuriously grow a second "implicit"
        // block once it had ever been run, named after its own node.
        let md = concat!(
            "```bash name=\"smoke\" cache\necho hi\n```\n",
            "<!-- meshfox:output name=\"smoke\" -->\n",
            "```text\nexit code: 0\n\nhi\n```\n",
            "<!-- /meshfox:output -->\n",
        );
        let blocks = scan_runnable_blocks("smoke-test", md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].name.as_deref(), Some("smoke"));
    }

    #[test]
    fn scan_runnable_blocks_leaves_multiple_unnamed_fences_unnamed() {
        // Ambiguous which one would be "the" implicit block — neither gets
        // a name, same as scan_code_blocks already treats any unnamed
        // fence (matches ignores_fences_without_name above).
        let md = "```bash\necho a\n```\n\n```bash\necho b\n```\n";
        assert!(scan_runnable_blocks("my-node", md).is_empty());
    }

    #[test]
    fn scan_runnable_blocks_names_the_sole_unnamed_fence_even_alongside_named_ones() {
        let md = "```bash name=\"build\" cache\ncargo build\n```\n\n```bash\necho hi\n```\n";
        let blocks = scan_runnable_blocks("my-node", md);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].name.as_deref(), Some("build"));
        assert_eq!(blocks[1].name.as_deref(), Some("my-node"));
    }

    #[test]
    fn scan_runnable_blocks_explicit_name_still_wins_over_implicit() {
        // An explicit `name=` always takes precedence — a fence naming
        // itself after the node explicitly behaves exactly the same as
        // the implicit case (both end up with name == node_id), just
        // without needing scan_runnable_blocks's fallback at all.
        let md = "```bash name=\"my-node\"\necho hi\n```\n";
        assert_eq!(scan_code_blocks(md)[0].name.as_deref(), Some("my-node"));
        assert_eq!(
            scan_runnable_blocks("my-node", md)[0].name.as_deref(),
            Some("my-node")
        );
    }

    #[test]
    fn deps_defaults_to_empty() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert!(scan_code_blocks(md)[0].deps.is_empty());
    }

    #[test]
    fn deps_parses_bare_and_qualified_names() {
        let md = "```bash name=\"deploy\" deps=\"build,other-node/test\"\necho hi\n```\n";
        let deps = &scan_code_blocks(md)[0].deps;
        assert_eq!(
            deps,
            &vec![
                BlockRef {
                    node_id: None,
                    block_name: "build".to_string(),
                    sync: false,
                    condition: None,
                },
                BlockRef {
                    node_id: Some("other-node".to_string()),
                    block_name: "test".to_string(),
                    sync: false,
                    condition: None,
                },
            ]
        );
    }

    #[test]
    fn deps_parses_conditions_in_every_form_and_renders_them_back() {
        let md = "```bash name=\"c\" deps=\"a?FLAG,b?!FLAG,n/c?$PROVIDER=claude,d?!PROVIDER=none!,e[lang=$L]?FLAG\"\necho hi\n```\n";
        let deps = &scan_code_blocks(md)[0].deps;
        let cond = |negate: bool, var: &str, equals: Option<&str>| {
            Some(DepCondition {
                negate,
                var: var.to_string(),
                equals: equals.map(str::to_string),
            })
        };
        assert_eq!(deps[0].block_name, "a");
        assert_eq!(deps[0].condition, cond(false, "FLAG", None));
        assert_eq!(deps[1].condition, cond(true, "FLAG", None));
        assert_eq!(deps[2].node_id.as_deref(), Some("n"));
        assert_eq!(deps[2].block_name, "c");
        assert_eq!(deps[2].condition, cond(false, "PROVIDER", Some("claude")));
        assert_eq!(deps[3].condition, cond(true, "PROVIDER", Some("none")));
        assert!(deps[3].sync);
        assert_eq!(deps[4].block_name, "e[lang=$L]");
        assert_eq!(deps[4].condition, cond(false, "FLAG", None));
        assert_eq!(
            deps.iter().map(BlockRef::render).collect::<Vec<_>>(),
            vec![
                "a?FLAG",
                "b?!FLAG",
                "n/c?PROVIDER=claude",
                "d?!PROVIDER=none!",
                "e[lang=$L]?FLAG"
            ]
        );
    }

    #[test]
    fn a_question_mark_inside_application_arguments_is_not_a_condition() {
        let plain = parse_block_ref("e[q=\"x?y\"]");
        assert_eq!(plain.block_name, "e[q=\"x?y\"]");
        assert!(plain.condition.is_none());
        let conditional = parse_block_ref("e[q=\"x?y\"]?FLAG");
        assert_eq!(conditional.block_name, "e[q=\"x?y\"]");
        assert_eq!(conditional.condition.unwrap().var, "FLAG");
    }

    #[test]
    fn a_bare_question_mark_parses_to_an_empty_condition_for_validate_to_reject() {
        let dep = parse_block_ref("fix?");
        assert_eq!(dep.block_name, "fix");
        assert_eq!(dep.condition.as_ref().map(|c| c.var.as_str()), Some(""));
        assert!(parse_block_ref("fix").condition.is_none());
    }

    #[test]
    fn dep_condition_holds_for_bool_and_comparisons() {
        let c = |s: &str| parse_block_ref(&format!("x?{s}")).condition.unwrap();
        assert!(c("F").holds("true", true) && !c("F").holds("false", true));
        assert!(!c("!F").holds("true", true) && c("!F").holds("false", true));
        assert!(c("P=a").holds("a", true) && !c("P=a").holds("b", true));
        assert!(!c("!P=a").holds("a", true) && c("!P=a").holds("b", true));
    }

    #[test]
    fn deps_parses_trailing_bang_as_sync_on_bare_and_qualified_names() {
        let md = "```bash name=\"deploy\" deps=\"build!,other-node/test!\"\necho hi\n```\n";
        let deps = &scan_code_blocks(md)[0].deps;
        assert_eq!(
            deps,
            &vec![
                BlockRef {
                    node_id: None,
                    block_name: "build".to_string(),
                    sync: true,
                    condition: None,
                },
                BlockRef {
                    node_id: Some("other-node".to_string()),
                    block_name: "test".to_string(),
                    sync: true,
                    condition: None,
                },
            ]
        );
    }

    #[test]
    fn fingerprint_changes_when_a_deps_entry_gains_the_sync_suffix() {
        let a = &scan_code_blocks("```bash name=\"x\" deps=\"y\"\necho hi\n```\n")[0];
        let b = &scan_code_blocks("```bash name=\"x\" deps=\"y!\"\necho hi\n```\n")[0];
        assert_ne!(fingerprint(a), fingerprint(b));
    }

    #[test]
    fn cache_defaults_to_false() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        let blocks = scan_code_blocks(md);
        assert!(!blocks[0].cache);
    }

    #[test]
    fn env_defaults_to_empty() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert!(scan_code_blocks(md)[0].env.is_empty());
    }

    #[test]
    fn env_parses_bare_dollar_as_pass_through() {
        let md = "```bash name=\"install\" env=\"$INSTALL_PATH\"\necho hi\n```\n";
        let env = &scan_code_blocks(md)[0].env;
        assert_eq!(
            env,
            &vec![EnvRef {
                format: None,
                local_name: "INSTALL_PATH".to_string(),
                var_name: "INSTALL_PATH".to_string()
            }]
        );
    }

    #[test]
    fn env_dollar_prefix_is_optional_for_pass_through() {
        let md = "```bash name=\"install\" env=\"INSTALL_PATH\"\necho hi\n```\n";
        let env = &scan_code_blocks(md)[0].env;
        assert_eq!(
            env,
            &vec![EnvRef {
                format: None,
                local_name: "INSTALL_PATH".to_string(),
                var_name: "INSTALL_PATH".to_string()
            }]
        );
    }

    #[test]
    fn env_parses_rename_with_and_without_dollar() {
        let md = "```bash name=\"install\" env=\"PREFIX=$INSTALL_PATH,MODE2=MODE\"\necho hi\n```\n";
        let env = &scan_code_blocks(md)[0].env;
        assert_eq!(
            env,
            &vec![
                EnvRef {
                    format: None,
                    local_name: "PREFIX".to_string(),
                    var_name: "INSTALL_PATH".to_string()
                },
                EnvRef {
                    format: None,
                    local_name: "MODE2".to_string(),
                    var_name: "MODE".to_string()
                },
            ]
        );
    }

    #[test]
    fn env_parses_multiple_comma_separated_entries() {
        let md = "```bash name=\"x\" env=\"$A,$B,C=$D\"\necho hi\n```\n";
        let env = &scan_code_blocks(md)[0].env;
        assert_eq!(
            env,
            &vec![
                EnvRef {
                    format: None,
                    local_name: "A".to_string(),
                    var_name: "A".to_string()
                },
                EnvRef {
                    format: None,
                    local_name: "B".to_string(),
                    var_name: "B".to_string()
                },
                EnvRef {
                    format: None,
                    local_name: "C".to_string(),
                    var_name: "D".to_string()
                },
            ]
        );
    }

    #[test]
    fn default_flag_defaults_to_false() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert!(!scan_code_blocks(md)[0].default);
    }

    #[test]
    fn default_flag_parses_bare_and_explicit_false() {
        let md = "```bash name=\"x\" default\necho hi\n```\n\n```bash name=\"y\" default=false\necho hi\n```\n";
        let blocks = scan_code_blocks(md);
        assert!(blocks[0].default);
        assert!(!blocks[1].default);
    }

    #[test]
    fn tty_flag_defaults_to_false() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert!(!scan_code_blocks(md)[0].tty);
    }

    #[test]
    fn tty_flag_parses_bare_and_explicit_false() {
        let md =
            "```bash name=\"x\" tty\necho hi\n```\n\n```bash name=\"y\" tty=false\necho hi\n```\n";
        let blocks = scan_code_blocks(md);
        assert!(blocks[0].tty);
        assert!(!blocks[1].tty);
    }

    #[test]
    fn autoclose_flag_defaults_to_false() {
        let md = "```bash name=\"x\" tty\necho hi\n```\n";
        assert!(!scan_code_blocks(md)[0].autoclose);
    }

    #[test]
    fn autoclose_flag_parses_bare_and_explicit_false() {
        let md = "```bash name=\"x\" tty autoclose\necho hi\n```\n\n```bash name=\"y\" tty autoclose=false\necho hi\n```\n";
        let blocks = scan_code_blocks(md);
        assert!(blocks[0].autoclose);
        assert!(!blocks[1].autoclose);
    }

    #[test]
    fn service_flag_defaults_to_false() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert!(!scan_code_blocks(md)[0].service);
    }

    #[test]
    fn service_flag_parses_bare_and_explicit_false() {
        let md = "```bash name=\"x\" service\necho hi\n```\n\n```bash name=\"y\" service=false\necho hi\n```\n";
        let blocks = scan_code_blocks(md);
        assert!(blocks[0].service);
        assert!(!blocks[1].service);
    }

    #[test]
    fn always_flag_defaults_to_false() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert!(!scan_code_blocks(md)[0].always);
    }

    #[test]
    fn always_flag_parses_bare_and_explicit_false() {
        let md =
            "```bash name=\"x\" always\necho hi\n```\n\n```bash name=\"y\" always=false\necho hi\n```\n";
        let blocks = scan_code_blocks(md);
        assert!(blocks[0].always);
        assert!(!blocks[1].always);
    }

    #[test]
    fn autorun_flag_defaults_to_false() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert!(!scan_code_blocks(md)[0].autorun);
    }

    #[test]
    fn autorun_flag_parses_bare_and_explicit_false() {
        let md =
            "```bash name=\"x\" autorun\necho hi\n```\n\n```bash name=\"y\" autorun=false\necho hi\n```\n";
        let blocks = scan_code_blocks(md);
        assert!(blocks[0].autorun);
        assert!(!blocks[1].autorun);
    }

    #[test]
    fn render_defaults_to_none() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert_eq!(scan_code_blocks(md)[0].render, None);
    }

    #[test]
    fn render_parses_any_string_leniently() {
        let md = "```bash name=\"x\" render=\"form\"\necho hi\n```\n\n```bash name=\"y\" render=\"not-a-real-kind\"\necho hi\n```\n";
        let blocks = scan_code_blocks(md);
        assert_eq!(blocks[0].render, Some("form".to_string()));
        // Lenient at parse time -- an unrecognized kind is still parsed;
        // `deps::validate` is what actually rejects it (see deps.rs tests).
        assert_eq!(blocks[1].render, Some("not-a-real-kind".to_string()));
    }

    #[test]
    fn fold_flag_defaults_to_false() {
        let md = "```bash name=\"x\"\necho hi\n```\n";
        assert!(!scan_code_blocks(md)[0].fold);
    }

    #[test]
    fn fold_flag_parses_bare_and_explicit_false() {
        let md = "```bash name=\"x\" fold\necho hi\n```\n\n```bash name=\"y\" fold=false\necho hi\n```\n";
        let blocks = scan_code_blocks(md);
        assert!(blocks[0].fold);
        assert!(!blocks[1].fold);
    }

    #[test]
    fn is_default_true_for_explicit_flag_or_name_matching_node_id() {
        let md = "```bash name=\"build\" default\necho hi\n```\n";
        let flagged = &scan_code_blocks(md)[0];
        assert!(is_default(flagged, "any-node"));

        let md = "```bash name=\"my-node\"\necho hi\n```\n";
        let by_name = &scan_code_blocks(md)[0];
        assert!(is_default(by_name, "my-node"));
        assert!(!is_default(by_name, "other-node"));
    }

    #[test]
    fn default_block_finds_the_sole_qualifying_block() {
        let md =
            "```bash name=\"build\"\necho a\n```\n\n```bash name=\"run\" default\necho b\n```\n";
        let blocks = scan_code_blocks(md);
        let default = default_block("node", &blocks).unwrap();
        assert_eq!(default.unwrap().name.as_deref(), Some("run"));
    }

    #[test]
    fn default_block_ok_none_when_nothing_qualifies() {
        let md = "```bash name=\"build\"\necho a\n```\n\n```bash name=\"run\"\necho b\n```\n";
        let blocks = scan_code_blocks(md);
        assert_eq!(default_block("node", &blocks).unwrap(), None);
    }

    #[test]
    fn default_block_errs_when_more_than_one_qualifies() {
        // "node" is both explicitly named after the node id (implicit
        // default) and there's a second block explicitly flagged default
        // too — only one is allowed.
        let md =
            "```bash name=\"node\"\necho a\n```\n\n```bash name=\"run\" default\necho b\n```\n";
        let blocks = scan_code_blocks(md);
        let err = default_block("node", &blocks).unwrap_err();
        assert_eq!(err.len(), 2);
        assert!(err.contains(&"node".to_string()));
        assert!(err.contains(&"run".to_string()));
    }

    #[test]
    fn multiple_blocks_in_order() {
        let md = "```bash name=\"a\"\necho a\n```\ntext\n```bash name=\"b\"\necho b\n```\n";
        let blocks = scan_code_blocks(md);
        let names: Vec<_> = blocks.iter().map(|b| b.name.clone().unwrap()).collect();
        assert_eq!(names, vec!["a", "b"]);
    }

    #[test]
    fn span_covers_whole_fence() {
        let md = "```bash name=\"a\"\necho a\n```\nafter";
        let blocks = scan_code_blocks(md);
        assert_eq!(
            &md[blocks[0].span.clone()],
            "```bash name=\"a\"\necho a\n```"
        );
    }

    #[test]
    fn shorter_nested_fence_does_not_close_a_longer_outer_one() {
        // A 4-backtick fence wrapping a 3-backtick example, same convention
        // README.md itself uses to show a fence-inside-a-fence. The inner
        // ``` markers must not end the outer fence early.
        let md = "````markdown\n```bash name=\"inner\"\necho hi\n```\n````\n";
        // The inner ``` markers are just content of the outer fence, so
        // scan_code_blocks (backtick fences only) sees the outer fence as
        // unnamed (info = "markdown", no name= attr) and finds no runnable
        // block at all — not a spurious one named "inner".
        assert!(scan_code_blocks(md).is_empty());
    }

    #[test]
    fn closing_fence_must_be_at_least_as_long_as_opening() {
        // A 4-backtick fence is not closed by a 3-backtick line.
        let raw = scan_raw_fences("````text\nline with ``` inside\n````\n");
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0].delim_len, 4);
        assert_eq!(raw[0].code, "line with ``` inside");
    }

    #[test]
    fn arbitrary_backtick_runs_in_content_do_not_confuse_a_long_enough_fence() {
        // Simulates cached command output containing runs of backticks up
        // to length 5; a 6-backtick wrapper must stay intact around it.
        let md =
            "``````text\nexit code: 0\n\n# not a heading\n```\n````\n`````\ntail\n``````\nafter\n";
        let raw = scan_raw_fences(md);
        assert_eq!(raw.len(), 1);
        assert!(raw[0].code.contains("# not a heading"));
        assert!(raw[0].code.contains("`````"));
    }

    #[test]
    fn scan_constraint_blocks_finds_a_flagged_fence() {
        let md = "prose\n\n```starlark constraint\nfail(\"bad\")\n```\n\nmore prose";
        let blocks = scan_constraint_blocks(md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "fail(\"bad\")");
        assert_eq!(blocks[0].name, None);
    }

    #[test]
    fn scan_constraint_blocks_ignores_a_plain_starlark_fence() {
        // No bare `constraint` flag — just an example/documentation fence,
        // not a real check.
        let md = "```starlark\nfail(\"bad\")\n```";
        assert!(scan_constraint_blocks(md).is_empty());
    }

    #[test]
    fn scan_constraint_blocks_ignores_wrong_language_even_with_the_flag() {
        let md = "```lua constraint\nfail(\"bad\")\n```";
        assert!(scan_constraint_blocks(md).is_empty());
    }

    #[test]
    fn scan_constraint_blocks_reads_the_name_attribute() {
        let md = "```starlark constraint name=\"table-shape\"\npass\n```";
        let blocks = scan_constraint_blocks(md);
        assert_eq!(blocks[0].name.as_deref(), Some("table-shape"));
    }

    #[test]
    fn scan_constraint_blocks_finds_several_in_document_order() {
        let md = "```starlark constraint name=\"a\"\npass\n```\n\ntext\n\n```starlark constraint name=\"b\"\npass\n```\n";
        let blocks = scan_constraint_blocks(md);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].name.as_deref(), Some("a"));
        assert_eq!(blocks[1].name.as_deref(), Some("b"));
    }

    #[test]
    fn scan_constraint_blocks_coexists_with_prose_and_other_fences() {
        let md = "some description\n\n```bash name=\"build\"\ncargo build\n```\n\n```starlark constraint\npass\n```\n";
        let blocks = scan_constraint_blocks(md);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "pass");
    }

    #[test]
    fn strip_fence_attrs_drops_meshfox_attributes() {
        let md = "prose\n\n```bash name=\"build\" cache deps=\"x\"\necho hi\n```\n\nmore prose";
        let stripped = strip_fence_attrs(md);
        assert!(stripped.contains("```bash\necho hi\n```"));
        assert!(!stripped.contains("name="));
        assert!(!stripped.contains("cache"));
        assert!(stripped.starts_with("prose\n\n"));
        assert!(stripped.ends_with("more prose"));
    }

    #[test]
    fn strip_fence_attrs_leaves_plain_text_untouched() {
        let md = "just prose, no fences\n";
        assert_eq!(strip_fence_attrs(md), md);
    }

    // TODO.canvas.md: "Ошибка при неизвестных параметрах в validate" —
    // `unknown_fence_attr` is `validate`-only, same split as
    // `mdcanvas::unknown_node_edge_attr`.
    #[test]
    fn unknown_fence_attr_is_none_for_known_attributes_only() {
        let md = "```bash name=\"build\" cache deps=\"other\"\ncargo build\n```\n";
        assert_eq!(unknown_fence_attr(md), None);
    }

    // `web/src/fence.ts`'s `fingerprint` must hash env formats exactly like
    // this (see `web/scripts/block-details.test.mjs`, same constants).
    #[test]
    fn env_format_is_part_of_the_fingerprint() {
        let block = |env: &str| {
            let md = format!("```bash name=\"b\" env=\"{env}\"\nx\n```\n");
            scan_code_blocks(&md).remove(0)
        };
        let plain = fingerprint(&block("IDS"));
        let space = fingerprint(&block("IDS|space"));
        let pg = fingerprint(&block("L=IDS|pg"));
        assert_ne!(plain, space);
        assert_ne!(space, pg);
        // Fixed vectors, shared with the TypeScript port.
        assert_eq!(plain, "8124c0c5");
        assert_eq!(space, "555eb9b7");
        assert_eq!(pg, "01cf924c");
    }

    #[test]
    fn cancel_is_a_known_fence_attribute() {
        let md = "```form name=\"review\" send=\"Go\" cancel=\"Stop\"\n```\n";
        assert_eq!(unknown_fence_attr(md), None);
    }

    #[test]
    fn unknown_fence_attr_catches_a_typo_d_attribute() {
        let md = "```bash name=\"build\" cach\ncargo build\n```\n";
        let err = unknown_fence_attr(md).expect("cach is not a known attribute");
        assert_eq!(err.attr, "cach");
        assert!(err.context.contains("build"));
    }

    #[test]
    fn unknown_fence_attr_also_checks_an_unnamed_fence() {
        let md = "```bash cach\ncargo build\n```\n";
        let err = unknown_fence_attr(md).expect("cach is not a known attribute");
        assert_eq!(err.attr, "cach");
    }

    #[test]
    fn fingerprint_is_deterministic_for_the_same_block() {
        let md = "```bash name=\"x\" env=\"$A\" deps=\"y\"\necho hi\n```\n";
        let block = &scan_code_blocks(md)[0];
        assert_eq!(fingerprint(block), fingerprint(block));
    }

    #[test]
    fn fingerprint_changes_when_the_code_changes() {
        let a = &scan_code_blocks("```bash name=\"x\"\necho a\n```\n")[0];
        let b = &scan_code_blocks("```bash name=\"x\"\necho b\n```\n")[0];
        assert_ne!(fingerprint(a), fingerprint(b));
    }

    #[test]
    fn fingerprint_changes_when_env_changes() {
        let a = &scan_code_blocks("```bash name=\"x\" env=\"$A\"\necho hi\n```\n")[0];
        let b = &scan_code_blocks("```bash name=\"x\" env=\"$B\"\necho hi\n```\n")[0];
        assert_ne!(fingerprint(a), fingerprint(b));
    }

    #[test]
    fn fingerprint_changes_when_deps_changes() {
        let a = &scan_code_blocks("```bash name=\"x\" deps=\"a\"\necho hi\n```\n")[0];
        let b = &scan_code_blocks("```bash name=\"x\" deps=\"b\"\necho hi\n```\n")[0];
        assert_ne!(fingerprint(a), fingerprint(b));
    }

    #[test]
    fn fingerprint_changes_when_interpreter_changes() {
        let a = &scan_code_blocks("```python name=\"x\" interpreter=\"python3\"\npass\n```\n")[0];
        let b =
            &scan_code_blocks("```python name=\"x\" interpreter=\"python3.11\"\npass\n```\n")[0];
        assert_ne!(fingerprint(a), fingerprint(b));
    }

    #[test]
    fn session_fingerprint_changes_when_a_referenced_var_value_changes() {
        let block = &scan_code_blocks("```bash name=\"x\" env=\"$A\"\necho hi\n```\n")[0];
        let mut a = HashMap::new();
        a.insert("A".to_string(), "1".to_string());
        let mut b = HashMap::new();
        b.insert("A".to_string(), "2".to_string());
        assert_ne!(
            session_fingerprint(block, &a),
            session_fingerprint(block, &b)
        );
    }

    #[test]
    fn session_fingerprint_ignores_an_unrelated_var_value_changing() {
        let block = &scan_code_blocks("```bash name=\"x\" env=\"$A\"\necho hi\n```\n")[0];
        let mut a = HashMap::new();
        a.insert("A".to_string(), "1".to_string());
        a.insert("UNRELATED".to_string(), "1".to_string());
        let mut b = HashMap::new();
        b.insert("A".to_string(), "1".to_string());
        b.insert("UNRELATED".to_string(), "2".to_string());
        assert_eq!(
            session_fingerprint(block, &a),
            session_fingerprint(block, &b)
        );
    }

    #[test]
    fn session_fingerprint_changes_when_an_interpreter_referenced_var_value_changes() {
        let block =
            &scan_code_blocks("```python name=\"x\" interpreter=\"$PYTHON -u\"\npass\n```\n")[0];
        let mut a = HashMap::new();
        a.insert("PYTHON".to_string(), "python3".to_string());
        let mut b = HashMap::new();
        b.insert("PYTHON".to_string(), "python3.11".to_string());
        assert_ne!(
            session_fingerprint(block, &a),
            session_fingerprint(block, &b)
        );
    }

    #[test]
    fn session_fingerprint_matches_plain_fingerprint_for_a_block_with_no_vars() {
        let block = &scan_code_blocks("```bash name=\"x\"\necho hi\n```\n")[0];
        assert_eq!(
            session_fingerprint(block, &HashMap::new()),
            fingerprint(block)
        );
    }

    #[test]
    fn fingerprint_ignores_attributes_that_do_not_affect_execution() {
        // `cache`/`tty`/`default`/`name` itself don't change what running
        // the block actually does — only its code/lang/interpreter/env=/
        // deps= do.
        let a = &scan_code_blocks("```bash name=\"x\" cache\necho hi\n```\n")[0];
        let b = &scan_code_blocks("```bash name=\"y\"\necho hi\n```\n")[0];
        assert_eq!(fingerprint(a), fingerprint(b));
    }

    #[test]
    fn unknown_fence_attr_ignores_an_unsupported_language() {
        // `yaml` isn't `is_supported_lang`, so this is never a candidate
        // fence at all — a typo'd key here is just prose to meshfox.
        let md = "```yaml cach\nkey: value\n```\n";
        assert_eq!(unknown_fence_attr(md), None);
    }

    #[test]
    fn every_suggested_fence_attribute_is_a_known_one() {
        for attr in crate::suggest::FENCE_VALUE_ATTRS
            .iter()
            .chain(crate::suggest::FENCE_FLAG_ATTRS)
        {
            assert!(
                FENCE_ATTRS.contains(attr),
                "{attr:?} is offered by completion but rejected by `meshfox validate`"
            );
        }
    }
}
