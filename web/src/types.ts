// Mirrors crates/core/src/canvas.rs's Node/Canvas (JSON shape, camelCase).

// "include" only ever appears here as something the client *writes* (via
// NodeSettings' type dropdown + `NodePatch.nodeType`) — the server always
// resolves an include node into a "text" node (its target's own content
// dumped straight into its body) before it's ever sent back over
// `GET /api/canvas` (see crates/core/src/include.rs), so `CanvasNode.type`
// itself never actually carries this value on read.
export type NodeType = "text" | "file" | "link" | "group" | "include";

/** One embedded ` ```starlark constraint ` fence's most recently evaluated
 * result — mirrors crates/core/src/constraint.rs's `ConstraintStatus`. A
 * node can carry several (see `CanvasNode.constraintResults`); present at
 * all means the server has evaluated it (always, as of `GET /api/canvas` —
 * see `crates/server/src/lib.rs`'s `canvas_response`). */
export interface ConstraintStatusDto {
  /** Display identifier for this fence specifically: the explicit
   * `name="..."` (as `"<node-id>/<name>"`) if given, else the node's own id
   * when it's the node's only constraint, else `"<node-id>#<n>"`. */
  label: string;
  ok: boolean;
  /** Every `fail(msg)` call the script made, or the one parse/runtime/
   * resource-limit error if it didn't run to completion. Empty when `ok`. */
  messages: string[];
}

/** An extra incoming edge (`meshfox:edge from="..."`), plus optional
 * per-edge styling — mirrors crates/core/src/canvas.rs's `ExtraEdge`.
 * Every field but `from` is `undefined` when the author never set it; a
 * renderer is free to pick its own default in that case (see App.tsx,
 * which keeps the pre-existing dashed/arrow-end look for such an edge). */
export interface ExtraEdgeDto {
  from: string;
  sourceSide?: "left" | "right" | "top" | "bottom" | null;
  targetSide?: "left" | "right" | "top" | "bottom" | null;
  via?: { x: number; y: number }[];
  label?: string;
  /** Thousandths of the rendered path length; absent means midpoint. */
  labelAt?: number | null;
  color?: string;
  style?: "solid" | "dashed" | "dotted";
  arrowStart?: "none" | "arrow";
  arrowEnd?: "none" | "arrow";
  /** Free-form labels — purely descriptive, no structural meaning. Absent
   * or empty means "no tags". */
  tags?: string[];
}

