import { NULL_VALUE, NullableField } from "./NullableField";
import { FieldBox, ListField } from "./ListField";
import remarkColorSpans from "./remarkColorSpans";
import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Handle, NodeResizer, NodeToolbar, Position, useReactFlow, type NodeProps } from "@xyflow/react";
import ReactMarkdown, { defaultUrlTransform, type Components, type UrlTransform } from "react-markdown";
import remarkGfm from "remark-gfm";
import { refreshImageUrl } from "./imageRefresh";
import { NodeFitSize } from "./NodeFitSize";
import type { NodeSize } from "./contentFit";
import remarkImageAttrs from "./remarkImageAttrs";
import remarkSubSup from "./remarkSubSup";
import remarkGfmAlerts from "./remarkGfmAlerts";
import { mathRemarkPlugin, mathRehypePlugins } from "./mathPlugins";
import { highlightToHtml } from "./shiki";
import { FileTablePreview } from "./TablePreview";
import { ChoiceSelect } from "./ChoiceSelect";
import { SuggestInput } from "./SuggestInput";
import { DateField } from "./DateField";
import { dateValueProblem, isValidDateValue } from "./dateValues";
import { PathField } from "./PathPicker";
import {
  BUTTON_LANG,
  FORM_LANG,
  defaultBlock,
  parseBody,
  parseFormFields,
  selectedEnvNames,
  type BodySegment,
  type CodeSegment,
  type ConstraintSegment,
  type RenderSegment,
} from "./fence";
import { parseBlockRef, blockDomId } from "./deps";
import { exportsForBlock, implicitDepsForBlock, interpreterVarRefsNaive, type ClientVarDecl } from "./vars";
import { AnsiText } from "./AnsiText";
import { formatDurationMs } from "./format";
import { RunHistoryDialog } from "./RunHistoryDialog";
import { NodeTextEditor, usePrefersDark } from "./NodeTextEditor";
import { readPageTheme, themeSvgDataUrl } from "./svgTheme";
import { imageOutputMarkdown } from "./imageOutput";
import {
  fetchNodeFileContent,
  fetchLinkPreview,
  fetchFormFields,
  resetForm,
  FORM_RESET_EVENT,
  FORM_AWAITED_EVENT,
  FORM_RESOLVED_EVENT,
  cancelForm,
  type LinkPreview,
  type FormFieldStatus,
  type SaveTextOutcome,
} from "./api";
import type { RenderResultDto, ConstraintStatusDto, NodeType, ServiceStatusDto } from "./types";

import { resolveAssetHref } from "./assetHref";
import { canOpenOnServer } from "./openUrl";

/**
 * Text in a node (its title and prose body) opts out of React Flow's
 * pan-on-drag with `nopan`, so a mouse drag that starts on it selects the
 * text instead of moving the canvas. A finger has no such drag: it can only
 * scroll or pan, and with `nopan` here a touch that lands on a node does
 * nothing at all — the canvas moved only from the gaps between nodes. So on a
 * touch screen (`pointer: coarse`) the text does not opt out. Code blocks,
 * forms and the like keep `nopan` everywhere: they scroll or take input.
 */
const TEXT_NOPAN =
  typeof window !== "undefined" && window.matchMedia?.("(pointer: coarse)").matches ? "" : "nopan";

/**
 * `react-markdown`'s own `defaultUrlTransform` strips any URL scheme
 * outside `http(s)`/`irc(s)`/`mailto`/`xmpp` down to `""` — a sensible
 * default (blocks a `javascript:`/`data:text/html` link), but it also
 * silently blanks a `data:image/...;base64,...` `<img src>` (TODO.canvas.md:
 * "Base64 image"), which is exactly the wire format `Node.effectiveColor`'s
 * sibling scheme uses on purpose. Scoped to `key === "src"` — react-markdown
 * calls this per-attribute with the *property* name, not the tag, but `src`
 * is only ever an image's own source here (never a link's `href`, which
 * stays under the strict default) — so a pasted image renders, without
 * loosening what a plain link is allowed to point at.
 */
const allowDataImageUrls: UrlTransform = (url, key, node) => {
  if (key === "src" && url.startsWith("data:image/")) return url;
  return defaultUrlTransform(url);
};

/**
 * react-markdown v9+ dropped the `inline` prop its `code` component used to
 * get (a breaking change — see its own migration notes), so there's no
 * longer a direct signal telling `MarkdownCodeBlock` whether it's rendering
 * a block-level fence or an inline `` `snippet` ``; `className` alone only
 * distinguishes "has a language" from "doesn't", not "block" from
 * "inline" — a language-less *block* fence and inline code both hit
 * `code` with no `className` at all. The underlying hast tree still makes
 * the distinction structurally, the same way real HTML does: a block
 * fence's `code` is nested inside a `pre`, inline code never is. `pre`'s
 * own component (below) provides this context around its children so
 * `MarkdownCodeBlock` can read the one bit of structural info it actually
 * needs, without needing `node`/parent access react-markdown doesn't give it.
 */
const InsideMarkdownPre = createContext(false);

/** Bumped by `App` on local file/image changes and reconnection — the server
 * noticed (by mtime/size, like it does for the canvas file) that the target
 * of some `display="code"` file node changed on disk: the signal for such a
 * preview to re-read its own target. */
export const FileRefreshContext = createContext(0);

/** Whether a foreground run — anything but a `service` — is in progress
 * (a plain run or chain, or a live `tty` session): `App` derives it from
 * what it already tracks. A `form`'s Send commits values and starts every
 * `autorun` block they reach, so the server refuses it (`409`) while one is
 * running, and `FormBlock` disables its button rather than let the click
 * fail. */
export const ForegroundRunContext = createContext(false);

/**
 * A fenced code block embedded in plain prose (not a runnable/constraint
 * fence — those are split out of the "markdown" segment entirely by
 * `fence.ts::parseBody` and highlighted separately, see `RunnableCodeBlock`/
 * `ConstraintFenceBlock` below) — react-markdown's own default rendering
 * for these is a bare, unhighlighted `<pre><code>`, the exact bug
 * TODO.canvas.md's "Подсветка синтаксиса в блоках кода в webui не
 * работает" was about, just for the one case that fix never actually
 * covered (a plain example snippet in the middle of a node's write-up,
 * with no `name=`/`cache=`/`constraint` marking it a *runnable* fence).
 * Routes it through the same `HighlightedCode`/Shiki path as every other
 * read-only code block instead. `className` is react-markdown's own
 * `language-xxx` (from the fence's info string) on a block-level `code`;
 * absent entirely for inline code (`` `foo` ``) *and* for a block fence
 * with no language of its own — `InsideMarkdownPre` (above) is what tells
 * these two apart. A language-less block fence still needs its own
 * `<pre>` (dropped entirely otherwise, since `pre`'s own component below
 * is a passthrough) so it renders as a preformatted block — monospace,
 * whitespace/line breaks preserved — even with nothing to highlight;
 * genuine inline code is left as the plain unwrapped default, same as
 * before.
 */
function MarkdownCodeBlock({ className, children }: { className?: string; children?: React.ReactNode }) {
  const insidePre = useContext(InsideMarkdownPre);
  const lang = /language-(\S+)/.exec(className ?? "")?.[1];
  if (lang) return <HighlightedCode code={String(children).replace(/\n$/, "")} lang={lang} />;
  if (!insidePre) return <code className={className}>{children}</code>;
  return (
    <div className="mesh-code-block-source nodrag nopan">
      <pre>
        <code className={className}>{children}</code>
      </pre>
    </div>
  );
}

/**
 * A Markdown image. An inline SVG (`data:image/svg+xml;base64,…`, e.g.
 * `output="image"`'s own output) is shown through `<img>`, which can't see
 * the page's CSS — so the page's live theme is injected into the SVG text
 * first (see `svgTheme.ts`): `currentColor` and `var(--mf-*)` then follow
 * the light/dark theme. Recomputed whenever the theme changes
 * (`usePrefersDark` fires on both the OS preference and the toolbar's
 * manual override); every other `src` passes through untouched.
 */
function ThemedImg({ src, ...props }: React.ImgHTMLAttributes<HTMLImageElement>) {
  const dark = usePrefersDark();
  const refresh = useContext(FileRefreshContext);
  const themed = useMemo(() => {
    if (!src?.startsWith("data:image/svg+xml;base64,")) return src;
    // `dark` is only the cache key: the actual colors are read from the
    // page's CSS custom properties, which `index.css` swaps per theme.
    return themeSvgDataUrl(src, readPageTheme());
  }, [src, dark]);
  // Relative URLs are served by this worker. Remote and inline images
  // keep their own caching semantics. Preserve query parameters and fragments.
  return <img {...props} alt={props.alt ?? ""} src={refreshImageUrl(themed, refresh, document.baseURI)} />;
}

/**
 * Builds this file's `<ReactMarkdown>` `components` — same shape
 * everywhere (a link in a node's rendered body opens in a new tab rather
 * than navigating the canvas itself away from the app; `rel=` is the
 * standard `target="_blank"` companion, since the opened page otherwise
 * gets a live `window.opener` back to this one), just with `img`/`a`
 * targets resolved against `assetBase` first (see `resolveAssetHref`).
 * `node` is react-markdown's own mdast node for the element, not a real
 * DOM attribute — destructured out so it never reaches the native tag.
 *
 * `pre` never renders its own `<pre>` tag — in CommonMark/GFM output it
 * only ever wraps a fenced `code` block, and `MarkdownCodeBlock`/
 * `HighlightedCode` already supplies whichever wrapper that block actually
 * needs (Shiki's own for a highlighted one, a plain `<pre>` for a
 * language-less fence, none at all if it turns out to be inline instead —
 * see `MarkdownCodeBlock`'s own doc comment) — keeping this one around too
 * would double one of those up. It still runs the code node through the
 * `InsideMarkdownPre` context flag first, though: that's the one piece of
 * structural information (block-level fence vs. inline code) this level
 * has that `MarkdownCodeBlock` itself can't recover otherwise.
 */
function makeMarkdownComponents(assetBase: string | undefined): Components {
  return {
    a: ({ node: _node, href, ...props }) => (
      <a {...props} href={resolveAssetHref(href, assetBase)} target="_blank" rel="noopener noreferrer" />
    ),
    img: ({ node: _node, src, ...props }) => <ThemedImg {...props} src={resolveAssetHref(src, assetBase)} />,
    pre: ({ children }) => <InsideMarkdownPre.Provider value={true}>{children}</InsideMarkdownPre.Provider>,
    code: ({ node: _node, className, children }) => (
      <MarkdownCodeBlock className={className}>{children}</MarkdownCodeBlock>
    ),
  };
}

/** `assetBase` is never set for the draft text `NodeBodyPreview` renders
 * (an unsaved edit, not a resolved include), so it always resolves the
 * same as before includes existed. */
const markdownComponents = makeMarkdownComponents(undefined);

/**
 * Live state of one block's most recent run, from `App.tsx`'s handling of
 * `runBlockStream`'s events (see `./api.ts`'s `RunEvent`) — replaces both
 * the old `running` flag and `transientOutputs`, since a streaming run has
 * more states than "not running" / "done" (queued behind an earlier chain
 * step, actively streaming output, killed mid-flight).
 */
export interface LiveBlockState {
  /** `"queued"` is a client-side preview (see `deps.ts`'s `resolveChain`)
   * shown the instant a run is requested, before the server has actually
   * confirmed this block is even part of the chain — reconciled against
   * real `step-start`/`step-end` events once those arrive. */
  /** `"skipped"` — a `"step-skipped"` event: this dependency already ran
   * successfully earlier in the session and hasn't changed since, so the
   * server didn't actually re-run it (see SPEC.md's "Runnable code
   * fences"). Never the status of the block actually requested, only a
   * pulled-in dependency.
   *
   * `"blocked"` — never actually run at all: still `"queued"` when the rest
   * of its chain's run ended (a `step-end` with a non-zero exit, a `killed`,
   * or a network failure — see App.tsx's `executeRun`/`blockStuckQueued`),
   * so the server never got around to a `step-start`/`step-skipped` for it.
   * Purely a client-side inference — the server itself has no such status,
   * it just stops sending events for a chain it gave up on partway
   * through. */
  /** `"started"` — a `service` block's own `"service-started"` event (see
   * `./api.ts`'s `RunEvent`, SPEC.md's "Service blocks (experimental)"):
   * the process was spawned and the chain moved on immediately, so there's
   * no eventual `step-end`/exit code to reach `"done"`/`"killed"` from —
   * this is the terminal state for a service step's own live display, a
   * static "started" (see `LiveRunOutput`) rather than an indefinitely
   * spinning `"running"`. Ongoing status/log/resource tracking for the
   * process itself lives in the service panel (`ServicePanel.tsx`), not
   * here. */
  status: "queued" | "running" | "started" | "done" | "killed" | "skipped" | "blocked";
  /** Set (only for the block whose button was actually clicked) when that
   * click was "⛓ run chain" rather than plain "run" — lets the two buttons'
   * labels change independently: whichever one was clicked shows
   * "running…"/"queued…", while the other stays disabled but keeps its
   * static label instead of also flipping (see App.tsx's `handleRun`). */
  viaChain?: boolean;
  /** Only meaningful while `status` is `"queued"`: the run's WebSocket isn't
   * open yet, so the request hasn't reached the worker at all (the labels
   * read "connecting…" instead of "queued…" — a browser can hold a
   * connection attempt back for a long time, and "queued" would suggest the
   * worker is busy). Cleared by App.tsx's `markConnected` once it opens. */
  connecting?: boolean;
  exitCode?: number;
  /** Accumulated output so far — grows line by line while `status` is
   * `"running"`. Not persisted anywhere; a page reload loses it (same as
   * the old `transientOutputs` did), same rationale: it was never written
   * to the file unless `cache` + Edit mode, in which case the eventual
   * canvas reload picks up the real cached copy instead. */
  text: string;
  /** Just this run's stdout lines so far, kept separately from `text`
   * (merged stdout+stderr) as each `"output"` event's own `stream` tag
   * says which one it was — mirrors `core::output::ExecOutput::stdout`/
   * `.stderr`, needed for the same reason: `output="markdown"` mode
   * (`RunOutput`'s `MarkdownOutput`) renders stdout as Markdown and stderr
   * as its own plain-text block, and merged `text` alone can't be split
   * back apart once interleaved. `undefined` until the first `"output"`
   * event of a run arrives (cleared to `undefined`, not `""`, at
   * `"step-start"` — see App.tsx — so a block with no stdout at all this
   * run reads as "nothing yet", not "empty markdown"). */
  stdoutText?: string;
  /** Just this run's stderr lines so far — see `stdoutText` above. */
  stderrText?: string;
  /** Set once `status` becomes `"running"` — what `onKill` needs to
   * identify *this* run to the server. Cleared once the block is no
   * longer the actively-streaming step. */
  runId?: string;
  /** Persisted ledger identity of a restored finished run. */
  historyId?: number;
  /** `Date.now()` when this step's own `"step-start"` event arrived —
   * client-side wall-clock, used only to tick a live elapsed-time counter
   * while `status === "running"` (see `LiveElapsed`). Not meant to be
   * precise to the millisecond (network latency between the server
   * actually starting the process and this event arriving isn't
   * accounted for) — the authoritative figure is `durationMs`, set once
   * `"step-end"` actually reports it. */
  startedAt?: number;
  /** The server's own authoritative wall-clock duration for this step's
   * process, in milliseconds — from `"step-end"`'s `durationMs` (mirrors
   * `core::output::ExecOutput::duration_ms`, the same figure a `cache`d
   * block's persisted output header carries after a reload). Set once
   * `status` becomes `"done"`/`"killed"`. */
  durationMs?: number;
}

