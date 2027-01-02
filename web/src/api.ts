import type { CanvasDoc, CanvasNode, ExtraEdgeDto, FsListing, NodeType, ServiceStatusDto, VarStatus } from "./types";
import { isVSCodeHost, vscodeApi } from "./vscodeHost";
import { isEmptyView, type TableMeta, type TableRowsPage, type ViewSpec } from "./tableView";
import { canvasOpenUrl } from "./openUrl";

export async function fetchCanvas(): Promise<CanvasDoc> {
  const res = await fetch("api/canvas");
  if (!res.ok) throw new Error(`GET /api/canvas: ${res.status}`);
  return res.json();
}

/**
 * What this worker was started with, fixed for its whole lifetime:
 * `readOnly` — it serves its canvas read-only (the canvas or its directory
 * isn't writable, or `--read-only`): blocks still run, but nothing can be
 * edited, so the toolbar offers no "Edit"; `noExec` — it was started with
 * `--no-exec`: editing works, but every run is refused. `remote` is about
 * *this page* rather than the worker: it was reached through the gateway
 * (`meshfox serve --http`), so anything that opens a file on the server's
 * machine (the OS default application, the file manager) does nothing
 * useful and the page doesn't offer it. `serverless` — there is no worker at
 * all: the page answers its own requests (the in-browser build), so nothing
 * was ever run and there is no run history to show — unlike `noExec`, where
 * a worker may still hold the results of earlier runs.
 */
export async function fetchWorkerInfo(): Promise<{
  readOnly: boolean;
  noExec: boolean;
  remote: boolean;
  serverless: boolean;
}> {
  const res = await fetch("api/info");
  if (!res.ok) throw new Error(`GET /api/info: ${res.status}`);
  const info = await res.json();
  return {
    readOnly: info.readOnly === true,
    noExec: info.noExec === true,
    remote: info.remote === true,
    serverless: info.serverless === true,
  };
}

/**
 * Only the declared `meshfox:var`s `block`'s own chain actually
 * references (via `env=` — a block that declares none gets back an empty
 * list, regardless of how many variables the document declares), each
 * with its current resolve-without-prompting status (env/cache/default —
 * no overrides) — see SPEC.md's "Variables". Call before running a block
 * to find out whether anything still needs asking (`resolved: false`);
 * pass whatever the user answers as `runBlockStream`'s `vars` argument.
 */
export async function fetchVars(path: string[], block: string, withDeps: boolean): Promise<VarStatus[]> {
  const params = new URLSearchParams({ path: path.join(","), block, noDeps: String(!withDeps) });
  const res = await fetch(`api/vars?${params}`);
  if (!res.ok) throw new Error(`GET /api/vars: ${res.status}`);
  return res.json();
}

/**
 * Every declared *non-secret* `meshfox:var` in the whole document, in
 * declaration order, regardless of which (if any) block's `env=`
 * references it — the browser counterpart to `meshfox configure`, unlike
 * `fetchVars` which is scoped to one block's own chain. Each entry's
 * `resolved`/`value` reflect its current env/cache/default status (no
 * overrides), same as `fetchVars`.
 */
export async function fetchConfigureVars(): Promise<VarStatus[]> {
  const res = await fetch("api/vars/configure");
  if (!res.ok) throw new Error(`GET /api/vars/configure: ${res.status}`);
  return res.json();
}

/**
 * Saves `answers` (declared non-secret variable name -> value) to the
 * on-disk cache — every entry is written, even one left unchanged from
 * its current suggestion, same as `meshfox configure` always confirming
 * whatever's answered. `secrets` (new values for `secret` variables) go to
 * the secret store, and `clear` names variables whose saved value
 * is deleted. Doesn't run anything.
 */
export async function saveConfigureVars(
  answers: Record<string, string>,
  secrets: Record<string, string> = {},
  clear: string[] = [],
): Promise<void> {
  const res = await fetch("api/vars/configure", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ vars: answers, secrets, clear }),
  });
  if (!res.ok) throw new Error(`POST /api/vars/configure: ${res.status}`);
}

/**
 * `GET /api/fs/list` — a directory of the worker's file system, for the
 * `dir`/`file` variable pickers (SPEC.md, "Path pickers"). `path` may be
 * `@tmp[/...]`, `~[/...]`, absolute or relative to the canvas directory;
 * a file path lists its directory, a missing one its nearest existing
 * ancestor. Names only — never file content.
 */
export async function fetchFsList(
  path: string,
  kind: "dir" | "file",
  hidden: boolean,
): Promise<FsListing> {
  const params = new URLSearchParams({ path, kind, hidden: String(hidden) });
  const res = await fetch(`api/fs/list?${params}`);
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `GET /api/fs/list: ${res.status}`);
  }
  return res.json();
}

/** One field of a `form`-lang fence's own `GET /api/form/fields` response
 * — a declared variable's usual `VarStatus` plus whatever `label=`
 * override the field itself carries (falls back to `prompt`/`name` when
 * absent, same as `meshfox_core::form::FormField.label`). */
export type FormFieldStatus = VarStatus & { label?: string };

/**
 * Resolves one `form`-lang fence's own `field var=` list into display-
 * ready status, server-side (the server re-derives the field list itself
 * from the canvas — see `crates/server/src/lib.rs`'s `get_form_fields` —
 * rather than trusting anything the client might claim). `send` is the
 * fence's own `send=` caption, already defaulted to `"Send"` server-side.
 * Addressed by flat `nodeId` (the same possibly-namespaced id `GET
 * /api/canvas` already sends), not a root-relative `path` the way
 * `fetchVars`/`runBlockStream` address a block — this endpoint (like
 * `submitForm`) never needs to know which file on disk owns the node, so
 * there's nothing a path would add.
 */
export async function fetchFormFields(
  nodeId: string,
  block: string,
): Promise<{
  send: string;
  /** `cancel=` caption, defaulted to "Cancel" — shown while `awaiting`. */
  cancel: string;
  /** The form's explanatory `text` lines. */
  text: string[];
  /** A run is parked on this form right now. */
  awaiting: boolean;
  fields: FormFieldStatus[];
}> {
  const params = new URLSearchParams({ nodeId, block });
  const res = await fetch(`api/form/fields?${params}`);
  if (!res.ok) throw new Error(`GET /api/form/fields: ${res.status}`);
  return res.json();
}

/**
 * The submit side of a `form`-lang fence's own Send button (see SPEC.md's
 * "Form fences"): commits `values` into the server's session-lifetime
 * override store (never the on-disk cache — every variable a form targets
 * is implicitly `session`-scoped) and kicks off whichever `autorun` blocks
 * the just-changed values reach. `values`' keys not among this specific
 * form's own declared fields are silently ignored server-side — the same
 * defensive posture `POST /api/vars/configure` already has toward an
 * unrecognized name. `autorunTriggered` is every block address the
 * server just started in the background — pass each to `subscribeRun`
 * (or fold into `liveBlocks` the same way, see `App.tsx`'s
 * `watchAutorunBlock`) to watch it without waiting on a `"run-started"`
 * `api/watch` event, which exists for a passive tab that didn't submit
 * this form itself.
 */
export async function submitForm(
  nodeId: string,
  block: string,
  values: Record<string, string>,
): Promise<{
  saved: number;
  /** `tty` is set when the triggered block is itself a `tty` block — there
   * is no run output to `subscribeRun` to for it; its terminal is announced
   * by the watch socket's `"tty-started"` and joined by attaching. */
  autorunTriggered: { nodeId: string; block: string; tty?: boolean }[];
}> {
  const res = await fetch("api/form/submit", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ nodeId, block, values }),
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/form/submit: ${res.status}`);
  }
  return res.json();
}

/**
 * The Reset side of a `form`-lang fence (see SPEC.md's "Form fences",
 * "Reset"): drops the session values of its fields so they show their
 * declared defaults again. Starts nothing — never an `autorun` block.
 * `respectKeep` leaves the fields marked `keep` alone (what the automatic
 * reset after a Send does); the Reset button passes nothing, so every
 * field is reset. Refused with `409` while a foreground run is in progress.
 */
export async function resetForm(
  nodeId: string,
  block: string,
  respectKeep = false,
): Promise<{ cleared: number }> {
  const res = await fetch("api/form/reset", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ nodeId, block, respectKeep }),
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/form/reset: ${res.status}`);
  }
  return res.json();
}

/**
 * Cancels the run parked on a `form` step: that run fails with a "was
 * cancelled" error. `404` when no run waits on the form.
 */
