// Client-side mirror of crates/core/src/fence.rs's runnable-fence scan plus
// crates/core/src/output.rs's cached-output marker convention. Splits a
// node's Markdown body into alternating prose and runnable-code segments
// so the UI can render each code block with its own Run button and (if
// present) its own parsed output, instead of one opaque blob of Markdown —
// see README.md for the conventions themselves.

export function tokenize(s: string): string[] {
  const tokens: string[] = [];
  let cur = "";
  let quote: string | null = null;
  for (const c of s) {
    if ((c === '"' || c === "'") && (quote === null || quote === c)) {
      quote = quote === null ? c : null;
      cur += c;
    } else if (/\s/.test(c) && quote === null) {
      if (cur) {
        tokens.push(cur);
        cur = "";
      }
    } else {
      cur += c;
    }
  }
  if (cur) tokens.push(cur);
  return tokens;
}

function unquote(v: string): string {
  if (v.length >= 2 && (v.startsWith('"') || v.startsWith("'")) && v.endsWith(v[0])) {
    return v.slice(1, -1);
  }
  return v;
}

export function attrsFromTokens(tokens: string[]): Record<string, string> {
  const attrs: Record<string, string> = {};
  for (const tok of tokens) {
    const eq = tok.indexOf("=");
    if (eq >= 0) {
      attrs[tok.slice(0, eq)] = unquote(tok.slice(eq + 1));
    } else {
      attrs[tok] = "true";
    }
  }
  return attrs;
}

/** One entry of a fence's `env=` list — mirrors `core::fence::EnvRef`:
 * which declared `meshfox:var` to pull a value from (`varName`), and what
 * to call it in this block's own process environment (`localName`). */
export interface EnvRef {
  localName: string;
  varName: string;
  /** `|format` after the variable (`env="IDS|space"`): how a `list` variable
   * is rendered for this block. Absent means JSON. */
  format?: string;
}

/** A leading `$` is purely cosmetic (`env="$VAR"` and `env="VAR"` mean the
 * same thing) — direct port of `core::fence::parse_env_ref`. */