export interface MeshNodeData {
  /** The node's own stable id (`meshfox:node id="..."`) — the same handle
   * `meshfox:edge from=`/`deps=`/the CLI's node-id path address it by,
   * otherwise invisible in the rendered canvas. */
  id: string;
  title: string;
  level: number;
  nodeType: NodeType;
  /** True when position/size came from the web client's own auto-layout
   * (see `./autolayout.ts`) rather than the file — not authored, nothing
   * to feel bad about dragging away. */
  suggested: boolean;
  /** A `group` whose own x/y anchor is authored in the file. A group is
   * never `suggested` (its size is always derived), so the "authored" corner
   * marker needs its own flag for groups: only the anchor counts. */
  groupAnchored?: boolean;
  /** The document's root is a `group`: a free board whose members are just
   * placed on the canvas. Its frame (title, "+", properties) is drawn only
   * while editing; otherwise the node is never drawn. */
  board?: boolean;
  /** A depth-≥2 auto-placed node's content-driven height is capped here
   * (see `autolayout.ts`) — applied directly to this component's own root
   * element (not the surrounding React Flow node wrapper `App.tsx` sizes):
   * a `max-height` on the wrapper doesn't establish a *definite* height
   * for this element's own `height: 100%` to resolve against (confirmed
   * directly — Chromium treats a `max-height`-clamped auto height as still
   * indefinite for descendants' percentage-height purposes), which
   * silently defeated `.mesh-node-body`'s `overflow: auto` entirely:
   * content just kept growing instead of scrolling. Applying the cap here
   * instead means this element establishes its own definite (clamped)
   * height directly, which its `flex: 1; min-height: 0` body can actually
   * shrink against. Undefined for anything that isn't a capped auto node
   * (root/depth-1, or any node with a real, authored height). */
  maxHeight?: number;
  /** Both `width` and `height` are real, authored values (`n.width !==
   * undefined && n.height !== undefined` in App.tsx — never true for a
   * `group`, whose box is always derived) — a box the user picked on
   * purpose, as opposed to autolayout's own tier-based/measured guess.
   * Drives the header-only title's own auto-shrink-to-fit (see
   * `useAutoFitTitleFontSize`, TODO.canvas.md's "Автоскейл текста, если у
   * ноды есть фиксированный размер") — a node autolayout is still sizing
   * itself keeps growing to fit its content instead, so there's nothing
   * for auto-fit to do there. */
  fixedSize: boolean;
  /** `n.height` itself, but only when `fixedSize` is true (`undefined`
   * otherwise) — applied directly as this component's own root `style`
   * (see its render site) rather than relying on React Flow's own
   * `height` node prop to keep the box that size: `@xyflow/system`'s
   * `getNodeDimensions` resolves a node's dimensions as `node.measured ??
   * node.height ?? ...` — *measured* wins once `ResizeObserver` has ever
   * fired (which is almost immediately, for every node), so a `height`
   * only ever actually constrains the very first frame, before its own
   * real content has had a chance to grow the box past it. Confirmed
   * directly (a plain body-text node with `h=160` authored, content
   * clearly taller than that): rendered at 225px, the wrapper's own
   * inline `style` never getting a `height` at all, only `width` — width
   * doesn't suffer the same fate since nothing here ever measures wider
   * than a definite given width to begin with (text reflows to fit,
   * rather than pushing the box wider), so only height needed this.
   * Setting it here, directly, sidesteps React Flow's own measurement
   * bookkeeping entirely for the one thing that actually paints the box:
   * content taller than this now scrolls (`.mesh-node-body`'s own
   * `overflow: auto`, or `.mesh-node-title-centered`'s `overflow-y: auto`
   * for a title-only node — see `useAutoFitTitleFontSize`) instead of
   * silently growing past the size the file actually authored. */
  fixedHeight?: number;
  /** Read-only by default — dragging, resizing, and saving layout are
   * gated on this until the user clicks "Edit". Running blocks is always
   * allowed; this only controls whether a run persists its output. */
  editMode: boolean;
  /** Live/just-finished run state for blocks in *this* node, keyed by
   * block name — only present for blocks touched by an in-flight or
   * not-yet-reloaded-away run; absent means "show the cached `seg.output`
   * from the file, if any". */
  liveBlocks: Record<string, LiveBlockState>;
  preparingBlocks?: string[];
  /** Every declared `meshfox:var` in the whole document (see `./vars.ts`),
   * document-wide (not scoped to this node) — used by `RunnableCodeBlock`
   * to compute each of this node's own blocks' *implicit* (variable-based)
   * dependencies next to their explicit `after: …` line. */
  varDecls: Map<string, ClientVarDecl>;
  /** This node itself is folded — for a node with real body content, that
   * means shrinking to a compact title-only row (no body, no run buttons);
   * for an already-title-only node (empty body — see `isTitleOnly` at its
   * one render site below), its own row never changes either way, since
   * there was nothing in it to hide to begin with. Either way, every
   * descendant (if it has any) is hidden entirely too (see App.tsx's
   * `foldedNodeIds`/`visibleNodeIds`) — which is the *only* effect folding
   * a title-only node has, and exactly why `hasChildren` below gates
   * whether it even gets a toggle: with no children, folding one would do
   * nothing at all. A session preference (this component's own click just
   * flips `foldedNodeIds`, persisted to localStorage, never written to the
   * file) — but the *default* it starts from on a canvas's first-ever open
   * is the document's own, via a node's `fold=` attribute or the whole
   * document's `unfold` option (see `App.tsx`'s `resolveDefaultFold`,
   * SPEC.md's "Options" section). */
  folded: boolean;
  /** Whether this node has any structural children at all — irrelevant to
   * whether a node with real body content gets a fold toggle (it always
   * does, see `folded` above), but the one thing that decides it for an
   * already-title-only node: folding one hides only its subtree (its own
   * row is identical either way), so with no children there's nothing a
   * toggle could do, and the title-only render branch below hides it in
   * that case (mirrors the TUI's own `has_children`-gated marker, just
   * scoped to this one node shape rather than every node). */
  hasChildren: boolean;
  /** Whether folding does anything (App.tsx's `canFold`): false for a
   * childless title-only node and for a childless node with a one-/two-line
   * body — those get no fold toggle and ignore title clicks. */
  foldable: boolean;
  /** Held header-only because its authored box is too small to unfold in
   * place (App.tsx's `isTooSmallForInPlace`): the title click still opens
   * the full-screen panel, but the ▸ button would promise an in-place
   * unfold that never happens, so it is not rendered. */
  inPlaceDisabled?: boolean;
  onToggleFold: () => void;
  /** True for the one node keyboard nav (j/k/h/l/Enter, see App.tsx)
   * currently has focus on — distinct from React Flow's own mouse-driven
   * `selected` (NodeResizer visibility, multi-select), so a keypress never
   * silently changes what's selected for resize/multi-op purposes.
   * Undefined/false for every other node. */
  focused?: boolean;
  /** App.tsx's search bar's current query, trimmed — only set while the
   * bar is open and non-empty. Drives this node's own substring
   * highlighting (see `useSearchHighlight`); this component doesn't care
   * whether *this* node is actually among the matches, it just highlights
   * whatever occurrences of the string happen to be in its own rendered
   * text. Empty/undefined the rest of the time, which clears any
   * highlight this node was carrying. */
  searchQuery?: string;
  /** Which occurrence of `searchQuery`, 0-based, *within this node's own*
   * title+text (title occurrences first — App.tsx's `searchMatches` counts
   * them in that same order), is the one the search bar is currently
   * stopped on. Only meaningful — and only ever set — for the one node
   * that's also `focused`: it's what `useSearchHighlight` scrolls/pans to,
   * rather than always the first occurrence it finds, since a query that
   * appears more than once in one node is that many separate stops, not
   * one (see App.tsx's own `searchMatches` doc comment). `undefined`
   * outside active search navigation. */
  searchCurrentOccurrence?: number;
  /** Some descendant node (not this node itself) has a running / failed
   * block — set by App.tsx for every non-root ancestor, so a folded parent
   * shows the same spinner / failed badge as the node actually running. */
  descendantRunning?: boolean;
  descendantFailed?: boolean;
  target?: string;
  /** file/link/include only: optional plain-prose caption after the
   * required link (see `CanvasNode.caption`'s own doc comment) — rendered
   * below the target row, same markdown renderer a `text` node's body
   * uses. `undefined` means no caption. */
  caption?: string;
  /** Results of every embedded ` ```starlark constraint ` fence in this
   * node's own body, in document order (see `ConstraintStatusDto`) — matched
   * to its rendered `ConstraintSegment` purely by position, both being built
   * from the same document order. Absent or empty means this node has no
   * constraint fences (nothing to roll up into the title-bar badge below),
   * not "0 constraints, 0 passing". */
  constraintResults?: ConstraintStatusDto[];
  renderResults?: RenderResultDto[];
  /** Every `service` block belonging to this node (matched by `nodeId`,
   * folded in client-side from a separately-polled `GET /api/services` —
   * see `App.tsx`'s own service-polling effect), for the title-bar
   * `ServiceBadge` below and the global service panel. **Experimental**,
   * see SPEC.md's "Service blocks (experimental)". Absent or empty means
   * this node has no known service blocks. */
  services?: ServiceStatusDto[];
  /** file-node display mode — `"code"` shows a read-only, syntax-highlighted
   * preview of the target file's own content instead of a plain link;
   * `"table"` an interactive, read-only grid of a tabular target. */
  display?: "link" | "code" | "table";
  /** file-node syntax-highlighting language hint for `display: "code"`;
   * absent means auto-detect from the target's file extension. */
  lang?: string;
  /** file-node only: an executable (e.g. "python") to run against
   * `target` — present makes the node runnable via the title bar's "▷ run"
   * button (see `App.tsx`'s `handleRun`). */
  interpreter?: string;
  /** file-node only: see `CanvasNode.blockAttrs` / `blockFingerprint`. */
  blockAttrs?: Record<string, string>;
  blockFingerprint?: string;
  /** See `CanvasNode.extended`. */
  extended?: Record<string, { interpreter?: string }>;
  /** link-node only: shows an OpenGraph social preview card (title/
   * description/image) below the link — see `LinkPreviewCard`. */
  preview?: boolean;
  text: string;
  /** Fingerprint of `text` as the server has it — what the text editor
   * sends back as `baseRev` when saving (see `onSaveText`). */
  bodyRev?: string;
  /** Absolute directory a relative `img`/link target in `text` should
   * resolve against, when it's not the canvas file's own directory — set
   * when this node's body was spliced in from an `include` target that
   * lives elsewhere on disk (see `resolveAssetHref`, and
   * `crates/core/src/canvas.rs`'s `Node.asset_base`). `undefined` for
   * every node that wasn't, which resolves exactly as before includes
   * carried this field. */
  assetBase?: string;
  /** `true` when `text` is actually a plain-Markdown `include` target's
   * transcluded content, not this node's own real text — there's no
   * well-defined way to write a per-node body edit here back to the real
   * target file, so the title bar's pencil button opens Source mode
   * (already scoped to this node's own id, which doubles as the
   * include's `nodeId`) instead of the normal inline editor. See
   * `crates/core/src/canvas.rs`'s `Node.plain_markdown_include`. */
  plainMarkdownInclude?: boolean;
  /** JSON Canvas color — either a hex string or a preset `"1"`-`"6"` (see
   * `resolveNodeColor`) — `undefined`/empty means no color was set. */
  color?: string;
  /** `color`, or, when unset, a fallback derived from this node's tags
   * against the document's `meshfox:tag-color` defaults — see
   * `CanvasNode.effectiveColor`. Rendering (the title-bar accent below)
   * uses this, not `color` — `color` alone stays the raw value NodeSettings
   * edits. */
  effectiveColor?: string;
  /** Free-form labels, shown as small chips under the title — purely
   * descriptive, no structural meaning. */
  tags?: string[];
  /** `withDeps` picks which button was clicked: the plain "run" (false,
   * skips `deps=`) or "⛓ run chain" (true, runs the chain first). */
  onRun: (blockName: string, withDeps: boolean) => void;
  onKill: (blockName: string) => void;
  /** A `form`-lang fence's own Send button (see SPEC.md's "Form fences")
   * — submits `values` (keyed by the declared `meshfox:var` name each
   * field targets), which the server commits into its session-lifetime
   * override store and uses to kick off whichever `autorun` blocks the
   * change reaches. Never runs `blockName` itself — a form has no code of
   * its own; see `FormBlock`. */
  onSubmitForm: (blockName: string, values: Record<string, string>) => void;
  /** `tty` blocks only — opens a `TtyPanel` (a real interactive terminal)
   * instead of streaming captured output the way `onRun` does. Same
   * `withDeps` meaning: plain "run" (false) vs "⛓ run chain" (true).
   * `autoclose` mirrors the block's own `CodeSegment.autoclose` — whether
   * `TtyPanel` should close itself the instant the process exits, rather
   * than the default of staying open until closed by hand. */
  onRunTty: (blockName: string, withDeps: boolean, autoclose: boolean) => void;
  /** A constraint fence's Starlark isn't a `run`nable fence (only bash/sh
   * are), so each one gets this instead of a Run button: re-fetches the
   * whole canvas, which re-evaluates every constraint server-side (see
   * App.tsx's `load`) and refreshes this node's badge/messages. */
  onRecheckConstraint: () => void;
  /** Opens the global service panel (see App.tsx's `ServicePanel`), scrolled
   * to this node's own services — the title-bar `ServiceBadge`'s click
   * target. **Experimental**, see SPEC.md's "Service blocks (experimental)". */
  onOpenServicePanel: () => void;
  /** Creates a new child node under this one — the "+" button (inline in
   * the title bar for a group, floating at the right edge otherwise). */
  onAddChild: () => void;
  /** Moves this node's own heading immediately before/after its previous/
   * next sibling (`mdcanvas::move_sibling`, via `App.tsx`'s
   * `handleMoveSibling`) — an auto-placed node's only lever for changing
   * its own order among siblings, since it has no `x`/`y` to drag; a
   * positioned one gets a new order automatically (`reorder_by_position`)
   * just by being dragged, so its own ↑/↓ buttons stay hidden instead.
   * `undefined` when there's no such sibling to move past (already
   * first/last among its parent's children, or this node isn't
   * auto-placed at all) — hides the corresponding button entirely rather
   * than showing it disabled. */
  onMoveUp?: () => void;
  onMoveDown?: () => void;
  /** Drops this node's own authored `x`/`y`/`w`/`h`, reverting it to
   * auto-placement (`mdcanvas::set_node_meta`, via `App.tsx`'s
   * `handleClearNodeLayout`) — the per-node counterpart to the toolbar's
   * whole-document "Auto-layout" button. `undefined` for an already
   * auto-placed (`suggested`) node — hides the button entirely, since
   * there's nothing authored there to clear. */
  onClearLayout?: () => void;
  onFitSize?: (size: NodeSize) => void;
  /** Opens this node's settings modal (title/type/color/target/edges). */
  onOpenSettings: () => void;
  /** Renames this node inline — the canvas-native counterpart to
   * NodeSettings' own Title field (TODO.canvas.md: "Позволить редактировать
   * заголовок прямо на канвасе" / "Редактирование заголовка и вызов node
   * settings внутри редактора"). Fired on blur/Enter from wherever the
   * title is being edited (a double-click on the canvas title, or the
   * inline body editor's own title field) with whatever text is currently
   * in that field — may be unchanged, or blank (App.tsx falls back to the
   * node's existing title rather than writing an empty one; the file
   * format has no way to represent a heading with no text at all). */
  onCommitTitle: (title: string) => void;
  /** True for exactly one render, right after "add child" (App.tsx's
   * `autoStartTitleEditNodeId`) — a freshly-created node opens straight
   * into an editable title on the canvas rather than NodeSettings' modal,
   * since typing a real name is the first thing to do with a new node
   * (TODO.canvas.md: "Позволить редактировать заголовок прямо на
   * канвасе"). `undefined`/`false` the rest of the time. Paired with
   * `onAutoStartTitleEditConsumed`, which this component calls the moment
   * it's acted on `true` — App.tsx clears its own tracking state in
   * response, so this never re-fires for the same creation. */
  autoStartTitleEdit?: boolean;
  onAutoStartTitleEditConsumed?: () => void;
  /** file-node only — opens `target` in the OS's default application for
   * it (the title bar's "↗ open" button, and clicking the body's own link,
   * which now behaves the same way rather than fetching the raw file). */
  onOpenFile: () => void;
  /** file-node only — opens `target`'s containing directory in the OS's
   * default file manager (the body's "show folder" icon, right after the
   * download icon). */
  onOpenFileFolder: () => void;
  /** The page was reached through the gateway: a file node whose target
   * isn't a canvas has no server-side "open" to offer (see
   * `canOpenOnServer`). */
  remote: boolean;
  /** The core was started with `--no-exec` (or has no process at all, as in the
   * in-browser build): nothing here can run, so no control that would run
   * something is offered — run/chain/kill buttons, the ▷ quick-run, `button`
   * blocks, forms. Output a block already holds stays visible. */
  noExec: boolean;
  /** No worker at all (the in-browser build): nothing ever ran, so there is no
   * run history either. (`noExec` alone keeps it: earlier runs may exist.) */
  serverless: boolean;
  /** Opens this node's body in a floating window (`NodeExpandPanel`) — same
   * live content (run/kill buttons, streaming output) as the inline box,
   * just bigger and not at the mercy of the canvas's current pan/zoom.
   * Available read-only, unlike the edit-mode-only actions above. */
  onExpand: () => void;
  /** Persists a full replacement of this node's raw Markdown body — the
   * inline text editor's explicit save. `baseRev` is the `bodyRev` the editor
   * last saw; the outcome says whether it landed or the body had changed
   * since (see `SaveTextOutcome`). */
  onSaveText: (text: string, baseRev: string, title: string, baseTitle: string) => Promise<SaveTextOutcome>;
  canvasVersion: number;
  serverSession: string;
  /** `plainMarkdownInclude` nodes only — opens Source mode scoped to this
   * node's own id (the include's `nodeId`) instead of the inline text
   * editor, since that's the only place this content can actually be
   * edited (see `plainMarkdownInclude`'s own doc comment). */
  onOpenSourceMode: (includeNodeId: string) => void;
  /** `false` for the root — it can't be deleted (there'd be nothing left
   * to re-root the document at), so the title bar's trash button is
   * hidden entirely rather than shown disabled. */
  canDelete: boolean;
  /** Opens the delete-confirm dialog for this node — handled up in `App`
   * (like `onOpenSettings`), not locally: a `MeshNode` lives inside a
   * `transform`-positioned React Flow node wrapper, which becomes a CSS
   * containing block for any `position: fixed` descendant, so a modal
   * rendered here couldn't actually paint above sibling nodes. */
  onRequestDelete: () => void;
  [key: string]: unknown;
}

/** `file`/`link` nodes' title-bar type marker. Hand-drawn inline SVG rather
 * than the 📎/🔗 emoji this used to be: those are color-emoji-presentation
 * codepoints with no monochrome fallback in most font stacks, so unlike
 * this app's other symbol-character icons they can't be steered back to a
 * crisp vector glyph via `font-variant-emoji: text` (see index.css's `body`
 * rule) — a color-emoji glyph is a bitmap, and React Flow's zoom (a CSS
 * `transform: scale()`, not a font-size change) scales that bitmap into
 * pixelated noise at a low enough zoom. An SVG sized in `em` and colored via
 * `currentColor` scales cleanly at any zoom, same as the surrounding text. */
/** The ▸/▾ fold marker — mirrors the TUI's own `▾`/`▸` row marker (see
 * README's "Terminal UI" section) as closely as a spatial canvas
 * allows: folded shrinks this node to a title-only row and, if it has any,
 * hides its whole subtree too (see App.tsx's `foldedNodeIds`). Rendered on
 * every node with real body content — a leaf still gets one, same as any
 * node with children, since its own body can be just as unwieldy as a
 * whole subtree — but an already-title-only node (empty-bodied `text`
 * node — see `isTitleOnly` at its normal render site below) only gets one
 * when it has children: its own row is this exact compact single-line
 * layout whether folded or not (nothing there to hide), so folding one
 * with no children would be a total no-op with a button to show for it —
 * see that render site's own gate on `MeshNodeData.hasChildren`. */
// How far the pointer may move between `mousedown` and `mouseup` on a
// node's title text and still count as a click-to-toggle-fold rather than
// the start of a text-selection drag (see `MeshNode`'s `handleTitleClick`).
const TITLE_CLICK_MOVE_THRESHOLD = 5;

/** Never shrinks a header-only title past this, no matter how little of it
 * would otherwise fit (see `useAutoFitTitleFontSize`) — past this point
 * `.mesh-node-title-centered`'s own `overflow-y: auto` (index.css) takes
 * over instead, same fallback a node with real body content already gets
 * for its own overflow, rather than shrinking text down to unreadable. */
const MIN_AUTOFIT_TITLE_PX = 10;
/** Binary-search iterations for `useAutoFitTitleFontSize` — each halves
 * the remaining search range, so this many reliably lands within a
 * fraction of a px of the largest size that still fits, for a handful of
 * reflows total rather than one per whole-px step from the CSS default
 * down to `MIN_AUTOFIT_TITLE_PX`. */
const AUTOFIT_BINARY_SEARCH_STEPS = 6;

/** A single offscreen clone, shared and reused across every node's own
 * `useAutoFitTitleFontSize` call (created lazily, on first use) — binary-
 * searching against a scratch element nobody else ever looks at, rather
 * than the real, rendered, *observed* one, is what makes this immune to
 * the self-triggering feedback loop an earlier, live-DOM-mutating version
 * of this hook had: that version mutated `ref.current.style.fontSize`
 * directly to probe each candidate size, on the very element a
 * `ResizeObserver` (needed to catch a live resize/autolayout width
 * change) was watching — every probe (and even this function's own final
 * "reset to computed" step) looked like a fresh resize to react to,
 * retriggering the search before React ever got to actually commit the
 * previous call's result. Confirmed directly, repeatedly, across several
 * attempted fixes to that version (clearing state before re-reading the
 * CSS default, observing the parent instead of the element itself): the
 * title still intermittently stuck at the unshrunk default despite
 * genuinely overflowing. Probing a scratch element nothing observes
 * can't retrigger anything, no matter how many candidate sizes it's
 * mutated through. */
let autofitMeasureEl: HTMLDivElement | null = null;
function getAutofitMeasureEl(): HTMLDivElement {
  if (!autofitMeasureEl) {
    autofitMeasureEl = document.createElement("div");
    // Shares the real title's own class so its *un-overridden* font-size
    // resolves through the exact same CSS rule (`1rem`) — the only
    // reliable way to read back "the true default" later (see its use
    // in `recompute` below): this element's `style.fontSize` is cleared
    // and re-read fresh every single call, so unlike `el`'s own computed
    // style (which can already hold a *previous* shrink result by then),
    // it can never end up reading its own last answer back as if it
    // were the default.
    autofitMeasureEl.className = "mesh-node-title-centered";
    const s = autofitMeasureEl.style;
    s.position = "fixed";
    s.top = "-9999px";
    s.left = "-9999px";
    s.visibility = "hidden";
    s.pointerEvents = "none";
    s.boxSizing = "border-box";
    s.whiteSpace = "normal";
    document.body.appendChild(autofitMeasureEl);
  }
  return autofitMeasureEl;
}

/**
 * Shrinks a header-only node's own title just enough to fit inside its
 * box without overflowing vertically — Miro/Obsidian-style, and only ever
 * called with `enabled` true for a node with an explicit, authored
 * `width`/`height` (see `MeshNodeData.fixedSize`); every other node keeps
 * the CSS default (`.mesh-node-title-centered`'s `1rem`) and just wraps
 * normally, since autolayout is still free to grow its box to fit
 * whatever the title needs.
 *
 * `ref` should point at `.mesh-node-title-centered` itself — its
 * `clientHeight` (a real, authored `height` resolves this to a definite
 * pixel value — this is the only child in a title-only node's layout) is
 * read *once* per pass as the target to fit within; the actual search
 * happens against `getAutofitMeasureEl()`'s own `scrollHeight` instead of
 * this element's (see that function's own comment for why), cloning just
 * the handful of properties that affect wrapping/height (font, padding,
 * width) rather than the element itself.
 *
 * Binary search (a handful of reflows on the scratch element to converge,
 * rather than one per whole-px step down from the default) rather than a
 * linear decrement. The final chosen size is handed back as state so it
 * flows through React's own render (a plain `style` prop) like anything
 * else.
 *
 * Re-runs on `text` changing (a different title can need a different
 * size) and, via `ResizeObserver` on `ref.current` itself — safe here
 * precisely because this hook no longer mutates that element while
 * searching — whenever the box's own real rendered size changes (a
 * resize, or autolayout recomputing width): neither is a prop this hook
 * could otherwise depend on to know to re-measure, since the box's actual
 * pixel size is React Flow's own layout output, not state this component
 * owns.
 */
interface AutoFitTitleResult {
  fontSize: number | undefined;
  /** True only once shrinking all the way to `MIN_AUTOFIT_TITLE_PX` still
   * doesn't fit — see the render site's own `data-overflowing`: a title
   * this long needs `align-items: flex-start` instead of the usual
   * centered layout, or the overflowing lines end up unreachable (see
   * that CSS rule's own comment for why). */
  overflowing: boolean;
}

function useAutoFitTitleFontSize(
  ref: React.RefObject<HTMLElement | null>,
  enabled: boolean,
  text: string,
): AutoFitTitleResult {
  const [fontSize, setFontSize] = useState<number | undefined>(undefined);
  const [overflowing, setOverflowing] = useState(false);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!enabled || !el) {
      setFontSize(undefined);
      setOverflowing(false);
      return;
    }

    const recompute = () => {
      const targetHeight = el.clientHeight;
      const cs = getComputedStyle(el);
      const measure = getAutofitMeasureEl();
      measure.style.width = `${el.clientWidth}px`;
      measure.style.padding = cs.padding;
      measure.style.fontFamily = cs.fontFamily;
      measure.style.fontWeight = cs.fontWeight;
      measure.style.fontStyle = cs.fontStyle;
      measure.style.letterSpacing = cs.letterSpacing;
      measure.style.lineHeight = cs.lineHeight;
      measure.textContent = text;
      // The "default" (un-shrunk) size has to come from `measure`'s own
      // computed style (via its shared `mesh-node-title-centered` class —
      // see `getAutofitMeasureEl`), cleared first, *not* from `el`'s: `el`
      // is the real, rendered title, and its actual inline `font-size` is
      // this very hook's own `fontSize` state once any render has ever
      // applied a shrink — reading `el`'s computed style for "the
      // default" on a *later* pass silently read back its own last
      // result instead, and if that shrunk size happened to fit (which of
      // course it did — it was the answer), concluded "the default
      // fits" and dropped the override entirely, snapping back to the
      // real CSS default, which is exactly the size that doesn't fit,
      // undoing the shrink outright (confirmed directly via the
      // sequence of measurements this raced against: default misread as
      // 13.09px — the previous shrink result — right after it had
      // already been correctly identified as not fitting at the real
      // 16px default one pass earlier). `measure`'s own font-size is
      // never touched by anything but this hook, and always cleared
      // before being read, so it can't suffer the same corruption.
      measure.style.fontSize = "";
      const defaultPx = Number.parseFloat(getComputedStyle(measure).fontSize);
      const fits = (px: number) => {
        measure.style.fontSize = `${px}px`;
        return measure.scrollHeight <= targetHeight + 0.5;
      };
      if (fits(defaultPx)) {
        setFontSize(undefined);
        setOverflowing(false);
        return;
      }
      if (!fits(MIN_AUTOFIT_TITLE_PX)) {
        setFontSize(MIN_AUTOFIT_TITLE_PX);
        setOverflowing(true);
        return;
      }
      let lo = MIN_AUTOFIT_TITLE_PX;
      let hi = defaultPx;
      for (let i = 0; i < AUTOFIT_BINARY_SEARCH_STEPS; i++) {
        const mid = (lo + hi) / 2;
        if (fits(mid)) lo = mid;
        else hi = mid;
      }
      setFontSize(lo);
      setOverflowing(false);
    };

    recompute();
    const observer = new ResizeObserver(recompute);
    observer.observe(el);
    // A web font (e.g. Fira Code — see index.css) can still be loading at
    // the moment `recompute()` above first runs, so that very first
    // measurement can land against a fallback font's own metrics instead
    // — often narrower/shorter, so a title that "fit" against the
    // fallback silently doesn't once the real font swaps in, and nothing
    // about that swap resizes `el` either, so the `ResizeObserver` above
    // never catches it on its own. One more pass once every font this
    // document uses is actually loaded and rendered closes that gap;
    // `cancelled` guards against a stale recompute landing after this
    // effect's own deps already moved on (a fast-changing title, or the
    // node's own `fixedSize` flag flipping) and fighting whatever the
    // newer instance already decided.
    let cancelled = false;
    void document.fonts.ready.then(() => {
      if (!cancelled) recompute();
    });
    return () => {
      cancelled = true;
      observer.disconnect();
    };
  }, [ref, enabled, text]);

  return { fontSize, overflowing };
}