export interface CanvasNode {
  id: string;
  title: string;
  level: number;
  /** Absent means "text" — meshfox omits the default from the wire format. */
  type?: NodeType;
  parent?: string;
  extraParents?: ExtraEdgeDto[];
  /** Absent means unpositioned — the web client lays such a node out
   * itself (see `./autolayout.ts`), never persisting the result unless the
   * user actually drags/resizes it into a real one. The server sends
   * exactly what's in the file, no computed fallback. */
  x?: number;
  y?: number;
  width?: number;
  height?: number;
  color?: string;
  /** This node's own `color`, or, when absent, a fallback derived from its
   * tags against the document's `meshfox:tag-color` defaults — mirrors
   * `crates/core/src/canvas.rs`'s `Node.effective_color`
   * (`crates/core/src/tag_colors.rs`). Always present when `color` is;
   * use this (not `color`) for anything that *renders* a node's color —
   * `color` itself stays the raw, editable value (see NodeSettings). */
  effectiveColor?: string;
  /** Per-node fold-state override (`fold="true"`/`fold="false"` on
   * `meshfox:node`) — see SPEC.md's "Options" section. Absent means "no
   * override": follow the document's own default (`CanvasDoc.options`'
   * `unfold`, see App.tsx's `resolveDefaultFold`). */
  fold?: boolean;
  /** Free-form labels — purely descriptive, no structural meaning. Absent
   * or empty means "no tags". */
  tags?: string[];
  /** For file/link nodes: the path or URL parsed out of the body's one link. */
  target?: string;
  /** file/link/include only: optional plain-prose explanatory text after
   * the required link (SPEC.md: body is exactly one Markdown link,
   * optionally followed by a caption) — absent means no caption. Inline
   * formatting only (bold/italic/code/links); rendered the same way a
   * `text` node's body is. */
  caption?: string;
  /** file-node only: how the target is shown — a plain link (default,
   * absent here), a read-only code preview of the target file's content, or
   * an interactive read-only table (needs the `duckdb` CLI). */
  display?: "link" | "code" | "table";
  /** file-node only: syntax-highlighting language hint for display="code";
   * absent means auto-detect from the target's file extension. */
  lang?: string;
  /** file-node only: an executable (e.g. "python") to run against
   * `target`, making the node runnable — absent means it isn't. */
  interpreter?: string;
  /** file-node only: the fence-style attributes (`deps`, `env`, `cache`, ...)
   * authored on its `meshfox:node` line — they configure the node's one
   * implicit runnable block, see `RunnableFileBlock`. */
  blockAttrs?: Record<string, string>;
  /** file-node only: that block's current fingerprint (it covers the target
   * file's content, which the client cannot recompute) — compared with the
   * cached output's `hash=` to flag it stale. */
  blockFingerprint?: string;
  /** `extends=` resolved server side, by block name (`Node.extended`): the
   * interpreter a block inherits from what it extends. */
  extended?: Record<string, { interpreter?: string }>;
  /** link-node only: whether to fetch and show an OpenGraph social preview
   * (title/description/image) below the link. Absent means off (the
   * default) — meshfox omits the default from the wire format, same as
   * `type`. */
  preview?: boolean;
  /** Label text for the *structural* edge from `parent` into this node
   * (`edgeLabel=` on `meshfox:node`) — see `crates/core/src/canvas.rs`'s
   * `Node.edge_label`. Absent for the root and for any node that's never
   * had one set. Purely descriptive text; unlike `ExtraEdgeDto`, a
   * structural edge has no color/style/arrowhead attributes to go with
   * it; its route attributes are stored separately on this node. */
  edgeLabel?: string;
  edgeLabelAt?: number;
  edgeSourceSide?: "left" | "right" | "top" | "bottom";
  edgeTargetSide?: "left" | "right" | "top" | "bottom";
  edgeVia?: { x: number; y: number }[];
  text: string;
  /** Fingerprint of `text` as the server has it right now — send it back as
   * `baseRev` when replacing the body (`updateNode`'s `text` patch), so the
   * server can tell whether the body changed since this was read. */
  bodyRev?: string;
  /** Results of every embedded ` ```starlark constraint ` fence in this
   * node's own body, in document order — see `ConstraintStatusDto`. Absent
   * or empty means this node has no constraint fences. */
  constraintResults?: ConstraintStatusDto[];
  renderResults?: RenderResultDto[];
  /** Absolute directory a relative asset reference (an `![](...)` image, or
   * a plain link) in `text` should resolve against, when it's not the
   * canvas file's own directory — set when this node's body was spliced in
   * from an `include` target that lives elsewhere on disk (see
   * `crates/core/src/include.rs`). Absent for every node that wasn't. */
  assetBase?: string;
  /** `true` when this node's `text` is actually an `include` target's
   * dumped-in content (shifted headings and all — see
   * `crates/core/src/include.rs`'s `resolve`), not this node's own real
   * text — there's no well-defined way to write a per-node body edit here
   * back to "the target file". `NodeTextEditor`'s caller uses this to
   * redirect into Source mode (already scoped to this node's own id, which
   * doubles as the include's `nodeId` — see `fetchIncludes`) instead of
   * opening the normal inline editor, which could only ever fail to save.
   * Absent (falsy) for every other node. */
  plainMarkdownInclude?: boolean;
}

export interface CanvasDoc {
  canvasVersion?: number;
  /** Set on the response to a write that was three-way merged with someone
   * else's concurrent change (`NodePatch.merge`): the node in this document
   * then holds the merged body, not what was sent. */
  merged?: boolean;
  serverSession?: string;
  /** Which document this is, when the page's own address does not already say
   * (the in-browser build serves any file from one address). Scopes what the
   * page remembers about the document, e.g. which nodes are folded. */
  documentKey?: string;
  nodes: CanvasNode[];
  /** Every `<!-- meshfox:option name="..." -->` this document declares
   * (see `crates/core/src/options.rs`, SPEC.md's "Options" section) — e.g.
   * `"unfold"`, which flips the web UI's own default fold state for the
   * whole document. Absent/empty means none declared. */
  options?: string[];
}