export async function cancelForm(nodeId: string, block: string): Promise<void> {
  const res = await fetch("api/form/cancel", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ nodeId, block }),
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/form/cancel: ${res.status}`);
  }
}

/** The `window` events `watchChanges` raises when a run parks on a `form`
 * step (`"form-awaited"`) and when that form is sent or cancelled
 * (`"form-resolved"`); `detail` is `{ nodeId, block }`. */
export const FORM_AWAITED_EVENT = "meshfox-form-awaited";
export const FORM_RESOLVED_EVENT = "meshfox-form-resolved";

/** The `window` event `watchChanges` raises for the server's `"form-reset"`
 * (a form's fields went back to their defaults, by the Reset button, the
 * CLI/MCP, or the automatic reset after a Send): the form with that
 * `nodeId`/`block` should refetch its fields. */
export const FORM_RESET_EVENT = "meshfox-form-reset";

/**
 * Replaces the document's whole set of declared `meshfox:option` names
 * (see SPEC.md's "Options") with exactly `options`, in the given order —
 * an empty array removes every declaration. The write path behind the
 * toolbar's "options" modal; unlike `meshfox:var` (never written by any
 * endpoint), an option is a bare presence flag with nothing to prompt
 * for, so there's no reason not to let the UI toggle it directly.
 */
export async function updateOptions(options: string[]): Promise<CanvasDoc> {
  const res = await fetch("api/options", {
    method: "PUT",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ options }),
  });
  if (!res.ok) throw new Error(`PUT /api/options: ${res.status}`);
  return res.json();
}

/** One node's new position (and, if it was resized, size) in `saveLayout`. */
export interface NodeBox {
  id: string;
  x: number;
  y: number;
  width?: number;
  height?: number;
}

/**
 * Saves the boxes of the nodes this tab itself just dragged or resized —
 * nothing else. The server applies each box onto the node's *current*
 * fields, so a stale copy of a node's tags or colour in this tab (another
 * tab changed them a moment ago) can never be written back along with a
 * drag. `width`/`height` omitted mean "leave the size as it is".
 *
 * `layoutHints` — a same-request-only sort hint for the server's own
 * `mdcanvas::reorder_by_position` (see its doc comment), keyed by node id:
 * this tab's own current on-screen position for a node it did *not* just
 * drag/resize this save (still auto-placed). Without it, a lone freshly-
 * positioned node among otherwise-auto siblings always sorts before every
 * one of them regardless of its own `y` (App.tsx's `handleSaveLayout`
 * builds this from `nodes`, which always has a real numeric position for
 * every node, positioned or not). Never persisted as real `x`/`y` on the
 * nodes it's about — purely advisory for this one save's reorder pass.
 */
export async function saveLayout(
  nodes: NodeBox[],
  layoutHints?: Record<string, { x: number; y: number }>,
): Promise<void> {
  const res = await fetch("api/canvas", {
    method: "PUT",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ nodes, layoutHints: layoutHints ?? {} }),
  });
  if (!res.ok) throw new Error(`PUT /api/canvas: ${res.status}`);
}

/**
 * One `include` declared directly in the document, resolved to the file it
 * points at but without dumping its content in — powers Source mode's file
 * picker (`includeNodeId` below), alongside the implicit "this document"
 * option that isn't in this list.
 */
export interface IncludeManifestEntry {
  nodeId: string;
  title: string;
  target: string;
}

export async function fetchIncludes(): Promise<IncludeManifestEntry[]> {
  const res = await fetch("api/includes");
  if (!res.ok) throw new Error(`GET /api/includes: ${res.status}`);
  return res.json();
}

/** The raw Markdown text of the document itself, verbatim — what the
 * toolbar's "Source" mode edits by default — with the file's revision (its
 * `ETag`), which a later `saveCanvasSource` must name. Pass an
 * `IncludeManifestEntry`'s `nodeId` (from `fetchIncludes`) to read that
 * include's own target file instead. */
export async function fetchCanvasSource(includeNodeId?: string): Promise<{ text: string; rev: string; readOnly: boolean }> {
  const url = includeNodeId ? `api/canvas/raw?include=${encodeURIComponent(includeNodeId)}` : "api/canvas/raw";
  const res = await fetch(url);
  if (!res.ok) throw new Error(`GET /api/canvas/raw: ${res.status}`);
  return { text: await res.text(), rev: res.headers.get("ETag") ?? "", readOnly: res.headers.get("x-meshfox-read-only") === "true" };
}

/**
 * A whole-file write made against a version of the file that is no longer
 * the current one — it changed (another tab, an agent, an editor) since it
 * was read. Carries the file as it is now, for the caller to show or merge
 * against, and its revision to retry with.
 */
export class SourceConflictError extends Error {
  constructor(
    readonly currentText: string,
    readonly currentRev: string,
    /** Present when a merge was attempted and the two edits overlapped;
     * `mine` indexes the text that was sent, `theirs` indexes `currentText`. */
    readonly conflicts?: ConflictHunk[],
  ) {
    super("the file changed since it was read");
    this.name = "SourceConflictError";
  }
}

function parseSourceConflict(text: string): SourceConflictError | undefined {
  try {
    const body = JSON.parse(text);
    if (body?.error === "sourceConflict" && typeof body.currentText === "string" && typeof body.currentRev === "string") {
      return new SourceConflictError(body.currentText, body.currentRev, parseHunks(body.conflicts));
    }
  } catch {
    // Not JSON: an ordinary text error body, reported as such by the caller.
  }
  return undefined;
}

/**
 * Overwrites the whole document (or, with `includeNodeId`, an include
 * target's own file — see `fetchCanvasSource`) with `text`. The worker cleans
 * uncached output from the primary canvas; callers reload after saving. The
 * server rejects (422, nothing written) anything that doesn't parse — the
 * thrown error's message is the parser's, suitable to show right next to
 * Source mode's Save button so an invalid edit is never silently lost or
 * half-applied.
 *
 * `rev` is the file's revision as it was read (`fetchCanvasSource`) — the
 * server requires it, and refuses a file that has changed since with a
 * `SourceConflictError` instead of overwriting it. With `merge`, a stale
 * revision of the document itself is instead three-way merged by the server
 * (the file this editor started from is found in the undo history): a clean
 * merge is written and comes back as `merged: true` with the text as stored;
 * overlapping edits are a `SourceConflictError` carrying `conflicts`. An
 * include has no history there, so `merge` has no effect on one. Returns the
 * revision of what was written.
 */
export async function saveCanvasSource(
  text: string,
  rev: string,
  includeNodeId?: string,
  merge = false,
): Promise<{ rev: string; merged: boolean; text?: string }> {
  const params = new URLSearchParams();
  if (includeNodeId) params.set("include", includeNodeId);
  if (merge && !includeNodeId) params.set("merge", "1");
  const query = params.toString();
  const url = query ? `api/canvas/raw?${query}` : "api/canvas/raw";
  const res = await fetch(url, {
    method: "PUT",
    headers: { "content-type": "text/plain", "if-match": rev },
    body: text,
  });
  if (!res.ok) {
    const msg = await res.text();
    if (res.status === 412) {
      const conflict = parseSourceConflict(msg);
      if (conflict) throw conflict;
    }
    throw new Error(msg || `PUT /api/canvas/raw: ${res.status}`);
  }
  const savedRev = res.headers.get("ETag") ?? "";
  // 200 (rather than 204) is a merge: the body is the merged file.
  if (res.status === 200 && res.headers.get("x-meshfox-merged") === "true") {
    return { rev: savedRev, merged: true, text: await res.text() };
  }
  return { rev: savedRev, merged: false };
}

/**
 * Adds a new, empty-bodied child node under `parentId`, titled `title` —
 * lands as the last item in the parent's existing subtree, with no
 * position set (the web client's own auto-layout, see `./autolayout.ts`,
 * places it same as any other position-less node, until it's dragged into
 * a real one). Returns the fresh canvas (same shape
 * `fetchCanvas` returns) so the caller can just `setCanvas` with it
 * directly.
 */
export async function createNode(parentId: string, title: string): Promise<CanvasDoc> {
  const res = await fetch("api/nodes", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ parentId, title }),
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/nodes: ${res.status}`);
  }
  return res.json();
}

/**
 * Changes to a node's tags, applied by the server to the tags the node has at
 * that moment — never a replacement list, so two tabs adding different tags
 * both land. `remove` first, then `add`.
 */
export interface TagOps {
  add?: string[];
  remove?: string[];
}

/**
 * Changes to individual fields of one extra edge, same conventions as a
 * node's own fields: a field left out is not touched, so two tabs changing
 * different fields of the same edge both land; a field that is present is
 * set, and cleared back to unset by `""` (`label`, `color`), `"auto"` (the
 * sides), `"default"` (`style`, and the arrow ends — `"none"` there is a real
 * value, an end with no arrowhead), `500` (`labelAt`, the midpoint) or `[]`
 * (`via`). `tags` are a change to the edge's tags, like a node's.
 */
/** A side an edge leaves/enters a node by; `"auto"` clears it back to routed. */
export type EdgeSidePatch = "left" | "right" | "top" | "bottom" | "auto";

export interface EdgePatch {
  from: string;
  label?: string;
  labelAt?: number;
  color?: string;
  style?: "solid" | "dashed" | "dotted" | "default";
  arrowStart?: "none" | "arrow" | "default";
  arrowEnd?: "none" | "arrow" | "default";
  sourceSide?: EdgeSidePatch;
  targetSide?: EdgeSidePatch;
  via?: { x: number; y: number }[];
  tags?: TagOps;
}

/**
 * Changes to a node's extra incoming edges, keyed by the source node's id,
 * applied to the edges the node has at that moment: `remove`, then `add` (a
 * plain edge; a no-op when one from that node already exists), then `patch`
 * (changes to fields of the edge from that node; a missing edge is skipped).
 * An edge created with properties is an `add` and a `patch` together.
 */
export interface EdgeOps {
  add?: string[];
  patch?: EdgePatch[];
  remove?: string[];
}

/** Diffs a tag list against the one it was edited from into the `TagOps` that turns one into the other. */
export function tagOpsBetween(before: string[], after: string[]): TagOps {
  return {
    add: after.filter((t) => !before.includes(t)),
    remove: before.filter((t) => !after.includes(t)),
  };
}

/**
 * The `EdgePatch` that turns edge `before` into `after` — only the fields
 * that differ, each in the spelling that sets it or clears it — or
 * `undefined` when nothing differs.
 */