function FoldToggle({
  folded,
  onToggle,
  foldedTitle = "Unfold this subtree",
  unfoldedTitle = "Fold this subtree",
}: {
  folded: boolean;
  onToggle: () => void;
  /** Override for a non-node caller (a code block's own collapse toggle —
   * see `ConstraintFenceBlock`/`RunnableCodeBlock`) — same ▸/▾ marker and
   * button styling, just not literally "a subtree" there. */
  foldedTitle?: string;
  unfoldedTitle?: string;
}) {
  return (
    <button
      type="button"
      className="mesh-node-icon-button mesh-node-fold-toggle nodrag"
      onClick={onToggle}
      title={folded ? foldedTitle : unfoldedTitle}
    >
      {folded ? "▸" : "▾"}
    </button>
  );
}

function TypeIcon({ type }: { type: NodeType }) {
  if (type === "file") {
    return (
      <svg className="mesh-node-type-icon" viewBox="0 0 24 24" aria-hidden="true">
        <path d="M15 5.5v9a3.5 3.5 0 1 1-7 0V7a2 2 0 1 1 4 0v7.5" />
      </svg>
    );
  }
  if (type === "link") {
    return (
      <svg className="mesh-node-type-icon" viewBox="0 0 24 24" aria-hidden="true">
        <path d="M9 15l6-6" />
        <path d="M10.5 6.5l1-1a3.5 3.5 0 0 1 5 5l-1 1" />
        <path d="M13.5 17.5l-1 1a3.5 3.5 0 0 1-5-5l1-1" />
      </svg>
    );
  }
  return null;
}

/** A `file` node body's "download" icon, right after its target link — same
 * hand-drawn-SVG rationale as `TypeIcon` above (a 📥/⬇️ glyph is color-emoji
 * presentation on most platforms, which pixelates at low zoom; this scales
 * cleanly via `currentColor`/`em` at any zoom instead). */
function DownloadIcon() {
  return (
    <svg className="mesh-node-button-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M12 4v10.5" />
      <path d="M7.5 10.5L12 15l4.5-4.5" />
      <path d="M5 18.5h14" />
    </svg>
  );
}

/** A `file` node body's "show folder" icon, right after the download icon —
 * same rationale as `DownloadIcon` above (a 📁 glyph is color-emoji
 * presentation). */
function FolderIcon() {
  return (
    <svg className="mesh-node-button-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M4.5 7a1.5 1.5 0 0 1 1.5-1.5h3.5l1.8 1.8H18a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5H6A1.5 1.5 0 0 1 4.5 17V7Z" />
    </svg>
  );
}

/** Rolls up every embedded constraint fence's result in a node into one
 * pass/fail summary for the title-bar pill — `undefined` when the node has
 * no constraint fences at all (nothing to show), `ok: true` only when every
 * one of them passed. Each failing fence's messages are prefixed with its
 * own `label` in the rolled-up tooltip, since a node's badge can now be
 * covering more than one check. */
function aggregateConstraintStatus(results: ConstraintStatusDto[] | undefined): ConstraintStatusDto | undefined {
  if (!results || results.length === 0) return undefined;
  const failing = results.filter((r) => !r.ok);
  return {
    label: "",
    ok: failing.length === 0,
    messages: failing.flatMap((r) => r.messages.map((m) => `${r.label}: ${m}`)),
  };
}

/** Small aggregate pass/fail pill for a node's title bar, covering every
 * embedded constraint fence in its body — green check when all of them
 * raised no violations, red cross (with every failing one's messages as a
 * tooltip) otherwise. Renders nothing for a node with no constraint fences
 * (see `aggregateConstraintStatus`). */
function ConstraintBadge({ status }: { status: ConstraintStatusDto | undefined }) {
  if (!status) return null;
  return (
    <span
      className={
        status.ok
          ? "mesh-node-constraint-badge mesh-node-constraint-badge-ok"
          : "mesh-node-constraint-badge mesh-node-constraint-badge-fail"
      }
      title={status.ok ? "Constraints pass" : status.messages.join("\n")}
    >
      {status.ok ? "✓" : "✗"}
    </span>
  );
}

/** Small title-bar pill for a node's own `service` blocks (see SPEC.md's
 * "Service blocks (experimental)") — reuses only `ConstraintBadge`'s visual
 * language (green ok / red fail pill), not any of its logic: a service's
 * pass/fail is "is anything crashed", not a constraint check, and clicking
 * it opens the global service panel rather than expanding inline detail.
 * Renders nothing for a node with no known service blocks. A distinct glyph
 * (●/⚠, not ✓/✗) so a node with both a failing constraint and a crashed
 * service shows two visually distinguishable badges. */
function ServiceBadge({ services, onOpen }: { services: ServiceStatusDto[] | undefined; onOpen: () => void }) {
  if (!services || services.length === 0) return null;
  const anyCrashed = services.some((s) => (s.status === "crashed" || s.status === "stop_failed"));
  const title = anyCrashed
    ? `${services.filter((s) => (s.status === "crashed" || s.status === "stop_failed")).length} service(s) crashed — click to open`
    : `${services.length} service(s) — click to open`;
  return (
    <span
      className={
        anyCrashed
          ? "mesh-node-service-badge mesh-node-service-badge-fail"
          : "mesh-node-service-badge mesh-node-service-badge-ok"
      }
      title={title}
      onClick={(e) => {
        e.stopPropagation();
        onOpen();
      }}
    >
      {anyCrashed ? "⚠" : "●"}
    </span>
  );
}

/** Shown in a node's title bar whenever any of its own blocks (fenced code
 * blocks by name, or a runnable `file` node's own run, keyed under its own
 * id — see `MeshNodeData.liveBlocks`'s doc comment) has `status ===
 * "running"`, so a busy node stays visible as busy even folded or scrolled
 * out of view of its actual output. Not shown for `"queued"` — that's
 * "about to run", not "running", and each runnable block's own button
 * already surfaces that via its "queued…" label. */
function RunningSpinner() {
  return <span className="mesh-node-running-spinner" title="A block in this node is running" />;
}

/** Shown in a node's title bar whenever any of its own blocks' most recent
 * run (see `RunningSpinner`'s doc comment for the same `liveBlocks` lookup)
 * failed — `"done"` with a non-zero or missing exit code — so a failure
 * stays visible even for a folded or scrolled-out-of-view node, the same way
 * `RunningSpinner` keeps a busy one visible. Cleared the same way the live
 * state itself is: a fresh run of that block, or the next canvas reload. */
function FailedBadge() {
  return <span className="mesh-node-failed-badge" title="A block in this node failed" />;
}

/** A pixel of slack for the "already at the scroll boundary" checks below —
 * `scrollTop`/`scrollLeft` can be fractional (subpixel layout, non-integer
 * zoom) while `scrollHeight`/`clientHeight` round differently, so a strict
 * `<`/`>` comparison right at the boundary can flip-flop by less than a
 * pixel and never quite agree that the end has been reached. */
const SCROLL_EPSILON = 1;

/** Whether `el` has somewhere to actually move along *the* axis this wheel
 * event is asking for — both that it overflows there and that its current
 * scroll position isn't already at the end in that direction. Only one
 * axis is ever considered: whichever of `deltaX`/`deltaY` is larger in
 * magnitude, the same "dominant axis" a real scroll gesture has. A real
 * mouse or trackpad's "vertical" scroll is rarely a mathematically pure
 * `deltaX: 0` — a couple of stray horizontal units riding along with an
 * otherwise-vertical gesture (see the Playwright test using
 * `wheel(2, 40)`) is normal, physical noise. Checking both axes
 * independently, as an earlier version of this function did, meant that
 * sliver of horizontal noise alone was enough for an element with
 * horizontal room (however much of the *vertical* gesture's real intent
 * got lost) to claim the whole event — silently swallowing the pan the
 * user was actually doing, while creeping the content sideways by a
 * couple of imperceptible pixels per tick. Picking one axis avoids that:
 * a mostly-vertical wheel only ever competes for vertical room, a
 * mostly-horizontal one only for horizontal, regardless of whatever noise
 * rides along on the other. */
function canScrollAlong(el: Element, e: WheelEvent): boolean {
  if (Math.abs(e.deltaY) >= Math.abs(e.deltaX)) {
    if (e.deltaY === 0) return false;
    // `overflowY` must actually be `auto`/`scroll` for `el` to be a real
    // scroll container at all — without this, an *inline* element (e.g.
    // `<code>` inside a `pre>code` fence, `overflow-y: visible` by
    // default) always reports `clientHeight === 0` (inline boxes have no
    // client box) while `scrollHeight` still measures real content
    // extent, so the raw comparison below finds "room to scroll" on
    // literally any inline element with enough text — even though it
    // isn't scrollable at all and the wheel should fall through to its
    // actual scrollable ancestor (`pre` here) or the canvas pan beneath
    // it. Confirmed directly: this is what made a wheel landing on the
    // `<code>` text node inside a horizontally-scrolling fence get
    // silently swallowed instead of panning.
    if (!isScrollableOverflow(getComputedStyle(el).overflowY)) return false;
    return e.deltaY < 0 ? el.scrollTop > SCROLL_EPSILON : el.scrollTop < el.scrollHeight - el.clientHeight - SCROLL_EPSILON;
  }
  if (!isScrollableOverflow(getComputedStyle(el).overflowX)) return false;
  return e.deltaX < 0
    ? el.scrollLeft > SCROLL_EPSILON
    : el.scrollLeft < el.scrollWidth - el.clientWidth - SCROLL_EPSILON;
}

function isScrollableOverflow(overflow: string): boolean {
  return overflow === "auto" || overflow === "scroll";
}

/** A node's body/code-preview area used to unconditionally opt out of
 * React Flow's zoom-on-scroll (the `nowheel` class) so a wheel over long
 * content scrolls it instead of zooming the canvas — but that's a static
 * class name, blind to whether the content actually overflows. A short
 * body has nothing to scroll, so it just as unconditionally ate every
 * wheel event for nothing, making the canvas feel "stuck" under the
 * cursor. This instead only swallows the event (stopping it from
 * bubbling up to React Flow's zoom pane) when there's genuinely something
 * under the cursor to scroll along the direction this specific event
 * actually asks for (see `canScrollAlong` — e.g. a wide code fence,
 * `.mesh-node-body pre { overflow-x: auto }`, scrolls horizontally on its
 * own even when the surrounding body doesn't overflow vertically at all,
 * and a purely vertical wheel over it shouldn't be swallowed just because
 * *some* axis of *something* in the chain overflows), and walking up from
 * the actual event target rather than trusting `currentTarget` alone,
 * since the element that actually has the overflow (that same `pre`) is
 * usually a descendant of the wrapper this handler is attached to, not the
 * wrapper itself. Finds nothing scrollable in that chain → left alone, so
 * the wheel pans the canvas exactly as if the cursor were over blank space.
 *
 * Takes a real `WheelEvent`, not a React `SyntheticEvent` — see
 * `useStopWheelIfScrollable` below for why that distinction matters. */
function stopWheelIfScrollable(e: WheelEvent) {
  let el: Element | null = e.target as Element;
  while (el) {
    if (canScrollAlong(el, e)) {
      e.stopPropagation();
      return;
    }
    if (el === e.currentTarget) return;
    el = el.parentElement;
  }
}

/** Attaches `stopWheelIfScrollable` as a genuine native `wheel` listener on
 * the returned ref's element, instead of via React's `onWheel` prop. React
 * delegates `onWheel` through a single listener on the app's root DOM node —
 * React Flow's own pan/zoom handling (d3-zoom, attached with a real
 * `addEventListener("wheel", …)` directly on `.react-flow__pane`) sits
 * *between* that root and any node's body in the DOM, so during the
 * browser's actual bubble phase the pane's listener always fires first,
 * before the event ever reaches React's delegated dispatch. Calling
 * `e.stopPropagation()` from a React `onWheel` handler was therefore always
 * too late to stop the pane from panning — it stops propagation to
 * ancestors *of the React root*, not to this closer, already-fired native
 * listener. Adding the listener straight to this element instead makes it
 * run — and be able to actually stop the event — before the pane's
 * listener does, the same fix any React app reaches for when a
 * non-React library's own native listener needs to be preempted.
 *
 * A callback ref, not a `useRef` object read inside a `useEffect(..., [])` —
 * the latter only ever runs once, right after this component's *first*
 * commit, so it silently attaches nothing at all for a caller whose
 * wheel-listened element isn't there yet on that first render (e.g.
 * `FileCodePreview` below: its wheelRef'd div only exists once its async
 * file fetch resolves and `state.status` flips from `"loading"` to
 * `"ready"` — at the first-and-only run, `ref.current` was still `null`,
 * and a plain-ref effect never gets a second chance to notice it showed up
 * later). Confirmed directly this was why wheeling over a file node's code
 * preview always fell through to pan the canvas instead of ever scrolling
 * the preview itself, however much it overflowed. A callback ref re-runs
 * on every mount/unmount of the actual underlying DOM node, however many
 * renders apart, which is exactly the "attach once the element genuinely
 * exists" semantics this needs. */
function useStopWheelIfScrollable<T extends HTMLElement>(): (node: T | null) => void {
  return useCallback((node: T | null) => {
    if (!node) return;
    node.addEventListener("wheel", stopWheelIfScrollable, { passive: true });
    return () => node.removeEventListener("wheel", stopWheelIfScrollable);
  }, []);
}

const SEARCH_HIGHLIGHT_NAME = "mesh-search-match";
const SEARCH_CURRENT_HIGHLIGHT_NAME = "mesh-search-match-current";

/** Two `Highlight`s (the CSS Custom Highlight API's own type — a `Set`-like
 * bag of `Range`s that `::highlight(name)` in index.css paints without
 * touching the DOM), each shared by every `MeshNode` instance, registered
 * once at module load. Shared rather than one per node because a
 * `::highlight()` name has to be a literal identifier already written
 * into the stylesheet — there's no way to mint one per node id at runtime
 * and still have anything style it. Each node just owns its own slice of
 * Ranges within these shared bags (added/removed independently in
 * `useSearchHighlight` below), so nothing about sharing them risks one
 * node's matches bleeding into another's.
 *
 * Split in two, not one, so the search bar's *current* occurrence reads
 * as visually distinct from every other match, not just another same-
 * colored highlight indistinguishable from the rest: `searchHighlight`
 * covers every occurrence search matched, `searchCurrentHighlight` covers
 * only the one `useSearchHighlight` is actively centering/panning to (at
 * most one `Range`, ever, across the whole app — see its own doc
 * comment), painted on top via a higher `.priority` (index.css's
 * `::highlight(mesh-search-match-current)` alone would otherwise have to
 * out-specificity the plain one some other, arbitrary way).
 *
 * `null` on a browser without the API at all (e.g. an older Firefox) —
 * every call site below checks this and just no-ops instead, so the rest
 * of search (reveal/focus/pan/fold-unfold, see App.tsx's
 * `revealAndFocus`) still works regardless of highlight support. */
const searchHighlight: Highlight | null =
  typeof CSS !== "undefined" && "highlights" in CSS && typeof Highlight !== "undefined" ? new Highlight() : null;
const searchCurrentHighlight: Highlight | null = searchHighlight ? new Highlight() : null;
if (searchHighlight && searchCurrentHighlight) {
  searchCurrentHighlight.priority = 1;
  CSS.highlights.set(SEARCH_HIGHLIGHT_NAME, searchHighlight);
  CSS.highlights.set(SEARCH_CURRENT_HIGHLIGHT_NAME, searchCurrentHighlight);
}

/**
 * Every scrollable ancestor of `range` up to (and including) `root` gets a
 * chance to bring it into its own view first, in both axes — same idea as
 * `Element.scrollIntoView()`, just walked by hand since a `Range` (not
 * necessarily backed by a single element) can't call that itself. Vertical
 * is the common case (`.mesh-node-body`'s own `overflow: auto`, a long
 * body capped by autolayout.ts's depth-≥2 `max-height`); horizontal
 * matters for a cached/live run output block's own `<pre>` (also
 * `overflow: auto`), whose `white-space: pre` content never wraps a long
 * line the way prose does. Written generally rather than hardcoded to
 * either one specific class, since any nested scroll container between
 * the match and `root` should count, on whichever axis it actually
 * overflows.
 *
 * That alone isn't always enough: a node with no such cap (root/depth-1 —
 * see autolayout.ts) just grows to fit its content, so a long enough one
 * has nothing to scroll *inside* at all — internally it's already
 * "fully shown", but the match can still be well outside the browser's
 * own visible viewport if the node itself is taller (or wider) than the
 * screen. Once every internal scroll above has done what it can, this
 * checks the range's final on-screen position against the window itself
 * and, if it's still out of view, pans the canvas via React Flow's own
 * `setCenter` — converting the range's *current* screen position to flow
 * coordinates first (`screenToFlowPosition`), then centering on that
 * point, the same mechanism App.tsx's `revealAndFocus` already uses for
 * centering a whole node's box, just aimed at this one occurrence's own
 * position within it instead. */
function ensureRangeVisible(
  range: Range,
  root: HTMLElement,
  rf: { setCenter: (x: number, y: number, opts?: { zoom?: number; duration?: number }) => void; getZoom: () => number; screenToFlowPosition: (pos: { x: number; y: number }) => { x: number; y: number } } | null,
) {
  // `getBoundingClientRect()` (what `rangeRect`/`ancestorRect` below are
  // built from) reports *screen*-space pixels — already scaled by
  // whatever the canvas's current zoom is (a `transform: scale()` on
  // `.react-flow__viewport`, an ancestor of every node here). `scrollTop`/
  // `scrollLeft`/`clientHeight`/`clientWidth` are the opposite: always in
  // the *element's own* unscaled CSS pixels, same regardless of zoom.
  // Centering purely with screen-space deltas — this used to compute
  // `clientHeight / 2` directly (an unscaled value) against `rangeRect`/
  // `ancestorRect` (scaled ones) — silently mixed the two, correct only
  // by coincidence right at zoom 1. Dividing the final screen-space delta
  // by `zoom` before adding it to `scrollTop`/`scrollLeft` is what
  // actually converts it into the unscaled units scrolling expects;
  // using `ancestorRect.height`/`.width` (already screen-space, matching
  // `rangeRect`) instead of `clientHeight`/`clientWidth` keeps every term
  // in that same delta in one consistent space. Confirmed directly this
  // was wrong: a zoomed-out-enough canvas (more content than
  // `clickFitViewAndWait` alone ever exercised) landed a "centered" match
  // hundreds of screen pixels off — including, at an extreme enough zoom,
  // entirely outside the very ancestor it was supposedly centered within.
  const zoom = rf?.getZoom() ?? 1;
  let ancestor = range.startContainer.parentElement;
  while (ancestor && root.contains(ancestor)) {
    if (ancestor.scrollHeight > ancestor.clientHeight) {
      const rangeRect = range.getBoundingClientRect();
      const ancestorRect = ancestor.getBoundingClientRect();
      if (rangeRect.top < ancestorRect.top || rangeRect.bottom > ancestorRect.bottom) {
        ancestor.scrollTop +=
          (rangeRect.top - ancestorRect.top - ancestorRect.height / 2 + rangeRect.height / 2) / zoom;
      }
    }
    // A cached/live run output block (`<pre>`, `overflow: auto`) never
    // wraps its content (`white-space: pre`, same as any real terminal
    // output) — a long enough line needs horizontal scrolling to bring a
    // match on it into view, same idea as the vertical case just above.
    // `getBoundingClientRect()` reports a range's geometric position
    // regardless of whatever clips it (clipping is a paint-time thing,
    // not a layout one) — so skipping this half doesn't just leave a
    // horizontally-scrolled-off match unscrolled, it also *poisons* the
    // window-visibility check and canvas-pan target below with an x
    // coordinate that was never actually the match's true on-screen
    // position, wherever this element's own clipped box happens to sit
    // (confirmed directly against CLI.canvas.md's own cached `meshfox -h`
    // output — the "3rd match" in `mcp` landed the camera on empty
    // canvas because the pan target's x came from this exact gap).
    if (ancestor.scrollWidth > ancestor.clientWidth) {
      const rangeRect = range.getBoundingClientRect();
      const ancestorRect = ancestor.getBoundingClientRect();
      if (rangeRect.left < ancestorRect.left || rangeRect.right > ancestorRect.right) {
        ancestor.scrollLeft +=
          (rangeRect.left - ancestorRect.left - ancestorRect.width / 2 + rangeRect.width / 2) / zoom;
      }
    }
    ancestor = ancestor.parentElement;
  }

  const rect = range.getBoundingClientRect();
  const inViewport =
    rect.top >= 0 && rect.left >= 0 && rect.bottom <= window.innerHeight && rect.right <= window.innerWidth;
  if (inViewport || !rf) return;
  const flowPoint = rf.screenToFlowPosition({ x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 });
  rf.setCenter(flowPoint.x, flowPoint.y, { zoom: rf.getZoom(), duration: 400 });
}

// How many consecutive, identically-positioned frames `waitForStableRect`
// needs before it trusts a range's on-screen position — see that
// function's own doc comment.
const STABLE_RECT_FRAMES_REQUIRED = 3;
// Hard cap on how long `waitForStableRect` will keep waiting for a
// position that never settles (e.g. some unrelated animation genuinely
// never stops) — `onSettled` still fires with whatever the position is by
// then, rather than never firing at all.
const STABLE_RECT_MAX_FRAMES = 30;

