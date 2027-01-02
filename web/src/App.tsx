import { ResponsiveToolbar } from "./ResponsiveToolbar";
import { canvasVersionGate } from "./canvasVersion";
import { retainLiveBlocks } from "./liveBlockSnapshot";
import { colorMeshfoxLine } from "./meshfoxLine";
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import {
  ReactFlow,
  Background,
  Controls,
  MiniMap,
  MarkerType,
  useNodesState,
  useEdgesState,
  useUpdateNodeInternals,
  type Node,
  type Edge,
  type Connection,
  type ReactFlowInstance,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import {
  fetchCanvas,
  fetchWorkerInfo,
  saveLayout,
  runBlockStream,
  openNodeFile,
  openNodeFileFolder,
  killRun,
  fetchVars,
  prepareArguments,
  fetchConfigureVars,
  saveConfigureVars,
  updateOptions,
  createNode,
  updateNode,
  BodyConflictError,
  deleteNode,
  reparentNode,
  renameNodeId,
  clearNodeId,
  moveSibling,
  clearNodeLayout,
  watchChanges,
  clearLayout,
  undo,
  redo,
  fetchUndoState,
  fetchHistory,
  HISTORY_FETCH_LIMIT,
  historyGoto,
  resetSession,
  fetchServices,
  fetchServiceLog,
  stopService,
  restartService,
  forceRun,
  fetchActiveRuns,
  subscribeRun,
  fetchRunResult,
  submitForm,
  type RunEvent,
  type NodePatch,
  type NodeBox,
  type SaveTextOutcome,
  edgePatchBetween,
  type ActiveRunDto,
  type NodeOpEvent,
  type HistoryEntry,
} from "./api";
import type { CanvasDoc, CanvasNode, ExtraEdgeDto, ServiceStatusDto, VarStatus } from "./types";
import { ServicePanel } from "./ServicePanel";
import { ExitServicesDialog, persistentServices } from "./ExitServicesDialog";
import { TtySessionsPanel } from "./TtySessionsPanel";
import { HistoryPanel } from "./HistoryPanel";
import { ServiceLockConflictDialog } from "./ServiceLockConflictDialog";
import { pathTo, deriveEdges, findRoot, visibleNodeIds, subtreeIds, liftEdges } from "./tree";
import { computeAutoLayout, FOLDED_HEIGHT, type LayoutBox } from "./autolayout";
import { buildBlockGraph, resolveChain, type BlockAddr } from "./deps";
import { parseVarDecls } from "./vars";
import { parseBody, type CodeSegment } from "./fence";
import { CanvasDocumentView } from "./CanvasDocumentView";
import { FileRefreshContext, ForegroundRunContext, MeshNode, NodeDocumentView, resolveNodeColor, type MeshNodeData, type LiveBlockState } from "./MeshNode";
import { VarsForm } from "./VarsForm";
import { RunConfirmDialog } from "./RunConfirmDialog";
import { DocumentOptions } from "./DocumentOptions";
import { TtyPanel } from "./TtyPanel";
import { NodeExpandPanel } from "./NodeExpandPanel";
import { NodeSettings } from "./NodeSettings";
import { DeleteNodeDialog } from "./DeleteNodeDialog";
import { AutoLayoutConfirmDialog } from "./AutoLayoutConfirmDialog";
import { ResetSessionConfirmDialog } from "./ResetSessionConfirmDialog";
import { ReparentChoiceDialog } from "./ReparentChoiceDialog";
import { DeletableEdge } from "./DeletableEdge";
import { distributeEdgePorts } from "./edgePorts";
import { withEdgeGeometry } from "./edgeRouteLayout";
import { CanvasSourceEditor } from "./CanvasSourceEditor";
import { foldedStorageKey } from "./foldedStorageKey";
import { ActivityBar } from "./ActivityBar";
import { activityIsLive, useRunActivity, type RunActivity } from "./runActivity";
import { ConsolePanel, type ConsoleLine } from "./ConsolePanel";
import { getThemePreference, setThemePreference, type ThemePreference } from "./theme";

const NO_EXEC_MESSAGE = "This core was started with --no-exec: running blocks is disabled.";

const nodeTypes = { mesh: MeshNode };

/**
 * Blocks whose live state says "running"/"queued" but that no activity of this
 * tab owns: runs started elsewhere, shown as activities of their own.
 */
function discoverRunningBlocks(
  nodes: readonly Node<MeshNodeData>[],
  activities: readonly RunActivity[],
  owned: ReadonlySet<string>,
  ttyKeys: ReadonlySet<string>,
): RunActivity[] {
  const discovered: RunActivity[] = [];
  for (const n of nodes) {
    for (const [block, value] of Object.entries(n.data.liveBlocks)) {
      const key = `${n.id}::${block}`;
      if (owned.has(key) || ttyKeys.has(key) || (value.status !== "running" && value.status !== "queued")) continue;
      // This tab's own run can settle (its Done event) a render before the
      // block's own live state stops saying "running" (the stream's
      // cleanup patches it afterwards). That leftover must not be adopted
      // as a foreign run: its later "result" would carry no exit code and
      // replace the real outcome of the run this tab started.
      if (settledByOwnActivity(activities, key, value.startedAt)) continue;
      discovered.push({ key, target: { nodeId: n.id, block }, current: { nodeId: n.id, block },
        phase: value.status === "queued" ? "preparing" : "running", runId: value.runId,
        startedAt: value.startedAt ?? Date.now(), stepStartedAt: value.startedAt, addresses: [key] });
    }
  }
  return discovered;
}

function settledByOwnActivity(activities: readonly RunActivity[], key: string, startedAt: number | undefined): boolean {
  return activities.some(a => a.endedAt !== undefined && a.addresses.includes(key)
    && (startedAt === undefined || startedAt <= a.endedAt));
}

/** Refresh ports together after visible nodes mount or their handles move. */
function NodeHandleRefresh({ nodes }: Readonly<{ nodes: Node<MeshNodeData>[] }>) {
  const updateNodeInternals = useUpdateNodeInternals();
  // A fold can keep the same measured size but still move its ports.
  // Include newly revealed children as well as changes on existing nodes.
  const previous = useRef(new Map<string, string>());
  useEffect(() => {
    const current = new Map(nodes.map(node => [node.id, `${node.data.folded}:${node.data.level}`]));
    const changed = nodes.filter(node => previous.current.get(node.id) !== current.get(node.id));
    previous.current = current;
    // One call schedules one animation frame and one store notification.
    // A callback per mounted node can cascade synchronous React updates
    // past its maximum depth when a large subtree appears at once.
    if (changed.length) updateNodeInternals(changed.map(node => node.id));
  }, [nodes, updateNodeInternals]);
  return null;
}
// "extra" is a real `meshfox:edge`; "tree" is the structural (nesting)
// edge, only ever registered under this type when it's actually deletable
// (its target has another incoming edge to fall back on — see the
// canvas-load effect below). Both render via the same `DeletableEdge`.
const edgeTypes = { extra: DeletableEdge, tree: DeletableEdge };

/** An extra edge's `strokeDasharray` for its declared `style` — `undefined`
 * (unset) keeps the dashed look every extra edge already had before
 * per-edge styling existed, same as an explicit `"dashed"`. */
function dashArrayFor(style: ExtraEdgeDto["style"]): string | undefined {
  if (style === "solid") return undefined;
  if (style === "dotted") return "1 3";
  return "4 4";
}
/** The zoom a freshly opened canvas starts at — fixed, not fitted to
 * content (`fitView` would otherwise shrink a large document down until
 * its text is unreadable, clamped only by the global `minZoom` floor). `1`
 * renders every node's text at exactly the size its own CSS (`.mesh-node`'s
 * `font-size`, etc.) actually specifies — the same "designed" size a
 * hand-authored `w=`/`h=` node is sized for — so this is the zoom every
 * node was implicitly sized to read well at. */
const INITIAL_ZOOM = 1;

/** How far the root node's own top-left corner sits from the canvas area's
 * top-left on first load — screen pixels, independent of zoom. Anchoring
 * the corner (see the initial-view effect below) rather than centering the
 * root, since a root normally has nothing to its left or above: centering
 * it would just waste the whole left half of the screen as empty canvas. */
const INITIAL_VIEW_PADDING_X = 80;
const INITIAL_VIEW_PADDING_Y = 80;

/** Perpendicular spacing (flow-space px, so it scales naturally with zoom
 * like everything else on the canvas) between two extra edges that share
 * the same unordered node pair — see the edge-building effect's own
 * `parallelOffsets` map, and `DeletableEdge.tsx`'s use of `data.parallelOffset`. */
const PARALLEL_EDGE_OFFSET = 24;

/** Grid step (px) that a persisted `x`/`y`/`width`/`height` is rounded to
 * (see `snapToGrid`, used by `handleSaveLayout`) — React Flow's own
 * drag/resize events carry high-precision floats
 * (e.g. `123.4578921...`), which would otherwise turn every tiny nudge into
 * noisy diff churn in the saved `.canvas.md`. Divides evenly into
 * `autolayout.ts`'s own spacing constants (`H_GAP`, `V_GAP`,
 * `ROOT_CHILD_INDENT`, `GROUP_PADDING`), so auto-placed boxes already land
 * on-grid and never visibly shift the first time they're touched and saved. */
const LAYOUT_GRID = 4;

/** Rounds `value` to the nearest `LAYOUT_GRID` step — applied only when
 * persisting a node's box (`handleSaveLayout`), never to React Flow's own
 * live position/size, so dragging itself stays exactly as smooth as before. */
function snapToGrid(value: number): number {
  return Math.round(value / LAYOUT_GRID) * LAYOUT_GRID;
}

/** Whether `addr`'s own fence opted into `cache` — i.e. whether running it
 * could have changed anything on disk worth reloading for. Used to decide
 * whether an edit-mode run needs to reload the canvas at all afterward;
 * see `executeRun`. */
function isBlockCached(canvas: CanvasDoc, addr: BlockAddr): boolean {
  const node = canvas.nodes.find((n) => n.id === addr.nodeId);
  if (!node) return false;
  const seg = parseBody(node.text, node.id).find(
    (s): s is CodeSegment => s.type === "code" && s.name === addr.blockName,
  );
  return seg?.cache ?? false;
}

/** Whether the `tty` block `addr` opted into `autoclose`. A terminal that
 * arrives as a `"tty-started"` watch event (a `tty` step a chain passed
 * through, or an `autorun`) has no run request of its own to carry the
 * flag, so the block's own fence is the only place to read it from. */
function isBlockAutoclose(canvas: CanvasDoc | null, addr: BlockAddr): boolean {
  const node = canvas?.nodes.find((n) => n.id === addr.nodeId);
  if (!node) return false;
  const seg = parseBody(node.text, node.id).find(
    (s): s is CodeSegment => s.type === "code" && s.name === addr.blockName,
  );
  return seg?.autoclose ?? false;
}

/** Whether `n` renders as an already-title-only, empty-bodied row (see
 * MeshNode.tsx's own `isTitleOnly`, computed independently there since it
 * additionally accounts for `editMode` — a purely display-time concern
 * this document-level default has no business depending on). Folding a
 * node like this doesn't change its own row (there was never a body to
 * hide), but it can still have real value if the node has children of its
 * own — see `canFold`, which is what actually decides foldability. */
function isTitleOnlyNode(n: CanvasNode): boolean {
  return (n.type ?? "text") === "text" && n.text.trim() === "";
}

/** Ids that are somebody's structural `parent` — i.e. have at least one
 * child — shared by `canFold` below and the keyboard handler's own h/l/
 * Enter fold logic (App component), and by `MeshNodeData.hasChildren` (the
 * one thing `FoldToggle`'s title-only render branch itself needs to know:
 * MeshNode.tsx has no other way to tell "an empty node with children,
 * worth folding for its subtree" apart from "an empty leaf, nothing to
 * fold at all"). */
function nodesWithChildren(canvas: CanvasDoc): Set<string> {
  return new Set(canvas.nodes.map((n) => n.parent).filter((p): p is string => !!p));
}

/** Whether `n` can be folded at all. Folding a title-only node (see
 * `isTitleOnlyNode`) never changes its own row — the fold toggle there
 * only ever hides *its subtree* — so one with no children of its own has
 * nothing folding could possibly do (no row change, no subtree) and isn't
 * foldable; one with children still is, purely for that subtree's sake.
 * Every other node is always foldable (its own body, if nothing else). */
function canFold(n: CanvasNode, withChildren: ReadonlySet<string>): boolean {
  if (withChildren.has(n.id)) return true;
  return !isTitleOnlyNode(n) && !isShortBodyNode(n);
}

/** A "short" body: at most this many non-blank lines and this many
 * characters in total (a long wrapped paragraph is one source line but many
 * rendered ones). See `isShortBodyNode`. */
const SHORT_BODY_MAX_LINES = 2;
const SHORT_BODY_MAX_CHARS = 120;

/** A childless text/file/link node whose body is one or two short plain
 * lines (no fenced block or image): folding it saves next to nothing, so
 * it's never foldable. An image's short source can render a tall body. */
function isShortBodyNode(n: CanvasNode): boolean {
  const type = n.type ?? "text";
  if (type !== "text" && type !== "file" && type !== "link") return false;
  // A `display="code"`/`"table"` file node's one-line body is just the
  // link; what it renders is the whole target's content.
  if (n.display === "code" || n.display === "table") return false;
  // Includes inline and reference-style Markdown images, with empty alt too.
  if (/!\[/.test(n.text)) return false;
  const lines = n.text.split("\n").filter((l) => l.trim() !== "");
  const chars = lines.reduce((sum, l) => sum + l.trim().length, 0);
  return (
    lines.length > 0 &&
    lines.length <= SHORT_BODY_MAX_LINES &&
    chars <= SHORT_BODY_MAX_CHARS &&
    !lines.some((l) => /^\s*(```|~~~)/.test(l))
  );
}

/** An authored height at or below this (flow px) is barely more than a
 * folded header (`FOLDED_HEIGHT`): unfolding in place would only show a
 * sliver, so the node stays a header-only row and its ▸/Enter opens the
 * full-screen panel instead (same as the expand button). Any taller
 * authored size is a deliberate "show this much of it" and is respected.
 * An explicit `fold="false"` opts a node out. */
const IN_PLACE_MIN_HEIGHT = FOLDED_HEIGHT + 20;

/** A leaf node whose authored height is below `IN_PLACE_MIN_HEIGHT`. Only
 * leaves: a node with children folds to hide its subtree, which a size rule
 * must not force. A node without an authored height is auto-sized by the
 * layout, so it's never "too small". */
function isTooSmallForInPlace(n: CanvasNode, withChildren: ReadonlySet<string>): boolean {
  if (n.type === "group" || n.fold === false || withChildren.has(n.id)) return false;
  return n.height !== undefined && n.height < IN_PLACE_MIN_HEIGHT;
}

/** The default folded set for `canvas` on its very first open (nothing
 * saved in localStorage for it yet — see the restore effect below) — the
 * document's own declared preference, not a hardcoded rule: a node's own
 * `fold="true"`/`fold="false"` (see `CanvasNode.fold`) always wins when
 * present. Absent that: root never folds by default; a node `canFold`
 * says isn't foldable at all (a childless title-only node) never folds by
 * default either, for the same reason; a node with a real, authored
 * `width`/`height` doesn't fold by default either — an explicit size is a
 * deliberate "show this much of it" the author already made, which
 * folding it away on open would silently override; every other node
 * folds by default unless the document declares the `unfold` option (see
 * `CanvasDoc.options`, SPEC.md's "Options" section). Matches the TUI's
 * own "collapsed outline, expand what you need" default unless a document
 * opts out. */
function resolveDefaultFold(canvas: CanvasDoc, rootId: string): Set<string> {
  const hasUnfoldOption = canvas.options?.includes("unfold") ?? false;
  const withChildren = nodesWithChildren(canvas);
  const folded = new Set<string>();
  for (const n of canvas.nodes) {
    const hasExplicitSize = n.width !== undefined || n.height !== undefined;
    const resolved =
      n.fold !== undefined
        ? n.fold
        : n.id !== rootId && !hasUnfoldOption && !hasExplicitSize && canFold(n, withChildren);
    if (resolved) folded.add(n.id);
  }
  return folded;
}

/** React Flow positions direct group members relative to the group's
 * visible frame. Canvas x/y instead use the group's logical anchor, which
 * can lie inside that padded frame. `computeAutoLayout` resolves both to
 * absolute boxes, so subtract the frame's origin for every member, whether
 * its coordinates are authored or automatic. */
function positionFor(
  n: CanvasNode,
  box: LayoutBox | undefined,
  byId: Map<string, CanvasNode>,
  boxes: Map<string, LayoutBox>,
): { x: number; y: number } {
  const groupParent = n.parent ? byId.get(n.parent) : undefined;
  const isGroupMember = groupParent?.type === "group";
  const parentBox = isGroupMember ? boxes.get(groupParent!.id) : undefined;
  const x = isGroupMember && box && parentBox ? box.x - parentBox.x : (box?.x ?? n.x ?? 0);
  const y = isGroupMember && box && parentBox ? box.y - parentBox.y : (box?.y ?? n.y ?? 0);
  return { x, y };
}

/** How many non-overlapping times `needle` occurs in `haystack` — both
 * assumed already lowercased by the caller (search's own case-insensitive
 * matching), so this is a plain count, not a search itself. Used by the
 * search bar's `searchMatches` to enumerate individual *occurrences*
 * rather than just matching nodes (see its own doc comment) — a query
 * appearing three times in one node's body is three stops to step
 * through, not one. */
/** Appends one `"output"` event's line onto `prev`'s accumulated live
 * state — `text` (merged stdout+stderr, unchanged from before `stream`
 * existed on the wire) plus whichever of `stdoutText`/`stderrText` this
 * line's own `stream` says it belongs to (the other one carries over
 * untouched). Shared by `executeRun`'s own `"output"`
 * handling below — see `LiveBlockState.stdoutText`'s own doc comment for
 * why the split exists at all (`output="markdown"` mode's live view). */
function appendOutputLine(
  prev: LiveBlockState,
  event: { stream: "stdout" | "stderr"; text: string; child?: { canvas: string; port: number; event: unknown } },
): LiveBlockState {
  const text = colorMeshfoxLine(event.text, event.child);
  const append = (s: string | undefined) => (s ? `${s}\n${text}` : text);
  return {
    ...prev,
    text: append(prev.text),
    stdoutText: event.stream === "stdout" ? append(prev.stdoutText) : prev.stdoutText,
    stderrText: event.stream === "stderr" ? append(prev.stderrText) : prev.stderrText,
  };
}

/** Put a block's live state back to what it was before a speculative watch
 * claimed it (`before`), or drop it if there was nothing — the `nds.map` body
 * of `watchAutorunBlock`'s "nothing to watch" rollback, hoisted out so it
 * doesn't nest six functions deep. */
function restoreLiveBlock(
  nds: Node<MeshNodeData>[],
  nodeId: string,
  blockName: string,
  before: LiveBlockState | undefined,
): Node<MeshNodeData>[] {
  return nds.map((n) => {
    if (n.id !== nodeId) return n;
    const liveBlocks = { ...n.data.liveBlocks };
    if (before) liveBlocks[blockName] = before;
    else delete liveBlocks[blockName];
    return { ...n, data: { ...n.data, liveBlocks } };
  });
}

/** How many attempts, per streamed line, the console will keep around before
 * dropping the oldest — same order of magnitude as the server's own
 * per-run ring buffers (`crates/server/src/run_registry.rs`'s
 * `LOG_CAPACITY`), for the same reasoning: generous for real use, small
 * enough to never be a real memory concern. */
const CONSOLE_MAX_LINES = 2000;

/** How long the console stays expanded after the last run activity before
 * auto-collapsing — mirrors the TUI's own `App::CONSOLE_COLLAPSE_GRACE`. */
const CONSOLE_COLLAPSE_GRACE_MS = 10_000;

function countOccurrences(haystack: string, needle: string): number {
  if (!needle) return 0;
  let count = 0;
  let from = 0;
  let idx: number;
  while ((idx = haystack.indexOf(needle, from)) !== -1) {
    count++;
    from = idx + needle.length;
  }
  return count;
}

/** Which of the canvas area's four views is showing: the source editor, the whole canvas as a flat page, a single node as a page, or the graph. */
function CanvasView({
  sourceMode,
  documentList,
  documentNode,
  source,
  flow,
}: Readonly<{
  sourceMode: boolean;
  documentList: ReactNode;
  documentNode: { id: string; data: MeshNodeData } | undefined;
  source: ReactNode;
  flow: ReactNode;
}>) {
  if (sourceMode) return source;
  if (documentList) return documentList;
  if (documentNode) return <NodeDocumentView nodeId={documentNode.id} data={documentNode.data} />;
  return flow;
}

export default function App() {
  const { activities, begin: beginActivity, event: recordActivity, close: closeActivity, clear: clearActivity } = useRunActivity();
  const [externalResult, setExternalResult] = useState<RunActivity | null>(null);
  const [canvas, setCanvasState] = useState<CanvasDoc | null>(null);
  const acceptCanvas = useRef(canvasVersionGate());
  const setCanvas = useCallback((next: React.SetStateAction<CanvasDoc | null>) => {
    setCanvasState((previous) => {
      const snapshot = typeof next === "function" ? next(previous) : next;
      return snapshot === null || acceptCanvas.current(snapshot) ? snapshot : previous;
    });
  }, []);
  const [error, setError] = useState<string | null>(null);
  // Every `service` block this server process has ever spawned, polled
  // independently of `canvas`/`fetchCanvas` (a service's lifetime spans
  // many requests/page-loads — see `MeshNodeData.services`'s own doc
  // comment). See SPEC.md's "Service blocks".
  const [services, setServices] = useState<ServiceStatusDto[]>([]);
  // Whether the global service panel (`ServicePanel.tsx`) is open — opened
  // by a title-bar `ServiceBadge` click (scoped to that node, see
  // `servicePanelFocusNodeId` below) or by the activity strip's services button
  // (unscoped — every service, same global panel as the activity strip's
  // checks indicator).
  const [servicePanelOpen, setServicePanelOpen] = useState(false);
  // Exit dialog (`ExitServicesDialog`) and its page-leave guard.
  const [exitDialogOpen, setExitDialogOpen] = useState(false);
  const [exitNote, setExitNote] = useState(false);
  const leavingRef = useRef(false);
  const persistentLive = persistentServices(services);
  const hasPersistentLive = persistentLive.length > 0;
  useEffect(() => {
    if (!hasPersistentLive) return;
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      if (leavingRef.current) return;
      e.preventDefault();
      e.returnValue = "";
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    return () => window.removeEventListener("beforeunload", onBeforeUnload);
  }, [hasPersistentLive]);
  // Which service to pre-select when the panel opens — `null` for
  // "whichever" (the activity strip's case). Set alongside
  // `servicePanelOpen` itself, never read while it's `false`.
  const [servicePanelFocusNodeId, setServicePanelFocusNodeId] = useState<string | null>(null);
  // A `"lock-conflict"` event awaiting the user's confirm/cancel —
  // see `executeRun`'s `onEvent` handling below and `ServiceLockConflictDialog`.
  // Not necessarily a `service` any more (see that event's own doc
  // comment in api.ts) — `conflictNodeId`/`conflictBlock` name the
  // *contested* address (a chain's own dependency, not necessarily
  // `requestBlock` itself), while `requestNodeId`/`requestBlock`/
  // `withDeps`/`vars`/`saveSecrets` are what's needed to retry the
  // *original* request via `forceRun` on confirm.
  const [serviceConflict, setServiceConflict] = useState<{
    conflictNodeId: string;
    conflictBlock: string;
    ownerPid: number;
    ownerDesc: string;
    requestNodeId: string;
    requestBlock: string;
    withDeps: boolean;
    vars?: Record<string, string>;
    saveSecrets?: string[];
  } | null>(null);
  // Briefly `true` right after a successful "reset session" click — purely
  // informational feedback (same `.saving-indicator` styling the layout
  // autosave uses), since the button itself has no other visible effect
  // until the *next* chain run behaves differently. Cleared by the
  // `setTimeout` in `handleResetSession` below, not by anything reacting to
  // a run.
  const [sessionResetJustNow, setSessionResetJustNow] = useState(false);
  // A node's subtree folded to a compact title-only row — a view
  // preference (never written to the file, see `handleSaveLayout`), one
  // React state shared by the fold-toggle UI, keyboard nav's visible
  // order, and the layout pass that reflows auto-placed siblings around a
  // folded subtree (see `computeAutoLayout`'s `foldedNodeIds`). Persisted
  // to localStorage per canvas (see the restore/persist effects below) so
  // it survives a reload without polluting the document itself.
  const [rawFoldedNodeIds, setFoldedNodeIds] = useState<Set<string>>(new Set());
  // What's actually folded: the stored set minus nodes that aren't
  // foldable (a stale localStorage entry or an explicit `fold="true"` on a
  // short-body node must not collapse it).
  const foldedNodeIds = useMemo(() => {
    if (!canvas) return rawFoldedNodeIds;
    const withChildren = nodesWithChildren(canvas);
    const byId = new Map(canvas.nodes.map((n) => [n.id, n]));
    const folded = new Set([...rawFoldedNodeIds].filter((id) => {
      const n = byId.get(id);
      return !n || canFold(n, withChildren);
    }));
    for (const n of canvas.nodes) {
      if (canFold(n, withChildren) && isTooSmallForInPlace(n, withChildren)) folded.add(n.id);
    }
    return folded;
  }, [canvas, rawFoldedNodeIds]);
  // Nodes held header-only by size (see `isTooSmallForInPlace`): their
  // fold toggle opens the full-screen panel instead of unfolding in place.
  const smallNodeIds = useMemo(() => {
    if (!canvas) return new Set<string>();
    const withChildren = nodesWithChildren(canvas);
    return new Set(
      canvas.nodes.filter((n) => canFold(n, withChildren) && isTooSmallForInPlace(n, withChildren)).map((n) => n.id),
    );
  }, [canvas]);
  const foldedStorageKeyRef = useRef<string | null>(null);
  // Restores folded state for whichever canvas just loaded, keyed by its
  // root node's id (stable across reloads/renames per SPEC.md — the only
  // thing here that reliably identifies "this document" client-side).
  // Runs once per distinct root id, not on every reload of the *same*
  // canvas (e.g. after a save), so an in-session fold toggle isn't
  // silently reverted by the reload that follows persisting it. The very
  // first time a given canvas is opened (nothing saved for it yet), the
  // document's own declared default applies (see `resolveDefaultFold`) —
  // by default a "collapsed outline, expand what you need" view, same
  // experience the TUI opens to, unless the document opts out via the
  // `unfold` option.
  useEffect(() => {
    if (!canvas) return;
    const rootId = findRoot(canvas)?.id;
    if (!rootId) return;
    const key = foldedStorageKey(rootId, canvas.documentKey, new URL(".", document.baseURI).pathname);
    if (foldedStorageKeyRef.current === key) return;
    foldedStorageKeyRef.current = key;
    try {
      const raw = localStorage.getItem(key);
      if (raw) {
        setFoldedNodeIds(new Set(JSON.parse(raw)));
        return;
      }
    } catch {
      // fall through to the default below
    }
    setFoldedNodeIds(resolveDefaultFold(canvas, rootId));
  }, [canvas]);
  useEffect(() => {
    const key = foldedStorageKeyRef.current;
    if (!key) return;
    localStorage.setItem(key, JSON.stringify([...rawFoldedNodeIds]));
  }, [rawFoldedNodeIds]);
  // True from the moment a drag/resize changes a node's position/size
  // until the debounced auto-save (below) has actually persisted it —
  // drives the toolbar's "saving layout…" indicator.
  const [dirty, setDirty] = useState(false);
  // Opening a canvas shouldn't be one click away from running its bash
  // blocks — read-only until the user explicitly opts in.
  const [editMode, setEditMode] = useState(false);
  // Count document nodes, never the folded/filtered render list.
  const documentNodeId = !editMode && canvas?.nodes.length === 1 && !canvas.nodes[0].parent
    ? canvas.nodes[0].id : null;
  // The toolbar's "Document" toggle: the whole canvas as one flat, read-only
  // page with edges as text links (see CanvasDocumentView). Never combined
  // with Edit — clicking Edit shows the graph — and a single-node canvas is
  // already shown as a page.
  // Until the reader picks one with the toggle, the document's own
  // `document` option (SPEC.md's "Options") decides. Derived during render
  // so that such a document never mounts the graph first.
  const [documentModeChoice, setDocumentModeChoice] = useState<boolean | null>(null);
  const documentMode = documentModeChoice ?? canvas?.options?.includes("document") ?? false;
  const canvasDocumentMode = documentMode && !editMode && !documentNodeId;
  // The worker serves this canvas read-only for good (it or its directory
  // isn't writable) — as opposed to `!editMode`, which is only "not yet
  // clicked Edit". Hides the Edit button; the worker refuses edits anyway.
  const [workerReadOnly, setWorkerReadOnly] = useState(false);
  // The worker was started with `--no-exec`: editing works, running is
  // refused. A browser can't read the reason off a refused WebSocket, so
  // the run handlers say it themselves instead of attempting the run.
  const [workerNoExec, setWorkerNoExec] = useState(false);
  // This page was reached through the gateway (`meshfox serve --http`):
  // opening a file on the server's machine does nothing useful, so the file
  // nodes don't offer it (see `canOpenOnServer`).
  const [workerRemote, setWorkerRemote] = useState(false);
  // No worker behind this page (the in-browser build): nothing ever ran, so
  // there is no run history to offer — unlike `--no-exec`, where earlier
  // runs' results may still be there.
  const [workerServerless, setWorkerServerless] = useState(false);
  useEffect(() => {
    fetchWorkerInfo()
      .then((info) => {
        setWorkerReadOnly(info.readOnly);
        setWorkerNoExec(info.noExec);
        setWorkerRemote(info.remote);
        setWorkerServerless(info.serverless);
      })
      .catch(() => {
        setWorkerReadOnly(false);
        setWorkerNoExec(false);
        setWorkerRemote(false);
        setWorkerServerless(false);
      });
  }, []);
  // True while the toolbar's "Source" toggle has swapped the graph view for
  // CanvasSourceEditor's raw-Markdown editor — edit-mode-only, see the
  // effect below that clears it if editMode itself turns off.
  const [sourceMode, setSourceMode] = useState(false);
  // Whether CanvasSourceEditor has unsaved edits — disables the "done"
  // button so leaving Edit mode can't silently discard them.
  const [sourceDirty, setSourceDirty] = useState(false);
  // Which file CanvasSourceEditor should open on — an include's own
  // `nodeId` (see `IncludeManifestEntry`), or `undefined` for the
  // document itself (the toolbar's plain "Source" toggle). Set by
  // `handleOpenSourceMode` (a `plainMarkdownInclude` node's title-bar
  // button, since that content can only ever be edited via its own real
  // file — see `MeshNode.tsx`'s `plainMarkdownInclude`), consumed once by
  // `CanvasSourceEditor`'s own initial-selection prop and not touched
  // again while Source mode stays open (switching files from there on is
  // that component's own picker's job).
  const [sourceInitialInclude, setSourceInitialInclude] = useState<string | undefined>(undefined);
  // Toolbar's light/dark toggle (see theme.ts) — "system" (the default)
  // follows the OS; initialized from localStorage rather than always
  // "system" so a stored override survives a reload without a flash (see
  // main.tsx's own `applyThemePreference` call, which sets the DOM
  // attribute before this ever renders).
  const [themePreference, setThemePreferenceState] = useState<ThemePreference>(getThemePreference);
  const cycleTheme = useCallback(() => {
    setThemePreferenceState((prev) => {
      const next: ThemePreference = prev === "system" ? "light" : prev === "light" ? "dark" : "system";
      setThemePreference(next);
      return next;
    });
  }, []);
  const handleResetSession = useCallback(() => {
    resetSession()
      .then(() => {
        clearActivity();
        setExternalResult(null);
        setSessionResetJustNow(true);
        setTimeout(() => setSessionResetJustNow(false), 1500);
      })
      .catch((e) => setError(String(e)));
  }, [clearActivity]);
  const [nodes, setNodes, onNodesChange] = useNodesState<Node<MeshNodeData>>([]);
  // The latest `nodes`, for callbacks that must compare against what's on screen
  // right now without being re-created on every change.
  const nodesRef = useRef(nodes);
  const fitNodeSizeRef = useRef<(id: string, size: { width: number; height: number }) => void>(() => {});
  const fitSizedNodeIds = useRef(new Set<string>());
  nodesRef.current = nodes;
  const [edges, setEdges, onEdgesChange] = useEdgesState<Edge>([]);
  // Set via `onInit` below — needed to call `setCenter` imperatively once
  // the canvas has actually loaded (see the initial-view effect further
  // down). Predates main.tsx's app-wide `<ReactFlowProvider>` (added for
  // NodeExpandPanel's `useReactFlow()` — see its own doc comment), which
  // would make `useReactFlow()` reachable here too now; kept as `onInit`
  // regardless, since this only ever needs the instance once, on load.
  const [flowInstance, setFlowInstance] = useState<ReactFlowInstance<Node<MeshNodeData>> | null>(null);
  // Only the very first load should recenter the view — not every
  // subsequent canvas reload (after a run, a save, a live-reload push),
  // which would otherwise yank the viewport out from under whatever the
  // user is currently looking at.
  const hasSetInitialView = useRef(false);
  // A deep link into this specific node, e.g. a cross-canvas "↗ open" on a
  // `[label](other.canvas.md#node-id)` link (see `crates/server/src/lib.rs`'s
  // `open_node_file`, which appends `#node-id` to the worker URL it hands
  // back for `api.ts`'s `openNodeFile` to open). Read once, at mount —
  // there's nothing to react to afterward, since navigating around the
  // canvas by hand never rewrites the URL.
  const [deepLinkNodeId, setDeepLinkNodeId] = useState<string | null>(() =>
    window.location.hash ? decodeURIComponent(window.location.hash.slice(1)) : null,
  );
  // The browser editor shows another canvas in this same page (no new tab to
  // load): its host says so with a `meshfox:canvas-opened` event, and from
  // then on a canvas older than `openedAt` is the one being left. The view is
  // placed again as on a first load, on the linked node if there is one.
  const openedAt = useRef(0);
  const hasFocusedDeepLink = useRef(false);
  useEffect(() => {
    const onOpened = (e: Event) => {
      const { fragment, version } = (e as CustomEvent<{ fragment: string | null; version: number }>).detail;
      openedAt.current = version;
      hasSetInitialView.current = false;
      hasFocusedDeepLink.current = false;
      setDeepLinkNodeId(fragment);
      setDocumentModeChoice(null);
    };
    window.addEventListener("meshfox:canvas-opened", onOpened);
    return () => window.removeEventListener("meshfox:canvas-opened", onOpened);
  }, []);
  // Snapshot, not live-tracked: the 60%/55% viewport-relative widths
  // `autolayout.ts` computes are read once per app load, not recomputed on
  // window resize (deliberate — see autolayout.ts's module doc comment).
  const viewportWidthRef = useRef(window.innerWidth);
  const [viewportHeight, setViewportHeight] = useState(window.innerHeight);
  const viewportHeightRef = useRef(viewportHeight);
  useEffect(() => {
    const onResize = () => {
      viewportHeightRef.current = window.innerHeight;
      setViewportHeight(window.innerHeight);
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  // Every auto-placed node's last known *real, rendered* height (React
  // Flow's own `measured.height`), keyed by node id — persists across a
  // canvas reload (unlike `nodes` state, which the canvas-load effect below
  // fully rebuilds), so a reload doesn't visibly snap every unpositioned
  // node back to the placeholder height for a frame before re-measuring.
  // Kept in sync by the measured-height effect further down.
  const measuredHeightsRef = useRef<Map<string, number>>(new Map());
  const toggleFold = useCallback(
    (id: string) => {
      if (smallNodeIds.has(id)) {
        setExpandedNodeId(id);
        return;
      }
      const isUnfolding = foldedNodeIds.has(id);
      setFoldedNodeIds((prev) => {
        const next = new Set(prev);
        if (next.has(id)) next.delete(id);
        else next.add(id);
        return next;
      });
      if (!isUnfolding || !canvas || !flowInstance) return;
      // Unfolding can reveal a subtree wide enough that it no longer fits
      // the current viewport at the current zoom — shift the camera so
      // the just-unfolded node's own left edge lands near the viewport's
      // own left edge (same left padding the very first view uses, see
      // `INITIAL_VIEW_PADDING_X`), maximizing how much of the newly
      // revealed content to its right actually ends up on screen.
      // Computed directly via `computeAutoLayout` against the *resulting*
      // folded set, rather than read back from `nodes`/React Flow's own
      // store afterward — those only settle a render or two later, once
      // the reflow effect further down reacts to this same
      // `foldedNodeIds` change, which would mean either racing that
      // effect or reading a stale, still-folded layout.
      const nextFolded = new Set(foldedNodeIds);
      nextFolded.delete(id);
      const boxes = computeAutoLayout({
        canvas,
        viewportWidth: viewportWidthRef.current,
        viewportHeight: viewportHeightRef.current,
        measuredHeight: (nodeId) => measuredHeightsRef.current.get(nodeId),
        foldedNodeIds: nextFolded,
      });
      const nodeBox = boxes.get(id);
      if (!nodeBox) return;
      // The revealed subtree's own rightmost extent — every descendant
      // that's now actually visible has an entry in `boxes`; one still
      // hidden behind its own, separately folded subtree doesn't, and is
      // rightly left out of this.
      let maxX = nodeBox.x + nodeBox.width;
      for (const descendantId of subtreeIds(canvas, id)) {
        const box = boxes.get(descendantId);
        if (box) maxX = Math.max(maxX, box.x + box.width);
      }
      // Whether it "fits" has to be judged against where the content
      // actually sits on screen *right now*, not just whether it's
      // narrower than the viewport in the abstract — content well within
      // the viewport's own width can still be scrolled off past its
      // right edge entirely (exactly what a group tucked far out to the
      // right, itself unfolded for the first time, routinely is), and a
      // width-only check would wrongly call that "already fits".
      const viewport = flowInstance.getViewport();
      const screenLeft = nodeBox.x * viewport.zoom + viewport.x;
      const screenRight = maxX * viewport.zoom + viewport.x;
      if (screenLeft >= 0 && screenRight <= viewportWidthRef.current) return;
      flowInstance.setViewport(
        { x: INITIAL_VIEW_PADDING_X - nodeBox.x * viewport.zoom, y: viewport.y, zoom: viewport.zoom },
        { duration: 400 },
      );
    },
    [foldedNodeIds, smallNodeIds, canvas, flowInstance],
  );
  // Set only while the pre-run "configure variables" modal is open (see
  // VarsForm) — remembers which run to actually start once it's answered.
  // Independent of editMode: asking for run configuration isn't editing
  // the document, so it works the same read-only or not.
  const [varsModal, setVarsModal] = useState<{
    nodeId: string;
    blockName: string;
    withDeps: boolean;
    missing: VarStatus[];
    arguments?: boolean;
    /** Set for a `tty` block's run — `handleVarsSubmit` opens `TtyPanel`
     * (via `ttySession`) with the answers instead of calling `executeRun`. */
    tty?: boolean;
    /** Carried through to `ttySession`/`TtyPanel` once the vars gate is
     * answered — see `handleRunTty`'s own `autoclose` param. */
    autoclose?: boolean;
  } | null>(null);
  // Resolving the listing can run computed choices/defaults. While unknown,
  // keep Configure visible and busy rather than hiding it until resolution.
  const [hasConfigurableVars, setHasConfigurableVars] = useState<boolean | null>(null);
  // Toolbar undo/redo buttons' own enabled state — reflects the *whole
  // document's* history, not just this tab's own edits (see
  // `crates/server/src/undo_log.rs`'s own doc comment: one shared linear
  // stack per canvas, not per-writer). Initialized by `load()`'s own
  // best-effort `fetchUndoState` call and kept live afterward by
  // `watchChanges`'s `onUndoStateChanged` — see the `ServerEvent::
  // UndoStateChanged` doc comment for why a *push* is needed here rather
  // than just trusting whatever `handleUndo`/`handleRedo` last computed:
  // another client's own edit can change this at any time.
  const [canUndo, setCanUndo] = useState(false);
  // Bumped on every `"files-changed"` — see `FileRefreshContext`.
  const [fileRefreshTick, setFileRefreshTick] = useState(0);
  const [canRedo, setCanRedo] = useState(false);
  // The open "configure every declared variable" modal (see VarsForm,
  // `handleConfigure`) — the browser counterpart to `meshfox configure`/
  // the TUI's `c` key. Independent of `varsModal`: this isn't gating a
  // run, it can be opened any time the toolbar button is visible.
  const [runConfirmation, setRunConfirmation] = useState<string[] | null>(null);
  const runTriggerRef = useRef<HTMLElement | null>(null);
  const runConfirmationResolve = useRef<((approved: boolean | null) => void) | null>(null);
  const finishRunConfirmation = useCallback((approved: boolean | null) => {
    const resolve = runConfirmationResolve.current;
    runConfirmationResolve.current = null;
    setRunConfirmation(null);
    resolve?.(approved);
  }, []);
  useEffect(() => () => {
    runConfirmationResolve.current?.(null);
    runConfirmationResolve.current = null;
  }, []);
  const confirmRun = useCallback(async (path: string[], block: string, withDeps: boolean): Promise<boolean | null> => {
    const prepared = await prepareArguments(path, block, {}, withDeps);
    if (prepared.confirmation.length === 0) return false;
    // A newer request cancels any older waiting invocation.
    runConfirmationResolve.current?.(null);
    return new Promise((resolve) => {
      runConfirmationResolve.current = resolve;
      setRunConfirmation(prepared.confirmation);
    });
  }, []);

  const [configureVars, setConfigureVars] = useState<VarStatus[] | null>(null);
  // Whether the toolbar's "options" modal (see DocumentOptions) is open —
  // unlike `configureVars`, needs no fetch first: `canvas.options` (from
  // `GET /api/canvas`'s own `declared_options` call) is already live in
  // `canvas` state, so the button just flips this straight to `true`.
  const [documentOptionsOpen, setDocumentOptionsOpen] = useState(false);
  // Set while a `tty` block's interactive terminal panel is open — see
  // `handleRunTty`/`TtyPanel`. Only one at a time (opening another closes
  // whatever's already open, same as `NodeTextEditor`'s single-editor
  // convention) — `TtyPanel` owns its own WebSocket for its whole
  // lifetime, so this is just the address it was opened for.
  const [ttySession, setTtySession] = useState<{
    panelId: number;
    path: string[];
    blockName: string;
    withDeps: boolean;
    vars?: Record<string, string>;
    saveSecrets?: string[];
    autoclose: boolean;
    confirm?: boolean;
    /** Set only when reattaching to an already-running session from
     * `TtySessionsPanel` (`GET /api/run/tty/attach`) rather than starting
     * a fresh one — every field above is ignored in this mode, see
     * `TtyPanel`'s own `attachTo` prop. */
    attachTo?: { nodeId: string; block: string };
  } | null>(null);
  // Each opening owns a fresh terminal/socket, even for the same address.
  const ttyPanelId = useRef(0);
  // Which node's settings modal (title/type/color/target/edges) is open,
  // if any — see NodeSettings.tsx. Opened only via a node's own gear
  // button (or the text editor's, see NodeTextEditor's own header) — no
  // longer right after "add child" (TODO.canvas.md: "Позволить
  // редактировать заголовок прямо на канвасе" — that flow uses
  // `autoStartTitleEditNodeId` below instead of this modal now).
  const [settingsNodeId, setSettingsNodeId] = useState<string | null>(null);
  // Which node's title should open straight into inline canvas editing —
  // set right after `handleAddChild` creates a node (TODO.canvas.md:
  // "Позволить редактировать заголовок прямо на канвасе"), consumed by
  // that one `MeshNode` instance via `onAutoStartTitleEditConsumed`, same
  // one-shot shape as `autoOpenTextEditorNodeId` used to have (and, once
  // consumed, `MeshNode`'s own local editing state carries on independent
  // of this — see its own doc comment). Committing or cancelling that
  // inline edit no longer auto-opens the body editor afterward — that
  // behavior (TODO.canvas.md: "Редактирование после Node settings") was
  // removed once creation stopped going through NodeSettings at all.
  const [autoStartTitleEditNodeId, setAutoStartTitleEditNodeId] = useState<string | null>(null);
  // Which node's body is expanded into a floating window (see
  // NodeExpandPanel) — available read-only, unlike `settingsNodeId`. Looked
  // up from `nodes` (the live React Flow state, not `canvas.nodes`) so the
  // panel renders the exact same `MeshNodeData` — live run state, callbacks
  // and all — the node's own inline box does.
  const [expandedNodeId, setExpandedNodeId] = useState<string | null>(null);
  // Which node's delete-confirm dialog (see DeleteNodeDialog) is open, if
  // any — same "id, not the node itself" shape as `settingsNodeId`, for the
  // same reason: re-look-up from `canvas` on every render rather than risk
  // holding a stale snapshot across an unrelated canvas reload.
  const [deleteConfirmNodeId, setDeleteConfirmNodeId] = useState<string | null>(null);
  // Which node's "choose a new parent" dialog (see ReparentChoiceDialog) is
  // open, if any — only used when deleting a node's structural parent edge
  // and it has *more than one* other incoming edge to choose from; with
  // exactly one, `requestReparentEdge` promotes it directly, no dialog.
  const [reparentPromptNodeId, setReparentPromptNodeId] = useState<string | null>(null);
  // Whether the edit-mode toolbar's "Auto-layout" confirm dialog (see
  // AutoLayoutConfirmDialog) is open — destructive (clears every node's
  // stored position/size in the file), so this is the one gate before
  // `handleAutoLayout` actually runs.
  const [autoLayoutConfirmOpen, setAutoLayoutConfirmOpen] = useState(false);
  // Whether the toolbar's "reset session" confirm dialog (see
  // ResetSessionConfirmDialog) is open — see that component's own doc
  // comment for why a purely in-memory reset still gets a confirm gate.
  const [resetSessionConfirmOpen, setResetSessionConfirmOpen] = useState(false);

  // Best-effort client-side mirror of crates/core/src/deps.rs — used only
  // to preview a run's dependency chain (so "running" indicators can light
  // up on every block about to run, not just the clicked one). The server
  // remains the source of truth for actually resolving and executing the
  // chain.
  const blockGraph = useMemo(() => (canvas ? buildBlockGraph(canvas) : new Map()), [canvas]);

  // Every declared `meshfox:var`, document-wide — best-effort client-side
  // mirror of crates/core/src/vars.rs (see ./vars.ts), threaded into every
  // node's own `data` below so `MeshNode`'s `RunnableCodeBlock` can compute
  // each block's own *implicit* (variable-based) dependencies next to its
  // explicit `after: …` line.
  const varDecls = useMemo(() => (canvas ? parseVarDecls(canvas) : new Map()), [canvas]);

  // Every node id that's a structural parent of at least one other node —
  // shared by the fold-marker's `hasChildren` prop (a title-only node
  // needs one to have anything worth folding — see MeshNode.tsx's
  // `FoldToggle`) and keyboard nav's own h/Enter fold logic (feature 5),
  // so both agree on what "has a subtree" means.
  const parentIdSet = useMemo(
    () => (canvas ? nodesWithChildren(canvas) : new Set<string>()),
    [canvas],
  );

  const load = useCallback(async () => {
    try {
      const doc = await fetchCanvas();
      setCanvas(doc);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
    // Best-effort and separate from the try/catch above: a failure here
    // (or the document simply declaring no configurable variable) should
    // just hide the toolbar button, never surface as the page's own error.
    try {
      const vars = await fetchConfigureVars();
      setHasConfigurableVars(vars.length > 0);
    } catch {
      setHasConfigurableVars(false);
    }
    // Best-effort, same "never surface as the page's own error" posture
    // as `fetchConfigureVars` above — `watchChanges`'s own
    // `onUndoStateChanged` is what actually keeps this current afterward;
    // this is just so the buttons aren't wrongly disabled before that
    // WebSocket has even connected.
    try {
      const { canUndo, canRedo } = await fetchUndoState();
      setCanUndo(canUndo);
      setCanRedo(canRedo);
    } catch {
      // Leave whatever was there before.
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  // Polls `GET /api/services` so every node's badge/the service panel stay
  // current across a page reload and while nothing's actively streaming a
  // run — plain interval, not SSE/WS, same "no live transport beyond
  // /api/run's own NDJSON" posture the rest of this app already has.
  // See SPEC.md's "Service blocks".
  useEffect(() => {
    let cancelled = false;
    const poll = () => {
      fetchServices()
        .then((list) => {
          if (!cancelled) setServices(list);
        })
        .catch(() => {
          // Best-effort — a transient fetch failure just leaves the last
          // known list in place until the next tick.
        });
    };
    poll();
    const id = setInterval(poll, 3000);
    return () => {
      cancelled = true;
      clearInterval(id);
    };
  }, []);

  // Which live `tty` sessions this server process currently knows about —
  // polled the same way `services` is, just filtered down to `kind ===
  // "tty" && status === "running"` (see `crates/server/src/lib.rs`'s own
  // `get_active_runs`). Drives both the toolbar pill's own count and
  // `TtySessionsPanel`'s list.
  const [liveTtySessions, setLiveTtySessions] = useState<ActiveRunDto[]>([]);
  // Nodes the server marks as failed (`GET /api/runs`, `failed`). The badge
  // comes from here alone, so it reads the same before and after a reload,
  // and the same as in the TUI.
  const [failedRunNodes, setFailedRunNodes] = useState<ReadonlySet<string>>(() => new Set());
  const [ttySessionsPanelOpen, setTtySessionsPanelOpen] = useState(false);
  // Mirrors `ttySession` for the watch-socket callback below, which is
  // created once and must not re-subscribe whenever a terminal opens.
  const ttySessionRef = useRef<typeof ttySession>(null);
  ttySessionRef.current = ttySession;

  // `HistoryPanel`'s own data — unlike `services`/`liveTtySessions`, not
  // polled: fetched fresh whenever the panel opens and again after every
  // `handleHistoryGoto`, since that's the only thing that can move the
  // cursor while the panel is open (the panel itself is the only UI that
  // calls `/api/history/goto`).
  const [historyEntries, setHistoryEntries] = useState<HistoryEntry[]>([]);
  const [historyCursor, setHistoryCursor] = useState(0);
  const [historyPanelOpen, setHistoryPanelOpen] = useState(false);
  const refreshHistory = useCallback(() => {
    fetchHistory(HISTORY_FETCH_LIMIT)
      .then((r) => {
        setHistoryEntries(r.entries);
        setHistoryCursor(r.cursor);
      })
      .catch((e) => setError(String(e)));
  }, []);
  const handleHistoryGoto = useCallback(
    async (seq: number) => {
      try {
        const result = await historyGoto(seq);
        setCanUndo(result.canUndo);
        setCanRedo(result.canRedo);
        if (result.changed) setCanvas(result);
        refreshHistory();
      } catch (e) {
        setError(String(e));
      }
    },
    [refreshHistory],
  );

  // Filled in below, once `patchLiveBlock` exists: sets each `tty` block's
  // node badge from what the server reports for it.
  const applyTtyRunsRef = useRef<(runs: ActiveRunDto[]) => void>(() => {});
  // Likewise for plain blocks run elsewhere — see `syncPlainRuns`.
  const syncPlainRunsRef = useRef<(runs: ActiveRunDto[]) => void>(() => {});
  const refreshLiveTtySessions = useCallback(() => {
    return fetchActiveRuns()
      .then((runs) => {
        setLiveTtySessions(runs.filter((r) => r.kind === "tty" && r.status === "running"));
        const failed = new Set(runs.filter((r) => r.failed).map((r) => r.nodeId));
        // Kept as is when nothing changed: this runs every few seconds.
        setFailedRunNodes((prev) =>
          prev.size === failed.size && [...failed].every((id) => prev.has(id)) ? prev : failed,
        );
        applyTtyRunsRef.current(runs);
        syncPlainRunsRef.current(runs);
      })
      .catch(() => {
        // Best-effort — a transient fetch failure just leaves the last
        // known list in place until the next tick.
      });
  }, []);
  useEffect(() => {
    let cancelled = false;
    const poll = () => {
      if (!cancelled) refreshLiveTtySessions();
    };
    poll();
    const id = setInterval(poll, 3000);
    return () => {
      cancelled = true;
      clearInterval(id);
    };
  }, [refreshLiveTtySessions]);

  // The "console" — a rolling transcript of the most recent run's output,
  // aggregated across every block it touches, independent of which node
  // happens to be visible/selected. The TUI equivalent (`crates/app/src/tui`'s
  // Output pane) keeps the same shape and the same collapse/auto-expand
  // policy — see that pane's own doc comments for the parity this mirrors.
  // Not persisted anywhere (a plain `useState`, gone on reload) — same "just
  // a live monitor" scope `LiveBlockState` itself already has.
  const [consoleLines, setConsoleLines] = useState<ConsoleLine[]>([]);
  const [consoleCollapsed, setConsoleCollapsed] = useState(true);
  const [consolePinned, setConsolePinned] = useState(false);
  // A ref, not state — updated far too often (every streamed line) to
  // re-render on, only ever read from the auto-collapse effect below.
  const consoleLastActivityRef = useRef<number>(0);
  const appendConsoleLine = useCallback(
    (
      nodeId: string,
      block: string,
      event: { stream: "stdout" | "stderr"; text: string; child?: { canvas: string; port: number; event: unknown } },
    ) => {
      consoleLastActivityRef.current = Date.now();
      const text = colorMeshfoxLine(event.text, event.child);
      setConsoleLines((lines) => {
        const next = [...lines, { nodeId, block, stream: event.stream, text }];
        return next.length > CONSOLE_MAX_LINES ? next.slice(next.length - CONSOLE_MAX_LINES) : next;
      });
    },
    [],
  );
  // Any active block, including terminals — used to preserve concurrent
  // runs' transcripts when another run starts.
  const anyBlockRunning = nodes.some((n) =>
    Object.values(n.data.liveBlocks).some((b) => b.status === "running" || b.status === "queued"),
  );
  const anyBlockRunningRef = useRef(anyBlockRunning);
  useEffect(() => {
    anyBlockRunningRef.current = anyBlockRunning;
  }, [anyBlockRunning]);
  // Terminal output has its own panel. A live TTY must not hold an
  // automatically opened transcript console open after its chain finishes.
  const ttyBlockKeys = useMemo(() => {
    const keys = new Set<string>();
    for (const node of canvas?.nodes ?? []) {
      if (node.plainMarkdownInclude) continue;
      for (const segment of parseBody(node.text, node.id)) {
        if (segment.type === "code" && segment.tty) keys.add(`${node.id}::${segment.name}`);
      }
    }
    return keys;
  }, [canvas]);
  const anyConsoleBlockRunning = nodes.some(n =>
    Object.entries(n.data.liveBlocks).some(([block, state]) =>
      (state.status === "running" || state.status === "queued") && !ttyBlockKeys.has(`${n.id}::${block}`)),
  );
  // Opening is *not* driven from here — only a run whose own chain has 2+
  // blocks should auto-expand the console (see `executeRun`'s own
  // `previewChain.length >= 2` check, mirroring the TUI's
  // `resolved_chain_len` gate); a lone block's output isn't worth losing
  // canvas space over. This effect only ever *closes* it again, once
  // everything has been idle for a while, unless the user opened it manually.
  useEffect(() => {
    if (anyConsoleBlockRunning || consoleCollapsed || consolePinned) return;
    // Give the completed transcript a full grace period, even if the process
    // spent its final seconds working silently.
    consoleLastActivityRef.current = Date.now();
    // Only polling while something *could* still need to re-collapse —
    // same "true no-op once there's nothing left to check" reasoning the
    // TUI's own guarded tick has.
    const id = setInterval(() => {
      if (Date.now() - consoleLastActivityRef.current >= CONSOLE_COLLAPSE_GRACE_MS) {
        setConsoleCollapsed(true);
      }
    }, 500);
    return () => clearInterval(id);
  }, [anyConsoleBlockRunning, consoleCollapsed, consolePinned]);

  // Folds the polled `services` list into every node's own `data.services`
  // (matched by `nodeId`) — the service-equivalent of `liveBlocks`' own
  // incremental-patch effects below, just reacting to a whole fresh list
  // landing every poll tick instead of one NDJSON event at a time.
  useEffect(() => {
    setNodes((nds) =>
      nds.map((n) => {
        const mine = services.filter((s) => s.nodeId === n.id);
        const prev = n.data.services ?? [];
        if (prev.length === 0 && mine.length === 0) return n;
        if (JSON.stringify(prev) === JSON.stringify(mine)) return n;
        return { ...n, data: { ...n.data, services: mine } };
      }),
    );
  }, [services, setNodes]);

  // True once `/api/watch`'s connection has ended for any reason — which,
  // for a purely local server with no other reason to drop a live
  // connection, means the server process itself has stopped (see
  // ./api.ts's watchChanges). Nothing here can be trusted to still work
  // once this is set, so the whole app is replaced with a plain message
  // instead (see the render below) rather than risk more failed requests.
  const [serverGone, setServerGone] = useState(false);

  // Mirrors `sourceMode` for the watch effect below, which shouldn't itself
  // re-subscribe every time Source mode toggles — only read at the moment
  // a `"changed"` event actually arrives.
  const sourceModeRef = useRef(sourceMode);
  useEffect(() => {
    sourceModeRef.current = sourceMode;
  }, [sourceMode]);

  // An external change (edited on disk, outside this tab) that arrived
  // while Source mode was open — CanvasSourceEditor keeps its own separate
  // copy of the raw text (fetched once on mount), so reloading `canvas`
  // here wouldn't even reach it; instead this just remembers to reload once
  // the user actually leaves Source mode.
  const pendingExternalChange = useRef(false);

  useEffect(() => {
    if (!sourceMode && pendingExternalChange.current) {
      pendingExternalChange.current = false;
      load();
    }
  }, [sourceMode, load]);

  // Best-effort: most browsers refuse to let a script close a tab it didn't
  // itself open via `window.open` (this one was opened by the OS's default-
  // browser handler, via the CLI's `open::that`), so this silently no-ops
  // there — the message below is what actually tells the user either way.
  useEffect(() => {
    if (serverGone) window.close();
  }, [serverGone]);

  // Leaving Edit mode (the "done" button) always leaves Source mode too —
  // there's no read-only source view, so the two can't be out of sync.
  useEffect(() => {
    if (!editMode) setSourceMode(false);
  }, [editMode]);

  useEffect(() => {
    if (!sourceMode) {
      setSourceDirty(false);
      // Whichever file a `plainMarkdownInclude` redirect (see
      // `handleOpenSourceMode`) pointed CanvasSourceEditor at shouldn't
      // linger for next time — covers every way out of Source mode
      // (the editor's own Cancel/Save, and the toolbar's own toggle,
      // which don't each need their own copy of this reset).
      setSourceInitialInclude(undefined);
    }
  }, [sourceMode]);

  // CanvasSourceEditor's Save succeeded — the file changed from underneath
  // every other bit of state here (positions, node ids, everything), so
  // reload from scratch same as any other server-driven canvas change.
  const handleSourceSaved = useCallback(async () => {
    setSourceMode(false);
    await load();
  }, [load]);

  // Patches one block's live state on its owning node, merging into
  // whatever was there (so an `output` event's text-append doesn't clobber
  // a status set by an earlier event, and vice versa).
  const patchLiveBlock = useCallback(
    (targetNodeId: string, blockName: string, patch: Partial<LiveBlockState>) => {
      setNodes((nds) =>
        nds.map((n) => {
          if (n.id !== targetNodeId) return n;
          const prev: LiveBlockState = n.data.liveBlocks[blockName] ?? { status: "queued", text: "" };
          return {
            ...n,
            data: {
              ...n.data,
              liveBlocks: { ...n.data.liveBlocks, [blockName]: { ...prev, ...patch } },
            },
          };
        }),
      );
    },
    [setNodes],
  );

  // A `tty` block has no output to replay (it's a live terminal — a running
  // one is reattached from `TtySessionsPanel`), but the server's record of
  // it still sets the node's status: running (spinner), or its latest
  // finished run's outcome (failed badge). Runs on load, on every
  // `"runs-changed"`, and on the periodic tick — so a terminal session
  // started or ended from another tab or the TUI shows up without a reload.
  const applyTtyRuns = useCallback(
    (runs: ActiveRunDto[]) => {
      const tty = runs.filter((r) => r.kind === "tty");
      if (tty.length === 0) return;
      setNodes((nds) => {
        let changed = false;
        const next = nds.map((n) => {
          let liveBlocks = n.data.liveBlocks;
          for (const run of tty) {
            if (run.nodeId !== n.id) continue;
            const status: LiveBlockState["status"] =
              run.status === "running" ? "running" : run.status === "killed" ? "killed" : "done";
            const prev = liveBlocks[run.block];
            // Already showing exactly this (this tab's own terminal events
            // got there first, or an earlier tick did): leave it alone, so
            // the periodic refresh doesn't churn every node every 3s.
            if (prev && prev.status === status && prev.exitCode === run.exitCode) continue;
            liveBlocks = {
              ...liveBlocks,
              [run.block]: {
                ...(prev ?? { status, text: "" }),
                status,
                text: "",
                exitCode: run.exitCode,
                startedAt: status === "running" ? Date.now() - run.uptimeMs : undefined,
                durationMs: status === "done" ? run.uptimeMs : undefined,
              },
            };
          }
          if (liveBlocks === n.data.liveBlocks) return n;
          changed = true;
          return { ...n, data: { ...n.data, liveBlocks } };
        });
        return changed ? next : nds;
      });
    },
    [setNodes],
  );
  applyTtyRunsRef.current = applyTtyRuns;

  // One `subscribeRun` watch per address can end up started twice for the
  // exact same triggered run: `handleSubmitForm` starts one straight from
  // `submitForm`'s own response, and this same tab's own `/api/watch`
  // connection *also* receives the server's `"run-started"` broadcast for
  // that very same run (see `ServerEvent::RunStarted`'s own doc comment —
  // it fires for every plain-block run, not just one some *other* tab
  // triggered) and would start a second, fully independent one. Two
  // readers both replaying the same buffered backlog from `sinceSeq: 0`
  // and both appending to the same `liveBlocks[blockName].text` race and
  // double up — confirmed directly: a resubmitted form's table briefly
  // showed the *previous* submission's rows concatenated above the new
  // ones (see `web/e2e/form-autorun-output.spec.ts`, written specifically
  // to catch this). Keyed by address, bumped at the start of every
  // `watchAutorunBlock` call and captured locally — an event handler
  // whose own generation has since been superseded (a newer call for the
  // same address started after it) is a stale reader and silently drops
  // every further event, leaving only the latest call's own reader
  // actually mutating `liveBlocks`.
  const autorunWatchGeneration = useRef<Map<string, number>>(new Map());

  // Addresses (`"<nodeId>::<block>"`) whose run this tab itself started via
  // `executeRun` and is still streaming — `/api/watch`'s `"run-started"`
  // for one of these must not spawn a second reader (see `executeRun`).
  const selfInitiatedRuns = useRef<Set<string>>(new Set());

  // How many `executeRun` streams this tab has open right now. The server
  // pulls in steps the client's own chain preview never lists (a producer
  // of an `inputs=` file), so `selfInitiatedRuns` can't name every step of
  // a chain this tab is streaming; while any stream is open, a still-running
  // run reported by `"runs-changed"` is part of it, not someone else's.
  const openOwnStreams = useRef(0);

  // Addresses an `executeRun` stream of this tab has shown a step of, mapped
  // to when that stream ended (`Infinity` while it is open). `"runs-changed"`
  // fires as a run finishes, but the `/api/runs` it triggers can still list
  // that run as running and be handled after the stream closed — adopting it
  // then would replay lines the stream already showed. Entries expire.
  const ownStreamedSteps = useRef<Map<string, number>>(new Map());

  // Run ids of the runs this tab started itself (from each stream's own
  // `"started"` event). `selfInitiatedRuns` only covers a run while its
  // stream is open, but the `"run-started"` broadcast travels on a different
  // socket and can arrive after the stream is already over.
  const ownRunIds = useRef<Set<string>>(new Set());

  // Claims `key` (an address, `"<nodeId>::<block>"`) as of *this* call —
  // bumps its generation and returns a checker any later event handler for
  // this same call should gate every state mutation on. Shared by
  // `watchAutorunBlock` and the "reconcile active runs on page load"
  // effect below: both independently decide, for the very same possible
  // address, "subscribe and fold the backlog into `liveBlocks`" — without
  // a shared generation counter between the two, whichever one lost the
  // race would keep mutating state after the other one (correctly) took
  // over, the same double-write this was written to fix for
  // `watchAutorunBlock` alone.
  const beginAddressWatch = useCallback((key: string) => {
    const generation = (autorunWatchGeneration.current.get(key) ?? 0) + 1;
    autorunWatchGeneration.current.set(key, generation);
    return () => autorunWatchGeneration.current.get(key) === generation;
  }, []);

  // `adoptPlainRun`, for `settleUnfinishedWatch` to re-watch a run that is
  // (declared later; filled in right after its definition).
  const adoptPlainRunRef = useRef<(run: ActiveRunDto, retried?: boolean) => void>(() => {});

  // A watch's stream can end without a `"done"` — the socket closed empty or
  // broke part-way, or this watch's own reader was the one left holding the
  // address after another one took the events. The block was already shown as
  // "running" optimistically, so without this it stays running forever. Asks
  // the server what actually happened to the address's run and shows that:
  // found → adopt it afresh (`retried` stops a stream that keeps ending empty
  // from looping; the second time only a finished outcome is shown),
  // unknown → `ifUnknown`.
  const settleUnfinishedWatch = useCallback(
    (nodeId: string, blockName: string, retried: boolean, ifUnknown: () => void) => {
      fetchActiveRuns()
        .then((runs) => {
          const run = runs.find((r) => r.kind === "plain" && r.nodeId === nodeId && r.block === blockName);
          if (!run) return ifUnknown();
          // Re-adopting replays the output too (a finished run is served from
          // the ledger); only if that already failed once is the outcome
          // shown without it.
          if (!retried) return adoptPlainRunRef.current(run, true);
          if (run.status === "running") return;
          patchLiveBlock(nodeId, blockName, {
            status: run.status === "killed" ? "killed" : "done",
            exitCode: run.exitCode,
            runId: undefined,
            startedAt: undefined,
            durationMs: run.uptimeMs,
          });
        })
        .catch(() => {
          // Best-effort, like the watches themselves.
        });
    },
    [patchLiveBlock],
  );

  // Watches one address's own most recent plain-block run via
  // `subscribeRun` and folds it into `liveBlocks` the same way a self-
  // initiated run already does (`patchLiveBlock`/the `"output"` handling
  // in `executeRun` below) — used both right after this tab's own form
  // Send (`handleSubmitForm`, from the response's own `autorunTriggered`
  // list) and for a *different* tab's `autorun` run, discovered passively
  // via `/api/watch`'s `"run-started"` event (see the `watchChanges` call
  // below, and `ServerEvent::RunStarted`'s own doc comment server-side).
  // `subscribeRun` itself is a harmless no-op (resolves with no events at
  // all) if this address never actually ran, or its run already finished
  // and was superseded before this connects — so calling it speculatively
  // is always safe. Deliberately simpler than `executeRun`'s own
  // `RunEvent` handling: `subscribeRun`'s vocabulary has no per-step
  // `started`/`step-start` (just `line`/`done` for the one address being
  // watched), so there's no `runId` to attach — the Kill button stays
  // disabled for a run discovered this way, same open gap `LiveBlockState.
  // runId`'s own doc comment flags.
  const watchAutorunBlock = useCallback(
    (targetNodeId: string, blockName: string) => {
      const isCurrent = beginAddressWatch(`${targetNodeId}::${blockName}`);

      // What the block showed before this watch claimed it — put back if
      // the subscription turns out to have nothing to watch (see below).
      const before = nodesRef.current.find((n) => n.id === targetNodeId)?.data.liveBlocks[blockName];
      let heardAnything = false;
      let sawDone = false;
      patchLiveBlock(targetNodeId, blockName, {
        status: "running",
        text: "",
        stdoutText: undefined,
        stderrText: undefined,
        exitCode: undefined,
        runId: undefined,
        startedAt: Date.now(),
        durationMs: undefined,
      });
      subscribeRun(targetNodeId, blockName, 0, (event) => {
        if (!isCurrent()) return;
        heardAnything = true;
        if (event.type === "line") {
          appendConsoleLine(targetNodeId, blockName, event);
          setNodes((nds) =>
            nds.map((n) => {
              if (n.id !== targetNodeId) return n;
              const prev: LiveBlockState = n.data.liveBlocks[blockName] ?? { status: "running", text: "" };
              return {
                ...n,
                data: {
                  ...n.data,
                  liveBlocks: { ...n.data.liveBlocks, [blockName]: appendOutputLine(prev, event) },
                },
              };
            }),
          );
        } else {
          sawDone = true;
          patchLiveBlock(targetNodeId, blockName, {
            status: event.outcome === "killed" ? "killed" : "done",
            exitCode: event.exitCode,
          });
        }
      }).then(() => {
        // A stream that ended without a single event had no run to watch:
        // `"run-started"` names a chain's *target*, but a chain that stops
        // at a failed dependency never starts it, and one this tab ran
        // itself can already be over by the time the broadcast arrives.
        // Leaving the optimistic "running" above in place would show that
        // block as running forever.
        if (!isCurrent() || sawDone) return;
        settleUnfinishedWatch(targetNodeId, blockName, false, () => {
          if (!isCurrent() || heardAnything) return;
          setNodes((nds) => restoreLiveBlock(nds, targetNodeId, blockName, before));
        });
      }).catch(() => {
        // The stream broke part-way: ask the server how the run really ended
        // rather than leaving the optimistic "running" up. If even that
        // fails, the block's next real run re-syncs everything — the same
        // best-effort posture the rest of this app's background refreshes
        // already have.
        if (isCurrent() && !sawDone) settleUnfinishedWatch(targetNodeId, blockName, false, () => {});
      });
    },
    [beginAddressWatch, patchLiveBlock, setNodes, appendConsoleLine],
  );

  // Watch deltas trigger a versioned reload, sharing the ordering gate with
  // mutation responses. Derived React Flow state still updates from canvas.
  const handleNodeOp = useCallback(
    (_op: NodeOpEvent) => {
      if (sourceModeRef.current) {
        pendingExternalChange.current = true;
        return;
      }
      // Watch operations are invalidations. A versioned complete snapshot
      // avoids applying a delayed delta over a newer HTTP response.
      void load();
    },
    [load],
  );

  // The watch subscription below outlives any one render, so it reads the
  // current canvas through a ref rather than closing over a stale one.
  const canvasRef = useRef<CanvasDoc | null>(null);
  canvasRef.current = canvas;
  useEffect(() => {
    const stop = watchChanges(
      () => {
        if (sourceModeRef.current) {
          pendingExternalChange.current = true;
          return;
        }
        load();
      },
      () => setServerGone(true),
      (nodeId, block, runId) => {
        if (selfInitiatedRuns.current.has(`${nodeId}::${block}`)) return;
        // This tab's own run, announced after its stream already ended —
        // watching it now would claim the block for a run that is over.
        if (runId !== undefined && ownRunIds.current.has(runId)) return;
        watchAutorunBlock(nodeId, block);
      },
      handleNodeOp,
      (nextCanUndo, nextCanRedo) => {
        setCanUndo(nextCanUndo);
        setCanRedo(nextCanRedo);
      },
      () => {
        refreshLiveTtySessions();
      },
      // A code preview's target changed on disk — see `FileRefreshContext`.
      () => setFileRefreshTick((t) => t + 1),
      // A terminal session started somewhere — most often an `autorun`
      // `tty` block after a form's Send, which no client asked for. Show
      // it unless a terminal is already open (only one at a time; a
      // session this tab started itself has its panel open already, and
      // any other stays one click away in `TtySessionsPanel`).
      (nodeId, block) => {
        if (ttySessionRef.current !== null || selfInitiatedRuns.current.has(`${nodeId}::${block}`)) return;
        setTtySession({
          panelId: ++ttyPanelId.current,
          path: [],
          blockName: block,
          withDeps: false,
          autoclose: isBlockAutoclose(canvasRef.current, { nodeId, blockName: block }),
          attachTo: { nodeId, block },
        });
      },
    );
    return stop;
  }, [load, watchAutorunBlock, handleNodeOp, refreshLiveTtySessions]);

  // A `form`-lang fence's own Send button (see SPEC.md's "Form fences") —
  // commits `values` server-side and immediately starts watching every
  // `autorun` block the submission triggered (`watchAutorunBlock`), rather
  // than waiting on the `"run-started"` `/api/watch` event that exists
  // for *other* tabs — this one already knows the addresses directly from
  // `submitForm`'s own response.
  const handleSubmitForm = useCallback(
    async (nodeId: string, blockName: string, values: Record<string, string>) => {
      try {
        const result = await submitForm(nodeId, blockName, values);
        for (const addr of result.autorunTriggered) {
          // A `tty` target has no output to watch — its terminal arrives
          // as a `"tty-started"` event, see `watchChanges` above.
          if (addr.tty) continue;
          watchAutorunBlock(addr.nodeId, addr.block);
        }
      } catch (e) {
        setError(String(e));
      }
    },
    [watchAutorunBlock],
  );

  // Actually starts a run — split out from `handleRun` (below) so the
  // vars-modal's "run" button can call straight back into this once
  // answered, without re-checking `fetchVars` a second time.
  const executeRun = useCallback(
    async (
      nodeId: string,
      blockName: string,
      withDeps: boolean,
      vars?: Record<string, string>,
      saveSecrets?: string[],
      /** Set only when retrying a request that just hit a lock conflict
       * (`ServiceLockConflictDialog`'s "kill and start") — the one
       * specific address to force-take, routing this call through
       * `forceRun` instead of `runBlockStream`. */
      force?: { nodeId: string; block: string },
    ) => {
      if (!canvas) return;
      const path = pathTo(canvas, nodeId);
      let confirm: boolean | null;
      try {
        confirm = await confirmRun(path, blockName, withDeps);
        if (confirm === null) return;
      } catch (error) { setError(String(error)); return; }
      // Start a new transcript without erasing another concurrently running chain.
      if (!anyBlockRunningRef.current) setConsoleLines([]);

      // Best-effort preview of the full chain this run will trigger
      // server-side, purely so every block about to run (not just the one
      // clicked) shows a "queued" state right away instead of waiting on
      // the network round-trip — falls back to just the clicked block if
      // the graph can't be resolved locally (e.g. it references something
      // that genuinely doesn't exist; the server reports that
      // authoritatively via an `"error"` event once the request lands).
      // Skipped entirely for a no-deps run: only the clicked block itself
      // is about to run, so there's nothing else to preview.
      let previewChain: BlockAddr[];
      if (!withDeps) {
        previewChain = [{ nodeId, blockName }];
      } else {
        try {
          previewChain = resolveChain(blockGraph, { nodeId, blockName });
        } catch {
          previewChain = [{ nodeId, blockName }];
        }
      }
      const activityKey = beginActivity({ nodeId, block: blockName },
        previewChain.map(addr => `${addr.nodeId}::${addr.blockName}`));
      // Auto-open the console only for a real chain — a single block's own
      // output isn't worth losing canvas space over (see the TUI's own
      // `resolved_chain_len` gate for the same rule there).
      if (previewChain.length >= 2) {
        consoleLastActivityRef.current = Date.now();
        setConsoleCollapsed(false);
      }
      const queuedByNode = new Map<string, string[]>();
      for (const addr of previewChain) {
        queuedByNode.set(addr.nodeId, [...(queuedByNode.get(addr.nodeId) ?? []), addr.blockName]);
      }
      setNodes((nds) =>
        nds.map((n) => {
          const names = queuedByNode.get(n.id);
          if (!names) return n;
          const liveBlocks = { ...n.data.liveBlocks };
          for (const name of names) {
            // Only the block whose button was actually clicked (not the
            // rest of its chain, pulled in automatically) records which
            // button that was — see LiveBlockState.viaChain in MeshNode.tsx.
            const viaChain = withDeps && n.id === nodeId && name === blockName;
            // `connecting` until the run's WebSocket is actually open (see
            // `markConnected` below) — before that the request hasn't
            // reached the worker at all, which "queued…" would misreport.
            liveBlocks[name] = { status: "queued", text: "", viaChain, connecting: true };
          }
          return { ...n, data: { ...n.data, liveBlocks } };
        }),
      );

      // The run's WebSocket is open: the request reached the worker, so what
      // is still `"queued"` now really is waiting on the server. Not tied to
      // any block's current status — a block already moved on by a
      // `step-start` just has the flag dropped too.
      const markConnected = () => {
        setNodes((nds) =>
          nds.map((n) => {
            const names = queuedByNode.get(n.id);
            if (!names || !names.some((name) => n.data.liveBlocks[name]?.connecting)) return n;
            const liveBlocks = { ...n.data.liveBlocks };
            for (const name of names) {
              if (liveBlocks[name]?.connecting) liveBlocks[name] = { ...liveBlocks[name], connecting: false };
            }
            return { ...n, data: { ...n.data, liveBlocks } };
          }),
        );
      };

      // Attached to whichever block is the currently-executing step, so
      // its Kill button knows what to cancel — the same `runId` covers the
      // whole chain (the server only ever runs one step of it at a time).
      let runId: string | undefined;
      let activeStep: { nodeId: string; block: string } | undefined;

      // The server stops running a chain the moment one step fails (a
      // non-zero exit) or the run is killed (see crates/server/src/lib.rs's
      // `run_block` loop: `if exit_code != 0 { break; }`) — no further
      // `step-start`/`step-skipped` event ever arrives for whatever was
      // still `queuedByNode`'s `"queued"` at that point, which used to leave
      // those blocks stuck reading "queued…" forever (nothing left to move
      // them out of it). Called once the stream ends, success or not
      // (including the network-failure `catch` below), to flip any of them
      // still `"queued"` to `"blocked"` — skipped, not run, because
      // something earlier in its own chain didn't finish cleanly.
      const blockStuckQueued = () => {
        setNodes((nds) =>
          nds.map((n) => {
            const names = queuedByNode.get(n.id);
            if (!names) return n;
            let changed = false;
            const liveBlocks = { ...n.data.liveBlocks };
            for (const name of names) {
              if (liveBlocks[name]?.status === "queued") {
                liveBlocks[name] = { ...liveBlocks[name], status: "blocked" };
                changed = true;
              }
            }
            return changed ? { ...n, data: { ...n.data, liveBlocks } } : n;
          }),
        );
      };

      // The server broadcasts `"run-started"` for *every* plain-block run,
      // this tab's own included — without this, the `/api/watch` handler
      // would start a second `watchAutorunBlock` reader on the very run
      // this stream is already folding into `liveBlocks`, and both would
      // append the same lines (doubled output).
      //
      // The chain's dependencies count too: `"runs-changed"` reports a
      // running dependency as an ordinary plain run, and `syncPlainRuns`
      // would adopt it (replaying the backlog from 0) while this stream
      // is also appending its lines — the same output twice.
      const selfRunKeys = [
        `${nodeId}::${blockName}`,
        ...previewChain.map((addr) => `${addr.nodeId}::${addr.blockName}`),
      ];
      for (const key of selfRunKeys) {
        selfInitiatedRuns.current.add(key);
        // A delayed background replay must not replace this new run.
        beginAddressWatch(key);
      }
      openOwnStreams.current += 1;
      const streamedKeys = new Set<string>();
      try {
        // Running is always allowed; only Edit mode persists a cache'd
        // block's output to the file. When `withDeps`, the server
        // automatically expands this into the block's full `deps=` chain
        // (see SPEC.md); otherwise only `blockName` itself runs. Streams
        // one event per line as it happens (see ./api.ts). Routes through
        // `forceRun` instead when retrying after a lock conflict (see
        // this function's own `force` param).
        const stream = force
          ? (onEvent: (event: RunEvent) => void) =>
              forceRun(path, blockName, editMode, withDeps, onEvent, force, vars, saveSecrets, confirm, markConnected)
          : (onEvent: (event: RunEvent) => void) =>
              runBlockStream(path, blockName, editMode, withDeps, onEvent, vars, saveSecrets, confirm, markConnected);
        await stream((event: RunEvent) => {
          recordActivity(activityKey, event);
          switch (event.type) {
            case "started":
              runId = event.runId;
              ownRunIds.current.add(event.runId);
              break;
            case "tty-start":
              setTtySession({ panelId: ++ttyPanelId.current, path: [], blockName: event.block, withDeps: false,
                autoclose: isBlockAutoclose(canvas, { nodeId: event.nodeId, blockName: event.block }),
                attachTo: { nodeId: event.nodeId, block: event.block } });
              break;
            case "step-start":
              activeStep = { nodeId: event.nodeId, block: event.block };
              streamedKeys.add(`${event.nodeId}::${event.block}`);
              ownStreamedSteps.current.set(`${event.nodeId}::${event.block}`, Infinity);
              patchLiveBlock(event.nodeId, event.block, {
                status: "running",
                text: "",
                stdoutText: undefined,
                stderrText: undefined,
                exitCode: undefined,
                runId,
                startedAt: Date.now(),
                durationMs: undefined,
              });
              break;
            case "step-skipped":
              appendConsoleLine(event.nodeId, event.block, { stream: "stdout", text: "skipped, already fresh this session" });
              // `event.output` is `SessionRun::output` (merged stdout+stderr
              // only — the session-skip cache doesn't keep them split, see
              // `crates/server/src/lib.rs`'s own `SessionRun`), and
              // `MeshNode.tsx`'s `SkippedRunOutput` always renders `text`
              // as plain text regardless, never Markdown — so there's
              // nothing for `stdoutText`/`stderrText` to do here even for
              // an `output="markdown"` block. Explicitly cleared anyway
              // (not left whatever an earlier run on this same block
              // happened to leave behind) so a *previous* run's split text
              // can't leak
              // into this skipped display.
              patchLiveBlock(event.nodeId, event.block, {
                status: "skipped",
                text: event.output,
                stdoutText: undefined,
                stderrText: undefined,
                exitCode: undefined,
                runId: undefined,
                startedAt: undefined,
                durationMs: event.durationMs,
              });
              break;
            case "output":
              appendConsoleLine(event.nodeId, event.block, event);
              setNodes((nds) =>
                nds.map((n) => {
                  if (n.id !== event.nodeId) return n;
                  const prev = n.data.liveBlocks[event.block] ?? { status: "running", text: "" };
                  return {
                    ...n,
                    data: {
                      ...n.data,
                      liveBlocks: { ...n.data.liveBlocks, [event.block]: appendOutputLine(prev, event) },
                    },
                  };
                }),
              );
              break;
            case "step-end":
              activeStep = undefined;
              patchLiveBlock(event.nodeId, event.block, {
                status: "done",
                exitCode: event.exitCode,
                runId: undefined,
                durationMs: event.durationMs,
              });
              break;
            case "killed":
              activeStep = undefined;
              patchLiveBlock(event.nodeId, event.block, { status: "killed", runId: undefined });
              break;
            case "error":
              // Preparation can fail after step-start without a step-end
              // (for example while resolving artifact inputs). The error
              // terminates that step even though no process exit code exists.
              if (activeStep) {
                const failedStep = activeStep;
                setNodes((nds) => nds.map((n) => {
                  if (n.id !== failedStep.nodeId) return n;
                  const prev = n.data.liveBlocks[failedStep.block] ?? { status: "running" as const, text: "" };
                  const next = appendOutputLine(prev, { stream: "stderr", text: event.message });
                  return { ...n, data: { ...n.data, liveBlocks: { ...n.data.liveBlocks, [failedStep.block]: next } } };
                }));
                patchLiveBlock(activeStep.nodeId, activeStep.block, {
                  status: "done",
                  exitCode: undefined,
                  runId: undefined,
                });
                activeStep = undefined;
              }
              setError(event.message);
              break;
            case "done":
              break;
            case "service-started":
              activeStep = undefined;
              // Fixes this block's own live status as a static "started"
              // (see `LiveBlockState.status`/`LiveRunOutput`) instead of
              // leaving it stuck on "running" forever — a service step
              // never gets a `step-end` to clear that, since "done" for it
              // means "spawned", not "exited". This also clears
              // `RunningSpinner`'s own `nodeRunning` check for this node,
              // since the service panel/badge is the right place to watch
              // it from here on, not a spinner that never resolves.
              patchLiveBlock(event.nodeId, event.block, {
                status: "started",
                runId: undefined,
                exitCode: undefined,
                durationMs: undefined,
              });
              // The registry (and the badge/panel) is polled independently
              // (see the `services` effect above) — nudge it right away
              // rather than waiting up to the next tick for this run's own
              // service to show up as running.
              fetchServices().then(setServices).catch(() => {});
              break;
            case "lock-conflict":
              setServiceConflict({
                conflictNodeId: event.nodeId,
                conflictBlock: event.block,
                ownerPid: event.ownerPid,
                ownerDesc: event.ownerDesc,
                requestNodeId: nodeId,
                requestBlock: blockName,
                withDeps,
                vars,
                saveSecrets,
              });
              break;
          }
        });
        blockStuckQueued();
        // Pick up freshly persisted cached output without resetting live runs.
        if (editMode && previewChain.some((addr) => isBlockCached(canvas, addr))) {
          await load();
        }
      } catch (e) {
        blockStuckQueued();
        setError(String(e));
      } finally {
        closeActivity(activityKey);
        if (activeStep) patchLiveBlock(activeStep.nodeId, activeStep.block, {
          status: "done", runId: undefined, startedAt: undefined,
        });
        for (const key of selfRunKeys) selfInitiatedRuns.current.delete(key);
        openOwnStreams.current -= 1;
        const endedAt = Date.now();
        for (const key of streamedKeys) ownStreamedSteps.current.set(key, endedAt);
      }
    },
    [canvas, editMode, load, blockGraph, setNodes, patchLiveBlock, appendConsoleLine, beginActivity, recordActivity, closeActivity, beginAddressWatch],
  );

  // Adopts one plain-block run the server reports (`GET /api/runs`) into this
  // tab's `liveBlocks` — status now, output replayed by `subscribeRun` (a
  // running one then keeps streaming). Used by the on-load reconcile below
  // and by `syncPlainRuns`.
  const adoptPlainRun = useCallback(
    (run: ActiveRunDto, retried = false) => {
      // Claims this address the same way `watchAutorunBlock` does
      // (same shared generation counter, `beginAddressWatch`) — this
      // effect and that one independently decide, for the very same
      // address, "subscribe and fold the backlog into `liveBlocks`";
      // without sharing one counter between them, whichever call
      // loses the race would keep mutating state after the other
      // (correctly) took over — confirmed directly: a fresh page
      // load racing an in-flight `autorun` trigger for the same
      // block could show a stale, already-superseded run's own
      // leftover output instead of (or mixed with) the real current
      // one.
      const isCurrent = beginAddressWatch(`${run.nodeId}::${run.block}`);
      const replay: LiveBlockState = {
        status: run.status === "killed" ? "killed" : run.status === "exited" ? "done" : "running",
        text: "",
        stdoutText: undefined,
        stderrText: undefined,
        exitCode: run.exitCode,
        runId: undefined,
        // Backdated so `LiveElapsed` (`Date.now() - startedAt`) shows
        // the real elapsed time immediately instead of restarting its
        // own clock from the moment this tab happened to notice.
        startedAt: run.status === "running" ? Date.now() - run.uptimeMs : run.startedAt ? Date.parse(run.startedAt) : undefined,
        historyId: run.historyId,
        durationMs: run.status === "exited" ? run.uptimeMs : undefined,
      };
      const finished = run.status !== "running";
      // Reconciliation can discover the history id after this tab already
      // displayed the result. Keep that result until its complete replay is
      // ready; clearing it first makes text and Markdown images disappear.
      if (finished) {
        void fetchRunResult(run.nodeId, run.block, run.historyId).then((result) => {
          if (!isCurrent()) return;
          patchLiveBlock(run.nodeId, run.block, {
            ...replay,
            status: result.outcome === "killed" ? "killed" : "done",
            text: result.text, stdoutText: result.stdout, stderrText: result.stderr,
            exitCode: result.exitCode ?? undefined, historyId: result.runId,
            durationMs: result.durationMs,
          });
        }).catch(() => {});
        return;
      }
      patchLiveBlock(run.nodeId, run.block, replay);
      let sawDone = false;
      subscribeRun(run.nodeId, run.block, 0, (event) => {
        if (!isCurrent()) return;
        switch (event.type) {
          case "line":
            // The console is a transcript of what this tab saw happen. A
            // run that already finished when it was adopted is only being
            // replayed into the block's own output — often it is this
            // tab's own run, whose lines the stream already logged.
            if (run.status === "running") appendConsoleLine(run.nodeId, run.block, event);
            setNodes((nds) =>
              nds.map((n) => {
                if (n.id !== run.nodeId) return n;
                const prev = n.data.liveBlocks[run.block] ?? { status: "running", text: "" };
                return {
                  ...n,
                  data: {
                    ...n.data,
                    liveBlocks: { ...n.data.liveBlocks, [run.block]: appendOutputLine(prev, event) },
                  },
                };
              }),
            );
            break;
          case "done":
            sawDone = true;
            patchLiveBlock(run.nodeId, run.block, {
              status: event.outcome === "killed" ? "killed" : "done",
              exitCode: event.exitCode,
              runId: undefined,
            });
            break;
        }
      }, run.historyId).then(
        () => {
          if (isCurrent() && !sawDone && run.status === "running") {
            settleUnfinishedWatch(run.nodeId, run.block, retried, () => {});
          }
        },
        () => {
          // The stream broke part-way (best-effort, nothing to retry blindly):
          // ask the server how the run really ended instead of leaving the
          // block running forever.
          if (isCurrent() && !sawDone && run.status === "running") {
            settleUnfinishedWatch(run.nodeId, run.block, retried, () => {});
          }
        },
      );
    },
    [beginAddressWatch, patchLiveBlock, setNodes, appendConsoleLine, settleUnfinishedWatch],
  );
  adoptPlainRunRef.current = adoptPlainRun;

  // Runs that started or ended elsewhere (another tab, the TUI, a chain's
  // dependency — `"run-started"` is only broadcast for a chain's target, so
  // only `"runs-changed"` tells us about those): adopts any plain run this
  // tab isn't already showing the outcome of. A block this tab is running
  // or watching right now, or shows as skipped/blocked/queued in a chain of
  // its own, is left alone.
  const syncPlainRuns = useCallback(
    (runs: ActiveRunDto[]) => {
      for (const run of runs) {
        if (run.kind !== "plain") continue;
        if (selfInitiatedRuns.current.has(`${run.nodeId}::${run.block}`)) continue;
        if (run.status === "running" && openOwnStreams.current > 0) continue;
        const ownEndedAt = ownStreamedSteps.current.get(`${run.nodeId}::${run.block}`);
        if (ownEndedAt !== undefined) {
          if (Date.now() - ownEndedAt < 10_000) continue;
          ownStreamedSteps.current.delete(`${run.nodeId}::${run.block}`);
        }
        const local = nodesRef.current.find((n) => n.id === run.nodeId)?.data.liveBlocks[run.block];
        // Only a block showing nothing, or a finished run, is adopted from
        // the server: a block that is running, queued, skipped or blocked
        // here is part of a chain this tab is running itself. The ledger
        // claims every step of a chain up front, so it already reports a
        // queued step as running — adopting that would replace "queued"
        // with a run that never starts, and a chain that stops at a failed
        // dependency would never show that step as blocked.
        if (local && local.status !== "done" && local.status !== "killed") continue;
        if (run.status !== "running") {
          const status = run.status === "killed" ? "killed" : "done";
          if (local && local.status === status && local.exitCode === run.exitCode && local.historyId === run.historyId) continue;
        }
        adoptPlainRun(run);
      }
    },
    [adoptPlainRun],
  );
  syncPlainRunsRef.current = syncPlainRuns;

  // Reconciles this tab's own `liveBlocks` against the server's registry
  // of still-running (or just-finished) plain-block runs (`GET
  // /api/runs`) — once, right after the canvas first loads. Without this,
  // reloading a tab (or opening a fresh one) while a plain block is
  // mid-run shows nothing for it at all until the user clicks Run again,
  // even though the process itself is still going and its output has been
  // sitting in the server's own registry the whole time (see
  // `run_registry`'s own module doc comment, `crates/server/src/lib.rs`).
  // Deliberately only once per page load (a plain `useRef` flag, not keyed
  // to the canvas's own identity) — not on every later reload `/api/watch`
  // triggers for an unrelated edit, since re-subscribing to something
  // already being watched would just race with itself. `tty` sessions are
  // handled by `TtySessionsPanel`/reattach instead of `liveBlocks` — a
  // still-running one isn't touched here, a finished one only sets the
  // node's status badge.
  const reconciledActiveRunsRef = useRef(false);
  useEffect(() => {
    if (!canvas || reconciledActiveRunsRef.current) return;
    reconciledActiveRunsRef.current = true;
    fetchActiveRuns()
      .then((runs) => {
        applyTtyRuns(runs);
        for (const run of runs) {
          // `tty` blocks are handled by `applyTtyRuns` below.
          if (run.kind === "tty") continue;
          if (run.kind !== "plain") continue;
          adoptPlainRun(run);
        }
      })
      .catch(() => {
        // No active runs to reconcile, or the endpoint failed — either
        // way, not worth surfacing as a page-level error.
      });
  }, [canvas, adoptPlainRun, applyTtyRuns]);

  // Reserve synchronously, before the first request; React's disabled button
  // alone cannot guard two clicks delivered before its next render.
  const preparingRunKeys = useRef(new Set<string>());
  const [preparingRuns, setPreparingRuns] = useState<string[]>([]);
  const withRunPreparation = useCallback(async (nodeId: string, block: string, action: () => Promise<void>) => {
    const key = `${nodeId}::${block}`;
    if (preparingRunKeys.current.has(key)) return;
    const trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    runTriggerRef.current = trigger;
    preparingRunKeys.current.add(key);
    setPreparingRuns([...preparingRunKeys.current]);
    try { await action(); }
    finally {
      if (runTriggerRef.current === trigger) runTriggerRef.current = null;
      preparingRunKeys.current.delete(key);
      setPreparingRuns([...preparingRunKeys.current]);
    }
  }, []);

  // Gate in front of `executeRun`: checks whether any declared
  // `meshfox:var` (see SPEC.md's "Variables") is still unresolved before
  // actually starting the run, and opens the modal to ask instead when
  // one is — the browser counterpart to the CLI's terminal prompt.
  // Fetches fresh every click rather than caching canvas-load-time
  // status, since an earlier run (this tab or another) may have just
  // resolved something. A runnable `file` node (see `CanvasNode.interpreter`)
  // goes the same way: its implicit block carries `deps=`/`env=`/arguments.
  const handleRun = useCallback(
    async (nodeId: string, blockName: string, withDeps: boolean) => withRunPreparation(nodeId, blockName, async () => {
      if (workerNoExec) {
        setError(NO_EXEC_MESSAGE);
        return;
      }
      if (!canvas) return;
      let path = pathTo(canvas, nodeId);
      let statuses: VarStatus[];
      let tty = false;
      let autoclose = false;
      setCheckingVars((n) => n + 1);
      try {
        const prepared = await prepareArguments(path, blockName, {}, withDeps);
        tty = prepared.tty;
        autoclose = prepared.autoclose;
        nodeId = prepared.nodeId;
        path = prepared.path;
        if (!blockName.includes("[")) blockName = prepared.definition;
        if (prepared.fields.length > 0 && (!blockName.includes("[") || !prepared.block)) {
          setVarsModal({ nodeId, blockName, withDeps, missing: prepared.fields, arguments: true, tty, autoclose });
          return;
        }
        blockName = prepared.block ?? blockName;
        statuses = await fetchVars(path, blockName, withDeps);
      } catch (e) {
        setError(String(e));
        return;
      } finally {
        setCheckingVars((n) => n - 1);
      }
      const missing = statuses.filter((v) => !v.resolved);
      if (missing.length > 0) {
        setVarsModal({ nodeId, blockName, withDeps, missing, tty, autoclose });
        return;
      }
      await executeRun(nodeId, blockName, withDeps);
    }),
    [canvas, executeRun, workerNoExec, withRunPreparation],
  );

  // TTY runs share the ordinary chain stream. Only a tty-start event
  // opens a terminal; dependencies keep their normal inline output.
  const handleRunTty = useCallback(
    async (nodeId: string, blockName: string, withDeps: boolean, autoclose: boolean) => withRunPreparation(nodeId, blockName, async () => {
      if (workerNoExec) {
        setError(NO_EXEC_MESSAGE);
        return;
      }
      if (!canvas) return;
      let path = pathTo(canvas, nodeId);
      let statuses: VarStatus[];
      setCheckingVars((n) => n + 1);
      try {
        const prepared = await prepareArguments(path, blockName, {}, withDeps);
        nodeId = prepared.nodeId;
        path = prepared.path;
        if (!blockName.includes("[")) blockName = prepared.definition;
        if (prepared.fields.length > 0 && (!blockName.includes("[") || !prepared.block)) {
          setVarsModal({ nodeId, blockName, withDeps, missing: prepared.fields, arguments: true, tty: true, autoclose });
          return;
        }
        blockName = prepared.block ?? blockName;
        statuses = await fetchVars(path, blockName, withDeps);
      } catch (e) {
        setError(String(e));
        return;
      } finally {
        setCheckingVars((n) => n - 1);
      }
      const missing = statuses.filter((v) => !v.resolved);
      if (missing.length > 0) {
        setVarsModal({ nodeId, blockName, withDeps, missing, tty: true, autoclose });
        return;
      }
      await executeRun(nodeId, blockName, withDeps);
    }),
    [canvas, executeRun, workerNoExec, withRunPreparation],
  );

  const handleVarsSubmit = useCallback(
    async (answers: Record<string, string>, saveSecrets: string[]) => {
      if (!varsModal) return;
      const { nodeId, blockName, withDeps, tty, autoclose } = varsModal;
      if (varsModal.arguments) {
        if (!canvas) return;
        setCheckingVars((n) => n + 1);
        try {
          const prepared = await prepareArguments(pathTo(canvas, nodeId), blockName, answers, withDeps);
          if (!prepared.block) throw new Error("Missing required argument");
          const useTty = tty || prepared.tty;
          const closeTerminal = autoclose ?? prepared.autoclose;
          const statuses = await fetchVars(pathTo(canvas, nodeId), prepared.block, withDeps);
          const missing = statuses.filter((v) => !v.resolved);
          setVarsModal(null);
          if (missing.length > 0) {
            setVarsModal({ nodeId, blockName: prepared.block, withDeps, missing, tty: useTty, autoclose: closeTerminal });
          } else {
            await executeRun(nodeId, prepared.block, withDeps);
          }
        } catch (e) { setError(String(e)); } finally { setCheckingVars((n) => n - 1); }
        return;
      }
      setVarsModal(null);
      await executeRun(nodeId, blockName, withDeps, answers, saveSecrets);
    },
    [varsModal, executeRun, canvas],
  );

  const handleVarsCancel = useCallback(() => setVarsModal(null), []);

  // Toolbar "configure" button — the browser counterpart to `meshfox
  // configure`/the TUI's `c` key: opens a form for *every* declared
  // non-secret variable in the document (not just what one block's chain
  // still needs), pre-filled with each one's currently-resolved value.
  // Always fetches fresh right before opening, same as `handleRun` does
  // for its own gate, rather than reusing whatever `load()` last saw.
  // The listing can take a while: a `select` fed by a `from=` source runs
  // that source first (see `materialize_choices_and_defaults`). Until it
  // arrives the button shows a spinner and ignores further clicks.
  const [configureLoading, setConfigureLoading] = useState(false);
  // Runs whose variables/arguments are still being checked (`GET /api/vars`
  // may have to run the source of a computed select list first): shown in the
  // activity bar so a click on "run" never looks ignored.
  const [checkingVars, setCheckingVars] = useState(0);
  const handleConfigure = useCallback(async () => {
    setConfigureLoading(true);
    try {
      setConfigureVars(await fetchConfigureVars());
    } catch (e) {
      setError(String(e));
    } finally {
      setConfigureLoading(false);
    }
  }, []);

  const handleConfigureSubmit = useCallback(async (
    answers: Record<string, string>,
    _saveSecrets: string[],
    clearSecrets: string[],
  ) => {
    const secretNames = new Set((configureVars ?? []).filter((v) => v.secret).map((v) => v.name));
    setConfigureVars(null);
    // A secret field left empty means "leave it alone"; only typed values go out.
    const plain: Record<string, string> = {};
    const secrets: Record<string, string> = {};
    for (const [name, value] of Object.entries(answers)) {
      if (clearSecrets.includes(name) && !(secretNames.has(name) && value !== "")) continue;
      if (!secretNames.has(name)) plain[name] = value;
      else if (value !== "") secrets[name] = value;
    }
    try {
      await saveConfigureVars(
        plain,
        secrets,
        clearSecrets.filter((name) => !(name in secrets)),
      );
    } catch (e) {
      setError(String(e));
    }
  }, [configureVars]);

  const handleConfigureCancel = useCallback(() => setConfigureVars(null), []);

  // Toolbar "options" button's submit — replaces the document's whole
  // declared `meshfox:option` set in one PUT (see `updateOptions`,
  // SPEC.md's "Options"). Doesn't touch `foldedNodeIds` itself — the
  // fold-restore effect above only ever applies `resolveDefaultFold` the
  // very first time a given root id is seen with nothing in localStorage
  // yet (see that effect's own comment), so toggling `unfold` here
  // changes what a *fresh* browser/session opens to, not this session's
  // already-resolved fold state.
  const handleDocumentOptionsSubmit = useCallback(async (options: string[]) => {
    setDocumentOptionsOpen(false);
    try {
      setCanvas(await updateOptions(options));
    } catch (e) {
      setError(String(e));
    }
  }, []);

  const handleDocumentOptionsCancel = useCallback(() => setDocumentOptionsOpen(false), []);

  // Reads current state through `setNodes`'s updater rather than closing
  // over the `nodes` variable directly: `data.onKill` is bound once (when
  // the canvas-load effect below builds each node, which deliberately
  // doesn't re-run on every `nodes` change — see that effect's comment),
  // so a plain closure over `nodes` here would always see whatever it was
  // at that one moment, never the `runId` a real run later attaches.
  // `setNodes`'s updater always receives the latest state instead,
  // regardless of when this closure was created.
  //
  // Falls back to killing by address (`{nodeId, block}`) when there's no
  // `runId` to target — exactly `killRun`'s own documented fallback case:
  // a run discovered passively via `watchAutorunBlock` (an `autorun` block
  // this tab never itself started — either this tab's own form Send, or
  // another tab's, or the page-load reconciliation effect) never gets a
  // `runId` attached (`subscribeRun`'s vocabulary has none to give), but
  // its Kill button still renders and is clickable since it only gates on
  // `status === "running"`, not on `runId` — without this fallback, that
  // click silently did nothing at all.
  const handleKill = useCallback(
    (nodeId: string, blockName: string) => {
      setNodes((nds) => {
        const node = nds.find((n) => n.id === nodeId);
        const runId = node?.data.liveBlocks[blockName]?.runId;
        if (runId) {
          killRun(runId).catch((e) => setError(String(e)));
        } else {
          killRun({ nodeId, block: blockName }).catch((e) => setError(String(e)));
        }
        return nds; // read-only — the eventual "killed" event updates state
      });
    },
    [setNodes],
  );

  // Opens a `file` node's target (the title bar's "↗ open" button) — what
  // that means depends on the host (`api.ts`'s `openNodeFile`: an editor
  // tab in VS Code, a new browser tab for a canvas, the OS's default
  // application for a plain file). Nothing for this component to do
  // afterward but surface a failure to the same error banner every other
  // action here uses.
  const handleOpenFile = useCallback(async (nodeId: string) => {
    try {
      await openNodeFile(nodeId);
    } catch (e) {
      setError(String(e));
    }
  }, []);

  // Opens the directory containing a `file` node's target (the body's
  // "show folder" icon) — same fire-and-forget shape as `handleOpenFile`.
  const handleOpenFileFolder = useCallback(async (nodeId: string) => {
    try {
      await openNodeFileFolder(nodeId);
    } catch (e) {
      setError(String(e));
    }
  }, []);

  // Creates a new child node under `parentId` (empty body, no position —
  // the server's layout suggestion places it to the parent's right, see
  // `mdcanvas::insert_child_node_random_id`'s doc comment) and immediately
  // starts inline-editing its title on the canvas — no settings modal
  // (TODO.canvas.md: "Позволить редактировать заголовок прямо на
  // канвасе"), and always type "text" (nothing here ever sets a `type=`,
  // so it's whatever the server defaults to): the id `createNode` gets
  // back is a random hash (TODO.canvas.md: "Id-хэши вместо new-node-X по
  // умолчанию"), not a slug of the "New Node" placeholder below — that
  // placeholder is only real text because a heading can't be empty, not a
  // real title the user chose.
  const handleAddChild = useCallback(
    async (parentId: string) => {
      if (!canvas) return;
      const previousIds = new Set(canvas.nodes.map((n) => n.id));
      try {
        const updated = await createNode(parentId, "New Node");
        setCanvas(updated);
        const added = updated.nodes.find((n) => !previousIds.has(n.id));
        if (added) setAutoStartTitleEditNodeId(added.id);
      } catch (e) {
        setError(String(e));
      }
    },
    [canvas],
  );

  // NodeSettings' "ok" commit for every field except the id (see
  // `handleNodeIdChange` for that one) — passed straight through as its
  // `onChange` prop, `id` supplied by `NodeSettings` itself rather than a
  // closure captured here (see that prop's own doc comment for why: a
  // same-click id rename makes any id captured at render time go stale
  // before this fires). Never closes the modal itself; errors (e.g. the
  // server rejecting an invalid type/target combination) are just
  // surfaced, since the user is likely still mid-edit.
  const handleNodeSettingsChange = useCallback(async (id: string, patch: NodePatch) => {
    try {
      const updated = await updateNode(id, patch);
      setCanvas(updated);
    } catch (e) {
      setError(String(e));
    }
  }, []);

  // MeshNode's inline title edit (canvas double-click, or the body
  // editor's own title field — TODO.canvas.md: "Позволить редактировать
  // заголовок прямо на канвасе" / "Редактирование заголовка и вызов node
  // settings внутри редактора") committing — fires on blur/Enter. A blank
  // commit (the field left empty) falls back to the node's existing title
  // instead of writing one — the file format has no way to represent a
  // heading with no text — same as `NodeSettings`' own empty-title guard.
  const handleCommitTitleEdit = useCallback(
    async (id: string, title: string) => {
      const trimmed = title.trim();
      const current = canvas?.nodes.find((n) => n.id === id);
      if (trimmed === "" || !current || trimmed === current.title) return;
      try {
        const updated = await updateNode(id, { title: trimmed });
        setCanvas(updated);
      } catch (e) {
        setError(String(e));
      }
    },
    [canvas],
  );

  const handleAutoStartTitleEditConsumed = useCallback(() => setAutoStartTitleEditNodeId(null), []);

  // MeshNode's ↑/↓ sibling-reorder buttons (auto-placed nodes only — see
  // `MeshNodeData.onMoveUp`/`onMoveDown`) — same fire-and-surface-globally
  // error handling as `handleNodeSettingsChange` above, nothing local to
  // revert since the buttons themselves aren't a form.
  const handleMoveSibling = useCallback((id: string, target: { before: string } | { after: string }) => {
    moveSibling(id, target)
      .then(setCanvas)
      .catch((e) => setError(String(e)));
  }, []);

  // MeshNode's ↺ "reset to auto-layout" button (positioned nodes only —
  // see `MeshNodeData.onClearLayout`) — same fire-and-surface-globally
  // error handling as the two callbacks above.
  const handleClearNodeLayout = useCallback((id: string) => {
    clearNodeLayout(id)
      .then(setCanvas)
      .catch((e) => setError(String(e)));
  }, []);

  // NodeSettings' ID field commit — unlike `handleNodeSettingsChange`, this
  // rejects (rethrows) on failure so the field itself can show the error
  // and revert, rather than just surfacing the global error banner. On
  // success, `settingsNodeId` (and the `touchedNodeIds` bookkeeping below)
  // both need to follow the id, or they'd keep pointing at an id that no
  // longer exists in the next canvas.
  const handleNodeIdChange = useCallback(async (id: string, newId: string) => {
    const updated = await renameNodeId(id, newId);
    setCanvas(updated);
    setSettingsNodeId((cur) => (cur === id ? newId : cur));
    if (touchedNodeIds.current.has(id)) {
      touchedNodeIds.current.delete(id);
      touchedNodeIds.current.add(newId);
    }
  }, []);

  // NodeSettings' "leave the ID field empty" commit — same "id might have
  // just changed out from under this component" bookkeeping as
  // `handleNodeIdChange` above, except the resulting id isn't known up
  // front (it's whatever the server derived from the title), so it comes
  // back from `clearNodeId` itself rather than being passed in.
  const handleNodeIdClear = useCallback(async (id: string) => {
    const { id: newId, doc } = await clearNodeId(id);
    setCanvas(doc);
    setSettingsNodeId((cur) => (cur === id ? newId : cur));
    if (touchedNodeIds.current.has(id)) {
      touchedNodeIds.current.delete(id);
      touchedNodeIds.current.add(newId);
    }
    return newId;
  }, []);

  // Deletes a node — `mode` is the delete-confirm dialog's choice of what
  // happens to its direct children (see DeleteNodeDialog): `"subtree"`
  // drops them too, `"reparent"` promotes them to this node's own parent.
  // Also closes the settings modal afterward if it happened to be open on
  // the very node just deleted — sitting in a settings panel for a node
  // that no longer exists isn't useful. The delete-confirm dialog itself is
  // always closed by its own caller before this even runs (see below).
  const handleDeleteNode = useCallback(async (id: string, mode: "subtree" | "reparent") => {
    try {
      const updated = await deleteNode(id, mode);
      setCanvas(updated);
    } catch (e) {
      setError(String(e));
    }
    setSettingsNodeId((cur) => (cur === id ? null : cur));
  }, []);

  // Reverts every node to auto-placed (see `AutoLayoutConfirmDialog`, the
  // toolbar button's actual caller). Also drops `touchedNodeIds` — those ids
  // named nodes whose *previous* on-screen box was authored/dragged; keeping
  // them would make `handleSaveLayout` immediately persist each one's fresh
  // auto-computed box back into the file the moment anything next
  // autosaves, defeating the whole point of resetting.
  const handleAutoLayout = useCallback(async () => {
    try {
      const updated = await clearLayout();
      touchedNodeIds.current.clear();
      setCanvas(updated);
    } catch (e) {
      setError(String(e));
    }
  }, []);

  // Toolbar "↶ undo"/keyboard shortcut — reverts the most recent
  // still-undoable edit to the *whole document* (any client, not just
  // this tab, see `canUndo`'s own doc comment). `changed: false` is a
  // harmless no-op (nothing left to undo — shouldn't normally happen
  // since the button is disabled then, but a stale keypress from just
  // before `canUndo` flipped false is still possible), not an error, so
  // it's simply ignored rather than surfaced via `setError`.
  const handleUndo = useCallback(async () => {
    try {
      const result = await undo();
      setCanUndo(result.canUndo);
      setCanRedo(result.canRedo);
      if (result.changed) setCanvas(result);
    } catch (e) {
      setError(String(e));
    }
  }, []);

  // The mirror image of `handleUndo`.
  const handleRedo = useCallback(async () => {
    try {
      const result = await redo();
      setCanUndo(result.canUndo);
      setCanRedo(result.canRedo);
      if (result.changed) setCanvas(result);
    } catch (e) {
      setError(String(e));
    }
  }, []);

  // Persists a full replacement of a node's raw Markdown body — the inline
  // NodeTextEditor's explicit save. `baseRev` is the body revision the editor
  // last saw; if the body has changed since (another tab, an agent, an
  // editor), nothing is written and the outcome carries the body as it is
  // now, for the editor to show instead of overwriting it.
  const handleSaveText = useCallback(
    async (id: string, text: string, baseRev: string, title: string, baseTitle: string): Promise<SaveTextOutcome> => {
      try {
        const updated = await updateNode(id, { text, baseRev, title, baseTitle, merge: true });
        setCanvas(updated);
        const saved = updated.nodes.find((n) => n.id === id);
        return { status: "saved", text: saved?.text ?? text, title: saved?.title ?? title, rev: saved?.bodyRev ?? "", version: updated.canvasVersion ?? 0, session: updated.serverSession ?? "", merged: updated.merged === true };
      } catch (e) {
        if (e instanceof BodyConflictError) {
          return { status: "conflict", currentText: e.currentText, currentRev: e.currentRev, currentTitle: e.currentTitle, conflicts: e.conflicts };
        }
        setError(String(e));
        return { status: "error" };
      }
    },
    [],
  );

  // A `plainMarkdownInclude` node's title-bar button (see `MeshNode.tsx`):
  // that content has no per-node write path of its own (see
  // `Node.plain_markdown_include`'s own doc comment), so this opens
  // Source mode pre-scoped to the include's real file instead of trying
  // (and failing) to save an inline edit.
  const handleOpenSourceMode = useCallback((includeNodeId: string) => {
    setSourceInitialInclude(includeNodeId);
    setSourceMode(true);
  }, []);

  // Removes one extra incoming edge (`meshfox:edge from="sourceNodeId"`)
  // from `targetNodeId` — shared by DeletableEdge's own "×" button (on a
  // real extra edge) and `onEdgesChangeAndPersist`'s keyboard-delete
  // handling below.
  const removeExtraEdge = useCallback(
    (targetNodeId: string, sourceNodeId: string) => {
      if (!canvas) return;
      const target = canvas.nodes.find((n) => n.id === targetNodeId);
      if (!target) return;
      updateNode(targetNodeId, { edges: { remove: [sourceNodeId] } })
        .then(setCanvas)
        .catch((e) => setError(String(e)));
    },
    [canvas],
  );

  // Patches one extra edge's own styling (label/color/style/arrow ends) —
  // the on-canvas edge editor's auto-save (see DeletableEdge), fired with
  // just the changed field(s). Sent as a patch of just those fields of just
  // this edge, so a change another tab made to some other field (or some
  // other edge) can't be reverted.
  const updateExtraEdgeStyle = useCallback(
    (targetNodeId: string, sourceNodeId: string, patch: Partial<Omit<ExtraEdgeDto, "from">>) => {
      if (!canvas) return;
      const target = canvas.nodes.find((n) => n.id === targetNodeId);
      if (!target) return;
      const current = (target.extraParents ?? []).find((e) => e.from === sourceNodeId);
      if (!current) return;
      // Only the fields that changed go to the server, so a change another
      // tab made to some *other* field of this edge isn't reverted.
      const fieldPatch = edgePatchBetween(current, { ...current, ...patch });
      if (!fieldPatch) return;
      updateNode(targetNodeId, { edges: { patch: [fieldPatch] } })
        .then(setCanvas)
        .catch((e) => setError(String(e)));
    },
    [canvas],
  );

  // Deletes `nodeId`'s structural (nesting) parent edge, promoting one of
  // its *other* declared incoming edges to take its place (see
  // `reparentNode` and `mdcanvas::reparent_node`) — shared by
  // DeletableEdge's own "×" button (on an eligible structural edge) and
  // `onEdgesChangeAndPersist`'s keyboard-delete handling below. Only
  // reachable when `nodeId` actually has at least one extra parent (the
  // edge-building effect never marks a structural edge deletable
  // otherwise): exactly one promotes it directly; more than one opens
  // ReparentChoiceDialog to ask which.
  const requestReparentEdge = useCallback(
    (nodeId: string) => {
      if (!canvas) return;
      const node = canvas.nodes.find((n) => n.id === nodeId);
      const candidates = (node?.extraParents ?? []).map((e) => e.from);
      if (candidates.length === 0) return;
      if (candidates.length === 1) {
        reparentNode(nodeId, candidates[0])
          .then(setCanvas)
          .catch((e) => setError(String(e)));
        return;
      }
      setReparentPromptNodeId(nodeId);
    },
    [canvas],
  );

  // Dragging a new connection between two node handles (edit mode only,
  // see `nodesConnectable` on <ReactFlow>) adds an extra `meshfox:edge` —
  // the canvas-native way to create one, alongside NodeSettings' "add
  // edge" picker.
  const handleConnect = useCallback(
    (connection: Connection) => {
      if (!canvas) return;
      const { source, target } = connection;
      if (!source || !target || source === target) return;
      const targetNode = canvas.nodes.find((n) => n.id === target);
      if (!targetNode) return;
      const current = targetNode.extraParents ?? [];
      if (current.some((e) => e.from === source)) return;
      updateNode(target, { edges: { add: [source] } })
        .then(setCanvas)
        .catch((e) => setError(String(e)));
    },
    [canvas],
  );

  // Rebuild React Flow nodes/edges whenever the canvas doc (re)loads. Node
  // position edits happen locally via onNodesChange and are only written
  // back to `canvas` by the debounced layout auto-save below, so this must
  // not run on every drag.
  useEffect(() => {
    if (!canvas) return;
    // Every distinct tag already used anywhere in the document — offered
    // as suggestions by `TagEditor` (node settings computes this itself
    // from its own `allNodes` prop; an extra edge's own tags editor has no
    // such prop, so it gets this instead — see `DeletableEdgeData.existingTags`).
    const documentTags = Array.from(new Set(canvas.nodes.flatMap((n) => n.tags ?? [])));
    // The web client computes its own tree-aware default (see
    // `autolayout.ts`) for any node missing a real position/size — always,
    // for `group`, whose box is never stored. Dragging a node in the
    // browser is the only way to give it a real position/size; see
    // README's "Auto-layout" section. Not the server anymore (no more
    // `suggested*` over the API): only the browser actually knows its own
    // viewport width and each node's real rendered content height, neither
    // of which the server has.
    const boxes = computeAutoLayout({
      canvas,
      viewportWidth: viewportWidthRef.current,
      viewportHeight: viewportHeightRef.current,
      measuredHeight: (id) => measuredHeightsRef.current.get(id),
      foldedNodeIds,
    });
    const byId = new Map(canvas.nodes.map((n) => [n.id, n]));
    setNodes((prevNodes) => {
      // React Flow's own click-driven `.selected` (what `NodeToolbar`'s
      // `isVisible` and the `.selected` box-shadow key off) lives only on
      // these node objects, not in `canvas`/anywhere else — a full replace
      // below with fresh objects would otherwise silently deselect
      // whatever was selected on every canvas reload (an edit made *through*
      // the selected node's own toolbar, like the ↑/↓ sibling-reorder
      // buttons, reloads `canvas` and used to lose its own toolbar and
      // selection highlight as a result). Carried forward by id instead.
      const selectedIds = new Set(prevNodes.filter((n) => n.selected).map((n) => n.id));
      const previousById = new Map(prevNodes.map((n) => [n.id, n.data]));
      // Same reasoning for the measured box: a fresh node object without it
      // reads to React Flow as "never measured", and it keeps the node
      // `visibility: hidden` until its ResizeObserver reports — which it
      // never does for a node whose DOM (and so size) didn't change, e.g.
      // after the ↺ reset of a size-only node. Carried forward by id; a real
      // size change still re-measures through the observer.
      const previousMeasured = new Map(prevNodes.map((n) => [n.id, n.measured]));
      return canvas.nodes.map((n) => {
        // A document edit must not erase output and wait for /api/runs to
        // replay it: that shrinks expanded nodes before growing them again.
        // Retain only addresses still defined in this worker's snapshot.
        const liveBlocks = retainLiveBlocks(n, canvas.serverSession ?? "", previousById.get(n.id));
        const isGroup = n.type === "group";
        const isFolded = foldedNodeIds.has(n.id);
        // Nothing about this node's box — position *or* size — has ever
        // been authored; still fully driven by this session's own auto-
        // layout guess (see `MeshNodeData.suggested`'s own doc comment,
        // which already promised "position/size", not just position).
        // Deliberately broader than "has a position": dragging a
        // `NodeResizer` handle alone (bottom-right corner, say) authors
        // `width`/`height` without ever touching `x`/`y` — checking only
        // x/y here used to leave that node's corner/↺ button hidden and
        // let the remeasure effect below keep silently snapping its real,
        // deliberately-resized box back to the auto-layout guess (both
        // read this same flag).
        const suggested =
          n.x === undefined && n.y === undefined && n.width === undefined && n.height === undefined;
        // Sibling reorder (↑/↓) is specifically about whether
        // `mdcanvas::reorder_by_position` sorts this node by its own y/x —
        // it does that (and only that) based on x/y alone, so a node with
        // an authored width/height but no x/y is still governed by
        // document/heading order among its equally-unpositioned siblings
        // and still needs the manual buttons, regardless of `suggested`
        // above.
        const autoOrdered = n.x === undefined || n.y === undefined;
        const box: LayoutBox | undefined = boxes.get(n.id);
        // A direct child of a `group` stores x/y relative to that group's
        // own anchor, not absolute (see SPEC.md) — React Flow's own
        // `parentId` already means exactly that for a node's `position`,
        // so wiring it up here is what lets the framework move a dragged
        // group's members along with it for free (no more manual delta
        // rewrite, see the deleted `groupMoves` this replaced). See
        // `positionFor` for how `x`/`y` themselves get computed.
        const rawParent = n.parent ? byId.get(n.parent) : undefined;
        const groupParent = rawParent?.type === "group" ? rawParent : undefined;
        // Document-order neighbors among the same structural parent's
        // children — an auto-placed node's own heading order (see
        // `autoOrdered` above) is its *only* sibling order, and moving it
        // past its immediate neighbor either way is exactly what
        // `mdcanvas::move_sibling` does. `undefined` at either end (already
        // first/last) hides the corresponding button entirely rather than
        // showing it disabled.
        const siblings = canvas.nodes.filter((s) => s.parent === n.parent);
        const siblingIdx = siblings.findIndex((s) => s.id === n.id);
        const prevSibling = siblingIdx > 0 ? siblings[siblingIdx - 1] : undefined;
        const nextSibling =
          siblingIdx >= 0 && siblingIdx < siblings.length - 1 ? siblings[siblingIdx + 1] : undefined;
        const { x, y } = positionFor(n, box, byId, boxes);
        const width = n.width ?? box?.width ?? 280;
        // A group's box is a computed wrapper around its members, not
        // something its own (essentially empty, `pointerEvents: none`) DOM
        // content could ever size itself from — always explicit. Every
        // other node either has a real, authored height (explicit, fixed —
        // never second-guessed) or doesn't, in which case `height` is left
        // undefined entirely so React Flow measures it from its actual
        // rendered content instead of this component dictating a number;
        // `box.maxHeight` (set only for an auto depth-≥2 node — see
        // autolayout.ts) is passed through `data.maxHeight` instead of a
        // `style` override here: MeshNode.tsx applies it directly to its own
        // root element, since a `max-height` on *this* React Flow node
        // wrapper doesn't give that element's own `height: 100%` anything
        // definite to resolve against (confirmed directly — see the
        // `maxHeight` doc comment on `MeshNodeData` in MeshNode.tsx).
        const height = isGroup ? box?.height : isFolded ? FOLDED_HEIGHT : n.height;
        const maxHeight = !isGroup && !isFolded && n.height === undefined ? box?.maxHeight : undefined;
        // Both dimensions authored on purpose — a group's box is always
        // derived from its members, and a folded node's own compact box
        // is `FOLDED_HEIGHT` regardless of what it's authored (see
        // `height` above) — excluded here for the same reason, so a
        // folded node with a real `h=` doesn't fight its own fold state
        // once unfolded/refolded. See `MeshNodeData.fixedSize`'s own doc
        // comment.
        const fixedSize = !isGroup && !isFolded && n.width !== undefined && n.height !== undefined;
        const fixedHeight = fixedSize ? n.height : undefined;
        const style: CSSProperties | undefined = isGroup ? { pointerEvents: "none" } : undefined;
        return {
          id: n.id,
          type: "mesh",
          selected: selectedIds.has(n.id),
          ...(previousMeasured.get(n.id) ? { measured: previousMeasured.get(n.id) } : {}),
          // `parentId` is React Flow's own native parent/child nesting —
          // once set, `position` above is relative to the parent (exactly
          // what a group member's own x/y already means, see above) and
          // dragging the parent moves every descendant with it automatically,
          // no manual delta rewrite needed (unlike the old per-drag
          // `groupMoves` synthesis this replaced). Deliberately no
          // `extent: "parent"` — that would clamp a member inside the
          // group's *current* (possibly stale) bounds, fighting the "box
          // grows to fit whatever members do" model `layoutGroups` gives it.
          ...(groupParent ? { parentId: groupParent.id } : {}),
          position: { x, y },
          // A board's origin is fixed at (0,0): only its members move.
          ...(isGroup && !n.parent ? { draggable: false } : {}),
          width,
          height,
          // Groups are draggable like everything else (deferring to the
          // global `nodesDraggable` prop, which the Edit toggle controls),
          // but a group's own position is only persisted once it's actually
          // been dragged this session (see `handleSaveLayout`'s own
          // `touchedNodeIds` check) — until then it stays whatever
          // `layoutGroups` derives from its members. Resizing stays off (no
          // `NodeResizer` for groups, below) since the box's *size* is
          // always derived, never authored, even once a group has a real
          // anchor of its own.
          //
          // React Flow gives every node wrapper `pointer-events: all` by
          // default (see its own NodeWrapper) — fine for an opaque node,
          // but a group's box is a big, mostly-empty rectangle with a
          // transparent background that visually wraps its members: you can
          // *see* whatever's underneath (an edge, another node's control)
          // but without this override the wrapper would still silently eat
          // clicks meant for it. `n.style` here is spread after React
          // Flow's own default, so this wins. `.mesh-node-title` (in
          // index.css) opts back into `pointer-events: auto` so the group
          // stays selectable/draggable by grabbing its title bar.
          style,
          data: {
            id: n.id,
            title: n.title,
            level: n.level,
            nodeType: n.type ?? "text",
            suggested,
            groupAnchored: isGroup && n.x !== undefined && n.y !== undefined,
            board: isGroup && !n.parent,
            maxHeight,
            fixedSize,
            fixedHeight,
            editMode,
            liveBlocks,
            varDecls,
            folded: isFolded,
            hasChildren: parentIdSet.has(n.id),
            foldable: canFold(n, parentIdSet),
            inPlaceDisabled: smallNodeIds.has(n.id),
            onToggleFold: () => toggleFold(n.id),
            target: n.target,
            caption: n.caption,
            constraintResults: n.constraintResults,
            renderResults: n.renderResults,
            // Populated by the dedicated `services`-patch effect right
            // after this (deliberately not read here — this whole effect
            // only depends on `[canvas]`, see its own closing comment; a
            // fresh empty array is corrected within the same render pass).
            services: [],
            display: n.display,
            lang: n.lang,
            interpreter: n.interpreter,
            blockAttrs: n.blockAttrs,
            blockFingerprint: n.blockFingerprint,
            extended: n.extended,
            preview: n.preview,
            text: n.text,
            bodyRev: n.bodyRev,
            color: n.color,
            effectiveColor: n.effectiveColor,
            tags: n.tags,
            assetBase: n.assetBase,
            plainMarkdownInclude: n.plainMarkdownInclude,
            onRun: (blockName: string, withDeps: boolean) => handleRun(n.id, blockName, withDeps),
            onKill: (blockName: string) => handleKill(n.id, blockName),
            onSubmitForm: (blockName: string, values: Record<string, string>) =>
              handleSubmitForm(n.id, blockName, values),
            onRunTty: (blockName: string, withDeps: boolean, autoclose: boolean) =>
              handleRunTty(n.id, blockName, withDeps, autoclose),
            onRecheckConstraint: () => load(),
            onOpenServicePanel: () => {
              setServicePanelFocusNodeId(n.id);
              setServicePanelOpen(true);
            },
            onOpenFile: () => handleOpenFile(n.id),
            onOpenFileFolder: () => handleOpenFileFolder(n.id),
            remote: workerRemote,
            noExec: workerNoExec,
            serverless: workerServerless,
            onAddChild: () => handleAddChild(n.id),
            onFitSize: size => fitNodeSizeRef.current(n.id, size),
            onMoveUp:
              autoOrdered && prevSibling
                ? () => handleMoveSibling(n.id, { before: prevSibling.id })
                : undefined,
            onMoveDown:
              autoOrdered && nextSibling
                ? () => handleMoveSibling(n.id, { after: nextSibling.id })
                : undefined,
            onClearLayout: suggested ? undefined : () => handleClearNodeLayout(n.id),
            onOpenSettings: () => setSettingsNodeId(n.id),
            onCommitTitle: (title: string) => handleCommitTitleEdit(n.id, title),
            onExpand: () => setExpandedNodeId(n.id),
            onSaveText: (text: string, baseRev: string, title: string, baseTitle: string) => handleSaveText(n.id, text, baseRev, title, baseTitle),
            canvasVersion: canvas.canvasVersion ?? 0,
            serverSession: canvas.serverSession ?? "",
            onOpenSourceMode: handleOpenSourceMode,
            canDelete: !!n.parent,
            onRequestDelete: () => setDeleteConfirmNodeId(n.id),
          },
        };
      });
    });
    const derivedEdges = deriveEdges(canvas);
    const edgePorts = distributeEdgePorts(
      derivedEdges,
      boxes,
      new Map(canvas.nodes.map((node) => [node.id, node.level])),
    );
    // Fallback-bezier separation for two extra edges sharing the same
    // *unordered* node pair. The normal obstacle router in
    // `DeletableEdge` uses separate side ports instead; this offset is
    // only used when no safe corridor exists. Two edges sharing the same
    // practice always exactly a mutual link, `A->B` declared alongside
    // `B->A` (an `extraParents` entry can't repeat the same `from` twice
    // under one node, so that's the only way to actually get two here) —
    // get identical `sourceX/Y`/`targetX/Y` regardless of which one is
    // which (both resolve to the exact same pair of handle points, see
    // the routing comment below), so a plain bezier between them draws
    // the exact same curve twice, on top of itself: indistinguishable
    // from one edge, and unclickable for anything but whichever rendered
    // last. `DeletableEdge.tsx`'s `getParallelBezierPath` offsets a
    // curve's own control point perpendicular to *its own* source→target
    // line — which already flips sign between `A->B` and `B->A`
    // (reversing direction negates the perpendicular), so giving every
    // edge in the group the exact same signed offset value below (not
    // alternating it per edge) is what lands `A->B`'s control point and
    // `B->A`'s on opposite sides of the line they share. A structural
    // edge never needs this: each node has exactly one `parent`, so two
    // structural edges can never share an unordered pair to begin with.
    const parallelOffsets = new Map<string, number>();
    {
      const groups = new Map<string, string[]>();
      for (const e of derivedEdges) {
        if (!e.extra) continue;
        const key = [e.source, e.target].sort((a, b) => a.localeCompare(b)).join("\u0000");
        const group = groups.get(key);
        if (group) group.push(e.id);
        else groups.set(key, [e.id]);
      }
      for (const ids of groups.values()) {
        if (ids.length < 2) continue;
        // Same signed value for every edge in the group, deliberately not
        // alternated per edge — see this block's own doc comment above
        // for why an earlier, alternating-by-index version of this
        // canceled itself back out to zero separation instead.
        for (const id of ids) parallelOffsets.set(id, PARALLEL_EDGE_OFFSET);
      }
    }
    const showError = (error: unknown) => setError(String(error));
    setEdges((previousEdges) => {
      const selectedIds = new Set(previousEdges.filter((edge) => edge.selected).map((edge) => edge.id));
      return derivedEdges.map((e) => {
        if (!e.extra) {
          // Deleting a structural (nesting) edge means reparenting the
          // node (moving its heading block) — only offered when there's
          // somewhere for it to go: another declared incoming edge
          // (`extraParents`) to promote in its place; see this edge's own
          // properties panel (`canDelete` below), reached the same way an
          // extra edge's is (click the edge, in edit mode). With no
          // candidate, `canDelete` is false and that panel's own "Delete"
          // button doesn't render — same accessibility rule as before this
          // had a panel at all, just relocated (see DeletableEdge.tsx's
          // own doc comment for why an on-canvas midpoint button doesn't
          // work well here).
          const targetNode = canvas.nodes.find((n) => n.id === e.target);
          const candidates = (targetNode?.extraParents ?? []).map((p) => p.from);
          const title =
            candidates.length === 0
              ? ""
              : candidates.length === 1
                ? `Delete this link — "${canvas.nodes.find((n) => n.id === candidates[0])?.title ?? candidates[0]}" becomes the new parent`
                : `Delete this link — choose which of its ${candidates.length} other edges becomes the new parent`;
          return {
            id: e.id,
            source: e.source,
            target: e.target,
            // Every node has more than one handle of each type now (see
            // MeshNode.tsx's routing-only top/bottom pair, added for
            // extra edges) — an explicit id here, matching the plain
            // Left/Right ones every node still has, is what keeps this
            // structural edge on them rather than React Flow's own
            // "no id given, just use whichever handle of that type it
            // finds first" fallback silently picking one of the new
            // ones instead.
            sourceHandle: edgePorts.get(e.id)?.sourceHandle ?? "source-default",
            targetHandle: edgePorts.get(e.id)?.targetHandle ?? "target-default",
            // Right-angle "elbow" routing to match the indented-tree-view
            // layout (see layout.rs) — nodes grow rightward with depth,
            // so a classic step/elbow connector reads better here than a
            // bezier. `"tree"` (not the built-in `"smoothstep"`) even for
            // one with nothing to delete — every structural edge is
            // clickable now (see `edgeTypes` in App.tsx's own
            // `<ReactFlow>`, both map to `DeletableEdge`), since its label
            // is editable regardless of whether it's also deletable.
            type: "tree",
            markerEnd: { type: MarkerType.ArrowClosed },
            data: {
              editMode,
              canDelete: candidates.length > 0,
              title,
              label: e.label,
              labelAt: e.labelAt,
              sourceSide: e.sourceSide,
              targetSide: e.targetSide,
              via: e.via,
              sourceOffset: edgePorts.get(e.id)?.sourceOffset ?? 0,
              targetOffset: edgePorts.get(e.id)?.targetOffset ?? 0,
              onDelete: () => requestReparentEdge(e.target),
              onUpdateRoute: (patch: { sourceSide?: string; targetSide?: string; via?: { x: number; y: number }[]; label?: string; labelAt?: number }) =>
                updateNode(e.target, {
                  ...(patch.sourceSide !== undefined ? { edgeSourceSide: patch.sourceSide as "auto" | "left" | "right" | "top" | "bottom" } : {}),
                  ...(patch.targetSide !== undefined ? { edgeTargetSide: patch.targetSide as "auto" | "left" | "right" | "top" | "bottom" } : {}),
                  ...(patch.via !== undefined ? { edgeVia: patch.via } : {}),
                  ...(patch.label !== undefined ? { edgeLabel: patch.label } : {}),
                  ...(patch.labelAt !== undefined ? { edgeLabelAt: patch.labelAt } : {}),
                }).then(setCanvas).catch(showError),
            },
          };
        }
        // Per-edge styling (label/color/line-style/arrow ends) — see
        // `ExtraEdgeDto`. Every field is optional; unset means "keep the
        // look this always had before these existed" (dashed, arrow only
        // at the end, no stroke override — see `dashArrayFor` below and
        // DeletableEdge's rounded obstacle routing, unlike a structural
        // `tree` edge).
        const strokeColor = e.color ? resolveNodeColor(e.color) : undefined;
        const dash = dashArrayFor(e.style);
        // `color` is only ever included on the marker object below when
        // there's an actual value to put there — never sent as an
        // explicit `color: undefined`, unlike an earlier version of this
        // that rendered every uncolored edge's arrowhead invisible.
        // React Flow's own `createMarkerIds` (`@xyflow/system`) builds
        // each marker definition as `{ color: marker.color || defaultColor,
        // ...marker }` — spreading `marker` *after* that computed
        // fallback, so a `color` key present on our own object at all
        // (even set to `undefined`) clobbers the fallback right back to
        // `undefined` regardless of its value, which its own
        // `ArrowClosedSymbol` component then turns into a literal inline
        // `style="stroke:none;fill:none"` (its own default parameter,
        // `color = 'none'`, only kicks in for a JS `undefined` *value*,
        // not for the key being altogether missing — a distinct thing
        // from what got clobbered here) — invisible, and an inline style
        // beats any CSS fallback rule regardless of specificity. Omitting
        // the key outright instead lets `defaultColor` (`--xy-edge-
        // stroke-default`, the same accent-colored default every other
        // edge already uses) through as intended.
        const markerEnd =
          e.arrowEnd === "none"
            ? undefined
            : { type: MarkerType.ArrowClosed, ...(strokeColor ? { color: strokeColor } : {}) };
        const markerStart =
          e.arrowStart === "arrow"
            ? { type: MarkerType.ArrowClosed, ...(strokeColor ? { color: strokeColor } : {}) }
            : undefined;
        // An extra edge can connect any two nodes anywhere on the canvas —
        // routed through the plain Left/Right handle pair every node also
        // has (the "default" case below), a bezier's horizontal tangents
        // bow the curve sideways regardless of where the other endpoint
        // actually is, which routinely cuts straight across a node's own
        // box on the way there. Picking the vertical Top/Bottom pair
        // instead (see MeshNode.tsx) avoids that whenever the two boxes'
        // *y-ranges* don't overlap at all — a real gap the curve can stay
        // inside of for its whole vertical travel, unlike a horizontal
        // chord between two wide boxes with lots of shared x-range, which
        // has nowhere to go but through one or both of them. Comparing
        // actual box extents rather than center-to-center distance
        // matters here: two wide boxes stacked with a real vertical gap
        // between them can still have their *centers* mostly offset
        // sideways (their width dwarfing the gap), which centroid
        // comparison alone would misread as "these are side by side" and
        // route horizontally anyway — straight through both. Symmetric
        // check for the x-ranges not overlapping (classic side-by-side,
        // already the common case the plain default handled correctly on
        // its own) rounds this out; where both ranges overlap (one box's
        // footprint genuinely overlaps the other's) there's no gap on
        // either axis to route through, so this just keeps the plain
        // default rather than attempting real obstacle-avoiding pathfinding.
        // Absolute box extents (`boxes`, already computed above for
        // `positionFor`) rather than each node's own possibly-group-
        // relative `position`, so this compares like with like regardless
        // of nesting. Always an explicit id either way — same "no id
        // given, just grab the first handle of that type" pitfall as the
        // structural edges above, now that every node has more than one
        // handle of each type.
        const handles = edgePorts.get(e.id);
        return {
          id: e.id,
          source: e.source,
          target: e.target,
          sourceHandle: handles?.sourceHandle ?? "source-default",
          targetHandle: handles?.targetHandle ?? "target-default",
          type: "extra",
          markerEnd,
          markerStart,
          style: { stroke: strokeColor, strokeDasharray: dash },
          data: {
            editMode,
            editable: true,
            canDelete: true,
            title: "Remove this edge",
            onDelete: () => removeExtraEdge(e.target, e.source),
            onUpdate: (patch: Partial<Omit<ExtraEdgeDto, "from">>) =>
              updateExtraEdgeStyle(e.target, e.source, patch),
            onUpdateRoute: (patch: { sourceSide?: string; targetSide?: string; via?: { x: number; y: number }[]; labelAt?: number }) =>
              updateExtraEdgeStyle(e.target, e.source, {
                ...(patch.sourceSide !== undefined ? { sourceSide: patch.sourceSide === "auto" ? null : patch.sourceSide as "left" | "right" | "top" | "bottom" } : {}),
                ...(patch.targetSide !== undefined ? { targetSide: patch.targetSide === "auto" ? null : patch.targetSide as "left" | "right" | "top" | "bottom" } : {}),
                ...(patch.via !== undefined ? { via: patch.via } : {}),
                ...(patch.labelAt !== undefined ? { labelAt: patch.labelAt === 500 ? null : patch.labelAt } : {}),
              }),
            label: e.label,
            labelAt: e.labelAt,
            color: e.color,
            style: e.style,
            arrowStart: e.arrowStart,
            arrowEnd: e.arrowEnd,
            tags: e.tags,
            sourceSide: e.sourceSide,
            targetSide: e.targetSide,
            via: e.via,
            existingTags: documentTags,
            parallelOffset: parallelOffsets.get(e.id) ?? 0,
            sourceOffset: handles?.sourceOffset ?? 0,
            targetOffset: handles?.targetOffset ?? 0,
          },
        };
      }).map((edge) => ({ ...edge, selected: selectedIds.has(edge.id) }));
    });
    setDirty(false);
    // Deliberately excludes handleRun/handleKill/setNodes/setEdges: this effect should
    // only re-run when a fresh canvas doc arrives.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [canvas, workerRemote, workerNoExec, workerServerless]);

  // Keeps `measuredHeightsRef` current — cheap (a ref write, no state) so
  // this can safely depend on `nodes` directly, unlike the canvas-load
  // effect above.
  useEffect(() => {
    for (const n of nodes) {
      if (n.measured?.height !== undefined) {
        measuredHeightsRef.current.set(n.id, n.measured.height);
      }
    }
  }, [nodes]);

  // Re-runs `autolayout.ts` and re-applies the result to every still
  // auto-placed node whenever one of *their* measured heights actually
  // changes — a node's first real render (correcting the placeholder
  // height the canvas-load effect above had to guess at), or later, its
  // content genuinely growing/shrinking (e.g. streamed run output). Only
  // touches position/width/the max-height style override (plus `height`
  // itself, but *only* for a `group` — its box is always derived from its
  // members, so it has to track a member's corrected height too, unlike an
  // ordinary node's own `height`, deliberately left undefined so it keeps
  // auto-measuring from content) — never rebuilds `data` (that would reset
  // each node's live run state for nothing), except for the `folded` flag
  // itself, which this is also responsible for keeping in sync (see below).
  // `measuredSignature`/`foldedNodeIds` — not `nodes` itself — are the
  // dependencies so this doesn't re-run on every drag/selection change,
  // only when it'd actually produce a different layout.
  const measuredSignature = useMemo(
    () =>
      nodes
        .filter((n) => n.data.suggested)
        .map((n) => `${n.id}:${n.measured?.height ?? ""}`)
        .join("|"),
    [nodes],
  );
  useEffect(() => {
    if (!canvas) return;
    const boxes = computeAutoLayout({
      canvas,
      viewportWidth: viewportWidthRef.current,
      viewportHeight: viewportHeightRef.current,
      measuredHeight: (id) => measuredHeightsRef.current.get(id),
      foldedNodeIds,
    });
    const byId = new Map(canvas.nodes.map((cn) => [cn.id, cn]));
    setNodes((prev) =>
      prev.map((n) => {
        const isFolded = foldedNodeIds.has(n.id);
        // `touchedNodeIds` (set the instant a drag/resize gesture starts —
        // see `onNodesChangeAndMark`) excluded here for the same reason
        // `handleSaveLayout`'s own node filter already does (further
        // down): this effect's own trigger, `measuredSignature`, reacts to
        // ANY `n.measured.height` change — including the ones React Flow's
        // own `NodeResizer` fires continuously *while the user is actively
        // dragging its handle*, well before the drag ends and
        // `handleSaveLayout` gets a chance to persist real `x`/`y`/`width`/
        // `height` into `canvas.nodes` (only that write flips
        // `data.suggested` false, so it alone still reads `true` for the
        // drag's entire duration). Without this, resizing a brand-new,
        // still-`suggested` node fought this effect on every single frame:
        // it kept snapping the box back to autolayout's own computed
        // size/position mid-drag, undoing whatever the user had just
        // dragged to — confirmed directly (a fresh node's first-ever
        // resize visibly jittered/fought the cursor; a *second* resize,
        // once a real width/height had actually persisted from the first,
        // was smooth, since `data.suggested` was `false` for it by then).
        if (n.data.suggested && !touchedNodeIds.current.has(n.id)) {
          const box = boxes.get(n.id);
          const canvasNode = byId.get(n.id);
          if (!box || !canvasNode) return n;
          // `positionFor` handles a group member's box the same way the
          // canvas-load effect above does — this branch used to write
          // `box.x`/`box.y` straight back regardless, which was correct
          // for every node *except* a group member (whose `position` has
          // to stay relative to its parent once `parentId` is wired) —
          // silently double-counting the group's own offset the moment a
          // member's height was first measured (this effect's own
          // trigger) undid the canvas-load effect's correct relative
          // value.
          const { x, y } = positionFor(canvasNode, box, byId, boxes);
          const isGroup = n.data.nodeType === "group";
          // A group's own height always tracks its members' derived box.
          // A plain suggested node's is deliberately `undefined` while
          // unfolded (auto-measured from content — see the canvas-load
          // effect above) and `FOLDED_HEIGHT` while folded, computed fresh
          // from `isFolded` rather than carried over from `n.height`: that
          // used to just pass `n.height` through unfolded too, which is
          // fine *unless* it was last set to an explicit `FOLDED_HEIGHT` by
          // the canvas-load effect (any full canvas reload — e.g. creating
          // an unrelated node elsewhere — while this one happened to be
          // folded writes exactly that number). Unfolding afterward flipped
          // `data.folded` back to `false` here (so its body starts
          // rendering again) but left that stale explicit height in place,
          // clamping the box to its folded size regardless — the node's
          // fold toggle visibly changed, the body was back in the DOM, but
          // the box itself never grew to show it (TODO.canvas.md:
          // "Проблема с разворачиванием ноды при редактировании").
          const nextHeight = isGroup ? box.height : isFolded ? FOLDED_HEIGHT : undefined;
          const heightChanged = n.height !== nextHeight;
          if (
            n.position.x === x &&
            n.position.y === y &&
            n.width === box.width &&
            n.data.maxHeight === box.maxHeight &&
            n.data.folded === isFolded &&
            !heightChanged
          ) {
            return n;
          }
          return {
            ...n,
            position: { x, y },
            width: box.width,
            height: nextHeight,
            data: isGroup ? { ...n.data, folded: isFolded } : { ...n.data, maxHeight: box.maxHeight, folded: isFolded },
          };
        }
        // A real (authored/dragged) node never moves here — but its own
        // rendered height still needs to collapse to a compact header when
        // folded (and restore its authored height when unfolded), same
        // compact size `computeAutoLayout`'s own `sizeFor` already reserves
        // for this node's box, so a later auto-placed sibling reflows
        // consistently either way.
        if (n.data.folded === isFolded) return n;
        const canvasHeight = canvas.nodes.find((cn) => cn.id === n.id)?.height;
        return {
          ...n,
          height: isFolded ? FOLDED_HEIGHT : canvasHeight,
          data: { ...n.data, folded: isFolded },
        };
      }),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [canvas, varDecls, measuredSignature, foldedNodeIds, viewportHeight]);

  // Anchors the very first view on the root node's own top-left corner, a
  // fixed padding in from the canvas area's, at a fixed readable zoom (see
  // INITIAL_ZOOM) — instead of `fitView`'s content-fitted one (shrinks a
  // large document until its text is unreadable) or centering root (root
  // normally has nothing to its left/above, so centering it just wastes
  // the left half of the screen as empty canvas). Waits for both the flow
  // instance (`onInit`, below) and the root's own measured node (built
  // from `canvas` above) — whichever arrives second triggers this, so it
  // doesn't matter which one that is. Skipped entirely when this load is a
  // deep link (see `deepLinkNodeId`) — the effect further down centers on
  // the linked node instead, once `focusNode` exists to call.
  useEffect(() => {
    if (hasSetInitialView.current || !flowInstance || !canvas || deepLinkNodeId) return;
    if ((canvas.canvasVersion ?? 0) < openedAt.current) return;
    const root = canvas.nodes.find((n) => !n.parent);
    const rootNode = root && nodes.find((n) => n.id === root.id);
    if (!rootNode) return;
    hasSetInitialView.current = true;
    flowInstance.setViewport(
      {
        x: INITIAL_VIEW_PADDING_X - rootNode.position.x * INITIAL_ZOOM,
        y: INITIAL_VIEW_PADDING_Y - rootNode.position.y * INITIAL_ZOOM,
        zoom: INITIAL_ZOOM,
      },
      { duration: 0 },
    );
  }, [flowInstance, canvas, nodes, deepLinkNodeId]);

  // Toggling Edit mode shouldn't rebuild the whole graph (that would reset
  // any in-progress drag/selection) — just patch the flags every node
  // reads.
  //
  // Also re-wires `onRun`/`onKill`/`onToggleFold`: those close over
  // `handleRun`/`handleKill`/`toggleFold`, which in turn close over
  // `editMode`/`foldedNodeIds`/`canvas`/`flowInstance` (see `executeRun`
  // and `toggleFold`'s own doc comment). The *other* effect that builds
  // these closures only runs when `canvas` itself changes, not on an
  // Edit-mode toggle or a fold/unfold, so without refreshing them here
  // too, every already-rendered node's run button (or fold toggle) would
  // keep calling the stale pre-toggle closure — a run button quietly
  // running with the *old* `editMode` (never persisting, never reloading)
  // even though the toolbar now says "editing"; a fold toggle's own
  // closure permanently stuck thinking `foldedNodeIds` is whatever it was
  // on the very first canvas load (empty, before `resolveDefaultFold`
  // even ran) — harmless for the toggle itself (its `setFoldedNodeIds`
  // call uses the functional-updater form, immune to this), but exactly
  // the trap its own "did this just reveal a subtree wider than the
  // viewport" check fell into otherwise.
  useEffect(() => {
    setNodes((nds) =>
      nds.map((n) => ({
        ...n,
        data: {
          ...n.data,
          editMode,
          preparingBlocks: preparingRuns.filter(key => key.startsWith(`${n.id}::`)).map(key => key.slice(n.id.length + 2)),
          onRun: (blockName: string, withDeps: boolean) => handleRun(n.id, blockName, withDeps),
          onKill: (blockName: string) => handleKill(n.id, blockName),
          onRunTty: (blockName: string, withDeps: boolean, autoclose: boolean) =>
            handleRunTty(n.id, blockName, withDeps, autoclose),
          onToggleFold: () => toggleFold(n.id),
        },
      })),
    );
    // Both deletable-edge kinds' "×" (see DeletableEdge.tsx) is gated on
    // the same flag.
    setEdges((eds) =>
      eds.map((e) => (e.type === "extra" || e.type === "tree" ? { ...e, data: { ...e.data, editMode } } : e)),
    );
  }, [editMode, preparingRuns, setNodes, setEdges, handleRun, handleKill, handleRunTty, handleSubmitForm, toggleFold, load]);

  // Every node reachable without descending into a folded subtree, in
  // document (depth-first) order — the same order keyboard nav's j/k walks
  // (feature 5). The set derived from it is what's actually handed to React
  // Flow, filtered from `nodes`/`edges` rather than baked into that state
  // itself, so a fold toggle never has to rebuild (and thus reset the live
  // run state of) anything that stays visible.
  const visibleOrder = useMemo(
    () => (canvas ? visibleNodeIds(canvas, foldedNodeIds) : []),
    [canvas, foldedNodeIds],
  );
  const visibleNodeIdSet = useMemo(() => new Set(visibleOrder), [visibleOrder]);
  const visibleNodes = useMemo(() => nodes.filter((n) => visibleNodeIdSet.has(n.id)), [nodes, visibleNodeIdSet]);
  // An extra edge with an end hidden by a fold is lifted to the nearest
  // shown ancestor of that end (see `liftEdges`): a folded group keeps its
  // links, merged into one dashed arrow per pair of shown nodes.
  const visibleEdges = useMemo(() => {
    if (!canvas) return [];
    const { keep, lifted } = liftEdges(
      canvas,
      visibleNodeIdSet,
      edges.map((e) => ({ id: e.id, source: e.source, target: e.target, extra: e.type === "extra" })),
    );
    const keepSet = new Set(keep);
    const out = edges.filter((e) => keepSet.has(e.id));
    const byId = new Map(edges.map((e) => [e.id, e]));
    for (const g of lifted) {
      const first = byId.get(g.members[0])!;
      const single = g.members.length === 1;
      const base = (first.data ?? {}) as Record<string, unknown>;
      const titleOf = (id: string) => canvas.nodes.find((n) => n.id === id)?.title ?? id;
      out.push({
        id: `lift:${g.source}->${g.target}`,
        source: g.source,
        target: g.target,
        sourceHandle: "source-default",
        targetHandle: "target-default",
        type: "extra",
        markerEnd: single ? first.markerEnd : { type: MarkerType.ArrowClosed },
        markerStart: single ? first.markerStart : undefined,
        style: { stroke: single ? (first.style?.stroke as string | undefined) : undefined, strokeDasharray: "3 5", opacity: 0.8 },
        data: {
          editMode: false,
          editable: true,
          canDelete: false,
          title: "",
          label: single ? (base.label as string | undefined) ?? "" : `×${g.members.length}`,
          labelAt: undefined,
          color: single ? base.color : undefined,
          style: "dotted",
          arrowStart: single ? base.arrowStart : undefined,
          arrowEnd: single ? base.arrowEnd : undefined,
          sourceSide: undefined,
          targetSide: undefined,
          via: undefined,
          parallelOffset: 0,
          sourceOffset: 0,
          targetOffset: 0,
          liftedHiders: g.hiders,
          onLiftedOpen: () =>
            setFoldedNodeIds((prev) => {
              const next = new Set(prev);
              for (const h of g.hiders) next.delete(h);
              return next;
            }),
          liftedTitle: g.members
            .map((id) => {
              const o = byId.get(id)!;
              return `${titleOf(o.source)} → ${titleOf(o.target)}`;
            })
            .join("\n"),
        },
      });
    }
    return out;
  }, [canvas, edges, visibleNodeIdSet]);

  // Keyboard-driven focus (j/k/h/l/Enter, see the keydown effect below) —
  // deliberately separate from React Flow's own mouse-driven `selected`
  // (NodeResizer visibility, multi-select), so a keypress never silently
  // changes what's selected for resize/multi-op purposes. `nodeDepth`
  // mirrors the TUI's own per-row depth (`tree::TreeRow.depth`) — how many
  // `parent` hops from root, used by `h`'s "jump to the nearest preceding
  // row at depth-1" (no stored parent-pointer needed, same linear scan the
  // TUI's `collapse_or_to_parent` does over its own flat row list).
  const [focusedNodeId, setFocusedNodeId] = useState<string | null>(null);
  const nodeDepth = useMemo(() => {
    if (!canvas) return new Map<string, number>();
    return new Map(visibleOrder.map((id) => [id, pathTo(canvas, id).length]));
  }, [canvas, visibleOrder]);
  const focusNode = useCallback(
    (id: string) => {
      setFocusedNodeId(id);
      const rfNode = flowInstance?.getNode(id);
      if (flowInstance && rfNode) {
        const w = rfNode.measured?.width ?? rfNode.width ?? 280;
        const h = rfNode.measured?.height ?? rfNode.height ?? 160;
        flowInstance.setCenter(rfNode.position.x + w / 2, rfNode.position.y + h / 2, {
          zoom: flowInstance.getZoom(),
          duration: 400,
        });
      }
    },
    [flowInstance],
  );

  // One-time deep-link focus (see `deepLinkNodeId`): unfolds whatever
  // ancestors are hiding the target, then waits for its real position to
  // land in `nodes` before centering — same gap `revealAndFocus`'s own
  // comment describes (unfolding only flips `foldedNodeIds`; the node's
  // actual `x`/`y` is a render-or-two-later reflow away), worked around
  // here by just re-running this effect on every `nodes`/`foldedNodeIds`
  // change instead of computing the resulting layout up front — there's no
  // race to avoid, unlike `revealAndFocus`'s search-highlight case, since
  // nothing else is trying to move the camera at the same time.
  useEffect(() => {
    if ((canvas?.canvasVersion ?? 0) < openedAt.current) return;
    if (hasFocusedDeepLink.current || !deepLinkNodeId || !canvas || !flowInstance) return;
    if (!canvas.nodes.some((n) => n.id === deepLinkNodeId)) {
      hasFocusedDeepLink.current = true; // no such node — bad/stale link, give up quietly
      return;
    }
    const ancestors = pathTo(canvas, deepLinkNodeId).slice(0, -1);
    if (ancestors.some((id) => foldedNodeIds.has(id))) {
      setFoldedNodeIds((prev) => {
        const next = new Set(prev);
        for (const a of ancestors) next.delete(a);
        return next;
      });
      return; // wait for the reflow this triggers, then retry below
    }
    const rfNode = flowInstance.getNode(deepLinkNodeId);
    if (!rfNode) return; // not measured/positioned yet — retry on the next `nodes` update
    hasFocusedDeepLink.current = true;
    focusNode(deepLinkNodeId);
  }, [deepLinkNodeId, canvas, flowInstance, nodes, foldedNodeIds, focusNode]);

  // TODO.canvas.md: "Поиск" — search across every node's title/body text,
  // with a small floating bar to type a query and
  // step through matches. Deliberately plain substring/case-insensitive,
  // not fuzzy or regex — this is "find the node about X", not a query
  // language.
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchMatchIndex, setSearchMatchIndex] = useState(0);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  // Which node ids were folded *before* this search session touched
  // anything — captured once in `openSearch`, not updated as matches are
  // stepped through. `revealAndFocus` diffs against this to know which of
  // its own auto-unfolds are safe to fold back once they're no longer
  // needed for the current candidate (see its own comment). Closing search
  // deliberately never reads this to restore anything — the whole point is
  // that whatever's left open when the user stops stays open (see
  // `closeSearch`) — it's only reset to `null` there so the next `/`
  // session starts its own fresh baseline instead of reusing a stale one.
  const searchFoldSnapshotRef = useRef<Set<string> | null>(null);
  // One entry per *occurrence* of the query, not per matching node — a
  // node with the query three times in its body is three stops here, not
  // one, same as a browser's own Ctrl+F. `occurrence` is 0-based, counted
  // within this node's own `title` then `text`, in that order — the same
  // order `useSearchHighlight`'s DOM walk finds them in (title always
  // renders before body), which is what lets that node line this index up
  // with the right `Range` to scroll/pan to (see its own `occurrence`
  // read of `MeshNodeData.searchCurrentOccurrence`).
  const searchMatches = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!canvas || !q) return [];
    const matches: { nodeId: string; occurrence: number }[] = [];
    for (const n of canvas.nodes) {
      const count = countOccurrences(n.title.toLowerCase(), q) + countOccurrences(n.text.toLowerCase(), q);
      for (let occurrence = 0; occurrence < count; occurrence++) {
        matches.push({ nodeId: n.id, occurrence });
      }
    }
    return matches;
  }, [canvas, searchQuery]);
  // A query edit can shrink `searchMatches` out from under whatever index
  // was current — clamped here (once, as a render-time derivation) rather
  // than in every place that reads `searchMatchIndex`, same "one place
  // reconciles it" reasoning `focusedRenderNodes` already applies to
  // `focused`/`autoStartTitleEdit`.
  const clampedSearchMatchIndex =
    searchMatches.length === 0 ? 0 : Math.min(searchMatchIndex, searchMatches.length - 1);
  // Un-hides `id` first if it's inside a folded subtree (walking every
  // ancestor, not just its direct parent — a deeply nested match could sit
  // under several folded groups at once), then focuses/centers it.
  //
  // Also folds back any ancestor (or the previous candidate itself)
  // `searchFoldSnapshotRef` says was folded *before this search session
  // started* that isn't needed to keep `id` itself visible — so stepping
  // match-to-match doesn't leave a trail of every previously-visited
  // candidate's ancestors pinned open, only the current one's. A node the
  // user unfolded by hand (never in the snapshot) or that was already open
  // before search began is left alone either way; this only ever folds
  // back what search itself opened.
  //
  // `id` itself is unfolded right alongside its ancestors, not just them —
  // a node's own `folded` state hides its *own* body (see `canFold`'s own
  // comment: any non-title-only node folds by default, children or not),
  // independently of whether some ancestor is also hiding the node
  // wholesale. Without this, a match on a leaf that starts pre-folded
  // (the common case — `resolveDefaultFold` folds everything but the root
  // by default) got its ancestors opened and got focused/centered, but
  // stayed collapsed to a title-only row — centering on an empty box, no
  // body in sight.
  //
  // The centering half deliberately doesn't just unfold and then call
  // `focusNode` — `flowInstance.getNode(id)` (what `focusNode` reads)
  // wouldn't have a real position for `id` yet: unfolding only updates
  // `foldedNodeIds`, and the newly-revealed node's actual `x`/`y` is a
  // render-or-two-later `setNodes` away (the reflow effect reacting to
  // this same `foldedNodeIds` change) — same gap `toggleFold`'s own
  // camera-shift has to route around, and the same fix: compute the
  // *resulting* box directly via `computeAutoLayout` against the target
  // folded set, rather than wait on `nodes`/React Flow's own store to
  // catch up.
  const revealAndFocus = useCallback(
    (id: string) => {
      if (!canvas) return;
      setFocusedNodeId(id);
      const ancestors = pathTo(canvas, id).slice(0, -1);
      // pathTo is a run path: it omits the root, which can itself be folded.
      const rootId = findRoot(canvas)?.id;
      const toReveal = [...(rootId ? [rootId] : []), ...ancestors, id];
      const revealSet = new Set(toReveal);
      const snapshot = searchFoldSnapshotRef.current;
      const nextFolded = new Set(foldedNodeIds);
      let changed = false;
      if (snapshot) {
        for (const nodeId of snapshot) {
          if (!nextFolded.has(nodeId) && !revealSet.has(nodeId)) {
            nextFolded.add(nodeId);
            changed = true;
          }
        }
      }
      for (const a of toReveal) {
        if (nextFolded.delete(a)) changed = true;
      }
      if (changed) setFoldedNodeIds(nextFolded);
      // Deliberately no camera pan here (this used to `computeAutoLayout`
      // + `flowInstance.setCenter` on `id`'s own box) — MeshNode.tsx's
      // `useSearchHighlight`/`ensureRangeVisible` already does that, once
      // this node's own render commits, aimed at the *specific occurrence*
      // rather than the node's whole box. Two independent `setCenter`
      // calls racing (this one synchronous/right away, that one from a
      // `useEffect` a render later) used to fight each other — this one
      // reading `computeAutoLayout`'s stale internal position bookkeeping
      // while the other read the real, live DOM mid-animation — and could
      // land the camera on empty canvas roughly half the time. One camera
      // mover, not two.
    },
    [canvas, foldedNodeIds],
  );
  const gotoSearchMatch = useCallback(
    (delta: number) => {
      if (searchMatches.length === 0) return;
      const next = (clampedSearchMatchIndex + delta + searchMatches.length) % searchMatches.length;
      setSearchMatchIndex(next);
      // Stepping between two occurrences *within the same node* (a query
      // that appears more than once in one body) calls this with the same
      // `nodeId` as last time — `revealAndFocus` itself has nothing left
      // to do then (already unfolded/focused/centered), but the
      // `data.searchCurrentOccurrence` derivation below still changes,
      // which is what actually moves `useSearchHighlight`'s scroll/pan
      // target on to the next occurrence.
      revealAndFocus(searchMatches[next].nodeId);
    },
    [searchMatches, clampedSearchMatchIndex, revealAndFocus],
  );
  const openSearch = useCallback(() => {
    // Baseline for `revealAndFocus`'s fold-back logic — must be captured
    // here, before anything about this search session has had a chance to
    // unfold a single node.
    searchFoldSnapshotRef.current = new Set(foldedNodeIds);
    setSearchOpen(true);
    // Runs after this render commits the now-mounted `<input>` (the
    // search bar only renders it once `searchOpen` is true) — a plain
    // synchronous `.focus()` call right here would still be targeting
    // last render's DOM (or nothing, on the very first open).
    requestAnimationFrame(() => searchInputRef.current?.focus());
  }, [foldedNodeIds]);
  const closeSearch = useCallback(() => {
    // Deliberately doesn't restore `searchFoldSnapshotRef` here — whatever
    // fold state search leaves behind when the user stops stays as-is
    // (see the ref's own comment). Just clears the snapshot so the next
    // `/` starts its own fresh baseline instead of reusing this one.
    searchFoldSnapshotRef.current = null;
    setSearchOpen(false);
  }, []);

  useEffect(() => {
    function isEditableTarget(el: Element | null): boolean {
      if (!(el instanceof HTMLElement)) return false;
      if (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.isContentEditable) return true;
      // Monaco 0.53's real typing surface, when the browser supports the
      // EditContext API (Chromium-based — VS Code's webview among them),
      // is `.native-edit-context`, a plain `<div>` with neither of the
      // checks above (see NodeTextEditor.tsx's own `nokey` comment for the
      // same gap in React Flow's built-in key handling) — so j/k/h/l
      // leaked through as canvas navigation while typing in either Monaco
      // instance (the per-node body editor or the whole-document source
      // editor) instead of being ignored like any other text input.
      // `.monaco-editor` is Monaco's own stable root class regardless of
      // which internal input strategy it picked, so this covers the
      // EditContext div and its older textarea-based fallback alike.
      return el.closest(".monaco-editor") !== null;
    }
    function onKeyDown(e: KeyboardEvent) {
      if (isEditableTarget(document.activeElement)) return;
      // Any modal/dialog open — keys here are for whatever it's showing,
      // not canvas navigation. Belt-and-suspenders alongside the
      // activeElement check above, since not every dialog necessarily
      // focuses an input (e.g. a plain confirm dialog).
      if (
        sourceMode ||
        canvasDocumentMode ||
        settingsNodeId ||
        ttySession ||
        varsModal ||
        configureVars ||
        runConfirmation ||
        deleteConfirmNodeId ||
        reparentPromptNodeId ||
        expandedNodeId ||
        autoLayoutConfirmOpen ||
        resetSessionConfirmOpen ||
        searchOpen
      ) {
        return;
      }
      // Same convention Slack/GitHub use for "focus the search box" — `/`
      // is otherwise unbound in this canvas-nav scheme (j/k/h/l/arrows/
      // Enter/Tab), so it never collides with anything above.
      if (e.key === "/") {
        e.preventDefault();
        openSearch();
        return;
      }
      // Standard cross-app convention (Docs/Figma/VS Code): Cmd/Ctrl-Z to
      // undo, Cmd/Ctrl-Shift-Z to redo — `e.code` (physical key), not
      // `e.key`, same layout-independence reasoning as j/k/h/l below. Always
      // calls through regardless of `canUndo`/`canRedo` (no need to thread
      // either into this effect's own dependency array): a stale keypress
      // just before either flips false lands as `handleUndo`/`handleRedo`'s
      // own harmless no-op, not a stale/wrong action. Gated on `editMode`
      // though, same as the toolbar buttons themselves — undoing/redoing
      // still mutates the shared document, which read-only mode's own
      // contract says a client can't do until "Edit" is clicked.
      if (editMode && (e.metaKey || e.ctrlKey) && e.code === "KeyZ") {
        e.preventDefault();
        if (e.shiftKey) handleRedo();
        else handleUndo();
        return;
      }
      if (documentNodeId || visibleOrder.length === 0) return;

      // `e.code` (the physical key position, e.g. "KeyJ" for whatever key
      // sits where a QWERTY "j" would) rather than `e.key` (the character
      // that key actually produces under the *active* layout) — on a
      // Cyrillic layout, the physical j/k/h/l keys produce "о"/"л"/"р"/"д",
      // not "j"/"k"/"h"/"l", so checking `e.key` here silently never
      // matched for anyone not on a Latin layout. Arrow keys and Enter
      // have no such ambiguity (`e.code`'s "ArrowDown"/"Enter" already
      // match `e.key`'s), so those still read `e.key` for clarity.
      const isDown = e.code === "KeyJ" || e.key === "ArrowDown";
      const isUp = e.code === "KeyK" || e.key === "ArrowUp";
      const isRight = e.code === "KeyL" || e.key === "ArrowRight";
      const isLeft = e.code === "KeyH" || e.key === "ArrowLeft";

      if (isDown || isUp) {
        e.preventDefault();
        const delta = isDown ? 1 : -1;
        const currentIndex = focusedNodeId ? visibleOrder.indexOf(focusedNodeId) : -1;
        const nextIndex = Math.min(Math.max(currentIndex + delta, 0), visibleOrder.length - 1);
        focusNode(visibleOrder[nextIndex]);
        return;
      }
      if (!focusedNodeId) return;
      // Whether the focused node supports folding at all (see `canFold`)
      // — every node except an already-title-only one with no children,
      // where folding could neither change its own row nor hide any
      // subtree, so there's nothing for h/Enter to actually do.
      const focusedNode = canvas?.nodes.find((n) => n.id === focusedNodeId);
      const foldable = focusedNode ? canFold(focusedNode, parentIdSet) : false;
      if (isRight) {
        if (foldedNodeIds.has(focusedNodeId)) {
          e.preventDefault();
          toggleFold(focusedNodeId);
        }
        return;
      }
      if (isLeft) {
        // Any foldable node can be folded, not just ones with children
        // (see MeshNode.tsx's `FoldToggle`) — `h` folds the focused node
        // first; pressed again once it's already folded (nothing left to
        // collapse here), or on a node that was never foldable to begin
        // with, it falls through to jumping up to the parent instead, same
        // as the TUI's own `collapse_or_to_parent`.
        if (foldable && !foldedNodeIds.has(focusedNodeId)) {
          e.preventDefault();
          toggleFold(focusedNodeId);
          return;
        }
        const depth = nodeDepth.get(focusedNodeId);
        if (depth === undefined || depth === 0) return;
        const currentIndex = visibleOrder.indexOf(focusedNodeId);
        for (let i = currentIndex - 1; i >= 0; i--) {
          if (nodeDepth.get(visibleOrder[i]) === depth - 1) {
            e.preventDefault();
            focusNode(visibleOrder[i]);
            break;
          }
        }
        return;
      }
      if (e.key === "Enter" && foldable) {
        e.preventDefault();
        toggleFold(focusedNodeId);
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    focusedNodeId,
    visibleOrder,
    nodeDepth,
    foldedNodeIds,
    focusNode,
    toggleFold,
    canvas,
    parentIdSet,
    sourceMode,
    settingsNodeId,
    ttySession,
    varsModal,
    configureVars,
    runConfirmation,
    deleteConfirmNodeId,
    reparentPromptNodeId,
    expandedNodeId,
    autoLayoutConfirmOpen,
    resetSessionConfirmOpen,
    searchOpen,
    openSearch,
    handleUndo,
    handleRedo,
    editMode,
    documentNodeId,
    canvasDocumentMode,
  ]);
  // Trimmed once here, not read fresh off `searchQuery` state inside the
  // map below — `useMemo`'s own dependency array needs a primitive it can
  // actually compare across renders, and every node's `data.searchQuery`
  // should carry the exact same already-trimmed string a keystroke-by-
  // keystroke `.trim()` inside the callback would otherwise recompute
  // identically N times over, once per visible node.
  const trimmedSearchQuery = searchOpen ? searchQuery.trim() : "";
  // Which occurrence *within its own node* the current search match is —
  // read by that node's own `useSearchHighlight` to scroll/pan to the
  // right one, not just always the first (see MeshNodeData.searchCurrentOccurrence's
  // own doc comment). `undefined` outside active search navigation, and
  // also right after a plain (non-search) focus change lands on some
  // other node than the current match — `focusedNodeId` drives both, and
  // this only means something when they agree.
  const currentSearchOccurrence =
    searchOpen && searchMatches.length > 0 && searchMatches[clampedSearchMatchIndex].nodeId === focusedNodeId
      ? searchMatches[clampedSearchMatchIndex].occurrence
      : undefined;
  // Every non-root ancestor of a node with a running (or failed) block,
  // so a folded parent still shows the spinner/failed badge for whatever's
  // going on underneath it — same rule as the TUI's `render_tree`. Walks the
  // canvas's own structural parents (not just visible ones), and stops
  // before the root.
  const { runningAncestors, failedAncestors } = useMemo(() => {
    const parentOf = new Map<string, string | undefined>();
    canvas?.nodes.forEach((n) => parentOf.set(n.id, n.parent));
    const running = new Set<string>();
    const failed = new Set<string>();
    const mark = (set: Set<string>, id: string) => {
      let cur = parentOf.get(id);
      while (cur !== undefined && parentOf.get(cur) !== undefined && !set.has(cur)) {
        set.add(cur);
        cur = parentOf.get(cur);
      }
    };
    for (const n of nodes) {
      const blocks = Object.values(n.data.liveBlocks);
      if (blocks.some((lb) => lb.status === "running")) mark(running, n.id);
      if (failedRunNodes.has(n.id)) mark(failed, n.id);
    }
    return { runningAncestors: running, failedAncestors: failed };
  }, [canvas, nodes, failedRunNodes]);
  // The group panel draws `nodes` itself, so it needs the nodes' own marks.
  const panelNodes = useMemo(
    () => nodes.map((n) => (failedRunNodes.has(n.id) ? { ...n, data: { ...n.data, failed: true } } : n)),
    [nodes, failedRunNodes],
  );
  const focusedRenderNodes = useMemo(
    () =>
      visibleNodes.map((n) => {
        const focused = n.id === focusedNodeId;
        const autoStartTitleEdit = n.id === autoStartTitleEditNodeId;
        const descendantRunning = runningAncestors.has(n.id);
        const descendantFailed = failedAncestors.has(n.id);
        const failed = failedRunNodes.has(n.id);
        if (
          (n.data.descendantRunning ?? false) === descendantRunning &&
          (n.data.descendantFailed ?? false) === descendantFailed &&
          (n.data.failed ?? false) === failed &&
          (n.data.focused ?? false) === focused &&
          (n.data.autoStartTitleEdit ?? false) === autoStartTitleEdit &&
          (n.data.searchQuery ?? "") === trimmedSearchQuery &&
          (n.data.searchCurrentOccurrence ?? undefined) === currentSearchOccurrence
        ) {
          return n;
        }
        return {
          ...n,
          data: {
            ...n.data,
            descendantRunning,
            descendantFailed,
            failed,
            focused,
            autoStartTitleEdit,
            onAutoStartTitleEditConsumed: handleAutoStartTitleEditConsumed,
            searchQuery: trimmedSearchQuery,
            searchCurrentOccurrence: currentSearchOccurrence,
          },
        };
      }),
    [
      visibleNodes,
      focusedNodeId,
      autoStartTitleEditNodeId,
      handleAutoStartTitleEditConsumed,
      trimmedSearchQuery,
      currentSearchOccurrence,
      runningAncestors,
      failedAncestors,
      failedRunNodes,
    ],
  );

  const settingsNode = useMemo(
    () => canvas?.nodes.find((n) => n.id === settingsNodeId),
    [canvas, settingsNodeId],
  );

  const expandedNode = useMemo(() => nodes.find((n) => n.id === expandedNodeId), [nodes, expandedNodeId]);

  const deleteConfirmNode = useMemo(
    () => canvas?.nodes.find((n) => n.id === deleteConfirmNodeId),
    [canvas, deleteConfirmNodeId],
  );
  const deleteConfirmChildCount = useMemo(
    () => (deleteConfirmNode ? (canvas?.nodes.filter((n) => n.parent === deleteConfirmNode.id).length ?? 0) : 0),
    [canvas, deleteConfirmNode],
  );

  const reparentPromptNode = useMemo(
    () => canvas?.nodes.find((n) => n.id === reparentPromptNodeId),
    [canvas, reparentPromptNodeId],
  );

  // Ids of nodes the user has actually dragged/resized (this session) —
  // `handleSaveLayout` only ever persists a position/size for a node that's
  // either already real (not `suggested`) or in this set, so dragging one
  // node doesn't silently bake every *other*, still-auto-placed node's
  // suggested position into the file as if it were authored data.
  const touchedNodeIds = useRef<Set<string>>(new Set());

  // Set (by `onNodesChangeAndMark`, below) the instant a drag/resize
  // *finishes* — checked by the effect right after `handleSaveLayout`,
  // which actually persists. A ref, not state: setting it doesn't need to
  // trigger a render, only to be seen by that effect once `nodes` itself
  // updates (see its own comment for why the save can't just happen
  // synchronously here).
  const layoutGestureEnded = useRef(false);

  const onNodesChangeAndMark: typeof onNodesChange = useCallback(
    (changes) => {
      // Dragging a group used to have nothing of its own to persist (its
      // box was always re-derived from its members) and needed a manual
      // delta rewrite of every descendant to move along with it. Neither
      // is true anymore: group members are wired with React Flow's own
      // `parentId` (see the node-building effect above), which moves them
      // with their parent natively, and a group's own dragged position is
      // now real, persistable data in its own right (see
      // `handleSaveLayout`) — so `changes` needs no synthesis here at all,
      // just the same touched/dirty/gesture-end bookkeeping every other
      // node's drag already gets.
      onNodesChange(changes);
      // React Flow also emits a `dimensions` change for every node purely
      // from its own passive remeasurement (e.g. right after `setNodes`
      // replaces the array with fresh object references — precisely what
      // the layout auto-save's own canvas-reload does) — those never carry
      // a `resizing` field, unlike one actually driven by dragging
      // `NodeResizer`'s handle. Same for `position` changes: only a real
      // drag carries `dragging`.
      const isUserDriven = (c: (typeof changes)[number]) =>
        (c.type === "position" && c.dragging !== undefined) ||
        (c.type === "dimensions" && c.resizing !== undefined);
      // The *last* event of a drag/resize carries `dragging: false` /
      // `resizing: false` specifically — every event before that (while
      // the gesture is still in progress) has it `true`. Saving on every
      // intermediate one would be pointless (the position/size is about to
      // change again immediately) — only the final value, once the user
      // actually lets go, is worth persisting.
      const isGestureEnd = (c: (typeof changes)[number]) =>
        (c.type === "position" && c.dragging === false) ||
        (c.type === "dimensions" && c.resizing === false);
      let touched = false;
      for (const c of changes) {
        if (isUserDriven(c) && "id" in c) {
          fitSizedNodeIds.current.delete(c.id);
          touchedNodeIds.current.add(c.id);
          touched = true;
        }
        if (isGestureEnd(c)) layoutGestureEnded.current = true;
      }
      if (touched) setDirty(true);
    },
    [onNodesChange],
  );
  fitNodeSizeRef.current = (id, size) => {
    onNodesChangeAndMark([{ id, type: "dimensions", dimensions: size, resizing: false, setAttributes: true }]);
    fitSizedNodeIds.current.add(id);
    setNodes(current => current.map(node => node.id === id
      ? { ...node, data: { ...node.data, maxHeight: undefined, fixedSize: true, fixedHeight: size.height } } : node));
  };

  // Intercepts a "remove" change (Backspace/Delete with an edge selected)
  // for either deletable-edge kind, persisting server-side instead of
  // forwarding it to React Flow's own local state — the subsequent canvas
  // reload is what actually drops it from `edges`, keeping the file the
  // single source of truth. Every structural edge is selectable now (its
  // label is editable regardless of whether it's also deletable — see its
  // own `canDelete`), so Backspace on one with nothing to promote in its
  // place *does* reach here — `requestReparentEdge` itself is what no-ops
  // on an empty candidate list, not this filter.
  const onEdgesChangeAndPersist: typeof onEdgesChange = useCallback(
    (changes) => {
      const toForward = changes.filter((change) => {
        if (change.type !== "remove") return true;
        const edge = edges.find((e) => e.id === change.id);
        if (edge?.type === "extra") {
          removeExtraEdge(edge.target, edge.source);
          return false;
        }
        if (edge?.type === "tree") {
          requestReparentEdge(edge.target);
          return false;
        }
        return true;
      });
      if (toForward.length > 0) onEdgesChange(toForward);
    },
    [edges, onEdgesChange, removeExtraEdge, requestReparentEdge],
  );

  const handleSaveLayout = useCallback(async () => {
    if (!canvas) return;
    // A group's *size* is always derived (see `layoutGroups`) — never
    // treat it as authored data to persist. Its own *position*, though, is
    // a real anchor now (see SPEC.md) — persisted exactly like any other
    // node's, but only once it's actually been dragged this session
    // (`touchedNodeIds`; a group is never `suggested`, so it'd otherwise
    // always look "touched enough" to save). Every non-group node keeps
    // the same rule as before: skip one that's still showing its
    // server-suggested position/size and that the user hasn't actually
    // touched — dragging one node shouldn't silently pin every other,
    // still-auto-placed node's suggested box into the file as if it were
    // real authored data. React Flow positions group members relative to
    // the visible frame, while saved x/y are relative to the group's
    // logical anchor. A group's own saved x/y similarly refer to its
    // anchor, not the padded frame's top-left corner.
    const layoutBoxes = computeAutoLayout({
      canvas,
      viewportWidth: viewportWidthRef.current,
      viewportHeight: viewportHeightRef.current,
      measuredHeight: (id) => measuredHeightsRef.current.get(id),
      foldedNodeIds,
    });
    const canvasById = new Map(canvas.nodes.map((n) => [n.id, n]));
    const canvasPosition = (n: Node<MeshNodeData>) => {
      const ownBox = layoutBoxes.get(n.id);
      const parent = canvasById.get(canvasById.get(n.id)?.parent ?? "");
      const parentBox = parent?.type === "group" ? layoutBoxes.get(parent.id) : undefined;
      const ownOffsetX = n.data.nodeType === "group" ? (ownBox?.anchorX ?? ownBox?.x ?? 0) - (ownBox?.x ?? 0) : 0;
      const ownOffsetY = n.data.nodeType === "group" ? (ownBox?.anchorY ?? ownBox?.y ?? 0) - (ownBox?.y ?? 0) : 0;
      const parentOffsetX = parentBox ? (parentBox.anchorX ?? parentBox.x) - parentBox.x : 0;
      const parentOffsetY = parentBox ? (parentBox.anchorY ?? parentBox.y) - parentBox.y : 0;
      return {
        x: n.position.x + ownOffsetX - parentOffsetX,
        y: n.position.y + ownOffsetY - parentOffsetY,
      };
    };
    // Only what this tab itself dragged or resized goes to the server: a
    // node it merely shows (its saved position already in the file, or
    // still auto-placed) is left alone, so a drag here can't write this
    // tab's possibly out-of-date copy of some other node back.
    const layout = new Map(
      nodes
        .filter((n) => touchedNodeIds.current.has(n.id))
        .map((n) => {
          const position = canvasPosition(n);
          // Fitting changes size only: retain the corner and the unchanged
          // dimension exactly, including an authored value off the grid.
          const snap = fitSizedNodeIds.current.has(n.id) ? (value: number) => value : snapToGrid;
          return [
            n.id,
            {
              x: snap(position.x),
              y: snap(position.y),
              width: n.data.nodeType === "group" || n.width === undefined ? undefined : snap(n.width),
              height: n.data.nodeType === "group" || n.height === undefined ? undefined : snap(n.height),
            },
          ] as const;
        }),
    );
    const boxes: NodeBox[] = [...layout].map(([id, box]) => ({ id, ...box }));
    // For every node *not* in `layout` above (still fully auto this save),
    // pass along where it's currently actually drawn as a same-request-only
    // sort hint (see `saveLayout`'s own doc comment) — lets a sibling that
    // *is* being positioned this save slot in among them by where it
    // visually landed, rather than always sorting before all of them.
    const layoutHints: Record<string, { x: number; y: number }> = {};
    for (const n of nodes) {
      if (layout.has(n.id)) continue;
      layoutHints[n.id] = canvasPosition(n);
    }
    try {
      await saveLayout(boxes, layoutHints);
      // Re-fetch rather than `setCanvas(updated)`: `updated` only carries
      // the positions/sizes this client already knew about, but saving can
      // shift server-computed values it didn't — most importantly every
      // group's box, always re-derived from its members' *new* positions
      // (see layout.rs) and never itself part of `updated`'s patched
      // fields. Skipping this was why a group's box used to sit stale until
      // a full page reload, however much its members grew or shrank.
      const fresh = await fetchCanvas();
      setCanvas(fresh);
      setDirty(false);
    } catch (e) {
      setError(String(e));
    }
  }, [canvas, nodes, foldedNodeIds]);

  // Auto-saves layout (position/size), but only once a drag/resize
  // actually *finishes* — not, e.g., 800ms after the last intermediate
  // frame, which would still fire mid-gesture for anything but a very
  // quick flick. `onNodesChangeAndMark` sets `layoutGestureEnded` the
  // instant it sees that final event; this effect can't just save
  // synchronously right there, though, since `onNodesChange` updates
  // `nodes` asynchronously — reading `nodes` in the same call would still
  // see the *previous* position. Depending on `nodes` here means this only
  // ever runs after that update has actually committed, so the save
  // reads the true final value.
  useEffect(() => {
    if (!layoutGestureEnded.current) return;
    layoutGestureEnded.current = false;
    handleSaveLayout();
  }, [nodes, handleSaveLayout]);

  // Aggregate pass/fail across every embedded constraint fence's most
  // recently evaluated status (see `ConstraintStatusDto`), across every
  // node — `null` when the document has none at all, so the toolbar badge
  // below can render nothing rather than a vacuous "0/0".
  const constraintStats = useMemo(() => {
    if (!canvas) return null;
    const results = canvas.nodes.flatMap((n) => n.constraintResults ?? []);
    if (results.length === 0) return null;
    const failed = results.filter((r) => !r.ok).length;
    return { total: results.length, failed };
  }, [canvas]);

  // A form's Send is refused server-side while a foreground run is in
  // progress (see `ForegroundRunContext`); this is what greys it out. Only
  // what this tab already tracks — a run started elsewhere shows up once
  // `"runs-changed"`/`"run-started"` bring it in, and the server's `409`
  // remains the backstop.
  const foregroundRunInProgress = useMemo(
    () =>
      liveTtySessions.length > 0 ||
      nodes.some((n) =>
        Object.values(n.data.liveBlocks ?? {}).some(
          (b) => b.status === "queued" || b.status === "running",
        ),
      ),
    [nodes, liveTtySessions],
  );

  // A group root has no card, so its title (the document's name) goes in the
  // toolbar instead; an ordinary root shows it on its own card.
  const boardTitle = useMemo(() => {
    const root = canvas ? findRoot(canvas) : undefined;
    return root?.type === "group" ? root.title : undefined;
  }, [canvas]);

  const toolbar = useMemo(
    () => (
      <ResponsiveToolbar>
        <strong>meshfox</strong>
        {boardTitle && (
          <span className="toolbar-board-title" title={boardTitle}>
            {boardTitle}
          </span>
        )}
        {editMode && (
          <>
            <button
              type="button"
              className="deps-toggle"
              onClick={handleUndo}
              disabled={!canUndo}
              title="Undo the last edit to this document (Cmd/Ctrl-Z) — any client, not just this tab"
            >
              ↶ undo
            </button>
            <button
              type="button"
              className="deps-toggle"
              onClick={handleRedo}
              disabled={!canRedo}
              title="Redo (Cmd/Ctrl-Shift-Z)"
            >
              ↷ redo
            </button>
            <button
              type="button"
              className="deps-toggle"
              onClick={() => {
                setHistoryPanelOpen(true);
                refreshHistory();
              }}
              title="Show the edit history and jump to any past point"
            >
              🕘 history
            </button>
          </>
        )}
        {workerNoExec && (
          <span className="mode-badge" title={NO_EXEC_MESSAGE}>
            noexec
          </span>
        )}
        {editMode && (
          <>
            <span className="mode-badge mode-badge-edit">editing</span>
            {dirty && <span className="saving-indicator">saving layout…</span>}
            <button
              className={sourceMode ? "deps-toggle deps-toggle-active" : "deps-toggle"}
              onClick={() => setSourceMode((s) => !s)}
              title="Edit the document's raw Markdown source directly"
            >
              {sourceMode ? "Canvas" : "Source"}
            </button>
            <button
              className="deps-toggle"
              onClick={() => setAutoLayoutConfirmOpen(true)}
              title="Clear every node's stored position and size, reverting to auto-placed"
            >
              Auto-layout
            </button>
            <button
              className="deps-toggle"
              onClick={() => setDocumentOptionsOpen(true)}
              title="Document-wide settings (see SPEC.md's Options) — e.g. whether the canvas opens with everything expanded by default"
            >
              ⚙ options
            </button>
            <button
              className="toolbar-primary"
              onClick={() => setEditMode(false)}
              disabled={sourceMode && sourceDirty}
              title={sourceMode && sourceDirty ? "Save or discard source changes first" : undefined}
            >
              done
            </button>
          </>
        )}
        {!editMode && workerReadOnly && (
          <span
            className="mode-badge"
            title="This canvas is served read-only (not writable, or started with --read-only) — changes cannot be saved"
          >
            read-only
          </span>
        )}
        {!editMode && !workerReadOnly && <button onClick={() => setEditMode(true)}>Edit</button>}
        {!editMode && !documentNodeId && (
          <button
            className={documentMode ? "toolbar-primary deps-toggle deps-toggle-active" : "toolbar-primary deps-toggle"}
            onClick={() => {
              if (!documentMode) closeSearch();
              setDocumentModeChoice(!documentMode);
            }}
            aria-pressed={documentMode}
            title="Read the whole canvas as one flat document, with connections as links instead of arrows"
          >
            {documentMode ? "Canvas" : "Document"}
          </button>
        )}
        {hasConfigurableVars !== false && !workerNoExec && !workerReadOnly && (
          <button
            className="deps-toggle"
            onClick={handleConfigure}
            disabled={hasConfigurableVars === null || configureLoading}
            aria-busy={hasConfigurableVars === null || configureLoading}
            title="Interactively resolve every declared meshfox:var and save the answers (see SPEC.md's Variables) — same as `meshfox configure`"
          >
            {hasConfigurableVars === null || configureLoading ? (
              <>
                <span className="toolbar-spinner" aria-hidden="true" /> configuring…
              </>
            ) : (
              "⚙ configure"
            )}
          </button>
        )}
        {!workerNoExec && (
          <button
            className="deps-toggle"
            onClick={() => setResetSessionConfirmOpen(true)}
            title="Forget which blocks already ran, so the next ⛓ run chain re-runs every dependency; also deletes @tmp and forgets node-scoped and ephemeral answers"
          >
            ↺ reset session
          </button>
        )}
        <button
          className={searchOpen ? "toolbar-search deps-toggle deps-toggle-active" : "toolbar-search deps-toggle"}
          onClick={() => (searchOpen ? closeSearch() : openSearch())}
          disabled={sourceMode || canvasDocumentMode}
          title={
            sourceMode
              ? "Source mode has its own search (the editor's own Ctrl/Cmd-F)"
              : canvasDocumentMode
                ? "Document mode is a plain page — use the browser's own find (Ctrl/Cmd-F)"
                : "Search every node's title/body (or press /)"
          }
        >
          🔍 search
        </button>
        {sessionResetJustNow && <span className="saving-indicator">session reset</span>}
        {error && <span className="error">{error}</span>}
        <button
          className="deps-toggle theme-toggle"
          onClick={cycleTheme}
          title="Cycle the color theme: follow the OS, or pin light/dark regardless of it"
        >
          {themePreference === "system" ? "Theme: Auto" : themePreference === "light" ? "Theme: Light" : "Theme: Dark"}
        </button>
      </ResponsiveToolbar>
    ),
    [
      boardTitle,
      editMode,
      sourceMode,
      documentMode,
      documentNodeId,
      canvasDocumentMode,
      sourceDirty,
      dirty,
      error,
      hasConfigurableVars,
      handleConfigure,
      configureLoading,
      themePreference,
      cycleTheme,
      handleResetSession,
      sessionResetJustNow,
      searchOpen,
      openSearch,
      closeSearch,
      canUndo,
      canRedo,
      handleUndo,
      handleRedo,
      refreshHistory,
    ],
  );

  const edgeGeometry = useMemo(
    () => withEdgeGeometry(focusedRenderNodes, visibleEdges),
    [focusedRenderNodes, visibleEdges],
  );
  const documentNode = documentNodeId ? focusedRenderNodes.find(n => n.id === documentNodeId) : undefined;
  const routeRenderNodes = edgeGeometry.nodes;
  const routedVisibleEdges = edgeGeometry.edges;
  const onRouteNodesChange: typeof onNodesChange = useCallback(changes => {
    const offsets = new Map(routeRenderNodes.map((node, index) => [node.id, {
      x: edgeGeometry.layoutNodes[index].position.x - node.position.x,
      y: edgeGeometry.layoutNodes[index].position.y - node.position.y,
    }]));
    onNodesChangeAndMark(changes.map(change => {
      if (change.type !== "position" || !change.position) return change;
      const offset = offsets.get(change.id);
      return offset ? { ...change, position: { x: change.position.x + offset.x, y: change.position.y + offset.y } } : change;
    }));
  }, [edgeGeometry, routeRenderNodes, onNodesChangeAndMark]);

  const activityItems = useMemo(() => {
    const owned = new Set(activities.filter(activityIsLive).flatMap(a => a.addresses));
    const discovered: RunActivity[] = [];
    const ttyKeys = new Set(liveTtySessions.map(a => `${a.nodeId}::${a.block}`));
    discovered.push(...discoverRunningBlocks(nodes, activities, owned, ttyKeys));
    for (const tty of liveTtySessions) {
      const key = `${tty.nodeId}::${tty.block}`;
      // A delayed /api/runs snapshot must not resurrect a tty whose
      // foreground stream already reported its final outcome.
      const ttyStartedAt = tty.startedAt ? Date.parse(tty.startedAt) : undefined;
      if (owned.has(key) || activities.some(a => a.endedAt !== undefined && a.addresses.includes(key)
        && (ttyStartedAt === undefined || ttyStartedAt <= a.endedAt))) continue;
      discovered.push({ key, target: { nodeId: tty.nodeId, block: tty.block },
        current: { nodeId: tty.nodeId, block: tty.block }, phase: "interactive",
        startedAt: ttyStartedAt ?? Date.now() - tty.uptimeMs, stepStartedAt: ttyStartedAt ?? Date.now() - tty.uptimeMs, addresses: [key] });
    }
    return [...activities, ...discovered];
  }, [activities, nodes, liveTtySessions]);
  // Retain outcomes only for external runs actually observed live in this tab,
  // never turn restored history into a new completion notification.
  const previousActivities = useRef<RunActivity[]>([]);
  useEffect(() => {
    const keys = new Set(activityItems.map(a => a.key));
    const owned = new Set(activityItems.filter(a => a.key.startsWith("local:") && activityIsLive(a)).flatMap(a => a.addresses));
    for (const old of previousActivities.current) {
      if (old.key.startsWith("local:") || keys.has(old.key) || owned.has(old.key)) continue;
      const value = nodes.find(n => n.id === old.target.nodeId)?.data.liveBlocks[old.target.block];
      if (value?.status !== "done" && value?.status !== "killed") continue;
      setExternalResult({ ...old, current: undefined, stepStartedAt: undefined, endedAt: Date.now(),
        exitCode: value.exitCode, phase: value.status === "killed" ? "killed" : value.exitCode === 0 ? "completed" : "failed" });
    }
    previousActivities.current = activityItems;
  }, [activityItems, nodes]);
  const [activityFocus, setActivityFocus] = useState<string | null>(null);
  useEffect(() => {
    if (!activityFocus || !visibleNodeIdSet.has(activityFocus) || !flowInstance?.getNode(activityFocus)) return;
    focusNode(activityFocus);
    setActivityFocus(null);
  }, [activityFocus, nodes, focusNode, visibleNodeIdSet, flowInstance]);

  if (serverGone) {
    return (
      <div className="server-gone">
        <p>meshfox: the server has stopped.</p>
        <p>You can close this tab.</p>
      </div>
    );
  }

  return (
    <FileRefreshContext.Provider value={fileRefreshTick}>
    <ForegroundRunContext.Provider value={foregroundRunInProgress}>
    <div className="app app-with-activity">
      {toolbar}
      <div className="canvas-area">
        <CanvasView
          sourceMode={sourceMode}
          documentNode={documentNode}
          documentList={
            canvasDocumentMode && canvas ? (
              <CanvasDocumentView
                canvasNodes={canvas.nodes}
                dataById={new Map(nodes.map((n) => [n.id, n.data]))}
                initialSectionId={deepLinkNodeId}
              />
            ) : null
          }
          source={
            <CanvasSourceEditor
              initialInclude={sourceInitialInclude}
              onSaved={handleSourceSaved}
              onClose={() => setSourceMode(false)}
              onDirtyChange={setSourceDirty}
            />
          }
          flow={
          <ReactFlow
            nodes={routeRenderNodes}
            edges={routedVisibleEdges}
            onNodesChange={onRouteNodesChange}
            onEdgesChange={onEdgesChangeAndPersist}
            onConnect={handleConnect}
            // A lifted edge (a link into a folded group, see `visibleEdges`)
            // opens the folded groups it hides, showing the real edges.
            onEdgeClick={(_, edge) => {
              const hiders = (edge.data as { liftedHiders?: string[] } | undefined)?.liftedHiders;
              if (!hiders?.length) return;
              setFoldedNodeIds((prev) => {
                const next = new Set(prev);
                for (const h of hiders) next.delete(h);
                return next;
              });
            }}
            onInit={setFlowInstance}
            nodeTypes={nodeTypes}
            edgeTypes={edgeTypes}
            // Without this, the Controls/MiniMap panels stay on React
            // Flow's light-mode colors (near-white button background,
            // `color: inherit`) even when the OS is in dark mode, which
            // resolves `inherit` to this app's light `--fg` text color —
            // near-invisible light-gray icons on a near-white background.
            // `themePreference`'s value ("system"/"light"/"dark") is
            // exactly React Flow's own `colorMode` type, so the toolbar's
            // manual override (see theme.ts) reaches these panels too,
            // not just this app's own `--fg`/`--bg`-driven CSS.
            colorMode={themePreference}
            // React Flow's own default (a flat gray, `#b1b1b7`) for an
            // arrowhead with no explicit per-edge `color` — the common
            // case, most edges never set one. `var(--accent)` matches
            // this app's own edge-stroke default (see index.css's
            // `--xy-edge-stroke-default` override) instead, so an
            // uncolored edge's arrowhead doesn't clash with its own line.
            // A literal CSS custom property reference works fine as an
            // inline style value (which is what this ultimately becomes —
            // see `createMarkerIds`/`ArrowClosedSymbol` in
            // `@xyflow/system`/`@xyflow/react`), resolving through the
            // cascade like any other `var()`, light/dark theme included.
            defaultMarkerColor="var(--accent)"
            nodesDraggable={editMode}
            // Dragging a new connection between handles creates an extra
            // `meshfox:edge` (see handleConnect) — only worth allowing once
            // there's somewhere for the result to be saved.
            nodesConnectable={editMode}
            // Wheel/two-finger scroll pans instead of zooming; zoom stays on
            // the Controls buttons and pinch (trackpad/touchscreen), which
            // React Flow keeps separate from plain scroll via zoomOnPinch.
            panOnScroll
            zoomOnScroll={false}
            zoomOnPinch
            // Matches the common case (root at canvas-space (0, 0), same as
            // a fresh `meshfox create`d file) so there's nothing to correct
            // visibly once the initial-view effect above runs for a root
            // positioned anywhere else.
            defaultViewport={{ x: INITIAL_VIEW_PADDING_X, y: INITIAL_VIEW_PADDING_Y, zoom: INITIAL_ZOOM }}
          >
            <Background />
            <Controls />
            <MiniMap />
            <NodeHandleRefresh nodes={routeRenderNodes} />
          </ReactFlow>
          }
        />
        {searchOpen && (
          <div className="search-bar" role="search">
            <input
              ref={searchInputRef}
              type="text"
              value={searchQuery}
              onChange={(e) => {
                setSearchQuery(e.target.value);
                setSearchMatchIndex(0);
              }}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.preventDefault();
                  closeSearch();
                } else if (e.key === "Enter") {
                  e.preventDefault();
                  gotoSearchMatch(e.shiftKey ? -1 : 1);
                }
              }}
              placeholder="Search title/body… (Enter: next, Shift+Enter: prev, Esc: close)"
            />
            <span className="search-bar-count">
              {searchQuery.trim() === "" ? "" : searchMatches.length === 0 ? "0/0" : `${clampedSearchMatchIndex + 1}/${searchMatches.length}`}
            </span>
            <button
              type="button"
              onClick={() => gotoSearchMatch(-1)}
              disabled={searchMatches.length === 0}
              title="Previous match (Shift+Enter)"
            >
              ↑
            </button>
            <button
              type="button"
              onClick={() => gotoSearchMatch(1)}
              disabled={searchMatches.length === 0}
              title="Next match (Enter)"
            >
              ↓
            </button>
            <button type="button" onClick={closeSearch} title="Close (Esc)">
              ×
            </button>
          </div>
        )}
      </div>
      {runConfirmation && (
        <RunConfirmDialog blocks={runConfirmation} returnFocusTo={runTriggerRef.current}
          onConfirm={() => finishRunConfirmation(true)}
          onCancel={() => finishRunConfirmation(null)} />
      )}
      {varsModal && (
        <VarsForm key={`${varsModal.blockName}:${varsModal.arguments ? "args" : "vars"}`} vars={varsModal.missing} onSubmit={handleVarsSubmit} onCancel={handleVarsCancel}
          title={varsModal.arguments ? "Configure arguments" : undefined}
          hint={varsModal.arguments ? "Confirm arguments for this application. These values are not saved as canvas variables." : undefined} />
      )}
      {configureVars && (
        <VarsForm
          vars={configureVars}
          onSubmit={handleConfigureSubmit}
          onCancel={handleConfigureCancel}
          title="Configure declared variables"
          hint="Every declared variable, whether or not any block currently needs it — answered here (even left unchanged) is saved right away, same as `meshfox configure`. Secrets are only written when you type a value."
          submitLabel="save"
          configure
        />
      )}
      {documentOptionsOpen && canvas && (
        <DocumentOptions
          options={canvas.options ?? []}
          onSubmit={handleDocumentOptionsSubmit}
          onCancel={handleDocumentOptionsCancel}
        />
      )}
      {ttySession && (
        <TtyPanel
          key={ttySession.panelId}
          path={ttySession.path}
          blockName={ttySession.blockName}
          withDeps={ttySession.withDeps}
          persist={editMode}
          vars={ttySession.vars}
          saveSecrets={ttySession.saveSecrets}
          autoclose={ttySession.autoclose}
          attachTo={ttySession.attachTo}
          onStepState={(nodeId, block, state) =>
            patchLiveBlock(
              nodeId,
              block,
              state.status === "running"
                ? { status: "running", text: "", exitCode: undefined, startedAt: Date.now(), durationMs: undefined }
                : state.status === "killed"
                  ? { status: "killed" }
                  : { status: "done", exitCode: state.exitCode },
            )
          }
          confirm={ttySession.confirm}
          onClose={() => setTtySession(null)}
        />
      )}
      <ActivityBar activities={externalResult ? [...activityItems, externalResult] : activityItems}
        checkingVars={checkingVars > 0}
        executionEnabled={!workerNoExec}
        checks={constraintStats}
        ttyCount={liveTtySessions.length}
        onTerminals={() => setTtySessionsPanelOpen(true)}
        onServices={() => { setServicePanelFocusNodeId(null); setServicePanelOpen(true); }}
        onExit={() => {
          if (hasPersistentLive) setExitDialogOpen(true);
          else { leavingRef.current = true; window.close(); setExitNote(true); }
        }}
        services={{ total: services.length, running: services.filter(s => s.status === "running").length,
          failed: services.filter(s => s.status === "crashed" || s.status === "stop_failed").length }}
        onLocate={address => { revealAndFocus(address.nodeId); setActivityFocus(address.nodeId); }}
        onStop={async activity => {
          try {
            await killRun(activity.runId ?? activity.current ?? activity.target);
          } catch (e) { setError(String(e)); }
        }}
        consoleOpen={!consoleCollapsed}
        onConsole={() => { setConsolePinned(consoleCollapsed); setConsoleCollapsed(!consoleCollapsed); }} />
      <ConsolePanel open={!consoleCollapsed} lines={consoleLines} onClose={() => { setConsolePinned(false); setConsoleCollapsed(true); }} />
      {ttySessionsPanelOpen && (
        <TtySessionsPanel
          sessions={liveTtySessions}
          onClose={() => setTtySessionsPanelOpen(false)}
          onReopen={(nodeId, block) => {
            setTtySessionsPanelOpen(false);
            setTtySession({ panelId: ++ttyPanelId.current, path: [], blockName: block, withDeps: false, autoclose: false, attachTo: { nodeId, block } });
          }}
          onKill={(nodeId, block) => {
            killRun({ nodeId, block })
              .then(() => refreshLiveTtySessions())
              .catch((e) => setError(String(e)));
          }}
        />
      )}
      {historyPanelOpen && editMode && (
        <HistoryPanel
          entries={historyEntries}
          cursor={historyCursor}
          onClose={() => setHistoryPanelOpen(false)}
          onGoto={handleHistoryGoto}
        />
      )}
      {expandedNode && (
        <NodeExpandPanel
          node={expandedNode}
          onClose={() => setExpandedNodeId(null)}
          canvas={canvas}
          nodes={panelNodes}
          edges={edges}
          onNodesChange={onNodesChangeAndMark}
          onEdgesChange={onEdgesChangeAndPersist}
          editMode={editMode}
          onAddChild={handleAddChild}
          themePreference={themePreference}
        />
      )}
      {settingsNode && (
        <NodeSettings
          // Keyed on id so a successful id rename remounts this modal fresh
          // (new `node.id`/`node.title` as the starting point for every
          // field, including NodeSettings' own id-suggestion tracking)
          // rather than reusing stale local state under the old id.
          key={settingsNode.id}
          node={settingsNode}
          allNodes={canvas?.nodes ?? []}
          onChange={handleNodeSettingsChange}
          onRenameId={handleNodeIdChange}
          onClearId={handleNodeIdClear}
          onClose={() => setSettingsNodeId(null)}
        />
      )}
      {deleteConfirmNode && (
        <DeleteNodeDialog
          title={deleteConfirmNode.title}
          childCount={deleteConfirmChildCount}
          parentTitle={canvas?.nodes.find((n) => n.id === deleteConfirmNode.parent)?.title}
          onDelete={(mode) => {
            setDeleteConfirmNodeId(null);
            handleDeleteNode(deleteConfirmNode.id, mode);
          }}
          onCancel={() => setDeleteConfirmNodeId(null)}
        />
      )}
      {autoLayoutConfirmOpen && (
        <AutoLayoutConfirmDialog
          onConfirm={() => {
            setAutoLayoutConfirmOpen(false);
            handleAutoLayout();
          }}
          onCancel={() => setAutoLayoutConfirmOpen(false)}
        />
      )}
      {resetSessionConfirmOpen && (
        <ResetSessionConfirmDialog
          onConfirm={() => {
            setResetSessionConfirmOpen(false);
            handleResetSession();
          }}
          onCancel={() => setResetSessionConfirmOpen(false)}
        />
      )}
      {exitDialogOpen && (
        <ExitServicesDialog
          services={persistentLive}
          onStop={(nodeId, block) => stopService(nodeId, block)}
          onCancel={() => setExitDialogOpen(false)}
          onClose={() => {
            leavingRef.current = true;
            setExitDialogOpen(false);
            fetchServices().then(setServices).catch(() => {});
            window.close();
            setExitNote(true);
          }}
        />
      )}
      {exitNote && (
        <div className="vars-modal-backdrop">
          <div className="vars-modal" role="status">
            <p>You can close this tab now.</p>
            <div className="vars-modal-actions">
              <button type="button" onClick={() => { setExitNote(false); leavingRef.current = false; }}>ok</button>
            </div>
          </div>
        </div>
      )}
      {servicePanelOpen && (
        <ServicePanel
          services={services}
          focusNodeId={servicePanelFocusNodeId}
          onClose={() => setServicePanelOpen(false)}
          onStop={(nodeId, block) => {
            stopService(nodeId, block)
              .then(() => fetchServices())
              .then(setServices)
              .catch((e) => setError(String(e)));
          }}
          onRestart={async (nodeId, block) => {
            if (!canvas) return;
            try {
              const confirm = await confirmRun(pathTo(canvas, nodeId), block, false);
              if (confirm === null) return;
              await restartService(nodeId, block, confirm);
              setServices(await fetchServices());
            } catch (error) { setError(String(error)); }
          }}
        />
      )}
      {serviceConflict && canvas && (
        <ServiceLockConflictDialog
          block={serviceConflict.conflictBlock}
          ownerPid={serviceConflict.ownerPid}
          ownerDesc={serviceConflict.ownerDesc}
          onCancel={() => setServiceConflict(null)}
          onKillAndStart={() => {
            const c = serviceConflict;
            setServiceConflict(null);
            executeRun(c.requestNodeId, c.requestBlock, c.withDeps, c.vars, c.saveSecrets, {
              nodeId: c.conflictNodeId,
              block: c.conflictBlock,
            });
          }}
        />
      )}
      {reparentPromptNode && (
        <ReparentChoiceDialog
          nodeTitle={reparentPromptNode.title}
          candidates={(reparentPromptNode.extraParents ?? []).map(({ from: id }) => ({
            id,
            title: canvas?.nodes.find((n) => n.id === id)?.title ?? id,
          }))}
          onChoose={(newParentId) => {
            setReparentPromptNodeId(null);
            reparentNode(reparentPromptNode.id, newParentId)
              .then(setCanvas)
              .catch((e) => setError(String(e)));
          }}
          onCancel={() => setReparentPromptNodeId(null)}
        />
      )}
    </div>
    </ForegroundRunContext.Provider>
    </FileRefreshContext.Provider>
  );
}