export function edgePatchBetween(before: ExtraEdgeDto, after: ExtraEdgeDto): EdgePatch | undefined {
  const patch: EdgePatch = { from: after.from };
  let changed = false;
  const set = <K extends keyof EdgePatch>(key: K, value: EdgePatch[K]) => {
    patch[key] = value;
    changed = true;
  };
  if ((before.label ?? "") !== (after.label ?? "")) set("label", after.label ?? "");
  if ((before.labelAt ?? 500) !== (after.labelAt ?? 500)) set("labelAt", after.labelAt ?? 500);
  if ((before.color ?? "") !== (after.color ?? "")) set("color", after.color ?? "");
  if (before.style !== after.style) set("style", after.style ?? "default");
  if (before.arrowStart !== after.arrowStart) set("arrowStart", after.arrowStart ?? "default");
  if (before.arrowEnd !== after.arrowEnd) set("arrowEnd", after.arrowEnd ?? "default");
  if ((before.sourceSide ?? null) !== (after.sourceSide ?? null)) set("sourceSide", after.sourceSide ?? "auto");
  if ((before.targetSide ?? null) !== (after.targetSide ?? null)) set("targetSide", after.targetSide ?? "auto");
  if (JSON.stringify(before.via ?? []) !== JSON.stringify(after.via ?? [])) set("via", after.via ?? []);
  if (JSON.stringify(before.tags ?? []) !== JSON.stringify(after.tags ?? [])) {
    set("tags", tagOpsBetween(before.tags ?? [], after.tags ?? []));
  }
  return changed ? patch : undefined;
}

/**
 * Same for a node's list of extra edges: sources that went away are
 * removed, new ones are added (with a patch for whatever properties they
 * came with), and an edge that exists on both sides gets a patch of just
 * its changed fields.
 */
export function edgeOpsBetween(before: ExtraEdgeDto[], after: ExtraEdgeDto[]): EdgeOps {
  const old = new Map(before.map((e) => [e.from, e]));
  const ops: EdgeOps = {
    remove: before.filter((e) => !after.some((a) => a.from === e.from)).map((e) => e.from),
    add: after.filter((e) => !old.has(e.from)).map((e) => e.from),
    patch: [],
  };
  for (const edge of after) {
    const patch = edgePatchBetween(old.get(edge.from) ?? { from: edge.from }, edge);
    if (patch) ops.patch!.push(patch);
  }
  return ops;
}

/** Only the fields actually present are changed — see `updateNode`. */
export interface NodePatch {
  title?: string;
  nodeType?: NodeType;
  color?: string;
  /** New link target for a `file`/`link` node (replaces its whole body). */
  target?: string;
  /** New raw Markdown body for a `text` node. Needs `baseRev`. */
  text?: string;
  /** The `bodyRev` of the node as this client last read it — required
   * whenever `text` is sent. A body that has changed since is a
   * `BodyConflictError`, never a silent overwrite. */
  baseRev?: string;
  /** Original title for an atomic title/body editor save; a mismatch is a conflict. */
  baseTitle?: string;
  /** With `text`: when `baseRev` is stale, have the server three-way merge
   * this text with the concurrent change instead of refusing. A clean merge
   * comes back as a document with `merged: true`; overlapping edits are a
   * `BodyConflictError` carrying `conflicts`. */
  merge?: boolean;
  /** Changes to the extra incoming edges (`meshfox:edge`) — omit to leave
   * them untouched. Never a replacement list, see `EdgeOps`. */
  edges?: EdgeOps;
  /** file-node display mode — see `CanvasNode.display`. */
  display?: "link" | "code" | "table";
  /** file-node syntax-highlighting language hint — see `CanvasNode.lang`. */
  lang?: string;
  /** file-node interpreter — see `CanvasNode.interpreter`. */
  interpreter?: string;
  /** link-node social preview toggle — see `CanvasNode.preview`. */
  preview?: boolean;
  /** Structural-edge label — see `CanvasNode.edgeLabel`. Omit to leave it
   * untouched; an explicit `""` clears it back to unset (see this field's
   * own handling in the server's `update_node`) — unlike `fold`, there's
   * no separate sentinel needed here since a caller only ever sends this
   * key at all when the label actually changed (see DeletableEdge.tsx). */
  edgeLabel?: string;
  /** Thousandths of the structural edge's rendered path length; 500 resets to midpoint. */
  edgeLabelAt?: number;
  edgeSourceSide?: EdgeSidePatch;
  edgeTargetSide?: EdgeSidePatch;
  edgeVia?: { x: number; y: number }[];
  /** Changes to the tags — omit to leave them untouched. Never a
   * replacement list, see `TagOps`. */
  tags?: TagOps;
  /** Per-node fold-state override — see `CanvasNode.fold`. Omit to leave
   * it untouched; otherwise a string sentinel (not a plain boolean,
   * matching the server's own `UpdateNodeRequest.fold`): `"true"`/
   * `"false"` sets an explicit override, `"default"` clears it back to
   * following the document's own default. Plain JSON `null` can't stand
   * in for "clear this back to unset" here — it's indistinguishable from
   * "omitted" to the server's usual `Option<T>` handling — hence the
   * sentinel string. */
  fold?: "true" | "false" | "default";
}

/**
 * `api/nodes/<id>` for one node. An id comes from the document, or is typed
 * in Node settings, so it is checked against what the server itself accepts
 * (`id_has_forbidden_char` in `crates/model/src/mdcanvas.rs`: not empty, no
 * `"`, no `,`, no control character) before it becomes part of a request
 * URL, and then appended as exactly one percent-encoded path segment — it
 * can never address another endpoint or host.
 */
function nodeApiPath(id: string): string {
  // eslint-disable-next-line no-control-regex
  if (id === "" || /["\u0000-\u001f\u007f-\u009f,]/.test(id)) {
    throw new Error(`invalid node id: ${JSON.stringify(id)}`);
  }
  return `api/nodes/${encodeURIComponent(id)}`;
}

/**
 * Applies `patch` to node `id` — title/type/color/target/text/edges
 * are all independently optional, so a caller only ever sends what it
 * actually changed. The server validates the fully-patched document parses
 * before saving anything (e.g. `nodeType: "group"` on a node with a
 * non-empty body is rejected, 422, with nothing written) — surfaces as a
 * thrown error carrying the server's message, same as `saveLayout`.
 */
export async function updateNode(id: string, patch: NodePatch): Promise<CanvasDoc> {
  const res = await fetch(nodeApiPath(id), {
    method: "PATCH",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(patch),
  });
  if (!res.ok) {
    const text = await res.text();
    if (res.status === 409) {
      const conflict = parseBodyConflict(text);
      if (conflict) throw conflict;
    }
    throw new Error(text || `PATCH /api/nodes/${id}: ${res.status}`);
  }
  return res.json();
}

/** A zero-based, end-exclusive line range. */
export interface LineRange {
  start: number;
  end: number;
}

/** One region both sides of a merge changed differently. */
export interface ConflictHunk {
  base: LineRange;
  mine: LineRange;
  theirs: LineRange;
}

function parseHunks(value: unknown): ConflictHunk[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const range = (r: unknown): LineRange | undefined => {
    const o = r as { start?: unknown; end?: unknown } | null;
    return typeof o?.start === "number" && typeof o?.end === "number" ? { start: o.start, end: o.end } : undefined;
  };
  const hunks: ConflictHunk[] = [];
  for (const h of value) {
    const base = range(h?.base);
    const mine = range(h?.mine);
    const theirs = range(h?.theirs);
    if (base && mine && theirs) hunks.push({ base, mine, theirs });
  }
  return hunks;
}

/**
 * A body replacement written against a revision the node no longer has: the
 * body changed (another tab, an agent, an editor) since this client read it.
 * Carries the node's body and revision as they are now, so the caller can
 * show them, merge, and retry against `currentRev` without another read.
 */
export class BodyConflictError extends Error {
  constructor(
    readonly currentText: string,
    readonly currentRev: string,
    readonly currentTitle?: string,
    /** Present when a merge was attempted and the two edits overlapped:
     * the lines both sides changed (`mine` indexes the text that was sent,
     * `theirs` indexes `currentText`). */
    readonly conflicts?: ConflictHunk[],
  ) {
    super("the node's body changed since it was read");
    this.name = "BodyConflictError";
  }
}

function parseBodyConflict(text: string): BodyConflictError | undefined {
  try {
    const body = JSON.parse(text);
    if (body?.error === "bodyConflict" && typeof body.currentText === "string" && typeof body.currentRev === "string") {
      return new BodyConflictError(body.currentText, body.currentRev, body.currentTitle, parseHunks(body.conflicts));
    }
  } catch {
    // Not JSON: an ordinary text error body, reported as such by the caller.
  }
  return undefined;
}

/** How one attempt to save a node's body ended — see `App.tsx`'s `handleSaveText`. */
export type SaveTextOutcome =
  | { status: "saved"; text: string; title: string; rev: string; version: number; session: string; merged?: boolean }
  | { status: "conflict"; currentText: string; currentRev: string; currentTitle?: string; conflicts?: ConflictHunk[] }
  | { status: "error" };

/**
 * Deletes `id` — the root is rejected by the server (422) rather than
 * producing a rootless document. `mode` picks what happens to `id`'s direct
 * children: `"subtree"` (default) deletes them too, along with every
 * descendant (`mdcanvas::delete_node`); `"reparent"` promotes them to `id`'s
 * own parent instead, leaving their own subtrees otherwise untouched
 * (`mdcanvas::delete_node_reparent_children`). Either way, any
 * `meshfox:edge` elsewhere that pointed at `id` itself is dropped too.
 */
export async function deleteNode(id: string, mode: "subtree" | "reparent" = "subtree"): Promise<CanvasDoc> {
  const params = mode === "reparent" ? "?children=reparent" : "";
  const res = await fetch(`${nodeApiPath(id)}${params}`, { method: "DELETE" });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `DELETE /api/nodes/${id}: ${res.status}`);
  }
  return res.json();
}