/**
 * Calls `onSettled` once `range`'s own `getBoundingClientRect()` stops
 * changing between animation frames (`STABLE_RECT_FRAMES_REQUIRED` in a
 * row, within `RECT_EPSILON`px — floating-point paint jitter, not a real
 * change), or once `STABLE_RECT_MAX_FRAMES` have passed either way.
 *
 * Exists because a single fixed delay (this used to be two nested
 * `requestAnimationFrame`s) isn't enough for a real, deep canvas: a newly-
 * unfolded node first mounts with an *estimated* height, and
 * autolayout.ts's real measurement — a `ResizeObserver`-driven reflow in
 * App.tsx (`measuredSignature`) — can take several of its own render
 * passes to settle, not just one, when unfolding reveals a whole subtree
 * rather than a single node (confirmed directly against INTERFACES.canvas.md's own
 * "MCP server" section, several levels deep: two fixed frames settled a
 * small two-level test fixture fine but still occasionally landed the
 * camera on a position the real page hadn't actually reached yet). Rather
 * than guess a bigger fixed number and still be wrong for an even deeper
 * cascade, this just watches the actual quantity that matters — this
 * range's own screen position — and waits until *it* stops moving.
 *
 * Returns a cancel function (used from the calling effect's own cleanup,
 * same as a plain `requestAnimationFrame` id would need).
 */
function waitForStableRect(range: Range, onSettled: () => void): () => void {
  const RECT_EPSILON = 0.5;
  let cancelled = false;
  let frameId: number | undefined;
  let prev: DOMRect | null = null;
  let stableStreak = 0;
  let frameCount = 0;
  function closeEnough(a: DOMRect, b: DOMRect): boolean {
    return (
      Math.abs(a.top - b.top) < RECT_EPSILON &&
      Math.abs(a.left - b.left) < RECT_EPSILON &&
      Math.abs(a.bottom - b.bottom) < RECT_EPSILON &&
      Math.abs(a.right - b.right) < RECT_EPSILON
    );
  }
  function tick() {
    if (cancelled) return;
    const rect = range.getBoundingClientRect();
    stableStreak = prev && closeEnough(prev, rect) ? stableStreak + 1 : 0;
    prev = rect;
    frameCount++;
    if (stableStreak >= STABLE_RECT_FRAMES_REQUIRED || frameCount >= STABLE_RECT_MAX_FRAMES) {
      onSettled();
      return;
    }
    frameId = requestAnimationFrame(tick);
  }
  frameId = requestAnimationFrame(tick);
  return () => {
    cancelled = true;
    if (frameId !== undefined) cancelAnimationFrame(frameId);
  };
}

/**
 * Highlights every occurrence of `data.searchQuery` inside `rootRef`'s own
 * rendered text (title, tags, and — unless folded/still being edited —
 * body: prose, code, cached/live run output, ANSI output, all of it,
 * since this walks the actual live DOM rather than any one content type's
 * own source) via `searchHighlight` above, and — only for the current
 * search candidate (`data.focused`, set by App.tsx's `revealAndFocus`
 * alongside the unfold it already does) — brings this node's *current*
 * occurrence (`data.searchCurrentOccurrence`, App.tsx's own 0-based index
 * within this node's title+text, in the same order this function's own
 * DOM walk finds them: title before body) into view via
 * `ensureRangeVisible` above, not just whichever occurrence happened to be
 * first — a query appearing more than once in one node is that many
 * separate stops (see App.tsx's own `searchMatches` doc comment), each
 * with its own scroll/pan target. That same current occurrence's `Range`
 * also goes into `searchCurrentHighlight`, on top of (not instead of)
 * `searchHighlight`, so it reads as visually distinct from every other
 * match rather than just another same-colored highlight — the only cue
 * beforehand was this node's own `data-focused` outline, useless for
 * telling apart two occurrences *within* the one focused node.
 *
 * Deliberately a DOM `Range` overlay, not real `<mark>` elements spliced
 * into the tree by hand — the body this scans is whatever
 * `ReactMarkdown`/Shiki/`AnsiText` last rendered, still fully owned and
 * reconciled by React; wrapping its text nodes here would fight React's
 * own diffing the next time any of that content actually changes (a live
 * run streaming more output, a re-fetch after `recheck`, ...).
 *
 * `skip` is `true` while this node's own inline text editor is open
 * (`editingText` in `MeshNode`) — its content is a live edit buffer, not
 * rendered prose, and not what search matched against to begin with.
 */
function useSearchHighlight(
  rootRef: React.RefObject<HTMLElement | null>,
  data: Pick<MeshNodeData, "searchQuery" | "searchCurrentOccurrence" | "focused" | "folded" | "text" | "title">,
  skip: boolean,
  documentView = false,
) {
  // `useReactFlow()`'s own returned object/methods aren't guaranteed
  // referentially stable across renders — read via a ref updated every
  // render instead of putting them in the effect's own dependency array,
  // so a change in *their* identity alone never re-triggers this (which
  // would otherwise risk re-scrolling/re-panning on renders that have
  // nothing to do with search at all).
  const rf = useReactFlow();
  const rfRef = useRef(rf);
  rfRef.current = rf;

  useEffect(() => {
    if (!searchHighlight) return;
    const root = rootRef.current;
    const query = skip ? undefined : data.searchQuery?.trim();
    if (!root || !query) return;
    const lowerQuery = query.toLowerCase();
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const ranges: Range[] = [];
    let textNode: Node | null;
    while ((textNode = walker.nextNode())) {
      const text = textNode.textContent ?? "";
      const lowerText = text.toLowerCase();
      let from = 0;
      let idx: number;
      while ((idx = lowerText.indexOf(lowerQuery, from)) !== -1) {
        const range = new Range();
        range.setStart(textNode, idx);
        range.setEnd(textNode, idx + query.length);
        ranges.push(range);
        from = idx + query.length;
      }
    }
    for (const r of ranges) searchHighlight.add(r);

    let currentRange: Range | undefined;
    // Waits for `target`'s own on-screen position to actually settle
    // before measuring/panning to it — see `waitForStableRect`'s own doc
    // comment for why a fixed frame delay isn't enough (a node that just
    // got unfolded this same render mounts with an *estimated* height
    // first; autolayout.ts's real measurement can take several of its own
    // render passes to land, not just one or two, for a deep enough
    // cascade).
    let cancelSettle: (() => void) | undefined;
    if (data.focused && ranges.length > 0) {
      const occurrence = Math.min(Math.max(data.searchCurrentOccurrence ?? 0, 0), ranges.length - 1);
      currentRange = ranges[occurrence];
      searchCurrentHighlight?.add(currentRange);
      const target = currentRange;
      cancelSettle = waitForStableRect(target, () => ensureRangeVisible(target, root, documentView ? null : rfRef.current));
    }

    return () => {
      for (const r of ranges) searchHighlight.delete(r);
      if (currentRange) searchCurrentHighlight?.delete(currentRange);
      cancelSettle?.();
    };
  }, [rootRef, data.searchQuery, data.searchCurrentOccurrence, data.focused, data.folded, data.text, data.title, skip, documentView]);
}

/** JSON Canvas's six numbered color presets — same hex values as
 * `NodeSettings`' own swatch buttons, so what you pick there is exactly
 * what renders here. A color that isn't one of these six is a literal hex
 * string, passed through unchanged. */
const COLOR_PRESETS: Record<string, string> = {
  "1": "#c22b2b",
  "2": "#d9822b",
  "3": "#d9c02b",
  "4": "#3d9e4f",
  "5": "#3d6ef5",
  "6": "#a05dd1",
};

export function resolveNodeColor(color: string | undefined): string | undefined {
  if (!color) return undefined;
  return COLOR_PRESETS[color] ?? color;
}

/** How long the target block's highlight flash stays visible after jumping
 * to it — long enough to catch the eye, short enough not to linger. */
const JUMP_HIGHLIGHT_MS = 1200;

/** Read-only, syntax-highlighted view of one fenced block's own source —
 * Shiki (see `./shiki.ts`), fed a fence's already-in-hand `code` string
 * directly instead of fetching one from the server. Previously
 * `RunnableCodeBlock` rendered this as a bare `<pre><code>{seg.code}</code>
 * </pre>` with no highlighting wired up at all (TODO.canvas.md: "Подсветка
 * синтаксиса в блоках кода в webui не работает") — falls back to that same
 * plain rendering while the grammar is still loading, or when `lang`
 * doesn't match anything Shiki (bundled or a local/global custom grammar)
 * knows.
 */
function HighlightedCode({ code, lang }: { code: string; lang: string }) {
  const [html, setHtml] = useState<string | null>(null);
  // React compares this prop by identity. A fresh object on a status
  // update rewrites innerHTML, replacing the scrollable <pre> even when
  // the highlighted source is unchanged.
  const highlightedHtml = useMemo(() => ({ __html: html ?? "" }), [html]);

  useEffect(() => {
    let cancelled = false;
    void highlightToHtml(code, lang).then((h) => {
      if (!cancelled) setHtml(h);
    });
    return () => {
      cancelled = true;
    };
  }, [code, lang]);

  if (html === null) {
    return (
      <div className="mesh-code-block-source nodrag nopan">
        <pre>
          <code>{code}</code>
        </pre>
      </div>
    );
  }
  return (
    <div
      className="mesh-code-block-source mesh-shiki nodrag nopan"
      // eslint-disable-next-line react/no-danger -- Shiki's own trusted HTML output, not user input
      dangerouslySetInnerHTML={highlightedHtml}
    />
  );
}

/** Keep canonical application state separate, while displaying it at its definition. */
function useBlockApplication(name: string, states: Record<string, LiveBlockState>) {
  const applications = Object.keys(states).filter(key => key === name || key.startsWith(`${name}[`))
    .sort((a, b) => (states[b].startedAt ?? 0) - (states[a].startedAt ?? 0)
      || (states[b].historyId ?? 0) - (states[a].historyId ?? 0) || a.localeCompare(b));
  const active = applications.find(key => states[key].status === "running")
    ?? applications.find(key => states[key].status === "queued");
  const newest = active ?? applications[0];
  const [selected, setSelected] = useState<string>();
  const newestStartedAt = newest ? states[newest].startedAt : undefined;
  const newestHistoryId = newest ? states[newest].historyId : undefined;
  useEffect(() => { if (newest) setSelected(newest); }, [newest, newestStartedAt, newestHistoryId]);
  const application = selected && applications.includes(selected) ? selected : newest ?? name;
  return { application, applications, select: setSelected, live: states[application],
    busy: applications.some(key => states[key].status === "running" || states[key].status === "queued") };
}