// Mirrors crates/server/src/lib.rs's `VarStatus` (JSON shape, camelCase) —
// one declared `meshfox:var` per entry, see SPEC.md's "Variables". `value`
// is omitted for a `secret` variable regardless of `resolved` — a secret is
// never sent to the browser even if the server process's own environment
// already resolved it, since there's no reason to. For a non-secret
// variable, `value` can be present even when `resolved` is false: a
// `required` declaration that's still unconfirmed still carries its own
// `default` here, purely as VarsForm's pre-filled suggestion.
/** One `service` block this server process has spawned and still knows
 * about (running, crashed, or explicitly stopped) — mirrors
 * `crates/server/src/lib.rs`'s `ServiceDto`. **Experimental**, see SPEC.md's
 * "Service blocks (experimental)". Fetched via `GET /api/services`,
 * independently of `CanvasDoc`/`fetchCanvas` — a service's lifetime spans
 * many requests/page-loads, unlike anything else `CanvasNode` carries. */
export interface ServiceStatusDto {
  nodeId: string;
  block: string;
  status: "running" | "starting" | "stopping" | "restarting" | "stop_failed" | "crashed" | "stopped";
  /** Present only when `status === "crashed"`. */
  exitCode?: number;
  pid: number;
  /** Milliseconds since this instance was spawned, as of the response —
   * recompute-on-poll rather than a client-side ticking clock, since a
   * page reload has no other way to know when it actually started. */
  uptimeMs: number;
  /** Absent if a resource sample couldn't be taken (process already gone,
   * or a permissions boundary). */
  cpuPercent?: number;
  memBytes?: number;
  /** The fence's `autostop` flag: the worker stops this service itself when it goes idle. */
  autostop?: boolean;
}

/** Where a `VarStatus`'s resolved value came from, when it was inherited
 * from a shared project-/global-config `[[env]]` section rather than an
 * override/process env/the per-document cache — see
 * `VarStatus.inheritedFrom`. Mirrors the server's `VarOrigin` enum. */
export type VarOrigin = { scope: "project" } | { scope: "global"; path?: string };

export interface VarStatus {
  name: string;
  type: "string" | "int" | "bool" | "select" | "dir" | "file" | "date" | "datetime" | "list";
  prompt: string;
  choices?: string[];
  /** `type="string"` only: `suggest=`/`suggest_var=` completion candidates —
   * offered while typing, never validated against. */
  suggest?: string[];
  /** `type="file"` only: `open` (the file must exist) or `save` (an output
   * path; only its directory must exist). */
  mode?: "open" | "save";
  /** `type="file"` only: extensions (lowercase, no dot) the path picker
   * filters by — a hint, never validated. */
  ext?: string[];
  secret: boolean;
  /** May be answered with no value; `value` spells that `"@null"`. */
  nullable?: boolean;
  resolved: boolean;
  value?: string;
  /** Set when `resolved`'s value was inherited from shared/global config
   * rather than entered for this document — the UI shows this as a badge
   * next to the field; typing a value still overrides it normally. */
  inheritedFrom?: VarOrigin;
  /** For a `secret` field: where ticking "save" puts the value, per the
   * `secret_store` setting — labels the checkbox. */
  /** A `secret` whose answer can also be saved (the "save" checkbox). */
  canSave?: boolean;
  secretStore?: "plaintext" | "keychain";
  /** A `secret` field of a `form` fence that has an answer; the value itself
   * is never sent. */
  secretState?: "null" | "set";
  /** Why the secret store couldn't be read for this field (locked keychain,
   * access denied, ...) — it's asked for again; this says why. */
  secretError?: string;
  /** `GET /api/vars/configure` only, for a `secret` field: whether the
   * secret store holds a value for it (never the value itself). */
  stored?: boolean;
  /** A `select` whose `choices_var=` source has no value: there are no
   * choices, and this says which variable they wait for and, when known,
   * why it was not computed. */
  choicesPending?: ChoicesPending;
}

/** See `VarStatus.choicesPending`; the same shape for block arguments. */
export interface ChoicesPending {
  var: string;
  reason?: string;
}

/** One entry of `GET /api/fs/list` — see `meshfox_core::fsbrowse`. */
export interface FsEntry {
  name: string;
  isDir: boolean;
  /** Bytes; files only. */
  size?: number;
}

/** `GET /api/fs/list`'s response: one directory, as the worker sees it. */
export interface FsListing {
  /** The directory listed — absolute and canonical. */
  path: string;
  /** Absent at the file system root. */
  parent?: string;
  home?: string;
  canvasDir: string;
  /** When the requested path named a file: its name inside `path`. */
  selected?: string;
  entries: FsEntry[];
  truncated: boolean;
}

export interface RenderResultDto { label: string; markdown: string; error: string | null; }
