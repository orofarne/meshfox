import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { ImageAddon } from "@xterm/addon-image";
import "@xterm/xterm/css/xterm.css";
import { usePrefersDark } from "./NodeTextEditor";
import { killRun, watchSilence } from "./api";

/** Mirrors `crates/server/src/lib.rs`'s `RunEvent` (JSON shape, camelCase)
 * as seen over `/api/run/tty`'s WebSocket — a superset of `./api.ts`'s
 * plain `RunEvent`: only this channel ever emits `tty-start`, right after
 * a `tty` step's own `step-start`, marking the point from which every
 * further WebSocket frame is raw pty I/O rather than a `RunEvent` (binary
 * frames both ways, and a text frame is a resize control message, not a
 * `RunEvent`) — until that step's own `step-end`. See SPEC.md's
 * "Interactive (`tty`) blocks". */
type TtyRunEvent =
  | { type: "started"; runId: string }
  | { type: "step-start"; nodeId: string; block: string }
  /** A pulled-in dependency (never the block actually requested) that
   * already ran successfully earlier in this session and hasn't changed
   * since — see `./api.ts`'s own `RunEvent` doc comment. `output`/
   * `durationMs` are whatever that earlier real run produced — written
   * straight into the terminal (dimmed) below, since this is already a
   * plain scrollback the user can scroll through, unlike the plain web
   * UI's own collapsed-by-default section (`MeshNode.tsx`'s
   * `SkippedRunOutput`) — no separate fold needed here. */
  | { type: "step-skipped"; nodeId: string; block: string; output: string; durationMs: number }
  | { type: "output"; nodeId: string; block: string; stream: "stdout" | "stderr"; text: string }
  | { type: "tty-start"; nodeId: string; block: string }
  | { type: "step-end"; nodeId: string; block: string; exitCode: number }
  | { type: "killed"; nodeId: string; block: string }
  | { type: "error"; message: string }
  | { type: "done"; exitCode: number };

type Status = "connecting" | "running" | "tty" | "exited" | "killed" | "error" | "closed";

interface TtyPanelProps {
  /** Node-id path from the root down to the node owning `blockName` — same
   * shape `pathTo` produces, joined with commas for the query string. */
  path: string[];
  blockName: string;
  withDeps: boolean;
  /** Whether a `cache`d step earlier in the chain (before the `tty` step
   * itself, which can never be `cache`d — see SPEC.md) should actually
   * persist its output — the Edit-mode flag, same role `RunRequest.persist`
   * plays for `/api/run`. */
  persist: boolean;
  vars?: Record<string, string>;
  /** Names of `secret`-declared variables (a subset of `vars`' own keys) to
   * persist to the on-disk var cache anyway, in plaintext — see
   * `VarsForm`'s own "save (plaintext)" checkbox. */
  saveSecrets?: string[];
  /** Mirrors the block's own `CodeSegment.autoclose` — once the process
   * exits (`status` becomes `"exited"`), this panel calls `onClose()`
   * itself instead of the default of staying open until closed by hand.
   * Never fires for `"killed"`/`"error"`/`"closed"` — those are already a
   * deliberate or abnormal end, not "the process finished on its own",
   * which is the one case `autoclose` is about. */
  confirm?: boolean;
  autoclose: boolean;
  /** When set, joins an *already-running* session (`GET /api/run/tty/
   * attach`) instead of starting a fresh one via `/api/run/tty` — every
   * prop above is ignored in this mode (see `TtySessionsPanel`'s own
   * "reopen"). There's no chain/`step-start`/`tty-start` preamble to wait
   * for here (this endpoint sends raw pty bytes and a final done/killed
   * event) — the mount effect flips straight to `"tty"`
   * status on `ws.onopen`, and killing goes by address
   * (`{nodeId, block}`) rather than a `runId`, since an attach-only
   * connection never has one. It receives a final done/killed event
   * before the server closes the socket. */
  attachTo?: { nodeId: string; block: string };
  /** Reports each step's state as this run's events arrive (a fresh run
   * only — an attach has none), so the canvas node can show it the same way
   * it does for a plain block's run: started, finished with an exit code,
   * or killed. */
  onStepState?: (nodeId: string, block: string, state: TtyStepState) => void;
  onClose: () => void;
}

export type TtyStepState = { status: "running" } | { status: "done"; exitCode: number } | { status: "killed" };

function statusLabel(status: Status, exitCode: number | undefined, errorMsg: string | undefined): string {
  switch (status) {
    case "connecting":
      return "connecting…";
    case "running":
      return "running…";
    case "tty":
      return "interactive";
    case "exited":
      return exitCode === 0 ? "✓ Completed · exit 0" : `✕ Failed · exit ${exitCode}`;
    case "killed":
      return "■ Killed";
    case "error":
      return errorMsg ?? "error";
    case "closed":
      return "⚠ Connection lost · result unknown";
  }
}