export interface NodeFileContent {
  content: string;
  /** `true` if the file was larger than the server's preview cap and
   * `content` is only its leading portion. */
  truncated: boolean;
}

/**
 * Reads a `file` node's target off disk, fresh, for its `display="code"`
 * preview — never cached client-side, since the underlying file can change
 * between renders. Rejects (thrown error) for a non-file node, a node with
 * no target, a target outside the canvas directory, a missing file, or one
 * that looks binary — the caller falls back to the plain link view in every
 * one of those cases.
 */
export async function fetchNodeFileContent(id: string): Promise<NodeFileContent> {
  const res = await fetch(`${nodeApiPath(id)}/file-content`);
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `GET /api/nodes/${id}/file-content: ${res.status}`);
  }
  return res.json();
}

/**
 * Schema and state of a `display="table"` file node (see SPEC.md "Table
 * previews"). The first call makes the worker start importing the target in
 * the background; poll while `state` is `"importing"`. A missing `duckdb` is
 * not a rejection — it comes back as `state: "failed"` with an `error` the
 * caller shows in place. Rejects for a node that isn't a table node, a
 * missing file, or a target outside the canvas directory.
 */
export async function fetchTableMeta(id: string, signal?: AbortSignal): Promise<TableMeta> {
  const res = await fetch(`${nodeApiPath(id)}/table`, { signal });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `GET /api/nodes/${id}/table: ${res.status}`);
  }
  return res.json();
}

/** One window of a table node's rows under `view` (sort/filters/search).
 * Rejects with the server's message when the view is invalid — e.g. a filter
 * value the column can't hold. */
export async function fetchTableRows(
  id: string,
  offset: number,
  limit: number,
  view: ViewSpec,
  signal?: AbortSignal,
): Promise<TableRowsPage> {
  const params = new URLSearchParams({ offset: String(offset), limit: String(limit) });
  if (!isEmptyView(view)) params.set("view", JSON.stringify(view));
  const res = await fetch(`${nodeApiPath(id)}/table/rows?${params}`, { signal });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `GET /api/nodes/${id}/table/rows: ${res.status}`);
  }
  return res.json();
}

export interface SyntaxGrammarEntry {
  /** Filename — also what `fetchSyntaxGrammar` expects. */
  name: string;
  /** `"local"` (`.meshfox/syntax/` next to the canvas) or `"global"`
   * (`~/.meshfox/syntax/`). */
  source: "local" | "global";
}

/**
 * Custom syntax-highlighting grammars available to this canvas — the same
 * `.meshfox/syntax/`/`~/.meshfox/syntax/` repository the TUI's own
 * `syntect::parsing::SyntaxSet` loads from (see `meshfox_core::syntax_dirs`
 * and `crate::syntax_registry` on the Rust side). Used by `shiki.ts` to
 * register anything Shiki's own bundled language set doesn't already cover.
 */
export async function fetchSyntaxList(): Promise<SyntaxGrammarEntry[]> {
  const res = await fetch("api/syntax");
  if (!res.ok) throw new Error(`GET /api/syntax: ${res.status}`);
  return res.json();
}

/** Raw content (JSON or YAML text) of one entry from `fetchSyntaxList`. */
export async function fetchSyntaxGrammar(name: string): Promise<string> {
  const res = await fetch(`api/syntax/${encodeURIComponent(name)}`);
  if (!res.ok) throw new Error(`GET /api/syntax/${name}: ${res.status}`);
  return res.text();
}

export interface LinkPreview {
  title?: string;
  description?: string;
  image?: string;
}

/**
 * Fetches (or returns the server's already-cached) OpenGraph preview for
 * `url` — used by `LinkPreviewCard` for a `link` node with `preview: true`.
 * Never throws for a fetch/SSRF failure on the server side (that's just
 * `{ preview: null }`, meaning "nothing to show"); only throws for an
 * actual request-level failure (network error, non-2xx from the endpoint
 * itself).
 */
export async function fetchLinkPreview(url: string): Promise<LinkPreview | null> {
  const res = await fetch(`api/link-preview?url=${encodeURIComponent(url)}`);
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `GET /api/link-preview: ${res.status}`);
  }
  const data: { preview: LinkPreview | null } = await res.json();
  return data.preview;
}

/**
 * Deletes `id`'s structural (nesting) parent edge, promoting its existing
 * extra edge from `newParentId` to take its place — `newParentId` must
 * already be one of `id`'s extra parents (see `CanvasNode.extraParents`),
 * the server rejects (422) anything else, same as it does for a cycle
 * (`newParentId` being `id` itself or one of its own descendants) or `id`
 * being the root (see `mdcanvas::reparent_node`).
 */
export async function reparentNode(id: string, newParentId: string): Promise<CanvasDoc> {
  const res = await fetch(`${nodeApiPath(id)}/reparent`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ newParentId }),
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/nodes/${id}/reparent: ${res.status}`);
  }
  return res.json();
}

/**
 * Drops `id`'s own authored `x`/`y`/`w`/`h`, reverting it to auto-placement
 * (`mdcanvas::set_node_meta` with position/size fields unset) — every other
 * field (color/type/tags/...) is preserved exactly. The web UI's own
 * per-node counterpart to the toolbar's whole-document "Auto-layout"
 * button (`clearLayout` below) — see `MeshNode.tsx`'s ↺ button, shown only
 * for a node that actually has a position to clear.
 */
export async function clearNodeLayout(id: string): Promise<CanvasDoc> {
  const res = await fetch(`${nodeApiPath(id)}/clear-layout`, { method: "POST" });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/nodes/${id}/clear-layout: ${res.status}`);
  }
  return res.json();
}

/**
 * Moves `id`'s whole subtree to sit immediately before or after another
 * sibling under the same structural parent (`mdcanvas::move_sibling`) — an
 * auto-placed node's only lever for changing its own order among siblings,
 * since it has no `x`/`y` to drag (see `MeshNode.tsx`'s ↑/↓ buttons, shown
 * only for one of those). Pass exactly one of `before`/`after`. The server
 * rejects (thrown error) two nodes that aren't siblings.
 */
export async function moveSibling(
  id: string,
  target: { before: string } | { after: string },
): Promise<CanvasDoc> {
  const res = await fetch(`${nodeApiPath(id)}/move`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(target),
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/nodes/${id}/move: ${res.status}`);
  }
  return res.json();
}

/**
 * Changes `id`'s own id to `newId` — rewrites every reference the server
 * tracks structurally (other nodes' `parent=`/`meshfox:edge from=`), plus
 * best-effort text rewrites of `deps="id/block"` fence references
 * elsewhere in the document. The server rejects (thrown error) an empty
 * `newId`, one containing a `"` character, or one already used by another
 * node — nothing is written in any of those cases.
 */
export async function renameNodeId(id: string, newId: string): Promise<CanvasDoc> {
  const res = await fetch(`${nodeApiPath(id)}/rename-id`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ newId }),
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/nodes/${id}/rename-id: ${res.status}`);
  }
  return res.json();
}

/**
 * Drops `id`'s own explicit id, handing it back to the parser's title-slug
 * fallback (no `id=` attribute in the `meshfox:node` comment at all, same
 * as a hand-written one that never had one) — the "leave the ID field
 * empty" case in `NodeSettings`. Can't fail the way `renameNodeId` can
 * (empty/invalid/colliding): the derived id is always a fresh slug of the
 * node's own title, deduplicated server-side. Returns the id the node
 * actually ends up with — usually unchanged (an untouched id is already
 * `slug(title)`), but the caller (same "id might have just changed out
 * from under this component" situation `renameNodeId` already has) needs
 * to know for sure rather than assume.
 */
export async function clearNodeId(id: string): Promise<{ id: string; doc: CanvasDoc }> {
  const res = await fetch(`${nodeApiPath(id)}/clear-id`, { method: "POST" });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/nodes/${id}/clear-id: ${res.status}`);
  }
  const body: { id: string; canvas: CanvasDoc } = await res.json();
  return { id: body.id, doc: body.canvas };
}