function parseEnvRef(s: string): EnvRef {
  // `NAME`, `LOCAL=NAME`, either optionally followed by `|format`.
  const splitFormat = (value: string): { varName: string; format?: string } => {
    const bar = value.indexOf("|");
    if (bar === -1) return { varName: value.trim().replace(/^\$(?!\{)/, "") };
    return {
      varName: value.slice(0, bar).trim().replace(/^\$(?!\{)/, ""),
      format: value.slice(bar + 1).trim(),
    };
  };
  const eq = s.indexOf("=");
  if (eq === -1) {
    const { varName, format } = splitFormat(s);
    return format === undefined ? { localName: varName, varName } : { localName: varName, varName, format };
  }
  const local = s.slice(0, eq).trim();
  const { varName, format } = splitFormat(s.slice(eq + 1));
  return format === undefined ? { localName: local, varName } : { localName: local, varName, format };
}

/** Splits a fence's raw `env="a,LOCAL=$b"` attribute into its individual
 * references — direct port of `core::fence::parse_env_list`. */
export function parseEnvList(raw: string): EnvRef[] {
  return raw
    .split(",")
    .map((s) => s.trim())
    .filter((s) => s.length > 0)
    .map(parseEnvRef);
}

/** Preview canonical applications reported by the server; never resolve values. */
export function selectedEnvNames(template: string, application: string): string | null {
  const start = application.indexOf("[");
  if (start < 0) return null;
  const values: Record<string, string> = {};
  for (const match of application.slice(start + 1, -1).matchAll(/([A-Za-z_]\w*)=("(?:\\.|[^"\\])*"|[^,\]]+)/g)) {
    try { values[match[1]] = match[2].startsWith('"') ? JSON.parse(match[2]) : match[2]; }
    catch { return null; }
  }
  let missing = false;
  const name = template.replace(/\$\{([A-Za-z_]\w*)\}/g, (_, key: string) => {
    if (!(key in values)) { missing = true; return ""; }
    return values[key];
  });
  return missing || !/^[A-Za-z_]\w*$/.test(name) ? null : name;
}

export interface CachedOutput {
  exitCode: number;
  text: string;
  /** The human-readable duration `core::output::format_duration_ms` already
   * rendered into the header (`"2.3s"`, `"1m 05s"`, ...) — kept as the same
   * string rather than re-parsed back into milliseconds, since nothing here
   * needs to do arithmetic on it, only display it. `undefined` for cached
   * output written before this field existed (no `· <duration>` in the
   * header at all). */
  durationText?: string;
  /** True when the fence's own live fingerprint (see `fingerprint` below)
   * no longer matches the `hash=` its cached-output marker was written
   * with — the code/lang/interpreter/env=/deps= changed since this output
   * was captured. Also true for a marker with no `hash=` at all (cached
   * before this field existed — nothing to compare against, so treated the
   * same as stale). Never hides/discards the cached text itself, only
   * flags it — see SPEC.md's "Cached output". */
  stale: boolean;
  /** `output="markdown"` mode only (`core::output::render_output_block_markdown`):
   * stderr, captured and rendered separately from `text` (stdout — the
   * half actually meant to be parsed as Markdown) as its own plain-text
   * block, shown *before* it regardless of the two streams' real emission
   * order relative to each other. `undefined` for text-mode output (which
   * never splits the two) or a markdown-mode block with no stderr at all. */
  stderrText?: string;
}

/** FNV-1a over UTF-8 bytes, returned as 8 lowercase hex digits — must stay
 * byte-for-byte in sync with `core::fence::fingerprint`'s own Rust
 * implementation (see that function's own doc comment for why this is
 * hand-ported rather than shared): same offset/prime constants, same
 * unsigned-32-bit wraparound. `Math.imul` is what gives the 32-bit wrapping
 * multiply JS numbers don't have natively. */
function fnv1aHex(bytes: Uint8Array): string {
  let hash = 0x811c9dc5;
  for (const byte of bytes) {
    hash ^= byte;
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(16).padStart(8, "0");
}

const NUL = "\u0000";

/** Index of the `?` that starts a `deps=` entry's condition (`fix?USE_AGENT`):
 * the first one outside quotes and outside the `[...]` application arguments.
 * Mirrors `core::fence::condition_start`. */
export function depConditionStart(s: string): number {
  let depth = 0;
  let quoted = false;
  let escape = false;
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (escape) { escape = false; continue; }
    if (quoted && c === "\\") { escape = true; continue; }
    if (c === '"') { quoted = !quoted; continue; }
    if (quoted) continue;
    if (c === "[") depth += 1;
    else if (c === "]") depth = Math.max(0, depth - 1);
    else if (c === "?" && depth === 0) return i;
  }
  return -1;
}

/** One raw `deps=` token the way `core::fence::BlockRef::render` writes it
 * back: the `?COND` part is normalized (whitespace trimmed, a cosmetic `$`
 * before the variable name dropped); a token without a condition is returned
 * untouched, so every existing fingerprint stays what it was. */
function normalizeDepToken(raw: string): string {
  const sync = raw.endsWith("!");
  const body = sync ? raw.slice(0, -1) : raw;
  const at = depConditionStart(body);
  if (at === -1) return raw;
  let condition = body.slice(at + 1).trim();
  let negate = false;
  if (condition.startsWith("!")) {
    negate = true;
    condition = condition.slice(1).trimStart();
  }
  const eq = condition.indexOf("=");
  let name = (eq >= 0 ? condition.slice(0, eq) : condition).trim();
  if (name.startsWith("$") && !name.startsWith("${")) name = name.slice(1);
  const value = eq >= 0 ? `=${condition.slice(eq + 1).trim()}` : "";
  return `${body.slice(0, at)}?${negate ? "!" : ""}${name}${value}${sync ? "!" : ""}`;
}

/** Mirrors `core::fence::fingerprint(block)` field-for-field: `lang`, `code`,
 * `interpreter` (empty string when unset, same as Rust's
 * `unwrap_or_default()`), then each `env=` entry as its own `local\0var`
 * pair (same `local_name`/`var_name` split+dollar-strip
 * `core::fence::parse_env_ref` does), then each raw `deps=` token (already in the
 * exact `node-id/block-name`-or-bare-name shape Rust reconstructs its own
 * parsed `BlockRef`s back into; a `?COND` suffix is normalized the way
 * `BlockRef::render` writes it). Joined with NUL,
 * hashed as UTF-8 bytes — see `fnv1aHex`. */
export function fingerprint(
  lang: string,
  code: string,
  interpreter: string | undefined,
  envAttr: string | undefined,
  depsAttr: string | undefined,
  outputAttr?: string,
  inputsAttr?: string,
  outputsAttr?: string,
): string {
  const parts = [lang, code, interpreter ?? ""];
  for (const raw of (envAttr ?? "").split(",").map((s) => s.trim()).filter((s) => s.length > 0)) {
    // Same split as `core::fence::parse_env_ref`: `local\0var` with `|format`
    // appended to the variable only when one is given.
    const ref = parseEnvRef(raw);
    parts.push(`${ref.localName}${NUL}${ref.varName}${ref.format === undefined ? "" : `|${ref.format}`}`);
  }
  for (const raw of (depsAttr ?? "").split(",").map((s) => s.trim()).filter((s) => s.length > 0)) {
    parts.push(normalizeDepToken(raw));
  }
  // `output-attrs=` is baked into the cached image (`output="image"`), so
  // it's part of what makes a cached output stale — only when present,
  // exactly like `core::fence::fingerprint`.
  if (outputAttr !== undefined) parts.push(`output-attrs${NUL}${outputAttr}`);
  if (inputsAttr !== undefined) parts.push(`inputs${NUL}${inputsAttr}`);
  if (outputsAttr !== undefined) parts.push(`outputs${NUL}${outputsAttr}`);
  return fnv1aHex(new TextEncoder().encode(parts.join(NUL)));
}

export interface MarkdownSegment {
  type: "markdown";
  content: string;
}

export interface BlockArgument {
  name: string;
  type: string;
  choices: string[];
  /** `choices_var="NAME"`: choices come from the variable `NAME` when the
   * launch form is prepared (see SPEC.md "Block arguments"). */
  choicesVar?: string;
  required: boolean;
  default?: string;
}

// Signatures are adjacent to their fence; prose/other comments stop attachment.
function precedingArguments(lines: string[], fenceLine: number): BlockArgument[] {
  const args: BlockArgument[] = [];
  for (let i = fenceLine - 1; i >= 0; i--) {
    if (!lines[i].trim()) continue;
    if (/^(?: {4}|\t)/.test(lines[i])) break;
    const marker = /^<!--\s*meshfox:arg\s+(.+?)\s*-->$/.exec(lines[i].trim());
    if (!marker) break;
    const attrs = attrsFromTokens(tokenize(marker[1]));
    args.unshift({ name: attrs.name, type: attrs.type ?? "string",
      choices: (attrs.choices ?? "").split(",").map(s => s.trim()).filter(Boolean),
      choicesVar: attrs.choices_var,
      required: attrs.required === "true" || attrs.default === undefined,
      default: attrs.default });
  }
  return args;
}

export interface CodeSegment {
  args?: BlockArgument[];
  inputs?: string[];
  outputs?: string[];
  type: "code";
  lang: string;
  name: string;
  cache: boolean;
  /** Mirrors `core::fence::CodeBlock.tty` — this block wants a real
   * interactive terminal instead of the usual captured/streamed output;
   * see SPEC.md's "Interactive (`tty`) blocks". Mutually exclusive with
   * `cache` (a `meshfox validate` error), so a segment is never both. */
  tty: boolean;
  /** Mirrors `core::fence::CodeBlock.autoclose` — only meaningful when
   * `tty` is also set (`meshfox validate` rejects it otherwise): once the
   * interactive process exits, return to the canvas immediately instead of
   * leaving the panel open showing its exit code until closed by hand. */
  autoclose: boolean;
  /** Mirrors `core::fence::CodeBlock.tangle` — the code runs from a stable
   * hidden file (`.meshfox-tangle-<canvas file>__<block>.<ext>`) in the
   * block's working directory instead of a throwaway temp file; see SPEC.md's
   * "Runnable code fences". Drives `MeshNode.tsx`'s `tangle` badge. */
  tangle: boolean;
  /** `extends=` entries as written (`defs`, `node/defs`): blocks whose code
   * runs in front of this one's. Drives the `extends` row in block details. */
  extends: string[];
  /** Mirrors `core::fence::CodeBlock.service` — **experimental**, see
   * SPEC.md's "Service blocks (experimental)". This block starts a
   * long-lived background process instead of one that runs to completion;
   * mutually exclusive with `tty`/`cache`. Drives `MeshNode.tsx`'s
   * `mesh-service-badge` tag and its "manage services" button in place of
   * the ordinary kill button. */
  service: boolean;
  /** Combined deps and lease references for dependency planning and edges.
   * A bare name is a block
   * in this same node, `node-id/block-name` is a block elsewhere. See
   * `./deps.ts` for resolving these into concrete addresses. */
  deps: string[];
  /** Authored dependency kinds, retained separately for display. */
  declaredDeps?: string[];
  leases?: string[];
  /** Mirrors `core::fence::CodeBlock.env` — which declared `meshfox:var`s
   * this block's own process environment pulls in. Used by `./vars.ts` to
   * compute this block's *implicit* dependencies (a referenced var that's
   * itself `from=`-computed needs its source block to have run first) —
   * see `MeshNode.tsx`'s implicit-deps hint next to the explicit `after:
   * …` line. */
  envRefs: EnvRef[];
  /** Mirrors the fence's own `output="markdown"` attribute (SPEC.md's
   * "Runnable code fences"/"Cached output" —
   * `core::output::render_output_block_markdown`): a `cache`d run's
   * captured stdout is spliced into the file as real Markdown instead of
   * the default passive `text` fence. Read by `parseCachedOutputBlock`
   * (a different marker-body shape to parse) and by `MeshNode.tsx`'s
   * `RunOutput`/`LiveRunOutput` (render the result through `ReactMarkdown`
   * instead of a `<pre>`/`AnsiText` block). */
  outputMarkdown: boolean;
  /** `output="image"` (`core::output::render_output_block_image`): the
   * cached region has exactly the markdown-mode shape (an optional stderr
   * `text` block, then Markdown — here one image line), so `outputMarkdown`
   * is set too and everything that renders a markdown-mode block works
   * unchanged. This flag only matters for the *live* "done" view, where the
   * captured stdout is the raw SVG and has to be turned into that image
   * line client-side (`imageOutput.ts`). */
  outputImage: boolean;
  /** The fence's `output-attrs=` — the image-attribute grammar forwarded
   * onto the generated image (`{width=50% bg=#fff}`). Only with
   * `output="image"`. */
  outputAttrs?: string;
  /** Mirrors `core::fence::CodeBlock.default` — the explicit `default`
   * flag (`` ```bash name="run" default ``). A block also counts as this
   * node's default when `name` equals the node's own id (see `MeshNode.tsx`'s
   * `defaultBlockName`), whether or not this flag is set — same "explicit
   * flag OR self-named" rule `core::fence::is_default` uses. */
  default: boolean;
  /** Mirrors `core::fence::CodeBlock.autorun` — in a live session, re-runs
   * this block's full chain automatically whenever a variable it
   * references changes, instead of waiting for a manual run. See SPEC.md's
   * "Runnable code fences" and `App.tsx`'s autorun-triggered-run handling. */
  autorun: boolean;
  /** Mirrors `core::fence::CodeBlock.render` — swaps this block's default
   * display from "code + run controls" to a custom widget for the named
   * kind (today, only `"form"`); `undefined` when unset. See SPEC.md's
   * "Runnable code fences". UI-hint only, same convention as the rest of
   * this file — `MeshNode.tsx` actually dispatches on `lang === FORM_LANG`
   * for the one kind that exists today, not on this field; it's parsed
   * here purely so a future kind has somewhere to read it from. */
  render?: string;
  /** Mirrors `core::fence::CodeBlock.fold` — this block's own source
   * starts collapsed (its output still shows regardless — see
   * `MeshNode.tsx`'s `RunnableCodeBlock`) instead of the usual expanded
   * default; one click on the same fold toggle next to the block's
   * language label expands it back. Purely a per-block authored default,
   * not a document-wide setting — see SPEC.md's "Runnable code fences". */
  fold: boolean;
  /** Mirrors `core::fence::CodeBlock.interpreter` — a shebang-style
   * command+flags string (`interpreter="python3 -u"`) this block runs
   * under instead of the implicit `bash`/`sh` executor. When set, `lang`
   * is purely a syntax-highlighting hint; see `isSupportedLang` below. */
  interpreter?: string;
  code: string;
  output?: CachedOutput;
}

export interface ConstraintSegment {
  type: "constraint";
  /** Explicit `name="..."` attribute, if given — mirrors
   * `core::fence::ConstraintBlock.name`. Together with this segment's
   * position among a node's other constraint segments, this is what the
   * server's `ConstraintStatusDto.label` is derived from; the client never
   * recomputes that itself; it matches this node's `constraintResults` to
   * its constraint segments purely by position (see `MeshNode.tsx`'s
   * `MeshNodeBody`), since both are built from the same document order. */
  name?: string;
  code: string;
}

export interface RenderSegment {
  type: "render";
  name?: string;
  code: string;
}
export type BodySegment = MarkdownSegment | CodeSegment | ConstraintSegment | RenderSegment;

const OUTPUT_END_MARKER = "<!-- /meshfox:output -->";

/** A line that's *only* a `<!-- meshfox:whatever ... -->` bookkeeping
 * comment — `meshfox:node`/`meshfox:canvas`/`meshfox:edge` markers never
 * reach here at all (they're structural: the server slices node/body
 * boundaries around them, so they're never part of `node.text` to begin
 * with), but `meshfox:var` declarations live inline in a node's own prose
 * exactly like any other body content, so `parseBody` sees them and would
 * otherwise hand them to `ReactMarkdown` — which renders an HTML comment
 * as plain visible text (no `rehype-raw`, so raw HTML is escaped, not
 * parsed as a comment) — same fate as `meshfox:output`'s markers would
 * have here if `parseBody` didn't already special-case consuming those
 * itself, just below. Matches any `meshfox:` marker generically (not just
 * `var`) so a future bookkeeping comment living inline doesn't need its
 * own one-off filter here too. */
function isBookkeepingCommentLine(line: string): boolean {
  return /^<!--\s*\/?meshfox:\S+.*-->$/.test(line.trim());
}

/**
 * True only when `line`'s leading indentation is under 4 spaces —
 * mirrors `core::fence::fence_open`'s own indent check (CommonMark: 4+
 * spaces of indentation makes a line part of an *indented* code block,
 * not a fence opener; this is how SPEC.md's own illustrative fence
 * examples, e.g. under "Runnable code fences", read as inert
 * documentation instead of being picked up as real runnable blocks).
 * Only the space-character count matters here, same as the Rust side —
 * a tab isn't treated as indentation for this check.
 */
function fenceIndentOk(line: string): boolean {
  let spaces = 0;
  while (spaces < line.length && line[spaces] === " ") spaces++;
  return spaces < 4;
}

/** Languages `crate::exec` actually knows how to run — mirrors
 * `core::exec::is_supported_lang`. A fence in any other language (`yaml`,
 * `starlark`, ...) is never runnable here, named or not, *unless* it
 * carries its own `interpreter=` attribute (see `isRunnableCandidate`) —
 * without this check, a `name=`'d or sole-unnamed fence in an unsupported
 * language with no `interpreter=` either would still get a Run button
 * that just errors when clicked, since the server's own
 * `candidate_fences` never considered it a candidate to begin with. */
function isSupportedLang(lang: string): boolean {
  return lang === "bash" || lang === "sh" || lang === "meshfox" || lang === BUTTON_LANG || lang === FORM_LANG
    || defaultInterpreter(lang) !== undefined;
}

/** Mirrors `core::block_refs::default_interpreter`: what runs a fence of this
 * language when it names no `interpreter=`. */
function defaultInterpreter(lang: string): string | undefined {
  return lang === "nu" || lang === "nushell" ? "nu" : undefined;
}

/** Mirrors `core::exec::BUTTON_LANG` — the fence "language" for a `button`
 * shortcut fence: always runnable, but its own body is never executed (see
 * `CodeSegment.label`/SPEC.md's "Button fences"). */
export const BUTTON_LANG = "button";

/** Mirrors `core::exec::FORM_LANG` — the fence "language" for a `form`
 * fence (SPEC.md's "Form fences"): also always runnable-addressable (same
 * non-executing family as `button`), but its own body is a `field var=`
 * list rather than a caption — see `parseFormFields`/`MeshNode.tsx`'s
 * `FormBlock`. */
export const FORM_LANG = "form";

/** A fence is a runnable candidate if its `lang` is one `isSupportedLang`
 * already knows, or it carries its own `interpreter=` attribute naming
 * one explicitly — mirrors `core::fence::candidate_fences`'s own
 * `is_supported_lang(lang) || attrs.contains_key("interpreter")` gate. */
function isRunnableCandidate(lang: string, attrs: Record<string, string>): boolean {
  if (lang === "starlark" && ["render", "constraint"].some(key => attrs[key] !== undefined && attrs[key] !== "false")) return false;
  // `extends=` takes its interpreter from the block it extends, so it also counts
  // (mirrors `candidate_fences`).
  return isSupportedLang(lang) || attrs.interpreter !== undefined || attrs.extends !== undefined;
}

/**
 * Lightweight first pass over `markdown`: every top-level, supported-
 * language fence's `name=` presence, skipping a cached-output block's own
 * (always unnamed) fence — mirrors
 * `core::fence::candidate_fences`/`is_cached_output_fence`. Used only to
 * decide whether a node has exactly one unnamed fence (that node's
 * implicit block, if so — see `parseBody`'s `nodeId` param).
 */
function fenceOpening(line: string): [string, string, string] | null {
  if (!fenceIndentOk(line)) return null;
  const value = line.trimStart();
  const marker = value[0];
  if (marker !== "`" && marker !== "~") return null;
  let length = 1;
  while (value[length] === marker) length++;
  return length >= 3 ? [value, value.slice(0, length), value.slice(length)] : null;
}
function fenceClosing(line: string, delimiter: string): boolean {
  const value = line.trim();
  return fenceIndentOk(line) && value.length >= delimiter.length && [...value].every(c => c === delimiter[0]);
}

function countUnnamedCandidateFences(markdown: string): number {
  const lines = markdown.split("\n");
  let count = 0;
  let i = 0;
  while (i < lines.length) {
    const opening = fenceOpening(lines[i]);
    if (!opening) {
      i++;
      continue;
    }
    const info = opening[2].trim();
    let j = i + 1;
    let closed = false;
    while (j < lines.length) {
      if (fenceClosing(lines[j], opening[1])) {
        closed = true;
        break;
      }
      j++;
    }
    if (!closed) break;
    if (info) {
      const precededByOutputMarker = (lines[i - 1] ?? "").trim().startsWith("<!-- meshfox:output");
      if (!precededByOutputMarker) {
        const [lang, ...rest] = tokenize(info);
        const attrs = attrsFromTokens(rest);
        if (opening[1].startsWith("`") && isRunnableCandidate(lang, attrs) && attrs.name === undefined) count++;
      }
    }
    i = j + 1;
  }
  return count;
}

function parseCachedOutputBlock(inner: string): Omit<CachedOutput, "stale"> {
  // Always exactly `​```text\nexit code: N · <duration>\n\n<output>\n```​` —
  // see core::output::render_output_block. The `· <duration>` half is
  // absent from output cached before that field existed, hence optional.
  const match = /```text\n([\s\S]*?)\n?```/.exec(inner);
  const body = match ? match[1] : inner;
  const exitMatch = /^exit code: (-?\d+)(?: · (.+?))?\n?/.exec(body);
  return {
    exitCode: exitMatch ? Number(exitMatch[1]) : 0,
    durationText: exitMatch ? exitMatch[2] : undefined,
    text: exitMatch ? body.slice(exitMatch[0].length).replace(/^\n/, "") : body,
  };
}

/** `output="markdown"` counterpart of `parseCachedOutputBlock` — mirrors
 * `core::output::render_output_block_markdown`'s shape: an optional
 * leading stderr `​```text​` block (same shape `parseCachedOutputBlock`
 * itself parses, extracted into `stderrText` rather than left in `text`),
 * then no wrapping fence at all for the rest — `text` (stdout), trimmed,
 * *is* the Markdown to render — and no `exit code`/duration line on a
 * successful run — only a leading bold `**⚠ exit code: N · duration**`
 * line on a failure, which is stripped back out here the same way the
 * plain-text header is above (`MeshNode.tsx` already shows exit
 * code/duration in this block's own head bar; leaving the bold line in
 * the rendered body too would just double it up). */
function parseCachedOutputBlockMarkdown(inner: string): Omit<CachedOutput, "stale"> {
  let body = inner.replace(/^\n+/, "").replace(/\n+$/, "");
  let stderrText: string | undefined;
  const stderrMatch = /^```text\n([\s\S]*?)\n?```\n*/.exec(body);
  if (stderrMatch) {
    stderrText = stderrMatch[1];
    body = body.slice(stderrMatch[0].length);
  }
  const exitMatch = /^\*\*⚠ exit code: (-?\d+)(?: · (.+?))?\*\*\n\n?/.exec(body);
  return {
    exitCode: exitMatch ? Number(exitMatch[1]) : 0,
    durationText: exitMatch?.[2],
    text: exitMatch ? body.slice(exitMatch[0].length) : body,
    stderrText,
  };
}

/** Parses a `<!-- meshfox:output name="..." hash="..." -->` marker line's
 * own attributes — `null` if `line` isn't that marker for `name` at all
 * (matched on the `name=` prefix, not a full literal string, since `hash=`
 * varies run to run — same reasoning `core::output::start_marker_prefix`
 * has on the Rust side). */
function parseOutputMarkerAttrs(line: string, name: string): Record<string, string> | null {
  const trimmed = line.trim();
  const prefix = `<!-- meshfox:output name="${name}"`;
  if (!trimmed.startsWith(prefix) || !trimmed.endsWith("-->")) return null;
  const inner = trimmed.slice("<!--".length, -"-->".length).trim();
  const [construct, ...rest] = tokenize(inner);
  if (construct !== "meshfox:output") return null;
  return attrsFromTokens(rest);
}

/**
 * Splits `markdown` into prose and runnable-code segments, in document
 * order. `nodeId` is used only for a fence with no `name=` at all: it's
 * runnable too, implicitly named after `nodeId`, but *only* when it's the
 * node's sole unnamed fence (another one, named or not, makes the
 * omission ambiguous) — mirrors `core::fence::scan_runnable_blocks`; see
 * SPEC.md's "Runnable code fences".
 */
export function parseBody(
  markdown: string,
  nodeId: string,
  extended?: Record<string, { interpreter?: string }>,
): BodySegment[] {
  const soloUnnamed = countUnnamedCandidateFences(markdown) === 1;
  const lines = markdown.split("\n");
  const segments: BodySegment[] = [];
  let mdBuffer: string[] = [];

  const flushMarkdown = () => {
    const content = mdBuffer.join("\n");
    if (content.trim().length > 0) {
      segments.push({ type: "markdown", content });
    }
    mdBuffer = [];
  };

  let i = 0;
  while (i < lines.length) {
    const opening = fenceOpening(lines[i]);
    if (!opening) {
      if (!isBookkeepingCommentLine(lines[i])) {
        mdBuffer.push(lines[i]);
      }
      i++;
      continue;
    }
    const info = opening[2].trim();
    let j = i + 1;
    const codeLines: string[] = [];
    let closed = false;
    while (j < lines.length) {
      if (fenceClosing(lines[j], opening[1])) {
        closed = true;
        break;
      }
      codeLines.push(lines[j]);
      j++;
    }

    if (!closed) {
      // Unclosed fence swallows the rest of the doc, same as fence.rs.
      mdBuffer.push(...lines.slice(i));
      break;
    }

    const [lang, ...rest] = tokenize(info);
    const attrs = attrsFromTokens(rest);

    if (lang === "starlark" && attrs.render !== undefined && attrs.render !== "false") {
      flushMarkdown();
      segments.push({ type: "render", name: attrs.name, code: codeLines.join("\n") });
      i = j + 1;
      continue;
    }

    if (lang === "starlark" && attrs.constraint !== undefined && attrs.constraint !== "false") {
      // Mirrors `core::fence::scan_constraint_blocks` — a bare `constraint`
      // flag opts a starlark fence in, same as a runnable fence opts in
      // with `name=`. A plain, unflagged `​```starlark`​` fence (e.g. a
      // documentation example) falls through below instead: `starlark`
      // isn't in `isSupportedLang`, so it's left as inert Markdown.
      flushMarkdown();
      segments.push({ type: "constraint", name: attrs.name, code: codeLines.join("\n") });
      i = j + 1;
      continue;
    }

    if (!opening[1].startsWith("`") || !isRunnableCandidate(lang, attrs) || (!attrs.name && !soloUnnamed)) {
      // Either not a runnable candidate at all (unsupported language and
      // no `interpreter=` either — see `isRunnableCandidate`), or not a
      // runnable block and not this node's (one and only) implicitly-named
      // fence either — leave it as plain Markdown, fence and all.
      mdBuffer.push(...lines.slice(i, j + 1));
      i = j + 1;
      continue;
    }

    flushMarkdown();
    const name = attrs.name ?? nodeId;
    const cache = attrs.cache !== undefined && attrs.cache !== "false";
    const tty = attrs.tty !== undefined && attrs.tty !== "false";
    const autoclose = attrs.autoclose !== undefined && attrs.autoclose !== "false";
    const tangle = attrs.tangle !== undefined && attrs.tangle !== "false";
    const service = attrs.interpreter === "@service" || (attrs.service !== undefined && attrs.service !== "false");
    const isDefault = attrs.default !== undefined && attrs.default !== "false";
    const autorun = attrs.autorun !== undefined && attrs.autorun !== "false";
    const render = attrs.render;
    const fold = attrs.fold !== undefined && attrs.fold !== "false";
    const outputImage = attrs.output === "image";
    const outputMarkdown = attrs.output === "markdown" || outputImage;
    const outputAttrs = attrs["output-attrs"];
    // `Node.extended` (resolved server side) supplies what `extends=` inherits.
    const interpreter = attrs.interpreter ?? defaultInterpreter(lang)
      ?? (name !== undefined ? extended?.[name]?.interpreter : undefined);
    const envRefs = attrs.env !== undefined ? parseEnvList(attrs.env) : [];
    const refs = (raw: string | undefined) => (raw ?? "").split(",").map(s => s.trim()).filter(Boolean);
    const declaredDeps = refs(attrs.deps);
    const extendsRefs = refs(attrs.extends);
    const leases = refs(attrs.lease);
    const deps = [...declaredDeps, ...leases];

    // Look for this block's cached-output marker immediately after the
    // fence (see core::output — no blank line is inserted between them).
    let cursor = j + 1;
    const markerAttrs = lines[cursor] !== undefined ? parseOutputMarkerAttrs(lines[cursor], name) : null;
    let output: CachedOutput | undefined;
    if (markerAttrs) {
      const inner: string[] = [];
      let k = cursor + 1;
      let foundEnd = false;
      while (k < lines.length) {
        if (lines[k].trim() === OUTPUT_END_MARKER) {
          foundEnd = true;
          break;
        }
        inner.push(lines[k]);
        k++;
      }
      if (foundEnd) {
        const code = codeLines.join("\n");
        // No `hash=` at all (output cached before this field existed) is
        // treated the same as a mismatch — nothing to compare against, so
        // "can't vouch this is still current" defaults to stale.
        const stale =
          markerAttrs.hash === undefined ||
          markerAttrs.hash !== fingerprint(lang, code, interpreter, attrs.env, attrs.deps, outputAttrs, attrs.inputs, attrs.outputs);
        const parsed = outputMarkdown
          ? parseCachedOutputBlockMarkdown(inner.join("\n"))
          : parseCachedOutputBlock(inner.join("\n"));
        output = { ...parsed, stale };
        cursor = k + 1;
      }
    }

    segments.push({ type: "code", args: precedingArguments(lines, i),
      inputs: (attrs.inputs ?? "").split(",").map(s => s.trim()).filter(Boolean),
      outputs: (attrs.outputs ?? "").split(",").map(s => s.trim()).filter(Boolean),
      lang, name, cache, tty, autoclose, tangle, extends: extendsRefs, service, deps, declaredDeps, leases, envRefs, default: isDefault, autorun, render, fold, outputMarkdown, outputImage, outputAttrs, interpreter, code: codeLines.join("\n"), output });
    i = cursor;
  }
  flushMarkdown();
  return segments;
}

/**
 * `nodeId`'s default runnable block, if it has exactly one — mirrors
 * `core::fence::default_block`. A block qualifies via the explicit
 * `default` flag or by sharing the node's own id (implicitly, via the sole
 * unnamed fence, or explicitly via `name="<node-id>"` — see `parseBody`'s
 * `nodeId` param). `null` both when no block qualifies and when more than
 * one does (ambiguous — same as the Rust side, this just isn't eligible
 * for the shortcut; `meshfox check` is what reports the conflict). Returns
 * the whole segment, not just its name, so a caller can also see its
 * `tty` flag — see `defaultBlockName` below and `MeshNode.tsx`'s title bar
 * "▷ run" quick-run button, which needs both.
 */
export function defaultBlock(markdown: string, nodeId: string): CodeSegment | null {
  const candidates = parseBody(markdown, nodeId).filter(
    (seg): seg is CodeSegment => seg.type === "code" && (seg.default || seg.name === nodeId),
  );
  return candidates.length === 1 ? candidates[0] : null;
}

/** Just `defaultBlock`'s own name, for callers that don't need its `tty`
 * flag too. */
export function defaultBlockName(markdown: string, nodeId: string): string | null {
  return defaultBlock(markdown, nodeId)?.name ?? null;
}

/** One `field var="NAME" [label="..."]` line of a `form` fence's body —
 * mirrors `core::form::FormField`. */
export interface FormField {
  var: string;
  label?: string;
}

/**
 * Parses a `form`-lang fence's own body into its `field` list, in document
 * order — direct port of `core::form::parse_form_body`'s line-based
 * grammar: a blank line is ignored, every other line must be `field ...`.
 * UI-hint only (see `CodeSegment.render`'s own doc comment) — a malformed
 * line (anything not blank and not starting with `field`) is silently
 * skipped here rather than erroring, since `meshfox validate`/the server's
 * `GET /api/form/fields` are the actual authority on whether a form is
 * well-formed; this only ever feeds a best-effort inline render.
 */
export function parseFormFields(code: string): FormField[] {
  const fields: FormField[] = [];
  for (const rawLine of code.split("\n")) {
    const line = rawLine.trim();
    if (line.length === 0) continue;
    if (line !== "field" && !line.startsWith("field ") && !line.startsWith("field\t")) continue;
    const rest = line.slice("field".length);
    const attrs = attrsFromTokens(tokenize(rest));
    if (attrs.var === undefined) continue;
    fields.push({ var: attrs.var, label: attrs.label });
  }
  return fields;
}