function RunnableCodeBlock({ seg, data, nodeId }: { seg: CodeSegment; data: MeshNodeData; nodeId: string }) {
  // A `button` fence has no real code of its own to show/edit — its whole
  // point is a prominent shortcut to its `deps=` chain (see SPEC.md's
  // "Button fences") — so it gets an entirely different, much smaller
  // rendering instead of the ordinary code-editor block below.
  if (seg.lang === BUTTON_LANG) {
    return <ButtonBlock seg={seg} data={data} nodeId={nodeId} />;
  }
  // A `form` fence has no real code either — SPEC.md's "Form fences": its
  // body is a `field var=` list, rendered as labeled inputs + a Send
  // button instead of a code editor (same non-executing-fence family as
  // `button`, same dispatch-on-`lang` pattern just above).
  if (seg.lang === FORM_LANG) {
    return <FormBlock seg={seg} data={data} nodeId={nodeId} />;
  }
  // Independent fold states, each with its own head-bar control:
  // - `expanded` — the block as a whole (code *and* output together),
  //   the original fold toggle this block has always had, always starts
  //   expanded. Collapsing it hides everything, same as collapsing the
  //   containing node would (just scoped to this one block).
  // - `sourceExpanded` — source only, defaults to collapsed when the
  //   fence's own `fold` attribute says so (see SPEC.md's "Runnable code
  //   fences"). Unlike a constraint fence (see `ConstraintFenceBlock`), a
  //   runnable block's own source isn't always the point of reading a
  //   node that's already running and producing output; `fold` exists
  //   for exactly that case (a `form`/`autorun` block whose own result
  //   table is the point, not its source) — collapsing *this* one never
  //   hides the block's own output (see this component's own render
  //   below): a reader watching an `autorun` block's result doesn't want
  //   it to vanish every time they fold the source back out of the way.
  // - `outputExpanded` — output only; survives live/cached output changes.
  // The run/chain/kill buttons in the head stay available in every state.
  const [expanded, setExpanded] = useState(true);
  const [sourceExpanded, setSourceExpanded] = useState(() => !seg.fold);
  const [outputExpanded, setOutputExpanded] = useState(true);
  const [historyOpen, setHistoryOpen] = useState(false);
  const applicationState = useBlockApplication(seg.name, data.liveBlocks);
  const { live, application } = applicationState;
  const queued = live?.status === "queued";
  const running = live?.status === "running";
  const preparing = data.preparingBlocks?.includes(seg.name) ?? false;
  const busy = applicationState.busy || preparing;
  const chainBusy = (queued || running) && live?.viaChain;
  const runBusy = (queued || running) && !live?.viaChain;
  const hasDeps = seg.deps.length > 0;
  const cacheHint = !seg.cache
    ? "output is not cached"
    : data.editMode
      ? "output will be cached in the canvas file"
      : "output won't be saved — click Edit to persist it";
  const chainTitle = hasDeps
    ? `runs its dependency chain first, then this block (${cacheHint}): ${seg.deps.join(", ")} → ${seg.name}`
    : cacheHint;
  const runTitle = hasDeps
    ? `runs only this block, skipping its deps= chain (${cacheHint})`
    : cacheHint;

  // This block's own live entry in the polled service registry (see
  // `MeshNodeData.services`'s doc comment) — `undefined` both for a
  // non-`service` block and for a `service` block never yet spawned (or
  // spawned by a different process that hasn't registered here). Drives
  // the tag's own dot color/animation right on the block, not just the
  // node-level `ServiceBadge` — see this tag's own render site below.
  const serviceStatus = seg.service ? data.services?.find((s) => s.block === seg.name)?.status : undefined;
  const queuedLabel = live?.connecting ? "connecting…" : "queued…";
  const runLabel = preparing && !applicationState.busy ? "preparing…" : !runBusy ? `run ${seg.name}` : queued ? queuedLabel : `running ${seg.name}…`;
  const chainLabel = !chainBusy ? `⛓ run chain: ${seg.name}` : queued ? queuedLabel : "running chain…";
  // `tty` opens a `TtyPanel` (a real terminal) instead of streaming
  // captured output into this node's body — a separate handler, since
  // it's not the same "queued/running/killed in liveBlocks" state machine
  // at all (see App.tsx's `onRunTty` vs `onRun`).
  const runHandler = seg.tty
    ? () => data.onRunTty(seg.name, false, seg.autoclose)
    : () => data.onRun(seg.name, false);
  const chainHandler = seg.tty
    ? () => data.onRunTty(seg.name, true, seg.autoclose)
    : () => data.onRun(seg.name, true);

  return (
    <div className="mesh-code-block" id={blockDomId({ nodeId, blockName: seg.name })}>
      <div className="mesh-code-block-head">
        <FoldToggle
          folded={!expanded}
          onToggle={() => setExpanded((e) => !e)}
          foldedTitle="Show this block (code + output)"
          unfoldedTitle="Collapse this block (code + output)"
        />
        {expanded && (
          <button
            type="button"
            className={
              sourceExpanded
                ? "mesh-code-source-toggle nodrag"
                : "mesh-code-source-toggle mesh-code-source-toggle-collapsed nodrag"
            }
            onClick={() => setSourceExpanded((s) => !s)}
            title={sourceExpanded ? "Hide the code (output stays visible)" : "Show the code"}
          >
            ‹/›
          </button>
        )}
        {expanded && !seg.tty && (
          <button
            type="button"
            className="mesh-code-source-toggle nodrag"
            onClick={() => setOutputExpanded((value) => !value)}
            aria-expanded={outputExpanded}
            title={outputExpanded ? "Hide output (code stays visible)" : "Show output"}
          >
            output {outputExpanded ? "▾" : "▸"}
          </button>
        )}
        {expanded && !seg.service && !data.serverless && (
          <button
            type="button"
            className={
              historyOpen
                ? "mesh-code-source-toggle nodrag"
                : "mesh-code-source-toggle mesh-code-source-toggle-collapsed nodrag"
            }
            onClick={() => setHistoryOpen((o) => !o)}
            title={
              historyOpen
                ? "Hide this block's run history"
                : "Show this block's run history — earlier runs' exit code, time and (except for a tty block) output, kept by the server across restarts"
            }
            aria-label="Run history"
          >
            <svg
              className="mesh-history-icon"
              viewBox="0 0 16 16"
              width="1.15em"
              height="1.15em"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.5"
              strokeLinecap="round"
              strokeLinejoin="round"
              aria-hidden="true"
            >
              <circle cx="8" cy="8" r="6" />
              <path d="M8 4.6V8l2.3 1.5" />
            </svg>
          </button>
        )}
        <span className="mesh-code-lang">
          {seg.lang}
          {seg.interpreter && <span className="mesh-code-interpreter"> #!{seg.interpreter}</span>}
        </span>
        {seg.tty && (
          <span className="mesh-tty-badge" title="Runs in a real interactive terminal, not captured/streamed output">
            tty
          </span>
        )}
        {seg.tangle && (
          <span
            className="mesh-tangle-badge"
            title="Runs from a stable hidden file, .meshfox-tangle-<canvas file>__<block>.<ext>, in the block's working directory — so relative imports and the project's package.json/tsconfig apply"
          >
            tangle
          </span>
        )}
        {seg.service && (
          <span
            className={
              serviceStatus === "running"
                ? "mesh-service-tag mesh-service-tag-running"
                : serviceStatus === "crashed"
                  ? "mesh-service-tag mesh-service-tag-crashed"
                  : "mesh-service-tag mesh-service-tag-idle"
            }
            title={
              serviceStatus === "running"
                ? "Service running — click ⚙ services for status/log/stop"
                : serviceStatus === "crashed"
                  ? "Service crashed — click ⚙ services for its exit code/log"
                  : "Service not running. Starts a long-lived background process instead of running to completion — 'done' means spawned, not exited. Experimental, see SPEC.md's 'Service blocks (experimental)'."
            }
          >
            service
          </span>
        )}
        {!data.noExec && (
          <>
        <button
          disabled={busy}
          aria-busy={busy}
          onClick={runHandler}
          title={seg.tty ? "Opens an interactive terminal for this block" : runTitle}
        >
          {busy && <span className="mesh-node-running-spinner" aria-hidden="true" />}
          {runLabel}
        </button>
        {hasDeps && (
          <button
            className="mesh-run-chain"
            disabled={busy}
            aria-busy={busy}
            onClick={chainHandler}
            title={seg.tty ? "Runs its dependency chain first, then opens an interactive terminal for this block" : chainTitle}
          >
            {busy && <span className="mesh-node-running-spinner" aria-hidden="true" />}
            {chainLabel}
          </button>
        )}
        {seg.service ? (
          // A service outlives the request that spawned it — the ordinary
          // kill button (`onKill`, `runId`-scoped to *this* run) is a
          // no-op for it by the time anyone would click it (the run
          // already ended with `service-started`, see App.tsx). Open the
          // service panel instead — stop/restart/log all live there, not
          // here. Shown regardless of `running`: a service already up from
          // an earlier session (before this page even loaded) still needs
          // this way in, not just while a fresh run is streaming.
          <button
            type="button"
            className="mesh-service-manage-button"
            onClick={data.onOpenServicePanel}
            title="Open the service panel — status, log, resource usage, stop/restart"
          >
            ⚙ services
          </button>
        ) : (
          running && (
            <button
              type="button"
              className="mesh-kill-button"
              onClick={() => data.onKill(application)}
              title="Kill this run — terminates the process (and anything it spawned), and stops the rest of its dependency chain, in case it's hung"
            >
              ⏹ kill
            </button>
          )
        )}
          </>
        )}
      </div>
      <BlockDetails seg={seg} data={data} nodeId={nodeId} />
      {expanded && (
        <>
          {sourceExpanded && <HighlightedCode code={seg.code} lang={seg.lang} />}
          {/* Deliberately outside `sourceExpanded` (but still inside the
           * whole-block `expanded`) — folding just the source away
           * shouldn't also hide whatever it already produced (see this
           * component's own `sourceExpanded` doc comment/SPEC.md's
           * "Runnable code fences", the `fold` attribute this decoupling
           * exists for); collapsing the *whole* block still hides both
           * together, same as it always has. */}
          {applicationState.applications.some(name => name !== seg.name) && (
            <div className="mesh-block-application nodrag nopan">
              <label>Application <select aria-label={`Application of ${seg.name}`} value={application}
                onChange={event => applicationState.select(event.target.value)}>
                {applicationState.applications.map(name => <option key={name} value={name}>{name} · {data.liveBlocks[name].status}</option>)}
              </select></label>
            </div>
          )}
          {seg.tty ? (
            <TtyRunStatus live={live} />
          ) : (
            outputExpanded && <RunOutput seg={seg} live={live} assetBase={data.assetBase} />
          )}
        </>
      )}
      {historyOpen && !seg.service && (
        <RunHistoryDialog
          nodeId={nodeId}
          blockName={seg.name}
          tty={seg.tty}
          liveStatus={live?.status}
          onClose={() => setHistoryOpen(false)}
        />
      )}
    </div>
  );
}

function BlockDetails({ seg, data, nodeId }: { seg: CodeSegment; data: MeshNodeData; nodeId: string }) {
  const deps = seg.declaredDeps ?? seg.deps;
  const leases = seg.leases ?? [];
  const extendsRefs = seg.extends ?? [];
  const exported = exportsForBlock(data.varDecls, nodeId, seg.name);
  const implicit = implicitDepsForBlock(nodeId, seg.envRefs.map(ref => ref.varName),
    interpreterVarRefsNaive(seg.interpreter), data.varDecls);
  const { setCenter, getNode, getZoom } = useReactFlow();
  // Jumps to a dependency's own block: pans/centers its owning node (if
  // it's a different one) via React Flow, then scrolls to and briefly
  // highlights the block itself inside that node's body.
  const jumpTo = (raw: string) => {
    const target = parseBlockRef(raw, nodeId);
    if (target.nodeId !== nodeId) {
      const flowNode = getNode(target.nodeId);
      if (flowNode) {
        const w = flowNode.measured?.width ?? flowNode.width ?? 280;
        const h = flowNode.measured?.height ?? flowNode.height ?? 160;
        setCenter(flowNode.position.x + w / 2, flowNode.position.y + h / 2, {
          zoom: getZoom(),
          duration: 400,
        });
      }
    }
    const el = document.getElementById(blockDomId(target));
    if (!el) return;
    el.scrollIntoView({ behavior: "smooth", block: "center" });
    el.classList.add("mesh-code-block-flash");
    window.setTimeout(() => el.classList.remove("mesh-code-block-flash"), JUMP_HIGHLIGHT_MS);
  };

  const templates = seg.envRefs.filter(ref => ref.varName.includes("${"));
  const applications = Object.keys(data.liveBlocks).filter(name => name.startsWith(`${seg.name}[`)).sort((a, b) => a.localeCompare(b));
  if ((seg.args?.length ?? 0) + (seg.inputs?.length ?? 0) + (seg.outputs?.length ?? 0) + templates.length + exported.length + deps.length + leases.length + extendsRefs.length + implicit.length === 0) return null;
  return (
    <div className="mesh-block-details nodrag">
      {deps.length > 0 && <div className="mesh-block-detail-row">
        <span className="mesh-block-detail-label">deps</span>
        <div className="mesh-block-detail-values">{deps.map(raw => (
          <button key={raw} type="button" className="mesh-dep-link" onClick={() => jumpTo(raw)} title={`jump to ${raw}`}>{raw}</button>
        ))}</div>
      </div>}
      {extendsRefs.length > 0 && <div className="mesh-block-detail-row">
        <span className="mesh-block-detail-label" title="Code of these blocks runs in front of this block's own; they are not run and are not dependencies">extends</span>
        <div className="mesh-block-detail-values">{extendsRefs.map(raw => (
          <button key={raw} type="button" className="mesh-dep-link" onClick={() => jumpTo(raw)} title={`jump to ${raw}`}>{raw}</button>
        ))}</div>
      </div>}
      {leases.length > 0 && <div className="mesh-block-detail-row">
        <span className="mesh-block-detail-label" title="Service held for the duration of this run">lease</span>
        <div className="mesh-block-detail-values">{leases.map(raw => (
          <button key={raw} type="button" className="mesh-dep-link" onClick={() => jumpTo(raw)} title={`jump to ${raw}`}>{raw}</button>
        ))}</div>
      </div>}
      {implicit.length > 0 && <div className="mesh-block-detail-row">
        <span className="mesh-block-detail-label">via var</span>
        <div className="mesh-block-detail-values">{implicit.map(({varName, source}) => {
          const raw = source.nodeId === nodeId ? source.blockName : `${source.nodeId}/${source.blockName}`;
          return <div key={varName}><code>{varName}</code>{" → "}<button type="button" className="mesh-dep-link" onClick={() => jumpTo(raw)} title={`jump to ${raw}`}>{raw}</button></div>;
        })}</div>
      </div>}
      {exported.length > 0 && <div className="mesh-block-detail-row">
        <span className="mesh-block-detail-label">exports</span>
        <div className="mesh-block-detail-values">{exported.map(variable => (
          <div className="mesh-block-argument" key={variable.name}>
            <code>{variable.name}</code><span className="mesh-block-argument-type">{variable.type}</span>
          </div>
        ))}</div>
      </div>}
      {templates.map(ref => <div className="mesh-block-detail-row" key={ref.localName}>
        <span className="mesh-block-detail-label">env</span>
        <div className="mesh-block-detail-values">
          <code>{ref.localName} ← {ref.varName}</code>
          {applications.map(application => {
            const selected = selectedEnvNames(ref.varName, application);
            if (!selected) return null;
            const source = data.varDecls.get(selected)?.from;
            return <code key={application}>{application}: {selected}{source ? ` ← ${source.nodeId}/${source.blockName}` : ""}</code>;
          })}
        </div>
      </div>)}
      {(seg.args?.length ?? 0) > 0 && <div className="mesh-block-detail-row">
        <span className="mesh-block-detail-label">args</span>
        <div className="mesh-block-detail-values">{seg.args!.map(arg => (
          <div className="mesh-block-argument" key={arg.name}>
            <code>{arg.name}</code><span className="mesh-block-argument-type">{arg.type}</span>
            {arg.choices.length > 0 && <code>[{arg.choices.join(" | ")}]</code>}
            {arg.choicesVar && <code>[from ${arg.choicesVar}]</code>}
            {arg.required && <span className="mesh-block-required">required</span>}
            {arg.default !== undefined && <span>{arg.required ? "suggestion" : "default"}: <code>{JSON.stringify(arg.default)}</code></span>}
          </div>
        ))}</div>
      </div>}
      {(["inputs", "outputs"] as const).map(kind => (seg[kind]?.length ?? 0) > 0 && (
        <div className="mesh-block-detail-row" key={kind}>
          <span className="mesh-block-detail-label">{kind}</span>
          <div className="mesh-block-detail-values">{seg[kind]!.map((path, index) => <code key={index}>{path}</code>)}</div>
        </div>
      ))}
    </div>
  );
}

/** Renders a `` ```button `` fence (see SPEC.md's "Button fences") as a
 * single prominent button, with no card/border around it — just the
 * button itself (plus a kill button alongside it while running), in place
 * of the ordinary bordered code-editor block. There's no separate
 * `label=` attribute: the fence's own body *is* its caption (falling back
 * to its `name` when blank), never executed as code — clicking it only
 * ever runs its `deps=` chain (the equivalent of "⛓ run chain" — there's
 * no "just this block" to run, since it has no real code of its own). */
function ButtonBlock({ seg, data, nodeId }: { seg: CodeSegment; data: MeshNodeData; nodeId: string }) {
  const { live, application, busy: applicationBusy } = useBlockApplication(seg.name, data.liveBlocks);
  const preparing = data.preparingBlocks?.includes(seg.name) ?? false;
  const busy = applicationBusy || preparing;
  const queued = live?.status === "queued";
  const running = live?.status === "running";
  const caption = seg.code.trim() || seg.name;
  const buttonLabel = preparing && !applicationBusy ? "preparing…" : !busy ? caption : queued ? (live?.connecting ? "connecting…" : "queued…") : "running…";

  const trigger = useRef<HTMLDivElement>(null);
  const tooltip = useRef<HTMLDivElement>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const tooltipId = `mesh-button-details-${nodeId}-${seg.name}`;
  const showDetails = () => {
    if (closeTimer.current) clearTimeout(closeTimer.current);
    const popup = tooltip.current;
    const anchor = trigger.current;
    if (!popup || !anchor || !popup.querySelector('.mesh-block-details')) return;
    popup.showPopover();
    const rect = anchor.getBoundingClientRect();
    const box = popup.getBoundingClientRect();
    popup.style.left = `${Math.max(8, Math.min(rect.left, window.innerWidth - box.width - 8))}px`;
    popup.style.top = `${Math.max(8, rect.bottom + box.height + 8 <= window.innerHeight ? rect.bottom + 8 : rect.top - box.height - 8)}px`;
  };
  const hideDetails = () => {
    if (closeTimer.current) clearTimeout(closeTimer.current);
    closeTimer.current = setTimeout(() => tooltip.current?.hidePopover(), 150);
  };
  useEffect(() => () => {
    if (closeTimer.current) clearTimeout(closeTimer.current);
  }, []);

  // A button only ever runs its dependency chain: with nothing runnable, it
  // has no reason to be on the page.
  if (data.noExec) return null;

  return (
    <div className="mesh-button-block" ref={trigger}
      onMouseEnter={showDetails} onMouseLeave={hideDetails}
      onFocus={showDetails} onBlur={hideDetails}
      onKeyDown={event => { if (event.key === "Escape") tooltip.current?.hidePopover(); }}
      id={blockDomId({ nodeId, blockName: seg.name })}>
      <button
        type="button"
        className="mesh-run-button"
        disabled={busy}
        aria-busy={busy}
        onClick={() => data.onRun(seg.name, true)}
        aria-details={tooltipId}
      >
        {busy && <span className="mesh-node-running-spinner" aria-hidden="true" />}
        {buttonLabel}
      </button>
      <div ref={tooltip} id={tooltipId} popover="manual" role="dialog" aria-label={`Details for ${caption}`}
        className="mesh-button-details-popover" onMouseEnter={showDetails} onMouseLeave={hideDetails}>
        <BlockDetails seg={seg} data={data} nodeId={nodeId} />
      </div>
      {running && (
        <button
          type="button"
          className="mesh-kill-button"
          onClick={() => data.onKill(application)}
          title="Kill this run — terminates the process (and anything it spawned), and stops the rest of its dependency chain, in case it's hung"
        >
          ⏹ kill
        </button>
      )}
    </div>
  );
}

// Mirrors `VarsForm.tsx`'s own `isValidValue`/`INT_PATTERN` — kept as a
// separate copy rather than importing from there (that component owns the
// document-wide "configure variables" modal; this is a structurally
// unrelated surface that happens to need the same one check).
const FORM_FIELD_INT_PATTERN = /^[+-]?\d+$/;

function isValidFormFieldValue(f: FormFieldStatus, value: string): boolean {
  if (f.nullable && value === NULL_VALUE) return true;
  if (f.type === "date" || f.type === "datetime") return isValidDateValue(f.type, value);
  return f.type !== "int" || FORM_FIELD_INT_PATTERN.test(value);
}

function initialFormFieldValue(f: FormFieldStatus): string {
  // A secret's value is never sent here: only "no value" can be shown.
  if (f.secret) return f.nullable && f.secretState === "null" ? "@null" : "";
  if (f.value !== undefined) return f.value;
  if (f.type === "bool") return "false";
  if (f.type === "select") return f.choices?.[0] ?? "";
  if (f.type === "list") return "[]";
  return "";
}

/**
 * A `form`-lang fence (see SPEC.md's "Form fences"): fetches its own
 * `field var=` list server-side (`GET /api/form/fields` — the server
 * re-derives it from the canvas, never trusts a client-parsed copy for
 * anything that affects correctness) and renders each as a labeled input,
 * same per-type control `VarsForm.tsx`'s own "configure variables" modal
 * already uses, plus a Send button. Nothing happens live as values are
 * typed — only clicking Send (`data.onSubmitForm`) commits them, which is
 * what may in turn auto-start an `autorun` block elsewhere (never this
 * block itself — a form has no code of its own to run).
 */
function FormBlock({ seg, data, nodeId }: { seg: CodeSegment; data: MeshNodeData; nodeId: string }) {
  const [fields, setFields] = useState<FormFieldStatus[] | null>(null);
  const [sendCaption, setSendCaption] = useState("Send");
  const [cancelCaption, setCancelCaption] = useState("Cancel");
  const [text, setText] = useState<string[]>([]);
  // A run is parked on this form: it waits for an answer, so Send is allowed
  // even though a run is in progress, and Cancel fails that run.
  const [awaiting, setAwaiting] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const [values, setValues] = useState<Record<string, string>>({});
  // Fields nobody has changed, with what they were filled with. A Send leaves
  // them out, so each keeps whatever value the run already has (and a secret
  // one never reaches this form at all).
  const [untouched, setUntouched] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const runInProgress = useContext(ForegroundRunContext);

  const loadFields = useCallback(
    (isCancelled: () => boolean) =>
      fetchFormFields(nodeId, seg.name)
        .then(({ send, cancel, text: lines, awaiting: waiting, fields: f }) => {
          if (isCancelled()) return;
          setSendCaption(send);
          setCancelCaption(cancel);
          setText(lines);
          setAwaiting(waiting);
          setFields(f);
          setValues(Object.fromEntries(f.map((field) => [field.name, initialFormFieldValue(field)])));
          setUntouched(Object.fromEntries(f.map((field) => [field.name, initialFormFieldValue(field)])));
        })
        .catch((e) => {
          if (!isCancelled()) setError(String(e));
        }),
    [nodeId, seg.name],
  );

  useEffect(() => {
    // A form only feeds blocks that run; there is nothing to ask the server.
    if (data.noExec) return;
    let cancelled = false;
    void loadFields(() => cancelled);
    return () => {
      cancelled = true;
    };
  }, [loadFields, seg.code, data.noExec]);

  // The server reset this form's fields (Reset button anywhere, CLI/MCP, or
  // the automatic reset after a Send): show the defaults again.
  useEffect(() => {
    if (data.noExec) return;
    const onReset = (e: Event) => {
      const d = (e as CustomEvent<{ nodeId: string; block: string }>).detail;
      if (d.nodeId === nodeId && d.block === seg.name) {
        setError(null);
        void loadFields(() => false);
      }
    };
    window.addEventListener(FORM_RESET_EVENT, onReset);
    return () => window.removeEventListener(FORM_RESET_EVENT, onReset);
  }, [nodeId, seg.name, data.noExec, loadFields]);

  // A run parked on / released from this form (any tab, the CLI, MCP).
  useEffect(() => {
    if (data.noExec) return;
    const matches = (e: Event) => {
      const d = (e as CustomEvent<{ nodeId: string; block: string }>).detail;
      return d.nodeId === nodeId && d.block === seg.name;
    };
    const onAwaited = (e: Event) => {
      if (!matches(e)) return;
      setAwaiting(true);
      void loadFields(() => false);
      rootRef.current?.scrollIntoView?.({ block: "nearest", behavior: "smooth" });
    };
    const onResolved = (e: Event) => {
      if (matches(e)) setAwaiting(false);
    };
    window.addEventListener(FORM_AWAITED_EVENT, onAwaited);
    window.addEventListener(FORM_RESOLVED_EVENT, onResolved);
    return () => {
      window.removeEventListener(FORM_AWAITED_EVENT, onAwaited);
      window.removeEventListener(FORM_RESOLVED_EVENT, onResolved);
    };
  }, [nodeId, seg.name, data.noExec, loadFields]);

  const handleCancel = () => {
    setError(null);
    cancelForm(nodeId, seg.name).catch((e) => setError(String(e)));
  };

  // Ticking "no value" and unticking it goes through here alone, so it leaves
  // an untouched field untouched; typing goes through `set`.
  const choose = (name: string, value: string) => setValues((prev) => ({ ...prev, [name]: value }));
  const set = (name: string, value: string) => {
    choose(name, value);
    setUntouched((prev) => Object.fromEntries(Object.entries(prev).filter(([key]) => key !== name)));
  };
  const isKept = (name: string) => name in untouched && untouched[name] === (values[name] ?? "");

  const handleSend = () => {
    if (!fields) return;
    const invalid = fields.find((f) => !isKept(f.name) && !isValidFormFieldValue(f, values[f.name] ?? ""));
    if (invalid) {
      setError(
        invalid.type === "date" || invalid.type === "datetime"
          ? dateValueProblem(invalid.type, invalid.label ?? invalid.prompt, values[invalid.name] ?? "")
          : `${invalid.prompt} needs a whole number (like 42 or -3), not ${JSON.stringify(values[invalid.name])}.`,
      );
      return;
    }
    setError(null);
    setSubmitting(true);
    try {
      const sent = Object.fromEntries(Object.entries(values).filter(([name]) => !isKept(name)));
      data.onSubmitForm(seg.name, sent);
      // What was sent is the user's own from now on: going back to what the
      // field started with is a change too.
      setUntouched((prev) => Object.fromEntries(Object.entries(prev).filter(([name]) => !(name in sent))));
    } finally {
      setSubmitting(false);
    }
  };

  const handleReset = () => {
    setError(null);
    resetForm(nodeId, seg.name)
      .then(() => loadFields(() => false))
      .catch((e) => setError(String(e)));
  };

  const renderField = (f: NonNullable<typeof fields>[number], i: number) => {
    const label = f.label ?? f.prompt;
    const value = values[f.name] ?? "";
    if (f.type === "bool") {
      return (
        <input
          type="checkbox"
          checked={value === "true"}
          onChange={(e) => set(f.name, e.target.checked ? "true" : "false")}
        />
      );
    }
    if (f.type === "select") {
      return (
        <ChoiceSelect
          value={value}
          choices={f.choices ?? []}
          onChange={(next) => set(f.name, next)}
          label={label}
          autoFocus={i === 0}
          pending={f.choicesPending}
        />
      );
    }
    if (f.type === "list") {
      return (
        <ListField
          value={value}
          choices={f.choices}
          onChange={(next) => set(f.name, next)}
          label={label}
          autoFocus={i === 0}
        />
      );
    }
    if (f.type === "dir" || f.type === "file") {
      return (
        <PathField
          kind={f.type}
          mode={f.mode}
          ext={f.ext}
          value={value}
          onChange={(next) => set(f.name, next)}
          label={label}
          autoFocus={i === 0}
        />
      );
    }
    if (f.type === "date" || f.type === "datetime") {
      return (
        <DateField
          kind={f.type}
          value={value}
          onChange={(next) => set(f.name, next)}
          label={label}
          autoFocus={i === 0}
        />
      );
    }
    if (f.type === "string" && !f.secret) {
      return <SuggestInput value={value} onChange={(next) => set(f.name, next)} suggest={f.suggest} autoFocus={i === 0} />;
    }
    return (
      <input
        type={f.type === "int" ? "number" : f.secret ? "password" : "text"}
        step={f.type === "int" ? 1 : undefined}
        value={value}
        placeholder={f.secretState === "set" && isKept(f.name) ? "(set)" : undefined}
        onChange={(e) => set(f.name, e.target.value)}
        autoFocus={i === 0}
      />
    );
  };

  if (data.noExec) return null;

  if (fields === null) {
    return (
      <div className="mesh-form-block" id={blockDomId({ nodeId, blockName: seg.name })}>
        {error ? <p className="vars-modal-error">{error}</p> : <p>loading form…</p>}
      </div>
    );
  }

  return (
    <div
      className={`mesh-form-block${awaiting ? " mesh-form-awaiting" : ""}`}
      id={blockDomId({ nodeId, blockName: seg.name })}
      ref={rootRef}
    >
      {awaiting && <p role="status">A run is waiting for this form.</p>}
      {text.map((line, i) => (
        <p key={i} className="mesh-form-text">
          {line}
        </p>
      ))}
      {error && <p className="vars-modal-error">{error}</p>}
      {fields.map((f, i) => (
        <FieldBox key={f.name} list={f.type === "list" || f.nullable === true}>
          <span>{f.label ?? f.prompt}</span>
          <NullableField v={f} value={values[f.name] ?? ""} onChange={(next) => choose(f.name, next)}>
            {() => renderField(f, i)}
          </NullableField>
        </FieldBox>
      ))}
      <button
        type="button"
        className="mesh-run-button"
        disabled={submitting || (runInProgress && !awaiting)}
        title={
          runInProgress && !awaiting
            ? "A run is in progress — wait for it to finish (or stop it) before sending"
            : undefined
        }
        onClick={handleSend}
      >
        {sendCaption}
      </button>
      {awaiting && (
        <button
          type="button"
          className="mesh-run-button"
          title="Fail the run that is waiting on this form"
          onClick={handleCancel}
        >
          {cancelCaption}
        </button>
      )}
      <button
        type="button"
        className="mesh-run-button"
        disabled={submitting || runInProgress}
        title={
          runInProgress
            ? "A run is in progress — wait for it to finish (or stop it) before resetting"
            : "Put every field back to its default"
        }
        onClick={handleReset}
      >
        Reset
      </button>
    </div>
  );
}

/** A ticking elapsed-time counter for a still-`"running"` step — like
 * Livebook's own live cell timer. Purely client-side wall-clock
 * (`Date.now() - startedAt`, re-rendered every 200ms via its own interval)
 * — an approximation good enough to watch tick up, not meant to match the
 * server's own authoritative `durationMs` (see `LiveBlockState.startedAt`'s
 * own doc comment) to the millisecond. */
function LiveElapsed({ startedAt }: { startedAt: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 200);
    return () => window.clearInterval(id);
  }, []);
  return <>{formatDurationMs(Math.max(0, now - startedAt))}</>;
}

/** The `"skipped"` branch of `LiveRunOutput` — never the block actually
 * requested (only a pulled-in dependency — see SPEC.md's "Runnable code
 * fences"), so there's no fresh output from *this* run: the server sends
 * whatever it printed last time it *actually* ran instead (`step-skipped`'s
 * own `output`/`durationMs`, see `./api.ts`'s `RunEvent`), shown here
 * collapsed by default — it's stale-by-definition (the whole point of the
 * skip is "nothing changed since"), so worth having a click away without
 * cluttering a chain of several skipped steps in a row by default. */
function SkippedRunOutput({ live }: { live: LiveBlockState }) {
  const [expanded, setExpanded] = useState(false);
  const duration =
    live.durationMs !== undefined ? ` · ${formatDurationMs(live.durationMs)}` : undefined;
  return (
    <div className="mesh-code-output" data-exit="skipped">
      <div className="mesh-code-output-head">
        {live.text && (
          <FoldToggle
            folded={!expanded}
            onToggle={() => setExpanded((e) => !e)}
            foldedTitle="Show its output from that earlier run"
            unfoldedTitle="Hide its output from that earlier run"
          />
        )}
        skipped · already ran this session, unchanged{duration}
      </div>
      {expanded && live.text && (
        <pre>
          <code><AnsiText text={live.text} /></code>
        </pre>
      )}
    </div>
  );
}

/** The `"blocked"` branch of `LiveRunOutput` — this block never actually
 * ran (see `LiveBlockState.status`'s doc comment): something earlier in its
 * own chain failed or was killed, so the server gave up on the rest of the
 * chain before ever reaching it. No output/duration to show (there's
 * nothing to expand, unlike `SkippedRunOutput`), just why it's not the
 * "queued…" it was stuck reading before this status existed — the run/chain
 * buttons above this are already re-enabled (this status is neither `busy`
 * in `RunnableCodeBlock`), so retrying is just clicking them again. */