// Mirrors crates/server/src/lib.rs's `RunEvent` (JSON shape, camelCase) —
// one of these per WebSocket text frame /api/run's streamed response sends.
// `started` is (almost) always first; `killed`/`error`/`done`/
// `lock-conflict` are each terminal for the run (no further messages
// follow).
export type RunEvent =
  | { type: "tty-start"; nodeId: string; block: string }
  /** Not terminal: the chain reached a `form` step and is parked there until
   * the form is sent or cancelled (`cancelForm`). The form block shows
   * itself as awaiting an answer. */
  | { type: "awaiting-form"; nodeId: string; block: string; runId: string }
  /** The non-secret answers a parked form was sent with (for the transcript);
   * `step-end` for that form follows. */
  | { type: "form-answered"; nodeId: string; block: string; values: Record<string, string> }
  | { type: "started"; runId: string }
  | { type: "step-start"; nodeId: string; block: string }
  /** Terminal for this one step (the chain keeps going) — this dependency
   * already ran successfully earlier in the same `meshfox view` session and
   * hasn't changed since, so it wasn't actually re-run. Never emitted for
   * the block actually requested, only a pulled-in `deps=`/`from=`
   * dependency. See SPEC.md's "Runnable code fences". `output`/`durationMs`
   * are whatever that earlier real run produced — there's no fresh output
   * from *this* run to show, so the client shows that instead (see
   * `MeshNode.tsx`'s `LiveRunOutput`, typically collapsed by default). */
  | { type: "step-skipped"; nodeId: string; block: string; output: string; durationMs: number }
  /** `stream` says which pipe this line actually came from — the two
   * remain interleaved on this one event stream in roughly their real
   * emission order (`stream_exec::OutputStream`'s own doc comment: two
   * separate pipes, no ordering guarantee between them), same as before
   * this field existed; `App.tsx`'s `"output"` handling uses it only to
   * *additionally* accumulate `stdoutText`/`stderrText` on `LiveBlockState`
   * (`MeshNode.tsx`), for `output="markdown"` mode's live view. */
  | { type: "output"; nodeId: string; block: string; stream: "stdout" | "stderr"; text: string; child?: { canvas: string; port: number; event: unknown } }
  | { type: "step-end"; nodeId: string; block: string; exitCode: number; durationMs: number }
  | { type: "killed"; nodeId: string; block: string }
  | { type: "error"; message: string }
  | { type: "done"; exitCode: number }
  /** Terminal for this one step (chain keeps going), a `service` block's
   * equivalent of `step-end` — "done" for a service is "spawned", not
   * "exited", so there's no `exitCode`/`durationMs` here. See SPEC.md's "Service blocks". */
  | { type: "service-started"; nodeId: string; block: string; pid: number }
  /** Terminal for the whole run (no `done` follows — same as `killed`) —
   * `nodeId`/`block`'s own address (any kind of block, not just
   * `service` — a chain's own dependency can just as easily be the one
   * that's contested) is already locked by another live-or-stale process.
   * Queued-time locking means this is always known before any step
   * actually runs, so it's (almost) always the very first message on the
   * socket — a browser `WebSocket` can't read a pre-upgrade HTTP status/
   * body at all, so the server always completes the upgrade and reports
   * this as a stream event instead (see `crates/server/src/lib.rs`'s own
   * `pump_run_response_into_ws` doc comment) rather than a rejected
   * connection. Show a confirm dialog; on confirm, call `forceRun`. */
  | { type: "lock-conflict"; nodeId: string; block: string; ownerPid: number; ownerDesc: string };

/**
 * Running is always allowed. `persist` controls whether a `cache`d block's
 * output actually gets written into the file — pass `false` (e.g. outside
 * Edit mode) to see the result without touching anything on disk.
 * `withDeps` controls whether `block`'s `deps=` chain runs first (the "⛓
 * run chain" button) or just `block` itself (the plain "run" button).
 *
 * The response streams as it happens (see SPEC.md's "Runnable code
 * fences") — `onEvent` is called once per line, in order, as each arrives,
 * not all at once at the end. Resolves once the stream closes; rejects
 * only for a failure before any of that started (chain resolution — a
 * dangling block, a cycle — reported as a normal HTTP error status by the
 * server since nothing has run yet at that point). A failure *after*
 * streaming began shows up as an `"error"` (or `"killed"`) event instead,
 * not a rejection — `onEvent` is where those need handling.
 */
export async function runBlockStream(
  path: string[],
  block: string,
  persist: boolean,
  withDeps: boolean,
  onEvent: (event: RunEvent) => void,
  vars?: Record<string, string>,
  /** Names of `secret`-declared variables (a subset of `vars`' own keys) to
   * persist to the on-disk var cache anyway, in plaintext — see
   * `VarsForm`'s own "save (plaintext)" checkbox. */
  saveSecrets?: string[],
  confirm = false,
  /** Called once the WebSocket is open — the request has reached the worker. */
  onOpen?: () => void,
): Promise<void> {
  const params = new URLSearchParams({
    confirm: String(confirm),
    path: path.join(","),
    block,
    persist: String(persist),
    noDeps: String(!withDeps),
    answers: JSON.stringify(vars ?? {}),
    saveSecrets: JSON.stringify(saveSecrets ?? []),
  });
  await openEventSocket(wsUrl(`api/run?${params}`), onEvent, onOpen);
}

/** Builds a WebSocket URL against the worker serving this document.
 * In VS Code, `window.location` is the webview origin, while the injected
 * `<base>` points API requests at the worker. Plain browser tabs use their
 * own URL as `document.baseURI`, so both hosts follow the same path. */
function wsUrl(path: string): string {
  const url = new URL(path, document.baseURI);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  return url.toString();
}

/** How long a worker's WebSocket may deliver nothing — not even the
 * `{"type":"heartbeat"}` the worker sends every 15 s on every stream — before
 * the page treats the worker as hung or the connection as dead. A browser
 * `WebSocket` never surfaces ping frames and never times out on silence (a
 * hung worker with its socket still open raises no event at all), so the
 * worker's heartbeat is an ordinary message and this clock is the page's own.
 * `localStorage["meshfox.wsSilenceMs"]` overrides it (test hook). */
const WS_SILENCE_MS = 45_000;

function wsSilenceMs(): number {
  try {
    const override = Number(localStorage.getItem("meshfox.wsSilenceMs"));
    if (override > 0) return override;
  } catch {
    // Storage can be unavailable (private window, blocked site data).
  }
  return WS_SILENCE_MS;
}

/** A restartable silence clock for one socket: `touch()` on every message
 * (heartbeats included), `stop()` once the socket is done. `onSilent` fires
 * after `wsSilenceMs()` with nothing touched. */
export function watchSilence(onSilent: () => void): { touch: () => void; stop: () => void } {
  const limit = wsSilenceMs();
  let timer: ReturnType<typeof setTimeout> | undefined = setTimeout(onSilent, limit);
  return {
    touch() {
      if (timer === undefined) return;
      clearTimeout(timer);
      timer = setTimeout(onSilent, limit);
    },
    stop() {
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
    },
  };
}

/** Gives up on a silent socket without waiting for it: a hung peer never
 * answers the closing handshake, so `onclose` may not fire for minutes —
 * detach the handlers, ask it to close, and let the caller treat the
 * connection as lost right away. */
function abandonSocket(ws: WebSocket): void {
  ws.onmessage = null;
  ws.onerror = null;
  ws.onclose = null;
  try {
    ws.close();
  } catch {
    // Already closing.
  }
}

/** Opens `url` as a WebSocket, calls `onEvent` for every JSON text frame it
 * sends, and resolves once the socket closes — the shared plumbing behind
 * `runBlockStream`/`forceRun`/`runFileStream`/`subscribeRun`, now that all
 * four are WebSocket endpoints instead of HTTP-streamed responses (see
 * `crates/server/src/lib.rs`'s own `pump_run_response_into_ws` doc comment
 * for why even a pre-stream failure — a bad chain, a lock conflict, a
 * missing run to subscribe to — arrives as an ordinary message instead of
 * a rejected connection: a browser `WebSocket` has no way to read a failed
 * handshake's own status/body at all). Only actually rejects for a
 * genuine transport-level failure (the worker isn't listening, a
 * malformed URL) — an `onerror` that fires before the socket ever closes. */
function openEventSocket<T>(url: string, onEvent: (event: T) => void, onOpen?: () => void): Promise<void> {
  return new Promise((resolve, reject) => {
    let settled = false;
    const ws = new WebSocket(url);
    // A worker that stops answering mid-stream ends the stream with an
    // error, not as if the run had finished.
    const silence = watchSilence(() => {
      if (settled) return;
      settled = true;
      abandonSocket(ws);
      reject(new Error(`${url}: the worker stopped responding`));
    });
    ws.onopen = () => onOpen?.();
    ws.onmessage = (ev) => {
      silence.touch();
      if (typeof ev.data !== "string") return;
      const event = JSON.parse(ev.data) as T & { type?: string };
      if (event.type === "heartbeat") return;
      onEvent(event);
    };
    ws.onerror = () => {
      silence.stop();
      if (!settled) {
        settled = true;
        reject(new Error(`${url}: WebSocket error`));
      }
    };
    ws.onclose = () => {
      silence.stop();
      if (!settled) {
        settled = true;
        resolve();
      }
    };
  });
}

/**
 * The confirm side of a `"lock-conflict"` event, generalized to
 * any block kind (not just `service` — see `crates/server/src/lib.rs`'s
 * own `force_run` doc comment): force-kills whatever the conflict's own
 * lock names, then re-runs the *exact same* request that hit it —
 * `path`/`block`/`persist`/`withDeps`/`vars`/`saveSecrets` all mirror
 * `runBlockStream`'s own arguments for the original run: `force` is the
 * one specific `{nodeId, block}` address the conflict named (not
 * necessarily `block` itself — a chain's own dependency can just as
 * easily be the one that's contested). Streams the same way
 * `runBlockStream` does; can itself resolve with *another* conflict (a
 * different address, or a fresh race) for the caller to offer forcing
 * again.
 */
export async function forceRun(
  path: string[],
  block: string,
  persist: boolean,
  withDeps: boolean,
  onEvent: (event: RunEvent) => void,
  force: { nodeId: string; block: string },
  vars?: Record<string, string>,
  saveSecrets?: string[],
  confirm = false,
  /** Called once the WebSocket is open — the request has reached the worker. */
  onOpen?: () => void,
): Promise<void> {
  const params = new URLSearchParams({
    confirm: String(confirm),
    path: path.join(","),
    block,
    persist: String(persist),
    noDeps: String(!withDeps),
    answers: JSON.stringify(vars ?? {}),
    saveSecrets: JSON.stringify(saveSecrets ?? []),
    forceNodeId: force.nodeId,
    forceBlock: force.block,
  });
  await openEventSocket(wsUrl(`api/run/force?${params}`), onEvent, onOpen);
}