/**
 * A `tty` block's run panel: a real interactive terminal (`xterm.js`)
 * wired to `/api/run/tty` (or, in attach mode, `/api/run/tty/attach`) over a
 * WebSocket, rendered via a portal — the same fixed-overlay-over-everything
 * approach `NodeTextEditor` uses, and for the same reason (a node's own box
 * is nowhere near big enough, and is at the mercy of the canvas's current
 * pan/zoom). Unlike `NodeTextEditor`, this also supports collapsing into a
 * small corner pill without ending the session — minimizing only ever
 * changes CSS (`visibility`, not `display`, and never a `fit()`/resize), so
 * a full-screen program running inside (`vim`, `htop`, an interactive
 * shell) never sees its terminal size change just because the panel was
 * tucked out of the way; only actually resizing the *expanded* panel (or
 * the window) does that.
 *
 * One WebSocket per mount, for the panel's whole lifetime — but closing it
 * (the × button, or just unmounting) no longer ends the session itself
 * (see `tty_registry`'s own module doc comment,
 * `crates/server/src/tty_registry.rs`): the server only ever removes *this*
 * viewer from the size negotiation and keeps the pty running in the
 * background, the same way `tmux` survives a client detaching. Only an
 * explicit "⏹ kill" (or the process exiting on its own) actually ends it —
 * see `handleKill`. A closed/unmounted-but-still-running session shows up
 * in `TtySessionsPanel` for reattaching later (`attachTo`, below).
 */