function BlockedRunOutput() {
  return (
    <div className="mesh-code-output" data-exit="blocked">
      <div className="mesh-code-output-head">blocked · a dependency in its chain failed</div>
    </div>
  );
}

/** Renders a `output="markdown"` block's captured stdout as real Markdown
 * (SPEC.md's "Cached output") instead of the `<pre><AnsiText/></pre>` every
 * other block's output gets — same `ReactMarkdown` setup (plugins,
 * `assetBase`-aware link/image resolution) `MeshNodeBody`'s own prose
 * segments use, via `makeMarkdownComponents`, so an `output="markdown"`
 * block's rendered table/etc. looks and behaves exactly like any other
 * Markdown in the node.
 *
 * `stderrText`, if present (`core::output::render_output_block_markdown`
 * captures stderr separately from stdout — see `CachedOutput.stderrText`'s
 * own doc comment), renders first as an ordinary `<pre><AnsiText/></pre>`
 * block, same treatment `RunOutput`'s default text-mode rendering already
 * gives a whole block's output — stderr was never meant to be parsed as
 * this block's Markdown content, so it stays visually distinct from it
 * rather than folded into the same `ReactMarkdown` call.
 *
 * The `.mesh-code-output-markdown` wrapper gives this (both halves
 * together) its own inset padding and dashed top separator (`index.css`),
 * mirroring `.mesh-code-output pre`'s own treatment — `.mesh-code-output`
 * itself has no padding of its own (every other kind of content it holds,
 * `pre` included, supplies its own), and a bare `<table>`'s per-cell
 * borders would otherwise land flush against the box's own border with
 * nothing else here to create that gap. */