/** One line of `subscribeRun`'s own streamed NDJSON response — a much
 * smaller vocabulary than `RunEvent` (see `crates/server/src/lib.rs`'s own
 * `SubscribeEvent`): this only ever watches one address's own
 * `run_registry::RunHandle`, independent of whatever chain/request
 * originally started it. */
export type SubscribeEvent =
  | { type: "line"; seq: number; stream: "stdout" | "stderr"; text: string }
  | { type: "done"; outcome: "exited" | "killed"; exitCode?: number };

/**
 * Watches one address's own most recent plain-block run — replays every
 * buffered line at or after `sinceSeq` (`0` for "everything still
 * buffered"), then tails live output until the run's own terminal outcome,
 * at which point the stream ends. Resolves normally (no events at all) if
 * this address has never been run, or its run has since been superseded
 * by a fresh one under a different registry entry — `404` is treated the
 * same as "nothing to show", not an error, since a caller reconciling
 * every block on page load can't tell in advance which ones are actually
 * live.
 */
export async function subscribeRun(
  nodeId: string,
  block: string,
  sinceSeq: number,
  onEvent: (event: SubscribeEvent) => void,
  runId?: number,
): Promise<void> {
  const params = new URLSearchParams({ nodeId, block, sinceSeq: String(sinceSeq) });
  if (runId !== undefined) params.set("runId", String(runId));
  await openEventSocket(wsUrl(`api/run/subscribe?${params}`), onEvent);
}

export interface RunResult {
  runId: number;
  outcome: "exited" | "killed";
  exitCode: number | null;
  durationMs: number;
  text: string;
  stdout: string;
  stderr: string;
}

/** Read a finished result without opening an event subscription. */
export async function fetchRunResult(nodeId: string, block: string, runId?: number): Promise<RunResult> {
  const params = new URLSearchParams({ nodeId, block });
  if (runId !== undefined) params.set("runId", String(runId));
  const res = await fetch(`api/run/result?${params}`);
  if (!res.ok) throw new Error(`GET /api/run/result: ${res.status}`);
  return res.json();
}

/** One finished run of a block, as `GET /api/run/history` lists it (see
 * `crates/server/src/run_ledger.rs`'s `RunSummary`). `stale` means it no
 * longer describes the document — the block, something it depends on, or a
 * variable value it used changed since, or the session was reset — not that
 * the run failed. */
export interface RunHistoryEntry {
  /** Canonical application address, including bound arguments. */
  block: string;
  id: number;
  outcome: "exited" | "killed";
  exitCode: number | null;
  startedAt: string;
  endedAt: string | null;
  /** Wall-clock length of the run. */
  durationMs: number | null;
  stale: boolean;
}

/** Finished runs of one application, or all applications for a bare block
 * name (newest first —
 * how many is the `[session] max_runs_per_block` setting). Pass an entry's
 * `id` as `subscribeRun`'s `runId` to replay its output. */
export async function fetchRunHistory(nodeId: string, block: string): Promise<RunHistoryEntry[]> {
  const params = new URLSearchParams({ nodeId, block });
  const res = await fetch(`api/run/history?${params}`);
  if (!res.ok) throw new Error(`GET /api/run/history: ${res.status}`);
  return res.json();
}

/**
 * What `POST /api/nodes/:id/open` tells this page to do next (see
 * `open_node_file`'s `OpenAction` in `crates/server/src/lib.rs`).
 */
type OpenAction =
  | { action: "done" }
  | { action: "open_file"; path: string }
  | {
      action: "open_canvas";
      path: string;
      fragment: string | null;
      port: number | null;
      /** Behind the gateway: the target page relative to this one (`../<slug>/`). */
      url: string | null;
    };

/**
 * Opens a `file` node's target — the web UI's "↗ open" button. The server
 * is told which kind of client is asking (`context`, required there) and
 * answers with what to do about it:
 * - in a VS Code webview (`vscode`) it opens nothing itself — the file or
 *   canvas is handed to the extension (`postMessage`), which opens it in an
 *   editor tab; works the same whichever coordinator spawned this worker;
 * - in a plain browser tab (`web`) a canvas target opens in a *new tab of
 *   this same browser* (the server hands back the target worker's port),
 *   and a plain file goes to the OS's default application via the server's
 *   coordinator (`done`: nothing left to do here).
 * Rejects (thrown error) for a non-file node, a node with no target, a
 * target outside the canvas directory, (web) no coordinator to ask
 * at all, or a popup blocker refusing the new tab.
 */
export async function openNodeFile(nodeId: string): Promise<void> {
  const context = isVSCodeHost ? "vscode" : "web";
  const res = await fetch(`api/nodes/${encodeURIComponent(nodeId)}/open?context=${context}`, {
    method: "POST",
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/nodes/${nodeId}/open: ${res.status}`);
  }
  const action = (await res.json()) as OpenAction;
  if (action.action === "done") {
    return;
  }
  if (vscodeApi) {
    vscodeApi.postMessage({ type: "meshfox.open", ...action });
    return;
  }
  if (action.action === "open_canvas" && (action.url !== null || action.port !== null)) {
    const hash = action.fragment ? `#${encodeURIComponent(action.fragment)}` : "";
    const url = canvasOpenUrl(action, window.location, document.baseURI) + hash;
    if (!window.open(url, "_blank")) {
      throw new Error(`The browser blocked the new tab — open ${url} manually.`);
    }
    return;
  }
  throw new Error(`unexpected open action from the server: ${JSON.stringify(action)}`);
}

/**
 * Opens the directory containing a `file` node's target — the web UI's
 * "show folder" icon. Same fire-and-forget shape as `openNodeFile` above,
 * just always handed off to the OS's default file manager for the
 * containing folder rather than the target itself.
 */
export async function openNodeFileFolder(nodeId: string): Promise<void> {
  const res = await fetch(`api/nodes/${encodeURIComponent(nodeId)}/open-folder`, { method: "POST" });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/nodes/${nodeId}/open-folder: ${res.status}`);
  }
}

/**
 * Cancels an in-flight run — either by `runId` (from `runBlockStream`'s own
 * `"started"` event, the connection that actually started it) or by
 * address (`{nodeId, block}`, for a tab that only ever knew about it via
 * `api/run/subscribe`/`api/run/tty/attach` and so never had a `runId` to
 * begin with — see `crates/server/src/lib.rs`'s own `KillRequest`). A 404
 * (already finished, or an unknown id/address) is treated the same as
 * success: either way, there's nothing left to kill.
 */
export async function killRun(target: string | { nodeId: string; block: string }): Promise<void> {
  const body = typeof target === "string" ? { runId: target } : { nodeId: target.nodeId, block: target.block };
  const res = await fetch("api/kill", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!res.ok && res.status !== 404) {
    throw new Error(`POST /api/kill: ${res.status}`);
  }
}

/**
 * Every `service` block this server process has ever spawned and still
 * knows about — what a freshly-loaded/refreshed tab polls to repopulate
 * the service panel and every node's own badge from. See
 * SPEC.md's "Service blocks".
 */
export async function fetchServices(): Promise<ServiceStatusDto[]> {
  const res = await fetch("api/services");
  if (!res.ok) throw new Error(`GET /api/services: ${res.status}`);
  return res.json();
}

/** One entry of `fetchActiveRuns`'s own result — see that function's doc
 * comment. */
export interface ActiveRunDto {
  nodeId: string;
  block: string;
  kind: "plain" | "tty";
  status: "running" | "exited" | "killed";
  exitCode?: number;
  uptimeMs: number;
  historyId?: number;
  startedAt?: string;
  /** The server's verdict: mark this block as failed. */
  failed?: boolean;
}

/**
 * Every plain-block run in flight, the latest *current* finished run of
 * each plain or `tty` block (from the server's session database, so it is still there
 * after the core restarted — a run counts as current until the block, a
 * dependency, a variable it used changes, or the session is reset; for a
 * finished one `uptimeMs` is its duration; a finished `tty` one has no
 * output to attach to, only its outcome), and every `tty` session this
 * server process currently knows about, whether
 * or not any tab is currently watching it — what a freshly-loaded/
 * reloaded tab reconciles its own live state against on mount (see
 * `App.tsx`'s reconciliation effect) and what `TtySessionsPanel` lists to
 * reattach to. The `kind === "plain"` equivalent of `fetchServices` — see
 * `crates/server/src/lib.rs`'s own `get_active_runs`.
 */
export async function fetchActiveRuns(): Promise<ActiveRunDto[]> {
  const res = await fetch("api/runs");
  if (!res.ok) throw new Error(`GET /api/runs: ${res.status}`);
  return res.json();
}

export async function fetchServiceLog(
  nodeId: string,
  block: string,
): Promise<{ stream: "stdout" | "stderr"; text: string }[]> {
  const params = new URLSearchParams({ nodeId, block });
  const res = await fetch(`api/services/log?${params}`);
  if (!res.ok) throw new Error(`GET /api/services/log: ${res.status}`);
  return res.json();
}

/** Awaits graceful service shutdown before releasing its ledger address —
 * the registry entry itself stays (now `"stopped"`), not removed. */
export async function stopService(nodeId: string, block: string): Promise<void> {
  const res = await fetch("api/services/stop", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ nodeId, block }),
  });
  if (!res.ok) throw new Error(`POST /api/services/stop: ${res.status}`);
}

/** Stops the running instance and spawns a fresh one with the exact
 * parameters it was last started with — "local only", never touches
 * anything that depends on this service. */
export async function restartService(nodeId: string, block: string, confirm = false): Promise<{ pid: number }> {
  const res = await fetch("api/services/restart", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ nodeId, block, confirm }),
  });
  if (!res.ok) throw new Error(`POST /api/services/restart: ${res.status}`);
  return res.json();
}

/** The confirm side of a `"lock-conflict"` event: kills whatever
 * process the lock file currently names as owner, releases the lock, and
 * starts the service fresh. `path`/`block`/`vars` mirror `runBlockStream`'s
 * own arguments for the same block. */
export async function forceStartService(
  path: string[],
  block: string,
  vars?: Record<string, string>,
  confirm = false,
): Promise<{ pid: number }> {
  const res = await fetch("api/services/force-start", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ path, block, vars: vars ?? {}, confirm }),
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/services/force-start: ${res.status}`);
  }
  return res.json();
}