export function TtyPanel({
  path,
  blockName,
  withDeps,
  persist,
  vars,
  saveSecrets,
  autoclose,
  confirm = false,
  attachTo,
  onStepState,
  onClose,
}: TtyPanelProps) {
  const dark = usePrefersDark();
  const containerRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<Terminal | null>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const runIdRef = useRef<string | undefined>(undefined);
  const ttyActiveRef = useRef(false);
  // Read through a ref: the socket handlers below are set up once per
  // mount, and must call whatever callback the parent passes *now*.
  const onStepStateRef = useRef(onStepState);
  onStepStateRef.current = onStepState;

  const [status, setStatus] = useState<Status>("connecting");
  const [exitCode, setExitCode] = useState<number | undefined>(undefined);
  const [errorMsg, setErrorMsg] = useState<string | undefined>(undefined);
  const [activeBlock, setActiveBlock] = useState(attachTo?.block ?? blockName);
  const [collapsed, setCollapsed] = useState(false);
  const [canKill, setCanKill] = useState(false);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const term = new Terminal({
      convertEol: true,
      fontFamily: '"Fira Code", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
      fontSize: 13,
      cursorBlink: true,
      theme: dark
        ? { background: "#16171a", foreground: "#e8e8e8" }
        : { background: "#1a1a1a", foreground: "#e8e8e8" },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(container);
    term.loadAddon(new ImageAddon());
    fit.fit();
    // Without this, xterm.js leaves its own hidden input textarea
    // unfocused until the user clicks into the terminal once — so the very
    // keystrokes someone opening this panel to actually type something
    // would send go nowhere until then. Focusing it the moment the panel
    // opens is what makes it behave like a real terminal window grabbing
    // focus on launch.
    term.focus();
    termRef.current = term;

    const params = attachTo
      ? new URLSearchParams({
          nodeId: attachTo.nodeId,
          block: attachTo.block,
          cols: String(term.cols),
          rows: String(term.rows),
        })
      : new URLSearchParams({
          path: path.join(","),
          block: blockName,
          noDeps: String(!withDeps),
          confirm: String(confirm),
          persist: String(persist),
          answers: JSON.stringify(vars ?? {}),
          saveSecrets: JSON.stringify(saveSecrets ?? []),
          cols: String(term.cols),
          rows: String(term.rows),
        });
    // `location.*` reflects the webview's own navigation origin
    // (`vscode-webview://<id>`) inside the VS Code host, not the real
    // meshfox server — `document.baseURI` is what follows the `<base
    // href>` that `editors/vscode/src/canvasHtml.ts` injects to point
    // relative resource/fetch/XHR URLs at the server (see that file's own
    // doc comment). In a plain browser tab there's no `<base>` tag, so
    // `document.baseURI` is just the page's own URL — same behavior as
    // before. The endpoint is relative so a path prefix in front of the
    // worker (a reverse proxy mounting it under `/c/<id>/`) is kept.
    const endpoint = attachTo ? "api/run/tty/attach" : "api/run/tty";
    const url = new URL(`${endpoint}?${params}`, document.baseURI);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    const ws = new WebSocket(url);
    ws.binaryType = "arraybuffer";
    wsRef.current = ws;
    // The worker sends a heartbeat even while the shell is quiet; nothing at
    // all for the silence limit means the worker hung or the connection died
    // (a browser raises no event for that), so say so instead of leaving a
    // dead terminal looking alive.
    const silence = watchSilence(() => {
      ws.onmessage = null;
      ws.onerror = null;
      ws.onclose = null;
      try {
        ws.close();
      } catch {
        // Already closing.
      }
      ttyActiveRef.current = false;
      setCanKill(false);
      setStatus("error");
      setErrorMsg("The worker stopped responding.");
    });

    if (attachTo) {
      // No chain to resolve, no `step-start`/`tty-start` to wait for —
      // this endpoint only ever sends raw pty bytes, so the moment the
      // socket is open, this *is* an interactive session already in
      // progress.
      ws.onopen = () => {
        ttyActiveRef.current = true;
        setCanKill(true);
        setStatus("tty");
      };
    }

    ws.onmessage = (ev) => {
      silence.touch();
      if (typeof ev.data === "string") {
        const event = JSON.parse(ev.data) as TtyRunEvent;
        switch (event.type) {
          case "started":
            runIdRef.current = event.runId;
            setCanKill(true);
            break;
          case "step-start":
            onStepStateRef.current?.(event.nodeId, event.block, { status: "running" });
            setActiveBlock(event.block);
            setStatus("running");
            term.write(`\x1b[2m── ${event.block} ──\x1b[0m\r\n`);
            break;
          case "step-skipped":
            term.write(`\x1b[2m(skipped ${event.block} — already ran this session, unchanged)\x1b[0m\r\n`);
            break;
          case "tty-start":
            ttyActiveRef.current = true;
            setStatus("tty");
            break;
          case "output":
            // A captured (non-`tty`) step earlier in the chain — printed
            // into the same terminal rather than a separate log widget, so
            // the whole chain reads as one continuous session.
            term.write(event.text.replace(/\n/g, "\r\n") + "\r\n");
            break;
          case "step-end":
            onStepStateRef.current?.(event.nodeId, event.block, { status: "done", exitCode: event.exitCode });
            if (ttyActiveRef.current) {
              ttyActiveRef.current = false;
              // Wait for the chain's final done event before declaring
              // completion: later dependencies may still be running.
            } else {
              term.write(`\x1b[2m(exit ${event.exitCode})\x1b[0m\r\n`);
            }
            break;
          case "killed":
            onStepStateRef.current?.(event.nodeId, event.block, { status: "killed" });
            ttyActiveRef.current = false;
            setCanKill(false);
            setStatus("killed");
            break;
          case "error":
            ttyActiveRef.current = false;
            setCanKill(false);
            setStatus("error");
            setErrorMsg(event.message);
            break;
          case "done":
            ttyActiveRef.current = false;
            setCanKill(false);
            setStatus((s) => s === "killed" || s === "error" ? s : "exited");
            setExitCode(event.exitCode);
            break;
        }
      } else {
        term.write(new Uint8Array(ev.data as ArrayBuffer));
      }
    };
    ws.onerror = () => {
      silence.stop();
      setCanKill(false);
      setStatus((s) => (s === "exited" || s === "killed" ? s : "error"));
    };
    ws.onclose = () => {
      silence.stop();
      ttyActiveRef.current = false;
      setCanKill(false);
      setStatus((s) => (s === "exited" || s === "killed" || s === "error" ? s : "closed"));
    };

    // Preserve modified Enter for multiline terminal applications.
    term.attachCustomKeyEventHandler((event) => {
      if (event.key === "Enter" && event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey) {
        if (event.type === "keydown" && ttyActiveRef.current && ws.readyState === WebSocket.OPEN) {
          ws.send(new TextEncoder().encode("\x1b[13;2u"));
        }
        return false;
      }
      return true;
    });

    const dataSub = term.onData((data) => {
      if (ttyActiveRef.current && ws.readyState === WebSocket.OPEN) {
        ws.send(new TextEncoder().encode(data));
      }
    });

    // Only actually resizes the pty while expanded — `.fit()` is never
    // called while collapsed (see the component doc comment), since the
    // collapsed pill doesn't change this container's real layout size at
    // all, only its visibility.
    const resizeObserver = new ResizeObserver(() => {
      fit.fit();
      if (ttyActiveRef.current && ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ cols: term.cols, rows: term.rows }));
      }
    });
    resizeObserver.observe(container);

    return () => {
      resizeObserver.disconnect();
      dataSub.dispose();
      silence.stop();
      ws.close();
      term.dispose();
    };
    // Mount-once: `path`/`blockName`/`withDeps`/`persist`/`vars`/
    // `saveSecrets`/`attachTo` address exactly the one run (or session to
    // attach to) this panel was opened for — a real change to any of them
    // means a different run, which means a fresh `TtyPanel` (a new `key`
    // from the caller, see `App.tsx`'s own `ttySession`-keyed render), not
    // a live-reconnect of this one.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Restores focus the same way expanding back out of the collapsed pill
  // (see `.mesh-tty-pill`'s `onClick` below) — otherwise it'd stay wherever
  // the click that expanded it landed (the pill button itself), same
  // "click first, then type" friction the mount-time `term.focus()` above
  // exists to avoid. Skipped on the initial mount (`collapsed` starts
  // `false`, so this would otherwise redundantly re-focus right after the
  // effect above already did) via the `justMounted` ref.
  const justMounted = useRef(true);
  useEffect(() => {
    if (justMounted.current) {
      justMounted.current = false;
      return;
    }
    if (!collapsed) termRef.current?.focus();
  }, [collapsed]);

  const handleKill = () => {
    // An attach-only connection never gets a `runId` of its own (see this
    // component's own `attachTo` doc comment) — kill by address instead.
    if (attachTo) {
      killRun({ nodeId: attachTo.nodeId, block: attachTo.block }).catch(() => {});
    } else if (runIdRef.current) {
      killRun(runIdRef.current).catch(() => {});
    }
  };
  const handleClose = () => {
    wsRef.current?.close();
    onClose();
  };
  // `autoclose` — return to the canvas the instant the process exits on
  // its own, instead of the default of leaving the panel open showing its
  // exit code. Deliberately keyed only to `"exited"`, not `"killed"`/
  // `"error"`/`"closed"` — those already end the session one way or
  // another; `autoclose` is specifically about the process finishing.
  useEffect(() => {
    if (autoclose && status === "exited") {
      handleClose();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoclose, status]);
  return createPortal(
    // Unlike NodeTextEditor's backdrop, a click here never closes the
    // panel — this is a real terminal someone may be mid-command in, and a
    // stray backdrop click shouldn't whisk it away; only the explicit ×
    // button does that (which, unlike before, no longer ends the session —
    // see this component's own JSDoc — so there's nothing to confirm).
    <div className={`mesh-tty-backdrop${collapsed ? " collapsed" : ""}`}>
      <div className="mesh-tty-panel">
        <div className="mesh-tty-head">
          <span className="mesh-tty-head-title">▶ {activeBlock}</span>
          <span className="mesh-tty-head-status" data-status={status} data-outcome={status === "exited" ? (exitCode === 0 ? "success" : "failure") : status}>
            {statusLabel(status, exitCode, errorMsg)}
          </span>
          <span className="mesh-tty-head-actions">
            {canKill && (
              <button type="button" onClick={handleKill} title="Kill this session">
                ⏹ kill
              </button>
            )}
            <button type="button" onClick={() => setCollapsed(true)} title={canKill ? "Minimize — session keeps running" : "Minimize terminal"}>
              _
            </button>
            <button type="button" onClick={handleClose} title={canKill ? "Close (session keeps running in the background)" : "Close terminal"}>
              ✕
            </button>
          </span>
        </div>
        <div className="mesh-tty-body">
          {/* `containerRef` (the element passed to `term.open()`/observed
           * for resize) deliberately isn't `.mesh-tty-body` itself: xterm's
           * `FitAddon` sizes rows/cols off this element's own `clientHeight`/
           * `clientWidth`, which *includes* CSS padding — putting padding
           * directly here computed one row taller than the actual visible
           * area really had room for, clipping the terminal's own bottom
           * row under `.mesh-tty-body`'s padding. Padding lives on the
           * outer, unmeasured wrapper instead; this inner element stays
           * padding-free so `FitAddon`'s measurement is the true usable
           * area. */}
          <div className="mesh-tty-terminal" ref={containerRef} />
        </div>
        {["exited", "killed", "error", "closed"].includes(status) && (
          <div className="mesh-tty-finished" role="status">
            <span>{status === "closed" ? "Connection lost — result unknown" : status === "error" ? "Session error" : "Session finished"}</span>
            <button type="button" onClick={handleClose}>Close</button>
          </div>
        )}
      </div>
      {collapsed && (
        <button type="button" className="mesh-tty-pill" data-outcome={status === "exited" ? (exitCode === 0 ? "success" : "failure") : status} onClick={() => setCollapsed(false)}>
          ▶ {activeBlock} · {statusLabel(status, exitCode, errorMsg)}
        </button>
      )}
    </div>,
    document.body,
  );
}