function MarkdownOutput({
  text,
  stderrText,
  assetBase,
}: {
  text: string;
  stderrText?: string;
  assetBase?: string;
}) {
  const components = useMemo(() => makeMarkdownComponents(assetBase), [assetBase]);
  return (
    <div className="mesh-code-output-markdown">
      {stderrText && (
        <pre>
          <code><AnsiText text={stderrText} /></code>
        </pre>
      )}
      <ReactMarkdown
        remarkPlugins={[remarkGfm, mathRemarkPlugin, remarkImageAttrs, remarkColorSpans, remarkSubSup, remarkGfmAlerts]}
        rehypePlugins={mathRehypePlugins}
        components={components}
        urlTransform={allowDataImageUrls}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}

/** Live output (queued/running/done/killed, from the current run) — shared
 * by `RunOutput` (a fenced block's own output, falling back to its cached
 * copy when nothing's live — see below) and a runnable `file` node's own
 * body (`NodeBodyContent`), which has no cached copy to fall back to at
 * all. Never shown at all for a read-only run beyond this component's own
 * lifetime (a page reload loses it, same as the transient-output behavior
 * this replaces always had).
 *
 * `outputMarkdown` (default `false`, since a `file` node's own live output
 * has no `output=` attribute to read it from) only switches the *finished*
 * (`"done"`) rendering to Markdown — a still-`"running"` stream is shown
 * raw regardless, the same way a Jupyter cell doesn't try to incrementally
 * render partial rich output either; it only ever renders once a
 * `display_data` payload is complete.
 *
 * `outputImage` (an `output="image"` block: its block name plus its
 * `output-attrs=`) turns the finished run's stdout — the raw SVG — into the
 * same one-line Markdown image the cached copy has (`imageOutputMarkdown`).
 * A failed run, or stdout that isn't an SVG, isn't an image: it falls back
 * to the plain streamed text below. */
function LiveRunOutput({
  live,
  outputMarkdown = false,
  outputImage,
  assetBase,
}: {
  live: LiveBlockState;
  outputMarkdown?: boolean;
  outputImage?: { name: string; attrs?: string };
  assetBase?: string;
}) {
  if (live.status === "skipped") {
    return <SkippedRunOutput live={live} />;
  }
  if (live.status === "blocked") {
    return <BlockedRunOutput />;
  }
  const duration =
    live.durationMs !== undefined ? ` · ${formatDurationMs(live.durationMs)}` : undefined;
  const label =
    live.status === "killed" ? (
      <>killed{duration}</>
    ) : live.status === "running" ? (
      <>running… {live.startedAt !== undefined && <LiveElapsed startedAt={live.startedAt} />}</>
    ) : live.status === "started" ? (
      <>started</>
    ) : (
      <>
        {live.exitCode === undefined ? "output · failed to run" : `output · exit ${live.exitCode}`}
        {duration}
      </>
    );
  const exitState =
    live.status === "killed"
      ? "killed"
      : live.status === "running"
        ? "running"
        : live.status === "started"
          ? "started"
          : live.exitCode === 0
            ? "ok"
            : "fail";
  // `RunEvent::Output`'s own `stream` tag (see `App.tsx`'s `appendOutputLine`)
  // is what makes this possible at all: `live.stdoutText`/`.stderrText`
  // accumulate separately from `live.text` (the merged view, still used
  // for every non-markdown block) as each line arrives, the same split
  // `ExecOutput.stdout`/`.stderr` gives a `cache`d run's persisted result —
  // so the live "done" view renders correctly split even before `App.tsx`
  // reloads the canvas and swaps in the cached copy.
  const imageMarkdown =
    outputImage && live.status === "done"
      ? imageOutputMarkdown(outputImage.name, live.stdoutText ?? "", live.exitCode, outputImage.attrs)
      : null;
  const renderMarkdown =
    outputMarkdown &&
    live.status === "done" &&
    (live.stdoutText !== undefined || live.stderrText !== undefined) &&
    (!outputImage || imageMarkdown !== null);
  return (
    <div className="mesh-code-output" data-exit={exitState}>
      <div className="mesh-code-output-head">
        {label}
        <span className="mesh-code-output-transient"> · not saved</span>
      </div>
      {renderMarkdown && (
        <MarkdownOutput text={imageMarkdown ?? live.stdoutText ?? ""} stderrText={live.stderrText} assetBase={assetBase} />
      )}
      {live.text && !renderMarkdown && (
        <pre>
          <code><AnsiText text={live.text} /></code>
        </pre>
      )}
    </div>
  );
}

/** A `tty` block's last run, as a one-line status under it — a terminal
 * session's output isn't stored, so there is nothing else to show, but its
 * outcome and time are (and a successful run is otherwise invisible: the node's
 * failed badge only ever appears for a failure). Same look as a plain block's
 * output header. */
function TtyRunStatus({ live }: { live?: LiveBlockState }) {
  if (!live || (live.status !== "running" && live.status !== "done" && live.status !== "killed")) return null;
  const duration = live.durationMs !== undefined ? ` · ${formatDurationMs(live.durationMs)}` : "";
  const exitState =
    live.status === "running" ? "running" : live.status === "killed" ? "killed" : live.exitCode === 0 ? "ok" : "fail";
  return (
    <div className="mesh-code-output mesh-tty-status" data-exit={exitState}>
      <div className="mesh-code-output-head">
        {live.status === "running" ? (
          <>running… {live.startedAt !== undefined && <LiveElapsed startedAt={live.startedAt} />}</>
        ) : live.status === "killed" ? (
          <>terminal · killed{duration}</>
        ) : (
          <>
            terminal · exit {live.exitCode}
            {duration}
          </>
        )}
        <span className="mesh-code-output-transient"> · output isn't stored</span>
      </div>
    </div>
  );
}

/** A fenced code block's own output: live (queued/running/done/killed, from
 * the current run) takes over from the cached copy in the file whenever
 * one's in progress or just finished — cleared back to the cached view once
 * `App.tsx` reloads the canvas after a persisted run. */
function RunOutput({ seg, live, assetBase }: { seg: CodeSegment; live?: LiveBlockState; assetBase?: string }) {
  if (live && live.status !== "queued") {
    return (
      <LiveRunOutput
        live={live}
        outputMarkdown={seg.outputMarkdown}
        outputImage={seg.outputImage ? { name: seg.name, attrs: seg.outputAttrs } : undefined}
        assetBase={assetBase}
      />
    );
  }
  if (!live && seg.output) {
    return (
      <div className="mesh-code-output" data-exit={seg.output.exitCode === 0 ? "ok" : "fail"} data-stale={seg.output.stale || undefined}>
        <div className="mesh-code-output-head">
          output · exit {seg.output.exitCode}
          {seg.output.durationText && ` · ${seg.output.durationText}`}
          {seg.output.stale && (
            <span className="mesh-code-output-stale" title="The code changed since this output was captured — re-run to refresh it.">
              {" "}
              · stale
            </span>
          )}
        </div>
        {seg.output.text && seg.outputMarkdown && (
          <MarkdownOutput text={seg.output.text} stderrText={seg.output.stderrText} assetBase={assetBase} />
        )}
        {seg.output.text && !seg.outputMarkdown && (
          <pre>
            <code><AnsiText text={seg.output.text} /></code>
          </pre>
        )}
      </div>
    );
  }
  return null;
}

/** `target`'s own extension (lowercase, no dot) as a best-effort Shiki
 * language id — used only when a `file` node has no explicit `lang=` of
 * its own. Not a real filename→language mapping table (Shiki has no
 * public equivalent of CodeMirror's `LanguageDescription.matchFilename`);
 * relies on the extension itself already being a Shiki bundled-language
 * alias (true for most common ones — `rs`, `py`, `ts`, ...) or a matching
 * local/global custom-grammar filename stem (see `shiki.ts`'s
 * `grammarNameMatches`). Anything else just renders unhighlighted, same
 * "still show *something*" fallback the rest of this component already
 * relies on.
 */
function extensionOf(target: string | undefined): string | undefined {
  const dot = target?.lastIndexOf(".");
  return dot && dot >= 0 ? target?.slice(dot + 1).toLowerCase() : undefined;
}

/**
 * A `file` node's `display: "code"` body (see SPEC.md): fetches the
 * target's own content fresh from the server on every mount
 * (`fetchNodeFileContent`, confined server-side to the canvas's own
 * directory) and renders it as a read-only, syntax-highlighted (Shiki, see
 * `./shiki.ts`) view — never runnable, unlike a node's own fenced code
 * blocks. `lang` picks the highlighting grammar when set; otherwise it's
 * guessed from the target's file extension. Falls back to the plain link
 * view on any error (missing file, binary content, a target outside the
 * canvas directory) — a node whose file preview can't load should still
 * show *something* useful, not go blank.
 */
function FileCodePreview({ nodeId, target, lang }: { nodeId: string; target?: string; lang?: string }) {
  const wheelRef = useStopWheelIfScrollable<HTMLDivElement>();
  const refreshTick = useContext(FileRefreshContext);
  const [state, setState] = useState<
    | { status: "loading" }
    | { status: "error"; message: string }
    | { status: "ready"; content: string; truncated: boolean; html: string }
  >({ status: "loading" });

  useEffect(() => {
    let cancelled = false;
    // A refresh (`refreshTick` changed) keeps showing the old preview until
    // the new one arrives — no flash of "loading…" after every run.
    setState((prev) => (prev.status === "ready" ? prev : { status: "loading" }));
    fetchNodeFileContent(nodeId)
      .then(async ({ content, truncated }) => {
        const html = await highlightToHtml(content, lang ?? extensionOf(target) ?? "text");
        if (cancelled) return;
        setState({ status: "ready", content, truncated, html });
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          setState({ status: "error", message: err instanceof Error ? err.message : String(err) });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [nodeId, target, lang, refreshTick]);

  if (state.status === "error") {
    return (
      <div className={`mesh-node-body ${TEXT_NOPAN}`}>
        {target ? (
          <a href={resolveAssetHref(target, undefined)} target="_blank" rel="noreferrer">
            {target}
          </a>
        ) : (
          <em>no target</em>
        )}
        <p className="mesh-node-hint">code preview unavailable: {state.message}</p>
      </div>
    );
  }
  if (state.status === "loading") {
    return <p className="mesh-node-hint">loading preview…</p>;
  }
  return (
    <div className="mesh-file-code-preview mesh-shiki nodrag nopan" ref={wheelRef}>
      {/* eslint-disable-next-line react/no-danger -- Shiki's own trusted HTML output, not user input */}
      <div dangerouslySetInnerHTML={{ __html: state.html }} />
      {state.truncated && <p className="mesh-node-hint">preview truncated to the first part of the file</p>}
    </div>
  );
}

/** Module-level so remounting the same node (a canvas re-layout, or
 * expanding it into `NodeExpandPanel`) doesn't re-request a preview this
 * tab has already seen — the server itself already caches per-process
 * (see `crates/server/src/link_preview.rs`), this just avoids the
 * redundant round trip. Keyed by URL, not node id, so two link nodes
 * pointing at the same target share one fetch. */
const linkPreviewCache = new Map<string, Promise<LinkPreview | null>>();

function getLinkPreview(url: string): Promise<LinkPreview | null> {
  let pending = linkPreviewCache.get(url);
  if (!pending) {
    pending = fetchLinkPreview(url).catch(() => null);
    linkPreviewCache.set(url, pending);
  }
  return pending;
}

/**
 * A `link` node's `preview: true` card: fetches (or reuses the
 * already-cached, see `getLinkPreview`) OpenGraph title/description/image
 * for `target` and renders it below the plain link. Renders nothing at all
 * once loaded if the server had nothing to show (blocked, unreachable, not
 * HTML, no OG tags) — same "just degrade to the plain link" spirit as
 * `FileCodePreview`'s own error fallback, just without even a hint
 * message, since "no preview" for an arbitrary link is unremarkable.
 */
function LinkPreviewCard({ target }: { target: string }) {
  const [preview, setPreview] = useState<LinkPreview | null | "loading">("loading");

  useEffect(() => {
    let cancelled = false;
    setPreview("loading");
    void getLinkPreview(target).then((result) => {
      if (!cancelled) setPreview(result);
    });
    return () => {
      cancelled = true;
    };
  }, [target]);

  if (preview === "loading") {
    return <p className="mesh-node-hint">loading preview…</p>;
  }
  if (!preview || (!preview.title && !preview.description && !preview.image)) {
    return null;
  }
  return (
    <a href={target} target="_blank" rel="noreferrer" className="mesh-link-preview-card nodrag">
      {preview.image && <img src={preview.image} alt="" className="mesh-link-preview-image" />}
      {(preview.title || preview.description) && (
        <div className="mesh-link-preview-text">
          {preview.title && <div className="mesh-link-preview-title">{preview.title}</div>}
          {preview.description && <div className="mesh-link-preview-description">{preview.description}</div>}
        </div>
      )}
    </a>
  );
}

/**
 * Read-only preview of a node's Markdown body — same segment parsing
 * (`parseBody`) and Markdown rendering `MeshNodeBody` uses, but code blocks
 * render plain (language label + code, no Run button, no live/cached
 * output). Used by `NodeTextEditor`'s preview pane, which is previewing
 * draft — possibly invalid, definitely unsaved — text, not something safe
 * to offer execution controls for.
 */
export function NodeBodyPreview({ text, assetBase }: { text: string; assetBase?: string }) {
  const components = useMemo(() => makeMarkdownComponents(assetBase), [assetBase]);
  const segments = parseBody(text, "preview");
  const wheelRef = useStopWheelIfScrollable<HTMLDivElement>();
  return (
    <div className={`mesh-node-body ${TEXT_NOPAN}`} ref={wheelRef}>
      {segments.map((seg, i) => {
        if (seg.type === "markdown") {
          return (
            <ReactMarkdown
              key={`markdown-${i}`}
              remarkPlugins={[remarkGfm, mathRemarkPlugin, remarkImageAttrs, remarkColorSpans, remarkSubSup, remarkGfmAlerts]}
        rehypePlugins={mathRehypePlugins}
              components={components}
              urlTransform={allowDataImageUrls}
            >
              {seg.content}
            </ReactMarkdown>
          );
        }
        if (seg.type === "code" && seg.lang === BUTTON_LANG) {
          // Same static, disabled-look rendering `ButtonBlock` would give
          // this fence in the real canvas — no run/kill state to show here
          // (this is an unsaved draft, see this component's own doc
          // comment), just what it would look like.
          return (
            <div className="mesh-button-block" key={`${seg.name}-${i}`}>
              <button type="button" className="mesh-run-button" disabled>
                {seg.code.trim() || seg.name}
              </button>
            </div>
          );
        }
        const highlightLang = seg.type !== "code" ? "starlark" : seg.lang;
        const constraintSuffix = seg.name ? ` · ${seg.name}` : "";
        const lang = seg.type !== "code" ? `starlark${constraintSuffix}` : seg.lang;
        return (
          <div className="mesh-code-block" key={`${seg.type === "constraint" ? "constraint" : seg.name}-${i}`}>
            <div className="mesh-code-block-head">
              <span className="mesh-code-lang">
                {lang}
                {seg.type === "code" && seg.interpreter && (
                  <span className="mesh-code-interpreter"> #!{seg.interpreter}</span>
                )}
              </span>
            </div>
            <HighlightedCode code={seg.code} lang={highlightLang} />
          </div>
        );
      })}
    </div>
  );
}

/**
 * Renders a text node's body: the plain stacked list of markdown/code
 * segments. Each block's own dependencies (if any) are spelled out inline
 * via its "after: …" links.
 */

/** One embedded ` ```starlark constraint ` fence within a node's body: its
 * Starlark source, read-only, with a "recheck" button in place of the Run
 * button a runnable fence would get (Starlark isn't a `run`nable language —
 * see `MeshNodeData.onRun`'s counterpart, `onRecheckConstraint`) — and,
 * once evaluated and failing, every `fail(msg)` the script raised, right
 * under the code (the same information the title-bar badge's tooltip has,
 * but readable without hovering, and not truncated to one line).
 *
 * Collapsed by default: the title-bar `ConstraintBadge` already carries the
 * pass/fail signal for the node as a whole, so the raw Starlark itself is
 * rarely what a reader actually came for — except right when it's failing,
 * which is exactly when the detail here (not just the badge's tooltip) is
 * the point, so a failing fence starts expanded instead. This is only the
 * *initial* state on mount; a manual toggle afterward stays put (a later
 * `recheck` doesn't collapse it back out from under whoever just opened
 * it).
 */
function ConstraintFenceBlock({
  seg,
  status,
  onRecheck,
}: {
  seg: ConstraintSegment;
  status: ConstraintStatusDto | undefined;
  onRecheck: () => void;
}) {
  const [expanded, setExpanded] = useState(() => !(status?.ok ?? true));
  return (
    <div className="mesh-code-block">
      <div className="mesh-code-block-head">
        <FoldToggle
          folded={!expanded}
          onToggle={() => setExpanded((e) => !e)}
          foldedTitle="Show the Starlark source"
          unfoldedTitle="Hide the Starlark source"
        />
        <span className="mesh-code-lang">starlark{seg.name ? ` · ${seg.name}` : ""}</span>
        <button onClick={onRecheck} title="Re-fetch the canvas and re-evaluate every constraint">
          ↻ recheck
        </button>
      </div>
      {expanded && (
        <>
          <HighlightedCode code={seg.code} lang="starlark" />
          {status && !status.ok && (
            <div className="mesh-code-output" data-exit="fail">
              <div className="mesh-code-output-head">{status.messages.length} failing</div>
              <pre>
                <code>{status.messages.join("\n")}</code>
              </pre>
            </div>
          )}
        </>
      )}
    </div>
  );
}

function RenderFenceBlock({ seg, result, assetBase }: Readonly<{
  seg: RenderSegment; result?: RenderResultDto; assetBase?: string;
}>) {
  const [expanded, setExpanded] = useState(false);
  let status = "…";
  if (result) status = result.error ? "✗" : "✓";
  return <div className="mesh-code-block mesh-render-block">
    <div className="mesh-code-block-head">
      <FoldToggle folded={!expanded} onToggle={() => setExpanded(e => !e)}
        foldedTitle="Show the Starlark source" unfoldedTitle="Hide the Starlark source" />
      <span className="mesh-code-lang">starlark · {seg.name ?? "render"}</span>
      <span title={result?.error ?? undefined}>{status}</span>
    </div>
    {expanded && <HighlightedCode code={seg.code} lang="starlark" />}
    {result?.error
      ? <div className="mesh-code-output" data-exit="fail"><pre><code>{result.error}</code></pre></div>
      : result && <MarkdownOutput text={result.markdown} assetBase={assetBase} />}
  </div>;
}

function MeshNodeBody({ data, nodeId }: { data: MeshNodeData; nodeId: string }) {
  const segments = parseBody(data.text, nodeId, data.extended);
  const wheelRef = useStopWheelIfScrollable<HTMLDivElement>();
  const components = useMemo(() => makeMarkdownComponents(data.assetBase), [data.assetBase]);

  let markdownIdx = 0;
  let constraintIdx = 0;
  let renderIdx = 0;
  // What an `include` pulls in is there to be read: its fences have nothing to
  // run or fill in.
  if (data.plainMarkdownInclude) {
    return <NodeBodyPreview text={data.text} assetBase={data.assetBase} />;
  }
  return (
    <div className={`mesh-node-body ${TEXT_NOPAN}`} ref={wheelRef}>
      {segments.map((seg) => {
        if (seg.type === "markdown") {
          return (
            <ReactMarkdown
              key={`markdown-${markdownIdx++}`}
              remarkPlugins={[remarkGfm, mathRemarkPlugin, remarkImageAttrs, remarkColorSpans, remarkSubSup, remarkGfmAlerts]}
        rehypePlugins={mathRehypePlugins}
              components={components}
              urlTransform={allowDataImageUrls}
            >
              {seg.content}
            </ReactMarkdown>
          );
        }
        if (seg.type === "render") {
          const result = data.renderResults?.[renderIdx];
          return <RenderFenceBlock key={`render-${renderIdx++}`} seg={seg}
            result={result} assetBase={data.assetBase} />;
        }
        if (seg.type === "constraint") {
          // Matched to `data.constraintResults` purely by position — both
          // are built from the same document order (see
          // `MeshNodeData.constraintResults`'s doc comment).
          const status = data.constraintResults?.[constraintIdx];
          return (
            <ConstraintFenceBlock key={`constraint-${constraintIdx++}`} seg={seg} status={status} onRecheck={data.onRecheckConstraint} />
          );
        }
        return <RunnableCodeBlock key={seg.name} seg={seg} data={data} nodeId={nodeId} />;
      })}
    </div>
  );
}

/**
 * Picks (and renders) a node's own body area by type — the same switch
 * `MeshNode` uses for its inline box, factored out so `NodeExpandPanel`
 * (the "expand into a floating window" view) can render *exactly* the
 * same live, interactive body (run/kill buttons, streaming output, the
 * deps rail) at a larger size, instead of a separate read-only copy that
 * could drift from what the node itself shows.
 */
/** Renders a `file`/`link`/`include` node's optional caption (see
 * `MeshNodeData.caption`) — plain-prose Markdown, same renderer/plugins as
 * a `text` node's body, just without `parseBody`'s fence/constraint
 * segmentation: a caption can't contain either (`mdcanvas::parse` rejects
 * any block-level Markdown in one at all — see SPEC.md), so there's
 * nothing for that segmentation to ever find. */
function FileLinkCaption({ caption }: { caption: string }) {
  return (
    <ReactMarkdown
      remarkPlugins={[remarkGfm, mathRemarkPlugin, remarkImageAttrs, remarkColorSpans, remarkSubSup, remarkGfmAlerts]}
        rehypePlugins={mathRehypePlugins}
      components={markdownComponents}
      urlTransform={allowDataImageUrls}
    >
      {caption}
    </ReactMarkdown>
  );
}

/** Quotes an attribute value for a synthetic fence info string. */
function quoteInfoValue(value: string): string {
  return value.includes('"') ? `'${value}'` : `"${value}"`;
}

/**
 * The `CodeSegment` a runnable `file` node stands in as: the node's own
 * block attributes, `interpreter` and `meshfox:arg` lines are written out as
 * the fence they would have been, the target's content is its code, and the
 * cached-output region at the end of the body follows it — then the one
 * ordinary parser (`parseBody`) builds the segment, so deps/args/output look
 * exactly like a fence's. The one thing it cannot know is whether the cached
 * output is stale: the block's fingerprint covers the file's content, which
 * only the server hashes, so that comes from `blockFingerprint`.
 */
export function fileBlockSegment(
  nodeId: string,
  data: Pick<MeshNodeData, "text" | "interpreter" | "target" | "lang" | "display" | "blockAttrs" | "blockFingerprint">,
  code: string,
): CodeSegment | null {
  if (!data.interpreter) return null;
  const lines = data.text.split("\n");
  const argLines: string[] = [];
  for (const line of lines) {
    const trimmed = line.trim();
    if (trimmed.startsWith("<!-- meshfox:arg ")) argLines.push(trimmed);
    else if (trimmed.startsWith("[")) break;
  }
  const regionStart = lines.findIndex((line) => line.startsWith("<!-- meshfox:output "));
  const region = regionStart >= 0 ? lines.slice(regionStart).join("\n") : "";
  const attrs = [`name=${quoteInfoValue(nodeId)}`, `interpreter=${quoteInfoValue(data.interpreter)}`];
  for (const [key, value] of Object.entries(data.blockAttrs ?? {})) attrs.push(`${key}=${quoteInfoValue(value)}`);
  // The source starts folded unless the node asks to show the file
  // (`display="code"`), like a fence with `fold`.
  if (data.display !== "code") attrs.push("fold");
  const lang = data.lang ?? extensionOf(data.target) ?? "text";
  const longestRun = Math.max(0, ...(code.match(/`+/g) ?? []).map((run) => run.length));
  const ticks = "`".repeat(Math.max(3, longestRun + 1));
  const markdown = [...argLines, `${ticks}${lang} ${attrs.join(" ")}`, code, ticks, region].join("\n");
  const seg = parseBody(markdown, nodeId).find((s): s is CodeSegment => s.type === "code");
  if (!seg) return null;
  if (seg.output) {
    const hash = /hash="([^"]*)"/.exec(region.split("\n", 1)[0])?.[1];
    seg.output = { ...seg.output, stale: hash === undefined || hash !== data.blockFingerprint };
  }
  return seg;
}

/** A runnable `file` node's block: `RunnableCodeBlock` over a segment built
 * from the node (`fileBlockSegment`), its code being the target file's
 * current content, re-read after every run/refresh. */
function RunnableFileBlock({ data, nodeId }: Readonly<{ data: MeshNodeData; nodeId: string }>) {
  const refreshTick = useContext(FileRefreshContext);
  const [source, setSource] = useState<{ content: string } | { error: string }>({ content: "" });
  useEffect(() => {
    let cancelled = false;
    fetchNodeFileContent(nodeId)
      .then(({ content }) => {
        if (!cancelled) setSource({ content });
      })
      .catch((err: unknown) => {
        if (!cancelled) setSource({ error: err instanceof Error ? err.message : String(err) });
      });
    return () => {
      cancelled = true;
    };
  }, [nodeId, data.target, refreshTick]);
  const code = "content" in source ? source.content : "";
  const seg = useMemo(
    () => fileBlockSegment(nodeId, data, code),
    [nodeId, data.text, data.interpreter, data.target, data.lang, data.display, data.blockAttrs, data.blockFingerprint, code],
  );
  if (!seg) return null;
  return (
    <>
      <RunnableCodeBlock seg={seg} data={data} nodeId={nodeId} />
      {"error" in source && <p className="mesh-node-hint">source unavailable: {source.error}</p>}
    </>
  );
}

/** The target row of a `file`/`link` node: its link (opening the file / URL)
 * plus, for a `file`, the download and show-in-folder buttons. */
function FileTargetRow({ data }: { data: MeshNodeData }) {
  const isFile = data.nodeType === "file";
  // Through the gateway a plain file can only be fetched, not opened on the
  // server: its name becomes an ordinary link to the file, like a `link`
  // node's. The show-folder icon is gone for every file there (a folder on
  // the server's machine is never reachable), canvases included.
  const serverOpen = isFile && canOpenOnServer(data.target, data.remote);
  return data.target ? (
      <div className="mesh-node-target-row">
        {/* A `file` node's own link now behaves exactly like the title
         * bar's "↗ open" button (opens `target` in the OS's default
         * application) instead of fetching the raw file — the download
         * and folder icons right after it are what took over that old
         * "click the link to get the file" behavior (and a new one,
         * respectively), so the two are no longer conflated on the one
         * link. A `link` node's own target is unaffected — it still
         * just opens the URL, same as before.
         *
         * Deliberately a hrefless `<button>` for the `file` case, not
         * an `<a href>` with a click handler that calls
         * `preventDefault()` — the VS Code extension embeds this app
         * in a webview, and VS Code's webview host intercepts *every*
         * anchor click by inspecting its `href` directly (to hand
         * `http(s)` targets off to the OS's real browser), completely
         * independent of whatever this page's own JS does with the
         * event; `preventDefault()` here never reaches it. With a real
         * `href` still on the tag, that interception fired *in
         * addition to* this handler's own `onOpenFile()` — one click
         * opening two tabs (confirmed directly: VS Code's own native
         * image-preview tab from `onOpenFile()`, plus a second raw
         * browser tab straight at the file's server URL from VS
         * Code's own interception). A `<button>` has no `href` at all
         * for that interception to ever find. */}
        {serverOpen ? (
          <button type="button" className="mesh-node-open-link nodrag" onClick={data.onOpenFile}>
            {data.target}
          </button>
        ) : (
          <a href={resolveAssetHref(data.target, data.assetBase)} target="_blank" rel="noreferrer" className="nodrag">
            {data.target}
          </a>
        )}
        {isFile && (
          <>
            <a
              href={resolveAssetHref(data.target, data.assetBase)}
              download
              className="mesh-node-icon-button mesh-node-inline-icon nodrag"
              title="Download this file"
            >
              <DownloadIcon />
            </a>
            {serverOpen && !data.remote && (
              <button
                type="button"
                className="mesh-node-icon-button mesh-node-inline-icon nodrag"
                onClick={data.onOpenFileFolder}
                title="Show this file's containing folder"
              >
                <FolderIcon />
              </button>
            )}
          </>
        )}
      </div>
    ) : (
      <em>no target</em>
    );
}

export function NodeBodyContent({ data, nodeId }: { data: MeshNodeData; nodeId: string }) {
  if (data.nodeType === "group") return null;
  // A runnable file node is a block like a fence: its link and caption on
  // top, then the same block (head controls, source, output) a fence gets.
  if (data.nodeType === "file" && data.interpreter && data.target) {
    return (
      <>
        <div className={`mesh-node-body ${TEXT_NOPAN}`}>
          <FileTargetRow data={data} />
          {data.caption && <FileLinkCaption caption={data.caption} />}
        </div>
        <RunnableFileBlock data={data} nodeId={nodeId} />
      </>
    );
  }
  if (data.nodeType === "file" && data.display === "code") {
    return (
      <>
        {/* Above the preview, not below — a caption here reads as a
         * heading/intro for the file content that follows, not a footnote
         * on it (unlike the plain-link display mode, where the caption
         * naturally reads as elaborating on the link above it). */}
        {data.caption && <div className={`mesh-node-body ${TEXT_NOPAN}`}><FileLinkCaption caption={data.caption} /></div>}
        <FileCodePreview nodeId={nodeId} target={data.target} lang={data.lang} />
      </>
    );
  }
  if (data.nodeType === "file" && data.display === "table") {
    return (
      <>
        {data.caption && <div className={`mesh-node-body mesh-table-caption ${TEXT_NOPAN}`}><FileLinkCaption caption={data.caption} /></div>}
        <FileTablePreview nodeId={nodeId} target={data.target} />
      </>
    );
  }
  if (data.nodeType === "file" || data.nodeType === "link") {
    return (
      <div className={`mesh-node-body ${TEXT_NOPAN}`}>
        <FileTargetRow data={data} />
        {data.nodeType === "link" && data.preview && data.target && (
          <LinkPreviewCard target={data.target} />
        )}
        {data.caption && <FileLinkCaption caption={data.caption} />}
      </div>
    );
  }
  return <MeshNodeBody data={data} nodeId={nodeId} />;
}

/** The same live body as a canvas card, with native page scrolling. */
export function NodeDocumentView({ data, nodeId }: Readonly<{ data: MeshNodeData; nodeId: string }>) {
  const pageRef = useRef<HTMLElement | null>(null);
  useSearchHighlight(pageRef, { ...data, focused: true, folded: false }, false, true);
  return (
    <main className="mesh-document" ref={pageRef} aria-label={data.title}>
      <article className="mesh-document-content" data-node-id={nodeId}>
        <h1>{data.title}</h1>
        <NodeBodyContent data={data} nodeId={nodeId} />
      </article>
    </main>
  );
}

export function MeshNode({ id, data, selected }: NodeProps & { data: MeshNodeData }) {
  const [editingText, setEditingText] = useState(false);
  const nodeRootRef = useRef<HTMLDivElement | null>(null);
  useSearchHighlight(nodeRootRef, data, editingText);
  const isTextNode = data.nodeType === "text";
  const isGroup = data.nodeType === "group";
  // Inline title editing (TODO.canvas.md: "Позволить редактировать
  // заголовок прямо на канвасе") — a local edit buffer (`titleDraft`), same
  // "own state until it's explicitly committed" shape as `editingText`'s
  // `NodeTextEditor` above, just for the title span instead of the body.
  // Started either by a double-click on the title (`handleTitleDoubleClick`
  // below) or by `data.autoStartTitleEdit` right after this node was
  // created — the trigger flag is consumed immediately (via
  // `onAutoStartTitleEditConsumed`), `editingTitle` itself then stays true
  // independent of it until commit/cancel. Unlike `editingText`'s own body
  // editor, committing or cancelling this doesn't auto-open anything else
  // afterward — that used to chain into `editingText` here, removed once
  // it turned out not to be wanted.
  const [editingTitle, setEditingTitle] = useState(false);
  const [titleDraft, setTitleDraft] = useState(data.title);
  const titleInputRef = useRef<HTMLInputElement | null>(null);
  // Set right before a deliberate Escape-cancel, so the `blur` it triggers
  // (moving focus off the about-to-unmount input) doesn't *also* fire a
  // commit — `onBlur`/`onKeyDown`'s Escape branch would otherwise race.
  const titleEditCancelledRef = useRef(false);
  useEffect(() => {
    if (!data.autoStartTitleEdit) return;
    setTitleDraft(data.title);
    titleEditCancelledRef.current = false;
    setEditingTitle(true);
    data.onAutoStartTitleEditConsumed?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [data.autoStartTitleEdit]);
  // A brand-new node (just created, right before `data.autoStartTitleEdit`
  // fires) hasn't been measured by React Flow yet — `.focus()` called on
  // its still-unmeasured title input is silently a no-op in Chromium (same
  // element, same visible/enabled computed style, but not yet focusable —
  // reproduced directly, not just theorized), and there's no single event
  // to await instead. Retries every animation frame (a real user's
  // double-click never hits this window at all — the node it's clicking
  // is already fully measured) until it actually lands, capped so a node
  // that somehow never becomes focusable doesn't retry forever.
  useEffect(() => {
    if (!editingTitle) return;
    let cancelled = false;
    let frame = 0;
    let attempts = 0;
    const tryFocus = () => {
      if (cancelled) return;
      const el = titleInputRef.current;
      if (!el) return;
      el.focus();
      el.select();
      attempts += 1;
      if (document.activeElement !== el && attempts < 60) {
        frame = requestAnimationFrame(tryFocus);
      }
    };
    frame = requestAnimationFrame(tryFocus);
    return () => {
      cancelled = true;
      cancelAnimationFrame(frame);
    };
  }, [editingTitle]);
  const handleTitleDoubleClick = (e: React.MouseEvent) => {
    if (!data.editMode) return;
    e.stopPropagation();
    setTitleDraft(data.title);
    titleEditCancelledRef.current = false;
    setEditingTitle(true);
  };
  // Double-clicking a node's rendered body in Edit mode opens the same
  // editor its own ✏ button does — the body's counterpart to
  // `handleTitleDoubleClick` above (TODO.canvas.md: "Позволить
  // редактировать заголовок прямо на канвасе" extended to the body, same
  // "double-click the read-only rendered thing to edit it" gesture).
  // `plainMarkdownInclude` has no inline editor of its own (see that
  // field's doc comment) — its ✏ slot is a different button entirely
  // (`onOpenSourceMode`), so this mirrors that instead. A `file`/`link`/
  // `group` node has no body editor at all; double-clicking those is a
  // no-op, same as clicking a ✏ button that was never rendered for them.
  const handleBodyDoubleClick = () => {
    if (!data.editMode || !isTextNode) return;
    if (data.plainMarkdownInclude) {
      data.onOpenSourceMode(id);
    } else {
      setEditingText(true);
    }
  };
  const commitTitleEdit = () => {
    if (titleEditCancelledRef.current) {
      titleEditCancelledRef.current = false;
      return;
    }
    setEditingTitle(false);
    data.onCommitTitle(titleDraft);
  };
  const cancelTitleEdit = () => {
    titleEditCancelledRef.current = true;
    setEditingTitle(false);
  };
  const titleEditInputProps = {
    ref: titleInputRef,
    className: "mesh-node-title-edit-input nodrag nopan",
    value: titleDraft,
    onChange: (e: React.ChangeEvent<HTMLInputElement>) => setTitleDraft(e.target.value),
    onMouseDown: (e: React.MouseEvent) => e.stopPropagation(),
    onKeyDown: (e: React.KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Enter") {
        e.preventDefault();
        (e.target as HTMLInputElement).blur();
      } else if (e.key === "Escape") {
        e.preventDefault();
        cancelTitleEdit();
      }
    },
    onBlur: commitTitleEdit,
  };
  const nodeColor = resolveNodeColor(data.effectiveColor ?? data.color);
  // `data.fixedHeight` (see its own doc comment) is the last-saved height,
  // refreshed only once a resize gesture ends, `handleSaveLayout` persists
  // it, and the refetched canvas flows back down through props — a full
  // network round trip. Applied unconditionally, that stale value fights
  // React Flow's own live per-frame resize of this node's outer wrapper:
  // dragging the bottom edge grew the wrapper live but this root `<div>`
  // stayed pinned to the old height, so nothing visibly changed until the
  // round trip landed; dragging the top edge additionally moves `y` live
  // (unmasked, so the box visibly slid), while the height stayed frozen —
  // together reading as "the node got dragged, not resized". `liveHeight`
  // is this component's own running height during an active drag (kept
  // straight from `NodeResizer`'s per-frame `onResize`), so the box tracks
  // the cursor instead of the stale prop; cleared once `data.fixedHeight`
  // itself changes to (presumably) the just-saved value, hand-off back to
  // the prop is silent since by then they agree.
  const [liveHeight, setLiveHeight] = useState<number | undefined>(undefined);
  const [fitPreview, setFitPreview] = useState<NodeSize | null>(null);
  useEffect(() => { if (!selected || !data.editMode) setFitPreview(null); }, [selected, data.editMode]);
  useEffect(() => {
    setLiveHeight(undefined);
  }, [data.fixedHeight]);
  // A heading-only node (no body Markdown at all) has nothing to show in
  // its body area — that's just dead space under a left-aligned title, so
  // it gets a distinct, centered-title layout instead, in edit mode too:
  // now that every edit action lives in the floating `NodeToolbar` above
  // (see its own comment) rather than inline in the title bar, there's no
  // longer a reason for edit mode to need the extra row this layout
  // doesn't have — matching view mode exactly means what you see while
  // editing is what you'll actually get once you leave edit mode, not a
  // different, wider box that shrinks the moment you're done.
  const isTitleOnly = isTextNode && data.text.trim() === "";
  const titleOnlyRef = useRef<HTMLDivElement | null>(null);
  const { fontSize: autoFitTitlePx, overflowing: autoFitOverflowing } = useAutoFitTitleFontSize(
    titleOnlyRef,
    isTitleOnly && data.fixedSize,
    data.title,
  );
  // Same `stopWheelIfScrollable` opt-out `.mesh-node-body`/`FileCodePreview`
  // already need (see that hook's own doc comment) — without it, a wheel
  // over an overflowing (`data-overflowing`) title fell through to React
  // Flow's own zoom-on-scroll instead of scrolling the title itself, since
  // `overflow-y: auto` alone doesn't opt out of the canvas's pane-level
  // native listener. Combined with `titleOnlyRef` (a plain object ref, for
  // this component's own `scrollHeight`/`clientHeight` reads above) via one
  // callback ref, since a DOM element only has one `ref` prop to give.
  const titleWheelRef = useStopWheelIfScrollable<HTMLDivElement>();
  const setTitleOnlyRef = useCallback(
    (node: HTMLDivElement | null) => {
      titleOnlyRef.current = node;
      // `titleWheelRef` (React 19's callback-ref cleanup convention —
      // see `useStopWheelIfScrollable`'s own doc comment) returns a
      // function that removes the listener it just added; propagated
      // here as *this* combined ref's own cleanup, or React would have
      // no way to know to call it and the listener would just leak.
      return titleWheelRef(node);
    },
    [titleWheelRef],
  );

  // The title bar's "▷ run" quick-run button: for a `text` node, its one
  // unambiguous default block (explicit `default` flag or self-named, same
  // rule `core::fence::default_block` uses — see `defaultBlock`); for a
  // runnable `file` node (`interpreter` set), the node's own id, matching
  // the same "the block shares its node's own id" convention its live run
  // state is keyed under (see `App.tsx`'s `handleRun`) — a file node
  // is never `tty` (that's only ever a fenced block's own attribute, see
  // `CodeSegment.tty`), so `quickRunIsTty` only checks `quickRunBlock`.
  // `null` when neither applies (nothing to quick-run) — the button just
  // isn't shown.
  const quickRunBlock = isTextNode && !data.plainMarkdownInclude ? defaultBlock(data.text, id) : null;
  const fileRunName = data.nodeType === "file" && data.interpreter && data.target ? id : null;
  const quickRunBlockName = data.noExec ? null : (quickRunBlock?.name ?? fileRunName);
  // A `tty` block needs `onRunTty` (opens a real terminal over its own
  // WebSocket), not `onRun` (the plain captured/streamed-output path) —
  // the server rejects a `tty` block run over `/api/run` outright (see
  // `crates/server/src/lib.rs`'s `run_block`). Mirrors `RunnableCodeBlock`'s
  // own `seg.tty ? onRunTty : onRun` branch just above, which this button
  // had drifted out of sync with (it always called `onRun`, unconditionally,
  // until this).
  const quickRunIsTty = quickRunBlock?.tty ?? false;
  const quickRunAutoclose = quickRunBlock?.autoclose ?? false;
  const quickRunLive = quickRunBlockName ? data.liveBlocks[quickRunBlockName] : undefined;
  const quickRunBusy = quickRunLive?.status === "queued" || quickRunLive?.status === "running"
    || !!(quickRunBlockName && data.preparingBlocks?.includes(quickRunBlockName));
  const canOpenFile =
    data.nodeType === "file" &&
    !!data.target &&
    // In the browser editor only a canvas can be opened: it is another canvas
    // of the opened files; a plain file has no application to go to.
    (data.serverless ? data.target.split("#")[0].endsWith(".canvas.md") : canOpenOnServer(data.target, data.remote));
  // A `link` node's own title-bar "↗ open" button — same spot/icon as a
  // `file` node's (`canOpenFile` above), just opening the URL directly in a
  // new tab (no OS-level app to hand it off to, unlike a file) rather than
  // via `onOpenFile`. Purely for behavioral consistency between the two
  // node types — the body's own link already does the exact same thing on
  // click, this is just a second, title-bar-level way to trigger it.
  //
  // Deliberately rendered as a real `<a target="_blank">` below (see its
  // own render site), not a `<button onClick={() => window.open(...)}>`:
  // the VS Code extension embeds this whole app in a webview, whose CSP
  // blocks a *scripted* `window.open` outright (silently — it just does
  // nothing, no thrown error to notice), while a real anchor click is
  // still a user-driven navigation, which VS Code's webview host already
  // intercepts and hands off to the OS's real browser (the same reason the
  // body's own `<a>` link already worked there before this button
  // existed). Confirmed directly: the button did nothing at all under the
  // VS Code extension until switched to a real anchor.
  const canOpenLink = data.nodeType === "link" && !!data.target;
  const constraintStatus = aggregateConstraintStatus(data.constraintResults);
  // `data.liveBlocks` is already scoped to this node's own blocks (App.tsx
  // keys each node's map by that node alone), so this covers both a `text`
  // node's fenced blocks (keyed by block name) and a runnable `file` node's
  // own run (keyed under its own id) without needing to special-case either.
  const nodeRunning =
    !!data.descendantRunning || Object.values(data.liveBlocks).some((lb) => lb.status === "running");
  const nodeFailed =
    !!data.descendantFailed ||
    Object.values(data.liveBlocks).some(
      (lb) => lb.status === "done" && lb.exitCode !== 0,
    );
  // Clicking the title text toggles fold both ways in read-only mode
  // (alongside `FoldToggle` itself), but the title text is also meant to
  // stay selectable (e.g. to copy it) — a plain `onClick` alone can't
  // tell "clicked" from "dragged to select text then released over the
  // same span", since the browser's `click` event fires either way. So
  // this tracks the `mousedown` position (`titleMouseDownRef`) and only
  // toggles if `mouseup` landed within `TITLE_CLICK_MOVE_THRESHOLD`px of
  // it *and* there's no active text selection left behind — a genuine
  // click, not a selection drag.
  //
  // A childless `isTitleOnly` node gets no `FoldToggle` at all (see that
  // render condition below) — its own row looks identical folded or not,
  // so there's nothing a toggle could do — and this mirrors that gate
  // rather than toggling anyway: `data.hasChildren` has to hold too for a
  // title-only node specifically, otherwise a plain click on its title
  // silently flips `folded` in state for a node that has no user-visible
  // way to *see* that flip (and, since that state is what the toggle
  // button itself would show once such a node acquires a child later,
  // that stale flip isn't even harmless). A normal (non-title-only) node
  // always keeps a real `FoldToggle` regardless of children (a leaf's own
  // body can be just as unwieldy as a whole subtree), so its title click
  // stays ungated.
  //
  // In Edit mode this is disabled outright — `FoldToggle`'s own button
  // is the only way to fold there. The title in Edit mode is also the
  // node's drag handle (its own click/drag ambiguity above only guards
  // against a *text-selection* drag, not a node-repositioning one), so a
  // plain click there needs to stay a no-op: a user clicking-and-slightly-
  // releasing while dragging the node into place shouldn't also
  // accidentally fold it out from under them.
  const titleMouseDownRef = useRef<{ x: number; y: number } | null>(null);
  const handleTitleMouseDown = (e: React.MouseEvent) => {
    titleMouseDownRef.current = { x: e.clientX, y: e.clientY };
  };
  const handleTitleClick = (e: React.MouseEvent) => {
    if (data.editMode) return;
    if (!data.foldable) return;
    const start = titleMouseDownRef.current;
    const moved = start ? Math.hypot(e.clientX - start.x, e.clientY - start.y) : 0;
    if (moved > TITLE_CLICK_MOVE_THRESHOLD) return;
    if (window.getSelection()?.toString()) return;
    data.onToggleFold();
  };

  // Rendered inline in the title row, right after the title text, in both
  // layouts below — not as a separate row underneath it (TODO.canvas.md:
  // "Тэги в заголовке"). A folded node's box height is a fixed constant
  // (`FOLDED_HEIGHT` in autolayout.ts) that assumes the title row is the
  // *whole* box; a below-title tags row rendered regardless of fold state
  // (there was nothing gating it on `data.folded`, unlike the body) added
  // real height autolayout never accounted for, so a folded, tagged node's
  // actual rendered box silently grew past its allotted slot and
  // overlapped whatever autolayout placed right after it. Living inside
  // the title row instead means a folded node's real height still matches
  // `FOLDED_HEIGHT` exactly, tagged or not.
  const nodeTags = data.tags && data.tags.length > 0 && (
    <span className="mesh-node-tags">
      {data.tags.map((t) => (
        <span className="mesh-tag-chip" key={t}>
          {t}
        </span>
      ))}
    </span>
  );

  return (
    <div
      ref={nodeRootRef}
      className="mesh-node"
      data-type={data.nodeType}
      data-suggested={data.suggested}
      data-anchored={data.groupAnchored ?? false}
      data-board={(data.board ?? false) && !data.editMode}
      data-folded={data.folded}
      data-focused={data.focused ?? false}
      style={{
        ...(nodeColor
          ? ({
              borderColor: nodeColor,
              boxShadow: `inset 4px 0 0 ${nodeColor}`,
              "--node-accent": nodeColor,
            } as React.CSSProperties)
          : undefined),
        ...(data.maxHeight !== undefined ? { maxHeight: data.maxHeight } : undefined),
        ...(liveHeight !== undefined
          ? { height: liveHeight }
          : data.fixedHeight !== undefined
            ? { height: data.fixedHeight }
            : undefined),
      }}
    >
      {fitPreview && data.editMode && selected && <div className="mesh-node-fit-preview" aria-hidden="true"
        style={{ width: fitPreview.width, height: fitPreview.height }} />}
      {data.nodeType !== "group" && (
        <NodeResizer
          minWidth={100}
          minHeight={100}
          // Live per-frame height while a drag is in progress (see
          // `liveHeight`'s own doc comment above) — width needs no such
          // override since nothing here ever pins it the way `fixedHeight`
          // pins height.
          onResize={(_event, params) => setLiveHeight(params.height)}
          onResizeEnd={(_event, params) => setLiveHeight(params.height)}
          // Colors the corner handles only — not the plain `color` prop,
          // which `ResizeControl`'s own implementation applies to *both*
          // variants (`{ [isHandleControl ? 'backgroundColor' : 'borderColor']: color }`,
          // spread in after `style`, so it always wins over a `lineStyle`
          // override below regardless of what that sets). The edge "line"
          // controls (a whole-edge hit target for an edge-drag resize) are
          // meant to be invisible — `.mesh-node`'s own border already marks
          // the edge — so they need `color` to just never reach them.
          handleStyle={{ backgroundColor: "var(--accent)" }}
          // Explicitly transparent, not merely "unset": the line controls'
          // own default (`.react-flow__resize-control.line`'s CSS,
          // `border-color: var(--xy-resize-background-color-default)`)
          // isn't transparent either. These used to render fully clipped
          // away by `.mesh-node`'s old `overflow: hidden` (see
          // `.mesh-node-clip`'s own comment for why that moved) — left at
          // their default now, the bottom one in particular reads as a
          // second border directly under the real one.
          lineStyle={{ borderColor: "transparent" }}
          isVisible={data.editMode && selected}
        />
      )}
      {/* Explicit `id`s on every handle, including these original two —
       * once a node has more than one handle of a given type (see the
       * routing-only ones below), React Flow no longer treats an edge's
       * unset `sourceHandle`/`targetHandle` as "the one with no id": it
       * just grabs the first handle of that type in render order,
       * whichever one that happens to be (`getHandle` in
       * `@xyflow/system`). Leaving these two id-less the first time this
       * file grew extra handles silently reassigned every plain
       * parent→child edge's source point to one of the new ones instead —
       * everything below (App.tsx's edge-building effect included) now
       * always passes an explicit id for exactly this reason. */}
      <Handle type="target" id="target-default" position={Position.Left} />
      <Handle type="target" id="target-right" position={Position.Right} className="mesh-handle-routing" />
      <Handle type="source" id="source-left" position={Position.Left} className="mesh-handle-routing" />
      <Handle type="source" id="source-right" position={Position.Right} className="mesh-handle-routing" />
      {/* A `meshfox:edge` extra edge can connect any two nodes anywhere on
       * the canvas, including ones stacked mostly vertically rather than
       * side by side — routed through the plain Left/Right pair above,
       * that case's bezier tangents (which always point horizontally)
       * bow the curve out sideways regardless, often straight through
       * whatever node happens to sit in between. App.tsx's edge-building
       * effect picks these top/bottom handles instead whenever a pair of
       * endpoints is more vertically than horizontally separated, giving
       * the curve a vertical tangent that runs past a between-node's side
       * rather than through its middle. Invisible (`mesh-handle-routing`,
       * see index.css) — an alternate attachment point for that routing
       * decision, not a new connect affordance alongside the visible
       * Left/Right ones. */}
      <Handle type="target" id="target-top" position={Position.Top} className="mesh-handle-routing" />
      <Handle type="target" id="target-bottom" position={Position.Bottom} className="mesh-handle-routing" />
      <Handle type="source" id="source-top" position={Position.Top} className="mesh-handle-routing" />
      <Handle type="source" id="source-bottom" position={Position.Bottom} className="mesh-handle-routing" />
      {/* Everything visible (title, body) lives inside this wrapper, which
       * carries the `overflow: hidden` `.mesh-node` itself used to have
       * (clipping the title bar's/body's own rectangular backgrounds to
       * the shared rounded corners) — moved here, rather than removed,
       * specifically so it stops clipping `NodeResizer`'s corner/edge
       * handles above and the connection `Handle`s around them: those are
       * positioned half outside the node's own border by design (the
       * standard resize/connect affordance), and sat directly inside
       * `.mesh-node`'s old `overflow: hidden` before this, visibly cut off
       * at every corner. Both toolbars and `NodeTextEditor` below are
       * portals (`NodeToolbar`, `createPortal`) — nesting them inside this
       * clipped wrapper has no visual effect either way, since a portal's
       * real DOM ancestor is wherever it portals to, never this JSX
       * position. */}
      <div className="mesh-node-clip">
      {isTitleOnly ? (
        <div
          ref={setTitleOnlyRef}
          className={`mesh-node-title mesh-node-title-centered ${TEXT_NOPAN}`}
          data-level={data.level}
          data-autofit={data.fixedSize || undefined}
          data-overflowing={autoFitOverflowing || undefined}
          style={autoFitTitlePx !== undefined ? { fontSize: `${autoFitTitlePx}px` } : undefined}
        >
          {/* `FoldToggle` only if there's a subtree to fold: an
           * empty-bodied text node's own row is this exact compact
           * single-line layout whether folded or not (its body was never
           * shown to begin with), so folding one with no children would be
           * a total no-op with a button to show for it — but one *with*
           * children still has real subtree content the toggle can hide,
           * even though this row itself won't visibly change. See
           * `MeshNodeData.hasChildren`. */}
          {data.hasChildren && <FoldToggle folded={data.folded} onToggle={data.onToggleFold} />}
          {/* The wrapper span below is still always worth keeping: plain,
           * no styling of its own (inherits `nopan`/`user-select: text`/
           * centering/wrapping straight from `.mesh-node-title-centered`
           * above), it's just a stable, icon-free target for a click/drag
           * meant for the title text — same idea as the normal (non-
           * title-only) layout's `.mesh-node-title-text` just below, kept
           * as a distinct class since this one must stay `white-space:
           * normal` (wrap, no ellipsis) for this layout's own "long title
           * wraps across a centered block" behavior. */}
          {editingTitle ? (
            <input {...titleEditInputProps} />
          ) : (
            <span
              className="mesh-node-title-centered-text"
              onMouseDown={handleTitleMouseDown}
              onClick={handleTitleClick}
              onDoubleClick={handleTitleDoubleClick}
            >
              <TypeIcon type={data.nodeType} />
              {data.title}
            </span>
          )}
          {nodeTags}
          {nodeRunning && <RunningSpinner />}
          {!nodeRunning && nodeFailed && <FailedBadge />}
        </div>
      ) : (
        <div className="mesh-node-title" data-level={data.level}>
          {data.foldable && !data.inPlaceDisabled && (
            <FoldToggle folded={data.folded} onToggle={data.onToggleFold} />
          )}
          {editingTitle ? (
            <input {...titleEditInputProps} />
          ) : (
            <span
              className={`mesh-node-title-text ${TEXT_NOPAN}`}
              onMouseEnter={(event) => {
                const title = event.currentTarget;
                if (title.scrollWidth > title.clientWidth) title.title = data.title;
                else title.removeAttribute("title");
              }}
              onMouseDown={handleTitleMouseDown}
              onClick={handleTitleClick}
              onDoubleClick={handleTitleDoubleClick}
            >
              <TypeIcon type={data.nodeType} />
              {data.title}
            </span>
          )}
          {nodeTags}
          {nodeRunning && <RunningSpinner />}
          {!nodeRunning && nodeFailed && <FailedBadge />}
          <ConstraintBadge status={constraintStatus} />
          <ServiceBadge services={data.services} onOpen={data.onOpenServicePanel} />
          {/* Read-only: these stay right in the title bar, same as always
           * — nothing here competes with `NodeResizer`'s own handles (only
           * shown in edit mode), so there's no small-node crowding to
           * solve outside edit mode. In edit mode, every one of these
           * (this group and the action buttons below) moves into the
           * `NodeToolbar` further down instead — see its own comment for
           * why. */}
          {!data.editMode && quickRunBlockName && (
            <button
              type="button"
              className="mesh-node-icon-button mesh-node-quick-run-icon nodrag"
              disabled={quickRunBusy}
              aria-busy={quickRunBusy}
              onClick={() =>
                quickRunIsTty
                  ? data.onRunTty(quickRunBlockName, true, quickRunAutoclose)
                  : data.onRun(quickRunBlockName, true)
              }
              title={
                quickRunBusy
                  ? "running…"
                  : quickRunIsTty
                    ? `runs its dependency chain first, then opens an interactive terminal for ${quickRunBlockName}`
                    : `⛓ runs its dependency chain first, then ${quickRunBlockName}`
              }
            >
              {quickRunBusy ? <span className="mesh-node-running-spinner" aria-hidden="true" /> : "▷"}
            </button>
          )}
          {!data.editMode && canOpenFile && (
            <button
              type="button"
              className="mesh-node-icon-button nodrag"
              onClick={data.onOpenFile}
              title="Open this file in the default application"
            >
              ↗
            </button>
          )}
          {!data.editMode && canOpenLink && (
            <a
              href={resolveAssetHref(data.target, data.assetBase)}
              target="_blank"
              rel="noopener noreferrer"
              className="mesh-node-icon-button mesh-node-inline-icon nodrag"
              title="Open this link in a new tab"
            >
              ↗
            </a>
          )}
          {/* Always the rightmost icon, read-only mode only (see above) —
           * for a group, this opens a mini sub-canvas of its own members
           * instead of a body panel (a group's own body is always empty) —
           * see NodeExpandPanel.tsx. */}
          {!data.editMode && (
            <button
              type="button"
              className="mesh-node-icon-button mesh-node-expand-icon nodrag"
              onClick={data.onExpand}
              title={
                isGroup ? "Open this group's members in their own view" : "Expand this node into a floating window"
              }
            >
              ⛶
            </button>
          )}
        </div>
      )}
      {/* Every action button, edit mode only, in one floating toolbar
       * above the node instead of crammed into its own title bar (see
       * TODO.canvas.md's own note on this) — a small `fixedSize` node
       * (see MeshNodeData.fixedSize) especially couldn't fit them all
       * without the row itself either wrapping past its own fixed height
       * or overlapping `NodeResizer`'s corner/edge handles just below it,
       * and either way the title text underneath them was the first thing
       * to get squeezed out or hidden entirely. `isVisible={selected}`
       * (not React Flow's own default — "visible whenever this is the
       * only selected node" — which would already match, but doing it
       * explicitly keeps this in sync with the `editMode` condition this
       * whole block is already gated on) — appearing only once a node is
       * actually clicked keeps a canvas full of nodes from filling up with
       * floating toolbars the instant Edit mode turns on. */}
      {data.editMode && (
        <NodeToolbar nodeId={id} isVisible={selected} position={Position.Top} align="center" offset={8}>
          <div className="mesh-node-toolbar nodrag nopan">
          {quickRunBlockName && (
            <button
              type="button"
              className="mesh-node-icon-button mesh-node-quick-run-icon nodrag"
              disabled={quickRunBusy}
              aria-busy={quickRunBusy}
              onClick={() =>
                quickRunIsTty
                  ? data.onRunTty(quickRunBlockName, true, quickRunAutoclose)
                  : data.onRun(quickRunBlockName, true)
              }
              title={
                quickRunBusy
                  ? "running…"
                  : quickRunIsTty
                    ? `runs its dependency chain first, then opens an interactive terminal for ${quickRunBlockName}`
                    : `⛓ runs its dependency chain first, then ${quickRunBlockName}`
              }
            >
              {quickRunBusy ? <span className="mesh-node-running-spinner" aria-hidden="true" /> : "▷"}
            </button>
          )}
          {canOpenFile && (
            <button
              type="button"
              className="mesh-node-icon-button nodrag"
              onClick={data.onOpenFile}
              title="Open this file in the default application"
            >
              ↗
            </button>
          )}
          {canOpenLink && (
            <a
              href={resolveAssetHref(data.target, data.assetBase)}
              target="_blank"
              rel="noopener noreferrer"
              className="mesh-node-icon-button mesh-node-inline-icon nodrag"
              title="Open this link in a new tab"
            >
              ↗
            </a>
          )}
          {isTextNode &&
            (data.plainMarkdownInclude ? (
              <button
                type="button"
                className="mesh-node-icon-button nodrag"
                onClick={() => data.onOpenSourceMode(id)}
                title="This content comes from an included file — edit it in Source mode"
              >
                ⇥
              </button>
            ) : (
              <button
                type="button"
                className="mesh-node-icon-button nodrag"
                onClick={() => setEditingText(true)}
                title="Edit this node's Markdown text"
              >
                ✏
              </button>
            ))}
          {isGroup && (
            <button
              type="button"
              className="mesh-node-icon-button nodrag"
              onClick={data.onAddChild}
              title="Add a child node to this group"
            >
              +
            </button>
          )}
          {data.onMoveUp && (
            <button
              type="button"
              className="mesh-node-icon-button mesh-node-move-up nodrag"
              onClick={data.onMoveUp}
              title="Move this node before its previous sibling"
            >
              ↑
            </button>
          )}
          {data.onMoveDown && (
            <button
              type="button"
              className="mesh-node-icon-button mesh-node-move-down nodrag"
              onClick={data.onMoveDown}
              title="Move this node after its next sibling"
            >
              ↓
            </button>
          )}
          {data.onClearLayout && (
            <button
              type="button"
              className="mesh-node-icon-button mesh-node-clear-layout nodrag"
              onClick={data.onClearLayout}
              title="Reset to auto-layout (clears this node's saved position/size)"
            >
              ↺
            </button>
          )}
          {!isGroup && !data.folded && data.onFitSize && <NodeFitSize nodeRef={nodeRootRef}
            onPreview={setFitPreview} onApply={size => { setLiveHeight(size.height); data.onFitSize!(size); }} />}
          <button
            type="button"
            className="mesh-node-icon-button nodrag"
            onClick={data.onOpenSettings}
            title="Edit node settings (title, type, color, tags, target, edges)"
          >
            ⚙
          </button>
          {data.canDelete && (
            <button
              type="button"
              className="mesh-node-icon-button mesh-node-delete-icon nodrag"
              onClick={data.onRequestDelete}
              title="Delete this node"
            >
              🗑
            </button>
          )}
          <button
            type="button"
            className="mesh-node-icon-button mesh-node-expand-icon nodrag"
            onClick={data.onExpand}
            title={isGroup ? "Open this group's members in their own view" : "Expand this node into a floating window"}
          >
            ⛶
          </button>
          </div>
        </NodeToolbar>
      )}
      {/* A node's counterpart to the settings gear, but kept as a floating
       * circle just outside the node's own right edge (rather than inline
       * in the title bar, which is reserved for groups — see above) so it
       * reads as "create something new to the right" rather than a node
       * property. Rendered via `NodeToolbar` rather than a plain
       * absolutely-positioned sibling: a plain sibling only wins z-order
       * *within this node's own stacking context*, so a tightly-packed
       * neighbor (common inside a group) could sit visually on top of it
       * and silently swallow the click. `NodeToolbar` portals into React
       * Flow's shared top-level layer instead, painted above every node
       * regardless of DOM order, so the button stays clickable no matter
       * what's nearby. */}
      {!isGroup && (
        <NodeToolbar
          nodeId={id}
          isVisible={data.editMode}
          position={Position.Right}
          align="center"
          offset={7}
        >
          <button
            type="button"
            className="mesh-node-add-child nodrag"
            onClick={data.onAddChild}
            title="Add a child node to the right"
          >
            +
          </button>
        </NodeToolbar>
      )}
      {isTitleOnly || data.folded ? null : (
        // `display: contents` — purely an event-bubbling boundary for
        // `handleBodyDoubleClick`, not a layout box: `NodeBodyContent`'s
        // own root (`.mesh-node-body` or similar) still needs to be a
        // direct flex child of `.mesh-node-clip` for its `flex: 1`/
        // `overflow` rules to mean anything.
        <div onDoubleClick={handleBodyDoubleClick} style={{ display: "contents" }}>
          <NodeBodyContent data={data} nodeId={id} />
        </div>
      )}
      </div>
      {editingText && (
        <NodeTextEditor
          title={data.title}
          initialText={data.text}
          serverText={data.text}
          serverRev={data.bodyRev ?? ""}
          onChange={(text, baseRev, title, baseTitle) => data.onSaveText(text, baseRev, title, baseTitle)}
          serverVersion={data.canvasVersion}
          serverSession={data.serverSession}
          onOpenSettings={data.onOpenSettings}
          onClose={() => setEditingText(false)}
        />
      )}
      {/* The root's children sit almost directly below it (just a small
       * nudge right — see layout.rs), so a source handle on the right
       * would force the connector into an ugly backward loop to reach
       * them. Exiting from the left instead gives a near-straight path
       * down. Every other level indents its children a full step to the
       * right, where exiting right is the natural direction. */}
      <Handle
        type="source"
        id="source-default"
        position={data.level === 1 ? Position.Left : Position.Right}
      />
    </div>
  );
}