/**
 * Forgets every block's session-freshness record on the server — the next
 * "⛓ run chain" re-runs every pulled-in dependency for real instead of
 * skipping whichever ones still look unchanged since their last run this
 * session (see `RunEvent`'s `"step-skipped"` variant). Purely in-memory on
 * the server side, so this never touches the canvas file itself or any
 * persisted `<!-- meshfox:output ... -->` cache — those are unaffected.
 */
export async function resetSession(): Promise<void> {
  const res = await fetch("api/session/reset", { method: "POST" });
  if (!res.ok) {
    throw new Error(`POST /api/session/reset: ${res.status}`);
  }
}

/**
 * Clears every non-group node's stored `x`/`y`/`width`/`height` back to
 * unset, reverting the whole document to auto-placed (see
 * `./autolayout.ts`) — irreversible except by undoing the file change some
 * other way. Returns the fresh canvas (same shape `fetchCanvas` returns),
 * ready to `setCanvas` with directly.
 */
export async function clearLayout(): Promise<CanvasDoc> {
  const res = await fetch("api/canvas/clear-layout", { method: "POST" });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/canvas/clear-layout: ${res.status}`);
  }
  return res.json();
}

/** `POST /api/undo`/`POST /api/redo`'s own response shape — the whole
 * (already-updated) canvas, same as every other mutating endpoint here,
 * plus `changed` (false for a harmless no-op — nothing left to undo/redo,
 * never an error, see `crates/server/src/lib.rs`'s `api_undo`) and the
 * resulting `canUndo`/`canRedo` so a caller doesn't need a second request
 * just to know whether to grey out its own buttons. */
export interface UndoRedoResult extends CanvasDoc {
  changed: boolean;
  canUndo: boolean;
  canRedo: boolean;
}

/** Reverts the most recent still-undoable edit — any node/edge/reorder
 * change, from any client (this tab, another tab, the CLI, an MCP-driven
 * agent). A no-op (`changed: false`), not a thrown error, when there's
 * nothing left to undo. */
export async function undo(): Promise<UndoRedoResult> {
  const res = await fetch("api/undo", { method: "POST" });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/undo: ${res.status}`);
  }
  return res.json();
}

/** The mirror image of {@link undo}. */
export async function redo(): Promise<UndoRedoResult> {
  const res = await fetch("api/redo", { method: "POST" });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/redo: ${res.status}`);
  }
  return res.json();
}

/** `GET /api/history?limit=0` — just the current `canUndo`/`canRedo`
 * state, with no entries, for the toolbar's own buttons to initialize
 * from on first load (later kept in sync live via `watchChanges`'s own
 * `onUndoStateChanged`, see `crates/server/src/lib.rs`'s
 * `ServerEvent::UndoStateChanged`). `limit: 0` still returns the *entire*
 * current redo tail (never capped, see `UndoLog::history_around`'s own
 * doc comment) — irrelevant here since only the two booleans are read,
 * but worth knowing this isn't "no history at all". */
export async function fetchUndoState(): Promise<{ canUndo: boolean; canRedo: boolean }> {
  const res = await fetch("api/history?limit=0");
  if (!res.ok) throw new Error(`GET /api/history: ${res.status}`);
  return res.json();
}

/** One entry in `GET /api/history`'s own `entries` list — see
 * `crates/server/src/lib.rs`'s `HistoryEntryResponse`/
 * `describe_history_entry`. `applied: true` means `seq <= cursor` (an
 * `api/undo` would revert it); `false` means it's sitting in the redo
 * tail (an `api/redo`, or a `historyGoto` to this same `seq`, would
 * reapply it). */
export interface HistoryEntry {
  seq: number;
  createdAt: string;
  opKind: string;
  applied: boolean;
  summary: string;
}

/** `GET /api/history`'s own response shape — see {@link fetchHistory}. */
export interface HistoryResponse {
  cursor: number;
  canUndo: boolean;
  canRedo: boolean;
  entries: HistoryEntry[];
}

/** Fetches the edit-history list for `HistoryPanel` — unlike
 * {@link fetchUndoState} (which passes `limit=0` and reads only the two
 * booleans), this reads the actual `entries`: the last `limit` applied
 * steps plus the *entire* current redo tail (never separately capped, see
 * `undo_log::UndoLog::history_around`'s own doc comment), most-future
 * first. */
export const HISTORY_FETCH_LIMIT = 50;

export async function fetchHistory(limit: number): Promise<HistoryResponse> {
  const res = await fetch(`api/history?limit=${limit}`);
  if (!res.ok) throw new Error(`GET /api/history: ${res.status}`);
  return res.json();
}

/** `POST /api/history/goto` — jumps directly to a given history `seq` (as
 * listed by {@link fetchHistory}), whichever direction that is from the
 * current cursor, in one step rather than one `undo`/`redo` call per
 * step. Same response shape as {@link undo}/{@link redo}. */
export async function historyGoto(seq: number): Promise<UndoRedoResult> {
  const res = await fetch("api/history/goto", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ seq }),
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `POST /api/history/goto: ${res.status}`);
  }
  return res.json();
}

/**
 * Delays (ms) between reconnect attempts after `api/watch` drops — see
 * `watchChanges` below. Cumulative sum (~9.6s) deliberately lands just under
 * the server's own `AUTO_EXIT_GRACE` (10s, see server's `lib.rs`): as long
 * as reconnecting succeeds within that window, the server never even
 * considers itself abandoned, so both sides agree on when a drop was real.
 */
const WATCH_RECONNECT_DELAYS_MS = [200, 400, 800, 1600, 3200, 3200];

/**
 * Opens a long-lived WebSocket to `api/watch` for as long as this tab stays
 * open, transparently reconnecting (see `WATCH_RECONNECT_DELAYS_MS`)
 * whenever the connection drops. The server counts each open connection as
 * one open tab and, once every one of them has stayed gone past its own
 * grace period, exits on its own (see README's roadmap) — so this is meant
 * to be called once, for the lifetime of the page, not per-request.
 *
 * Each event the server sends carries a `seq` (see
 * `crates/server/src/canvas_events.rs`) — this function tracks the highest
 * one it's seen and passes it back as `?since=` on every reconnect, so a
 * dropped connection can tell "nothing happened while I was gone" from
 * "something did, but I can't see what any more" (the server's own
 * backlog buffer only holds so much) instead of just resuming blind and
 * possibly missing the one change that happened during the gap. Either the
 * initial `"connected"` message reporting `resync: true`, or a mid-stream
 * `"resync"` message (the *live* broadcast falling behind, a different gap
 * than the backlog one), triggers `onChanged()` itself — a full refetch is
 * always a safe way to resolve "can't tell what changed."
 *
 * `onChanged` fires for each `"changed"` event: the on-disk file changed
 * from underneath the server (an external edit), so the caller should
 * reload. `onDisconnected` fires only once every reconnect attempt has
 * failed — that's this function's best guess that the server process itself
 * has actually stopped, since there's nothing left on the other end to keep
 * it open, as opposed to a connection that merely dropped and can be
 * re-established. Treating every single drop as fatal used to close the tab
 * too eagerly in two situations that are both just a transient drop, not a
 * dead server: waking a sleeping/hibernated laptop (the loopback socket can
 * come back looking reset even though the server process never exited), and
 * — on Firefox specifically — refreshing the tab, where the outgoing page's
 * socket can observe the connection die before its own `pagehide` handler
 * (below) has had a chance to mark it as leaving. Retrying instead of
 * reacting immediately gives both cases a chance to resolve themselves: the
 * hibernate case by the retry simply succeeding once the socket is usable
 * again, the refresh case because the retry is scheduled with `setTimeout`
 * on a page that's already being torn down by the navigation, so it never
 * actually fires. Returns a function that stops watching (closes the
 * underlying socket and any pending retry) without itself triggering
 * `onDisconnected`.
 *
 * A reload (or any other navigation away from this tab) also closes the
 * connection out from under the socket, from the browser's side, not this
 * function's own call to `.close()` — indistinguishable, by a close event
 * alone, from the server itself actually having died. `pagehide` fires
 * first in the common case (reload, back/forward, closing the tab), so it's
 * used here to tell "this tab is leaving" apart from "the server is gone":
 * without it, a plain reload would misread its own connection drop as the
 * server having stopped and (see App.tsx's `serverGone`) try to close the
 * very tab that's mid-reload instead of letting it finish. The reconnect
 * retries above are the backstop for when `pagehide` loses that race.
 */
/** `"node-upserted"`/`"node-removed"`/`"nodes-reordered"` — the precise,
 * per-operation counterpart to `"changed"` (see `crates/server/src/lib.rs`'s
 * own `ServerEvent` doc comment): a client that applies these in place
 * never needs the blanket `onChanged` reload for the mutation they
 * describe. `node` is already the exact same shape a `GET /api/canvas`
 * response's own `nodes` array entries are (same server-side type),
 * fully annotated (effective color, constraint status) — App.tsx's own
 * `onNodeOp` handler patches `canvas.nodes` with it directly, no
 * reshaping needed. */
export type NodeOpEvent =
  | { type: "node-upserted"; node: CanvasNode }
  | { type: "node-removed"; nodeId: string; keepChildren: boolean }
  | { type: "nodes-reordered"; parentId: string; childIds: string[] };

export function watchChanges(
  onChanged: () => void,
  onDisconnected: () => void,
  /** A `"run-started"` event — a plain block just started running in this
   * server process, whether or not *this* tab was the one that triggered
   * it (see `crates/server/src/lib.rs`'s `ServerEvent::RunStarted`). In
   * practice, today, only ever fired for an `autorun` block's own
   * server-triggered run (`submit_form`'s own trigger) — the tab that
   * actually clicked Send already learns the same addresses directly from
   * `submitForm`'s response (see `App.tsx`'s `handleSubmitForm`) and
   * doesn't need this; it's for every *other* open tab on the same
   * document. Optional — a caller that doesn't care about autorun-
   * triggered runs elsewhere just omits it. */
  onRunStarted?: (nodeId: string, block: string, runId?: string) => void,
  /** See `NodeOpEvent`'s own doc comment. Optional — a caller that skips
   * this just falls back to `onChanged`'s full reload for these too (see
   * below), same graceful degradation the server's own `ServerEvent` doc
   * comment describes for a client that doesn't know these event types
   * at all yet. */
  onNodeOp?: (op: NodeOpEvent) => void,
  /** `"undo-state-changed"` — pushed after *any* successful save (this
   * tab's own, another tab's, the CLI's, MCP's) and after `api/undo`/
   * `api/redo` themselves, so the toolbar's own buttons stay accurate
   * without polling — most importantly, so this tab notices its own
   * `canRedo` getting cleared the moment *any* client makes a fresh edit
   * on top of an undo, not just when this tab is the one doing it (see
   * `crates/server/src/undo_log.rs`'s own redo-tail truncation). Optional
   * — a caller that skips this just never updates its own undo/redo UI
   * from a change made elsewhere. */
  onUndoStateChanged?: (canUndo: boolean, canRedo: boolean) => void,
  /** `"runs-changed"` — a plain or `tty` run started or ended somewhere
   * (this tab, another tab, the TUI, a terminal session), or the session was
   * reset: `GET /api/runs` may differ from what was last fetched, so refetch
   * it. Optional — a caller that skips this just relies on its own polling. */
  onRunsChanged?: () => void,
  /** Local file previews or Markdown images changed on disk, or the
   * connection resumed: invalidate file and image caches. Optional. */
  onFilesChanged?: () => void,
  /** `"tty-started"` — a `tty` step's terminal session just started in the
   * server (a manual run in any tab, or an `autorun` after a form's Send),
   * with no output stream to subscribe to: a client that isn't already
   * showing a terminal attaches to `nodeId`/`block`
   * (`GET /api/run/tty/attach`). Optional. */
  onTtyStarted?: (nodeId: string, block: string) => void,
): () => void {
  let leaving = false;
  let stopped = false;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let socket: WebSocket | undefined;
  // The highest `seq` seen so far, across reconnects within this page's
  // lifetime — `undefined` until the first event ever arrives, which
  // naturally asks for no backlog at all on the very first connect.
  let lastSeq: number | undefined;
  const markLeaving = () => {
    leaving = true;
  };
  window.addEventListener("pagehide", markLeaving);

  const socketUrl = () => {
    const since = lastSeq !== undefined ? `?since=${lastSeq}` : "";
    return wsUrl(`api/watch${since}`);
  };

  const connectOnce = (onEstablished: () => void): Promise<void> =>
    new Promise((_resolve, reject) => {
      const ws = new WebSocket(socketUrl());
      socket = ws;
      // A silent connection is a dropped one: abandon it and reject, which
      // runs the same reconnect logic a close would.
      const silence = watchSilence(() => {
        if (socket === ws) socket = undefined;
        abandonSocket(ws);
        reject(new Error("WS /api/watch: the worker stopped responding"));
      });
      ws.onopen = () => { onEstablished(); onFilesChanged?.(); };
      ws.onmessage = (ev) => {
        silence.touch();
        const event = JSON.parse(ev.data as string) as {
          type: string;
          seq?: number;
          nodeId?: string;
          block?: string;
          runId?: string;
          resync?: boolean;
          node?: CanvasNode;
          keepChildren?: boolean;
          parentId?: string;
          childIds?: string[];
          canUndo?: boolean;
          canRedo?: boolean;
        };
        if (event.type === "heartbeat") return;
        if (event.seq !== undefined) lastSeq = event.seq;
        if (event.type === "changed" || (event.type === "connected" && event.resync) || event.type === "resync") {
          onChanged();
          onFilesChanged?.();
        } else if (event.type === "runs-changed") {
          onRunsChanged?.();
        } else if (event.type === "files-changed" || event.type === "images-changed") {
          onFilesChanged?.();
        } else if (event.type === "tty-started" && event.nodeId !== undefined && event.block !== undefined) {
          onTtyStarted?.(event.nodeId, event.block);
        } else if (event.type === "form-reset" && event.nodeId !== undefined && event.block !== undefined) {
          window.dispatchEvent(
            new CustomEvent(FORM_RESET_EVENT, { detail: { nodeId: event.nodeId, block: event.block } }),
          );
        } else if (
          (event.type === "form-awaited" || event.type === "form-resolved") &&
          event.nodeId !== undefined &&
          event.block !== undefined
        ) {
          window.dispatchEvent(
            new CustomEvent(event.type === "form-awaited" ? FORM_AWAITED_EVENT : FORM_RESOLVED_EVENT, {
              detail: { nodeId: event.nodeId, block: event.block },
            }),
          );
        } else if (event.type === "run-started" && event.nodeId !== undefined && event.block !== undefined) {
          onRunStarted?.(event.nodeId, event.block, event.runId);
        } else if (event.type === "node-upserted" && event.node !== undefined) {
          if (onNodeOp) onNodeOp({ type: "node-upserted", node: event.node });
          else onChanged();
        } else if (
          event.type === "node-removed" &&
          event.nodeId !== undefined &&
          event.keepChildren !== undefined
        ) {
          if (onNodeOp) onNodeOp({ type: "node-removed", nodeId: event.nodeId, keepChildren: event.keepChildren });
          else onChanged();
        } else if (
          event.type === "nodes-reordered" &&
          event.parentId !== undefined &&
          event.childIds !== undefined
        ) {
          if (onNodeOp) onNodeOp({ type: "nodes-reordered", parentId: event.parentId, childIds: event.childIds });
          else onChanged();
        } else if (
          event.type === "undo-state-changed" &&
          event.canUndo !== undefined &&
          event.canRedo !== undefined
        ) {
          onUndoStateChanged?.(event.canUndo, event.canRedo);
        }
      };
      // The stream ending is itself a drop (the server never sends a
      // deliberate "goodbye" event before closing) — reject exactly like a
      // connection error would, so the retry logic below handles both the
      // same way. `onerror` always precedes `onclose` for a WebSocket, so
      // driving the reject from `onclose` alone (not double-rejecting) is
      // enough.
      // Fires for a real drop *and* for this function's own returned
      // `stop()` closing the socket deliberately — `run`'s own `stopped`
      // check (below) is what tells those two apart, not anything here.
      ws.onclose = () => {
        silence.stop();
        if (socket === ws) socket = undefined;
        reject(new Error("WS /api/watch: closed"));
      };
    });

  const run = (attempt: number) => {
    let established = false;
    connectOnce(() => {
      established = true;
    }).catch(() => {
      if (leaving || stopped) return;
      const nextAttempt = established ? 0 : attempt;
      if (nextAttempt >= WATCH_RECONNECT_DELAYS_MS.length) {
        onDisconnected();
        return;
      }
      retryTimer = setTimeout(() => run(nextAttempt + 1), WATCH_RECONNECT_DELAYS_MS[nextAttempt]);
    });
  };
  run(0);

  return () => {
    stopped = true;
    window.removeEventListener("pagehide", markLeaving);
    if (retryTimer !== undefined) clearTimeout(retryTimer);
    socket?.close();
  };
}

/** Local launch arguments are confirmed per application and never cached as vars. */
export async function prepareArguments(path: string[], block: string, args: Record<string, string> = {}, withDeps = true): Promise<{
  confirmation: string[];
  tty: boolean;
  autoclose: boolean;
  definition: string;
  path: string[];
  nodeId: string;
  fields: (VarStatus & { required: boolean })[];
  block: string | null;
}> {
  const res = await fetch("api/args", {
    method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ path, block, args, noDeps: !withDeps }),
  });
  if (!res.ok) throw new Error(await res.text());
  const result = await res.json();
  return { ...result, fields: result.fields.map((field: VarStatus) => ({ ...field, secret: false })) };
}
