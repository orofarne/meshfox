import { defineConfig, devices } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { MESHFOX_VIEW } from "./e2e/meshfox-bin";
import { stopStaleServers } from "./e2e/stale-servers";

// E2E servers must own their fixture workers, even on a developer machine
// configured to hand `meshfox view` off to an external coordinator. Playwright
// workers and any MCP processes they spawn inherit this setting too.
process.env.MESHFOX_SERVER_SOCKET = "";

// TEMPORARY workaround for Playwright's bundled Firefox on macOS 27+, which
// hangs or dies with "Could not find profile folder": Gecko still resolves
// ~/Library/Application Support/Firefox (TCC-protected there, regardless of
// the `-profile` Playwright passes) and the denial is charged to whichever
// process launched the browser. Pointing CoreFoundation's home at a
// writable per-run dir sidesteps it. Node/npm keep using the real $HOME.
// See microsoft/playwright#42768; drop once a Firefox build fixes it.
if (process.platform === "darwin" && !process.env.CFFIXED_USER_HOME) {
  process.env.CFFIXED_USER_HOME = fs.mkdtempSync(path.join(os.tmpdir(), "meshfox-e2e-firefox-home-"));
}

// Drives the real `meshfox view` server (embedded UI + axum backend +
// actual bash execution), not a mocked frontend — the two bugs this suite
// exists to catch (a clipped dependency badge, a box-shadow eaten by
// `overflow: hidden`) were only visible against the genuinely rendered,
// genuinely laid-out canvas. See README.md's "End-to-end tests" section
// for the full pipeline this config drives.

// Every webServer below is pointed at a copy of e2e/fixtures/ in a fresh
// temp directory, never at the checked-in files directly. Several suites
// (group-drag/group-enter, and anything exercising an Edit-mode write)
// genuinely rewrite their fixture on disk as part of a normal passing run
// (see e.g. group-drag.canvas.md's own doc comment) — against the
// checked-in copy, that leaves e2e/fixtures/*.canvas.md dirtied in `git
// status` after every local run, and repeated local runs keep compounding
// that drift. For group-drag.spec.ts specifically, that drift was
// confirmed to be the actual cause behind its "flaky" failures (not
// machine/rendering sensitivity as originally suspected): enough
// accumulated real drag-and-persist writes push a node far enough from its
// start position that Fit View's fixed minZoom floor (see VIEWPORT's own
// comment below) can no longer bring it fully inside the viewport, so a
// drag's start coordinate lands off-screen and silently hits blank canvas
// instead of the node. Copying fresh before every run means each run starts
// from the pristine committed state and a write-heavy suite's mutations
// only ever land on a throwaway copy.
// Fixture servers outlive a run that was killed instead of finishing, and a
// run that finds one on its port must not reuse it: it keeps the state the
// earlier run gave it. Clear them first (the main process only: test workers
// load this config too, with TEST_WORKER_INDEX set). Every server below sets
// `reuseExistingServer: false`, so a port still taken fails the run loudly.
if (process.env.TEST_WORKER_INDEX === undefined) stopStaleServers();

const FIXTURES_DIR = fs.mkdtempSync(path.join(os.tmpdir(), "meshfox-e2e-fixtures-"));
fs.cpSync(path.join(import.meta.dirname, "e2e/fixtures"), FIXTURES_DIR, { recursive: true });
process.on("exit", () => {
  fs.rmSync(FIXTURES_DIR, { recursive: true, force: true });
});

// Firefox-specific copies of fixtures, for suites whose server keeps state
// (a session: finished runs, undo/redo history, a running `tty` block) that
// outlives a test. Chrome and Firefox projects of one suite used to share one
// server, so whichever browser ran second started from what the first had
// left behind: extra transient outputs, a `redo` already available, a `tty`
// block still "running…". A copy under a different file name is a different
// canvas to the worker — its own session database — so each browser gets a
// pristine one. The copy is made from the already-copied temp fixtures.
function firefoxFixtureCopy(name: string): string {
  const copy = `${name}-firefox`;
  fs.copyFileSync(path.join(FIXTURES_DIR, `${name}.canvas.md`), path.join(FIXTURES_DIR, `${copy}.canvas.md`));
  return copy;
}
// The `--no-exec` server gets its own copy: it is a different canvas to the worker.
fs.copyFileSync(path.join(FIXTURES_DIR, "choices.canvas.md"), path.join(FIXTURES_DIR, "choices-no-exec.canvas.md"));
const DEPS_FIREFOX_FIXTURE = firefoxFixtureCopy("deps");
const QUICK_RUN_FIREFOX_FIXTURE = firefoxFixtureCopy("quick-run");
// Activity tests run independently of quick-run; terminal processes must not
// leak between files or browsers that Playwright schedules concurrently.
for (const browser of ["chrome", "firefox"]) {
  fs.copyFileSync(path.join(FIXTURES_DIR, "quick-run.canvas.md"), path.join(FIXTURES_DIR, `activity-${browser}.canvas.md`));
}
// Mobile UI exercises the same real server, with a separate canvas per browser.
for (const browser of ["chrome", "firefox"]) {
  fs.copyFileSync(path.join(FIXTURES_DIR, "document-mode.canvas.md"), path.join(FIXTURES_DIR, `mobile-${browser}.canvas.md`));
}
const MOBILE_PORT = 4661;
const MOBILE_FIREFOX_PORT = 4662;
const ACTIVITY_PORT = 4638;
const ACTIVITY_FIREFOX_PORT = 4639;
// reload-live-run.spec.ts runs real blocks and the server remembers their output
// (a second browser would load the first one's finished runs).
const RELOAD_LIVE_RUN_FIREFOX_FIXTURE = firefoxFixtureCopy("reload-live-run");
const RELOAD_LIVE_RUN_FIREFOX_PORT = 4633;
const FORM_AUTORUN_OUTPUT_FIREFOX_FIXTURE = firefoxFixtureCopy("form-autorun-output");
const UNDO_REDO_FIREFOX_FIXTURE = firefoxFixtureCopy("undo-redo");
// clear-node-layout.spec.ts rewrites its fixture (↺ clears authored x/y/w/h, then
// restores it): the chrome and firefox projects run in parallel, so on one
// shared canvas one browser's clear/restore landed in the middle of the other's.
const CLEAR_NODE_LAYOUT_FIREFOX_FIXTURE = firefoxFixtureCopy("clear-node-layout");
const DEPS_FIREFOX_PORT = 4625;
const QUICK_RUN_FIREFOX_PORT = 4626;
const FORM_AUTORUN_OUTPUT_FIREFOX_PORT = 4627;
const UNDO_REDO_FIREFOX_PORT = 4628;
const CLEAR_NODE_LAYOUT_FIREFOX_PORT = 4632;

const PORT = 4590;
// Separate server + port for scroll.spec.ts: it needs its own fixture
// (scroll.canvas.md, with nodes sized via explicit w=/h= to force specific
// overflow combinations) rather than deps.canvas.md's content, so it can't
// share the server above — a second `webServer` entry keeps the two fixture
// documents, and their servers, from ever fighting over the same canvas file.
const SCROLL_PORT = 4591;
// Third server + port for select.spec.ts — same reasoning as SCROLL_PORT
// above, just its own fixture (select.canvas.md) and port.
const SELECT_PORT = 4592;
// Fourth server + port for settings.spec.ts — same reasoning again, its own
// fixture (settings.canvas.md, one node per NodeSettings type/field
// combination) and port, so its Edit-mode writes (or, if a regression
// reintroduces one, unwanted writes) can't collide with any other suite's
// canvas file.
const SETTINGS_PORT = 4593;
// Fifth server + port for fold.spec.ts — same reasoning again, its own
// fixture (fold.canvas.md, a parent with two children plus an auto-placed
// sibling) and port, so a fold-state localStorage key or a reload doesn't
// collide with any other suite's server/canvas.
const FOLD_PORT = 4594;
// Sixth server + port for keyboard-nav.spec.ts — same reasoning again, its
// own fixture (keyboard-nav.canvas.md) and port.
const KEYBOARD_NAV_PORT = 4595;
// Seventh server + port for group-drag.spec.ts — same reasoning again, its
// own fixture (group-drag.canvas.md, a group with a real anchor plus two
// real, group-relative members) and port, so its own Edit-mode drags never
// collide with any other suite's server/canvas.
const GROUP_DRAG_PORT = 4596;
// Eighth server + port for group-enter.spec.ts — same reasoning again, its
// own fixture (group-enter.canvas.md) and port.
const GROUP_ENTER_PORT = 4597;
// group-drag.spec.ts and group-enter.spec.ts each genuinely rewrite their
// fixture on disk (unlike every read-only suite above, where the
// chrome/firefox projects harmlessly share one server) — giving the
// `firefox-group-drag`/`firefox-group-enter` projects their own port *and*
// their own fixture copy (`group-drag-firefox.canvas.md`,
// `group-enter-firefox.canvas.md` — see each one's own doc comment) keeps a
// drag-and-persist write from one browser's run from racing a concurrent
// read/write from the other's when both run in the same `playwright test`
// invocation, exactly as every port above already does between suites.
const GROUP_DRAG_FIREFOX_PORT = 4610;
const GROUP_ENTER_FIREFOX_PORT = 4611;
// Twenty-second/third server + port for copy-paste.spec.ts — same
// GROUP_DRAG_FIREFOX_PORT-style split as above, its own fixture pair
// (copy-paste.canvas.md/copy-paste-firefox.canvas.md) and two ports: this
// suite's round-trip test genuinely rewrites its fixture's root body on
// both browsers (unlike image-paste.spec.ts, which skips Firefox
// entirely), so a real write from one browser's run could otherwise race
// a concurrent read/write from the other's.
const COPY_PASTE_PORT = 4612;
const COPY_PASTE_FIREFOX_PORT = 4613;
// Twenty-fourth server + port for form-autorun-output.spec.ts — same
// reasoning again, its own fixture (form-autorun-output.canvas.md, a
// node-scoped `form` paired with an `autorun`/`output="markdown"` block)
// and port.
const FORM_AUTORUN_OUTPUT_PORT = 4614;
// Twenty-fifth server + port for reload-live-run.spec.ts — same reasoning
// again, its own fixture (reload-live-run.canvas.md, a several-seconds-
// long block) and port, so reloading mid-run here never races a
// concurrent run against the same block from some other suite sharing a
// server.
const RELOAD_LIVE_RUN_PORT = 4615;
// Server + port for form-autorun-tty.spec.ts — its own fixture
// (form-autorun-tty.canvas.md, a `form` paired with a `tty`+`autorun`
// block) and port: it leaves a terminal session running for a few seconds
// and checks that Send is disabled meanwhile, which any other suite
// sharing this canvas's worker would trip over. Chrome only (see the
// spec): one server, so no second browser's copy to race it.
const FORM_AUTORUN_TTY_PORT = 4631;
// form-step.spec.ts — a run parked on a `form` step; its own fixture and
// port, since a parked run on a shared server would block other suites.
const FORM_STEP_PORT = 4643;
// list-form.spec.ts — list fields in a form (checkboxes / lines textarea).
const LIST_FORM_PORT = 4644;
// nullable.spec.ts — the "no value" checkbox of `nullable` form fields.
const NULLABLE_PORT = 4645;
// Ninth server + port for document-options.spec.ts — same reasoning
// again, its own fixture (document-options.canvas.md) and port, so its
// own `PUT /api/options` writes never collide with any other suite's
// server/canvas.
const DOCUMENT_OPTIONS_PORT = 4598;
// Tenth server + port for default-fold.spec.ts — same reasoning again,
// its own fixture (default-fold.canvas.md, deliberately undeclaring
// `unfold` so `resolveDefaultFold`'s own default is what's under test)
// and port.
const DEFAULT_FOLD_PORT = 4599;
// Eleventh server + port for quick-run.spec.ts — same reasoning again, its
// own fixture (quick-run.canvas.md) and port, so its `tty` run never
// collides with any other suite's server/canvas.
const QUICK_RUN_PORT = 4600;
// Twelfth server + port for edge-routing.spec.ts — same reasoning again,
// its own fixture (edge-routing.canvas.md, a root with two children, one
// of which has a child of its own) and port.
const EDGE_ROUTING_PORT = 4601;
const GROUP_EDGE_ROUTING_PORT = 4629;
// lifted-edges.spec.ts: arrows into folded groups, its own fixture and port.
const LIFTED_EDGES_PORT = 4660;
// Thirteenth server + port for vars-form.spec.ts — same reasoning again,
// its own fixture (vars-form.canvas.md, a `choices_var` chain reaching a
// `from=`-computed variable) and port.
const VARS_FORM_PORT = 4602;
// Servers for choices.spec.ts (a `select` fed by a computed list, and one whose
// list could not be computed) and choices-no-exec.spec.ts (the same fixture
// started with `--no-exec`, where such a list is never computed and the field
// must say so). Their own fixture keeps vars-form.canvas.md's height as it was.
const CHOICES_PORT = 4642;
const CHOICES_NO_EXEC_PORT = 4640;
// Fourteenth server + port for move-sibling.spec.ts — same reasoning
// again, its own fixture (move-sibling.canvas.md, three auto-placed
// siblings with a positioned one sandwiched between two of them) and
// port, so its own ↑/↓ reorder writes never collide with any other
// suite's server/canvas.
const MOVE_SIBLING_PORT = 4603;
// Fifteenth server + port for clear-node-layout.spec.ts — same reasoning
// again, its own fixture (clear-node-layout.canvas.md, one positioned and
// one auto-placed node) and port, so its own ↺ reset writes never collide
// with any other suite's server/canvas.
const CLEAR_NODE_LAYOUT_PORT = 4604;
// Sixteenth server + port for image-paste.spec.ts — same reasoning again,
// its own fixture (image-paste.canvas.md, one bare root) and port, so its
// own node-body/source saves never collide with any other suite's
// server/canvas.
const IMAGE_PASTE_PORT = 4605;
// Seventeenth server + port for markdown-extensions.spec.ts — same
// reasoning again, its own fixture (markdown-extensions.canvas.md, one
// bare root exercising image-attrs/subsup/GFM-alert markup) and port;
// this suite never writes to its canvas, but every other one still gets
// its own server, so this one does too.
const MARKDOWN_EXTENSIONS_PORT = 4606;
// Eighteenth server + port for search.spec.ts — same reasoning again, its
// own fixture (search.canvas.md, two independently-foldable branches each
// with one matching leaf) and port, so its own fold/unfold-via-search
// writes never collide with any other suite's server/canvas.
const SEARCH_PORT = 4607;
// Nineteenth server + port for search-pan.spec.ts — split out from
// search.spec.ts (own fixture, search-pan.canvas.md) rather than sharing
// its port: its one node is deliberately taller than the browser viewport,
// which wrecks `clickFitViewAndWait`'s fit-to-everything zoom for every
// other node on a shared canvas (confirmed directly) — see the fixture's
// own doc comment.
const SEARCH_PAN_PORT = 4608;
// Twentieth server + port for autofit-title.spec.ts — same reasoning
// again, its own fixture (autofit-title.canvas.md, header-only nodes with
// an authored `width`/`height` — see `MeshNode.tsx`'s `useAutoFitTitleFontSize`)
// and port.
const AUTOFIT_TITLE_PORT = 4609;
// Twenty-sixth/seventh server + port for drag-reorder.spec.ts — same
// GROUP_DRAG_FIREFOX_PORT-style split as above (its own fixture pair,
// drag-reorder.canvas.md/drag-reorder-firefox.canvas.md, and two ports):
// this suite's own drag genuinely rewrites its fixture on disk, so a real
// write from one browser's run could otherwise race — or simply run
// against the *other* browser's already-mutated file — a concurrent
// read/write from the other's.
const DRAG_REORDER_PORT = 4616;
const DRAG_REORDER_FIREFOX_PORT = 4617;
// Twenty-eighth server + port for external-edit.spec.ts — same reasoning
// again, its own fixture (external-edit.canvas.md) and port, so its own
// direct-filesystem write (bypassing the app, MCP, and the CLI entirely —
// see that spec's own doc comment) never collides with any other suite's
// server/canvas.
//
// Deliberately its own *fixed* directory, not a slice of `FIXTURES_DIR`
// above: Playwright reloads this whole config file fresh in every worker
// process, not just once in the root/orchestrator process — confirmed live
// (each reload's own `fs.mkdtempSync` prints a different path). Every other
// suite never notices, since their specs only ever reach their fixture over
// HTTP (`/api/*`), never caring which physical copy answered. This spec is
// the one exception — it needs to `fs.writeFileSync` the *exact* file the
// already-running server for `EXTERNAL_EDIT_PORT` was actually pointed at,
// so it needs a path stable across every reload, not `FIXTURES_DIR`'s own
// fresh-random-dir-per-load. Fixed (not `mkdtempSync`) and rebuilt from the
// checked-in fixture on every load — idempotent, and only the root
// process's copy is ever live when a test actually runs (a worker loads
// this config, and with it re-copies the fixture, once at its own startup,
// strictly before any test in it executes).
const EXTERNAL_EDIT_PORT = 4618;
const EXTERNAL_EDIT_DIR = path.join(os.tmpdir(), "meshfox-e2e-external-edit-fixture");
fs.mkdirSync(EXTERNAL_EDIT_DIR, { recursive: true });
fs.copyFileSync(
  path.join(import.meta.dirname, "e2e/fixtures/external-edit.canvas.md"),
  path.join(EXTERNAL_EDIT_DIR, "external-edit.canvas.md"),
);
process.env.MESHFOX_E2E_EXTERNAL_EDIT_CANVAS_PATH = path.join(EXTERNAL_EDIT_DIR, "external-edit.canvas.md");
// Firefox's own server, port and copy (see `firefoxFixtureCopy`): both tests
// rewrite the file on disk, so two browsers on one file raced.
const EXTERNAL_EDIT_FIREFOX_PORT = 4634;
const EXTERNAL_EDIT_FIREFOX_DIR = path.join(os.tmpdir(), "meshfox-e2e-external-edit-firefox-fixture");
fs.mkdirSync(EXTERNAL_EDIT_FIREFOX_DIR, { recursive: true });
fs.copyFileSync(
  path.join(import.meta.dirname, "e2e/fixtures/external-edit.canvas.md"),
  path.join(EXTERNAL_EDIT_FIREFOX_DIR, "external-edit.canvas.md"),
);
process.env.MESHFOX_E2E_EXTERNAL_EDIT_FIREFOX_CANVAS_PATH = path.join(EXTERNAL_EDIT_FIREFOX_DIR, "external-edit.canvas.md");

const MCP_LIVE_PORT = 4619;
const MCP_LIVE_FIREFOX_PORT = 4620;
// Server + port for undo-redo.spec.ts — same reasoning as CLEAR_NODE_LAYOUT_PORT
// above, its own fixture (undo-redo.canvas.md, one plain text child) and
// port. Firefox gets its own server and fixture copy (see
// `firefoxFixtureCopy`): "fully undone" still leaves a redo stack behind, so
// a second browser on the same server could never start with `redo` disabled.
const UNDO_REDO_PORT = 4621;
// Server + port for run-history.spec.ts — same reasoning again, its own
// fixture (run-history.canvas.md) and port, so its runs and its rewrite of
// the block's code never collide with any other suite's server/canvas.
const RUN_HISTORY_PORT = 4622;
// Server + port for body-conflict.spec.ts — same reasoning again, its own
// fixture (body-conflict.canvas.md, one plain text child) and port, so the
// body replacements it makes "from another client" never collide with any
// other suite's server/canvas. Chromium only (the spec skips Firefox), so
// one port is enough.
const BODY_CONFLICT_PORT = 4623;
// Server + port for ws-liveness.spec.ts — its own fixture copy and port; the
// spec replaces `/api/watch` with a scripted socket and never writes, but a
// worker is one-per-canvas-file, so it cannot share body-conflict's.
const WS_LIVENESS_PORT = 4624;
// Server + port for path-picker.spec.ts — its own fixture (path-picker.
// canvas.md plus the path-picker-data/ tree it browses) and port; the
// suite only reads (the picker lists, the form's values are session-only).
const PATH_PICKER_PORT = 4630;
const MCP_LIVE_DIRS = Object.fromEntries(
  (["chrome", "firefox"] as const).map((browser) => {
    const dir = path.join(os.tmpdir(), `meshfox-e2e-mcp-live-${browser}-fixture`);
    fs.mkdirSync(dir, { recursive: true });
    fs.copyFileSync(
      path.join(import.meta.dirname, "e2e/fixtures/mcp-live.canvas.md"),
      path.join(dir, "mcp-live.canvas.md"),
    );
    return [browser, dir];
  }),
);
process.env.MESHFOX_E2E_MCP_LIVE_CHROME_DIR = MCP_LIVE_DIRS.chrome;
process.env.MESHFOX_E2E_MCP_LIVE_FIREFOX_DIR = MCP_LIVE_DIRS.firefox;

// Taller than Playwright's 720px default — the app's own `minZoom` (0.5)
// is a hard floor on how far "fit view" can zoom out, and deps.canvas.md's
// content needs more room than a 720px-tall viewport gives it at that
// floor to fit without clipping the last node or two. Chromium's
// CDP-based click dispatch tolerated that clipping (it can still click a
// coordinate beyond what's actually visible); Firefox's driver correctly
// refuses to click a target that isn't genuinely in-viewport. A taller
// viewport sidesteps the floor entirely instead of relying on that
// Chromium leniency. Set per-project below (each `devices["Desktop …"]`
// preset already carries its own `viewport`, which would otherwise win
// over a top-level `use.viewport`), not just once at the top level.
const VIEWPORT = { width: 1280, height: 1600 };

// search.spec.ts needs `long-body-node` to overflow its own body, and
// autolayout.ts caps a depth-≥ 2 node at 60% of the viewport height — at
// VIEWPORT's 1600px that's 960px, taller than the fixture's content, so
// nothing would scroll. 800px gives the 480px cap the fixture was written for.
const SEARCH_VIEWPORT = { width: 1280, height: 800 };

export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 3,
  // Playwright's own default (half the CPU cores) still lets enough browser
  // instances run at once, across this file's many per-suite projects, to
  // starve timing-sensitive tests (e.g. select.spec.ts's drag-selection
  // tests) of real CPU under a full-suite run — capped lower here so a full
  // run trades some wall-clock time for not flaking under self-contention.
  workers: process.env.CI ? 1 : 2,
  reporter: [["list"]],
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  // One (deps/scroll/select) trio of projects per browser — `<browser>-deps`,
  // `<browser>-scroll`, `<browser>-select`, e.g. `chrome-deps`/`firefox-deps`.
  // Every `testMatch` below is anchored to the *end* of the path, requiring
  // a `/` or start-of-string right before the filename (`(^|\/)name\.spec\.ts$`)
  // — a bare `$`-only anchor still isn't enough on its own: Playwright
  // matches against each file's full path (test dir prefix and all), which
  // an anchor covering the *whole* string would never match. Left fully
  // unanchored (as this used to be), `/fold\.spec\.ts/` would also match
  // `default-fold.spec.ts` (a valid substring), silently running it as
  // part of the wrong project against the wrong fixture/server.
  projects: (
    [
      ["chrome", devices["Desktop Chrome"]],
      ["firefox", devices["Desktop Firefox"]],
    ] as const
  ).flatMap(([browser, device]) => [
    {
      name: `${browser}-mobile`,
      testMatch: /(^|\/)mobile\.spec\.ts$/,
      use: {
        ...device,
        hasTouch: true,
        // Firefox supports touch emulation, but not Playwright's isMobile flag.
        isMobile: browser === "chrome",
        viewport: { width: 390, height: 844 },
        baseURL: `http://127.0.0.1:${browser === "firefox" ? MOBILE_FIREFOX_PORT : MOBILE_PORT}`,
      },
    },
    {
      name: `${browser}-deps`,
      testMatch: /(^|\/)deps\.spec\.ts$/,
      use: {
        ...device,
        viewport: VIEWPORT,
        baseURL: `http://127.0.0.1:${browser === "firefox" ? DEPS_FIREFOX_PORT : PORT}`,
      },
    },
    {
      name: `${browser}-scroll`,
      testMatch: /(^|\/)scroll\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${SCROLL_PORT}` },
    },
    {
      name: `${browser}-select`,
      testMatch: /(^|\/)select\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${SELECT_PORT}` },
    },
    {
      name: `${browser}-settings`,
      testMatch: /(^|\/)settings\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${SETTINGS_PORT}` },
    },
    {
      name: `${browser}-fold`,
      testMatch: /(^|\/)fold\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${FOLD_PORT}` },
    },
    {
      name: `${browser}-keyboard-nav`,
      testMatch: /(^|\/)keyboard-nav\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${KEYBOARD_NAV_PORT}` },
    },
    {
      name: `${browser}-group-drag`,
      testMatch: /(^|\/)group-drag\.spec\.ts$/,
      use: {
        ...device,
        viewport: VIEWPORT,
        baseURL: `http://127.0.0.1:${browser === "firefox" ? GROUP_DRAG_FIREFOX_PORT : GROUP_DRAG_PORT}`,
      },
    },
    {
      name: `${browser}-group-enter`,
      testMatch: /(^|\/)group-enter\.spec\.ts$/,
      use: {
        ...device,
        viewport: VIEWPORT,
        baseURL: `http://127.0.0.1:${browser === "firefox" ? GROUP_ENTER_FIREFOX_PORT : GROUP_ENTER_PORT}`,
      },
    },
    {
      name: `${browser}-document-options`,
      testMatch: /(^|\/)document-options\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${DOCUMENT_OPTIONS_PORT}` },
    },
    {
      name: `${browser}-default-fold`,
      testMatch: /(^|\/)default-fold\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${DEFAULT_FOLD_PORT}` },
    },
    {
      name: `${browser}-run-history`,
      testMatch: /(^|\/)run-history\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${RUN_HISTORY_PORT}` },
    },
    {
      name: `${browser}-activity`,
      testMatch: /(^|\/)activity-bar\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${browser === "firefox" ? ACTIVITY_FIREFOX_PORT : ACTIVITY_PORT}` },
    },
    {
      name: `${browser}-quick-run`,
      testMatch: /(^|\/)quick-run\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${browser === "firefox" ? QUICK_RUN_FIREFOX_PORT : QUICK_RUN_PORT}` },
    },
    {
      name: `${browser}-edge-routing`,
      testMatch: /(^|\/)edge-routing\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${EDGE_ROUTING_PORT}` },
    },
    {
      name: `${browser}-lifted-edges`,
      testMatch: /(^|\/)lifted-edges\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${LIFTED_EDGES_PORT}` },
    },
    {
      name: `${browser}-group-edge-routing`,
      testMatch: /(^|\/)group-edge-routing\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${GROUP_EDGE_ROUTING_PORT}` },
    },
    {
      name: `${browser}-vars-form`,
      testMatch: /(^|\/)vars-form\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${VARS_FORM_PORT}` },
    },
    {
      name: `${browser}-choices`,
      testMatch: /(^|\/)choices\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${CHOICES_PORT}` },
    },
    {
      name: `${browser}-choices-no-exec`,
      testMatch: /(^|\/)choices-no-exec\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${CHOICES_NO_EXEC_PORT}` },
    },
    {
      name: `${browser}-move-sibling`,
      testMatch: /(^|\/)move-sibling\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${MOVE_SIBLING_PORT}` },
    },
    {
      name: `${browser}-clear-node-layout`,
      testMatch: /(^|\/)clear-node-layout\.spec\.ts$/,
      use: {
        ...device,
        viewport: VIEWPORT,
        baseURL: `http://127.0.0.1:${browser === "firefox" ? CLEAR_NODE_LAYOUT_FIREFOX_PORT : CLEAR_NODE_LAYOUT_PORT}`,
      },
    },
    {
      name: `${browser}-image-paste`,
      testMatch: /(^|\/)image-paste\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${IMAGE_PASTE_PORT}` },
    },
    {
      name: `${browser}-markdown-extensions`,
      testMatch: /(^|\/)markdown-extensions\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${MARKDOWN_EXTENSIONS_PORT}` },
    },
    {
      name: `${browser}-search`,
      testMatch: /(^|\/)search\.spec\.ts$/,
      use: { ...device, viewport: SEARCH_VIEWPORT, baseURL: `http://127.0.0.1:${SEARCH_PORT}` },
    },
    {
      name: `${browser}-search-pan`,
      testMatch: /(^|\/)search-pan\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${SEARCH_PAN_PORT}` },
    },
    {
      name: `${browser}-autofit-title`,
      testMatch: /(^|\/)autofit-title\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${AUTOFIT_TITLE_PORT}` },
    },
    {
      name: `${browser}-copy-paste`,
      testMatch: /(^|\/)copy-paste\.spec\.ts$/,
      use: {
        ...device,
        viewport: VIEWPORT,
        baseURL: `http://127.0.0.1:${browser === "firefox" ? COPY_PASTE_FIREFOX_PORT : COPY_PASTE_PORT}`,
      },
    },
    {
      name: `${browser}-form-autorun-output`,
      testMatch: /(^|\/)form-autorun-output\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${browser === "firefox" ? FORM_AUTORUN_OUTPUT_FIREFOX_PORT : FORM_AUTORUN_OUTPUT_PORT}` },
    },
    {
      name: `${browser}-form-autorun-tty`,
      testMatch: /(^|\/)form-autorun-tty\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${FORM_AUTORUN_TTY_PORT}` },
    },
    {
      name: `${browser}-form-step`,
      testMatch: /(^|\/)form-step\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${FORM_STEP_PORT}` },
    },
    {
      name: `${browser}-list-form`,
      testMatch: /(^|\/)list-form\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${LIST_FORM_PORT}` },
    },
    {
      name: `${browser}-nullable`,
      testMatch: /(^|\/)nullable\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${NULLABLE_PORT}` },
    },
    {
      name: `${browser}-reload-live-run`,
      testMatch: /(^|\/)reload-live-run\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${browser === "firefox" ? RELOAD_LIVE_RUN_FIREFOX_PORT : RELOAD_LIVE_RUN_PORT}` },
    },
    {
      name: `${browser}-drag-reorder`,
      testMatch: /(^|\/)drag-reorder\.spec\.ts$/,
      use: {
        ...device,
        viewport: VIEWPORT,
        baseURL: `http://127.0.0.1:${browser === "firefox" ? DRAG_REORDER_FIREFOX_PORT : DRAG_REORDER_PORT}`,
      },
    },
    {
      name: `${browser}-external-edit`,
      testMatch: /(^|\/)external-edit\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${browser === "firefox" ? EXTERNAL_EDIT_FIREFOX_PORT : EXTERNAL_EDIT_PORT}` },
    },
    {
      name: `${browser}-mcp-live`,
      testMatch: /(^|\/)mcp-live\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${browser === "firefox" ? MCP_LIVE_FIREFOX_PORT : MCP_LIVE_PORT}` },
    },
    {
      name: `${browser}-undo-redo`,
      testMatch: /(^|\/)undo-redo\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${browser === "firefox" ? UNDO_REDO_FIREFOX_PORT : UNDO_REDO_PORT}` },
    },
    {
      name: `${browser}-body-conflict`,
      testMatch: /(^|\/)body-conflict\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${BODY_CONFLICT_PORT}` },
    },
    {
      name: `${browser}-ws-liveness`,
      testMatch: /(^|\/)ws-liveness\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${WS_LIVENESS_PORT}` },
    },
    {
      name: `${browser}-path-picker`,
      testMatch: /(^|\/)path-picker\.spec\.ts$/,
      use: { ...device, viewport: VIEWPORT, baseURL: `http://127.0.0.1:${PATH_PICKER_PORT}` },
    },
  ]),
  webServer: [
    ...(["chrome", "firefox"] as const).map(browser => {
      const port = browser === "firefox" ? MOBILE_FIREFOX_PORT : MOBILE_PORT;
      return {
        command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/mobile-${browser}.canvas.md --port ${port} --no-open --no-auto-exit`,
        url: `http://127.0.0.1:${port}/api/canvas`,
        reuseExistingServer: false,
        timeout: 60_000,
      };
    }),
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/lifted-edges.canvas.md --port ${LIFTED_EDGES_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${LIFTED_EDGES_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/group-edge-routing.canvas.md --port ${GROUP_EDGE_ROUTING_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${GROUP_EDGE_ROUTING_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      // `web/dist` is built by `pretest:e2e` before the servers start, and
      // the debug server reads it from disk on every request. The binary
      // itself is built and signed once there too (see ./e2e/meshfox-bin.ts).
      // `--no-auto-exit`: `meshfox view` otherwise exits a few seconds after
      // its last connected tab closes (see README's roadmap) — Playwright
      // opens/closes a fresh page between tests against this one shared
      // server, which would otherwise risk killing it mid-suite during that
      // gap.
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/deps.canvas.md --port ${PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/scroll.canvas.md --port ${SCROLL_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${SCROLL_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/select.canvas.md --port ${SELECT_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${SELECT_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/settings.canvas.md --port ${SETTINGS_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${SETTINGS_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/fold.canvas.md --port ${FOLD_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${FOLD_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/keyboard-nav.canvas.md --port ${KEYBOARD_NAV_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${KEYBOARD_NAV_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/group-drag.canvas.md --port ${GROUP_DRAG_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${GROUP_DRAG_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/group-enter.canvas.md --port ${GROUP_ENTER_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${GROUP_ENTER_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/group-drag-firefox.canvas.md --port ${GROUP_DRAG_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${GROUP_DRAG_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/group-enter-firefox.canvas.md --port ${GROUP_ENTER_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${GROUP_ENTER_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/document-options.canvas.md --port ${DOCUMENT_OPTIONS_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${DOCUMENT_OPTIONS_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/default-fold.canvas.md --port ${DEFAULT_FOLD_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${DEFAULT_FOLD_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    ...(["chrome", "firefox"] as const).map(browser => {
      const port = browser === "firefox" ? ACTIVITY_FIREFOX_PORT : ACTIVITY_PORT;
      return {
        command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/activity-${browser}.canvas.md --port ${port} --no-open --no-auto-exit`,
        url: `http://127.0.0.1:${port}/api/canvas`,
        reuseExistingServer: false,
        timeout: 60_000,
      };
    }),
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/quick-run.canvas.md --port ${QUICK_RUN_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${QUICK_RUN_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/run-history.canvas.md --port ${RUN_HISTORY_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${RUN_HISTORY_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/edge-routing.canvas.md --port ${EDGE_ROUTING_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${EDGE_ROUTING_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/vars-form.canvas.md --port ${VARS_FORM_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${VARS_FORM_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/choices.canvas.md --port ${CHOICES_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${CHOICES_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/choices-no-exec.canvas.md --port ${CHOICES_NO_EXEC_PORT} --no-open --no-auto-exit --no-exec`,
      url: `http://127.0.0.1:${CHOICES_NO_EXEC_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/move-sibling.canvas.md --port ${MOVE_SIBLING_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${MOVE_SIBLING_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/clear-node-layout.canvas.md --port ${CLEAR_NODE_LAYOUT_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${CLEAR_NODE_LAYOUT_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/${CLEAR_NODE_LAYOUT_FIREFOX_FIXTURE}.canvas.md --port ${CLEAR_NODE_LAYOUT_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${CLEAR_NODE_LAYOUT_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/image-paste.canvas.md --port ${IMAGE_PASTE_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${IMAGE_PASTE_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/markdown-extensions.canvas.md --port ${MARKDOWN_EXTENSIONS_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${MARKDOWN_EXTENSIONS_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/search.canvas.md --port ${SEARCH_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${SEARCH_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/search-pan.canvas.md --port ${SEARCH_PAN_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${SEARCH_PAN_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/autofit-title.canvas.md --port ${AUTOFIT_TITLE_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${AUTOFIT_TITLE_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/copy-paste.canvas.md --port ${COPY_PASTE_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${COPY_PASTE_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/copy-paste-firefox.canvas.md --port ${COPY_PASTE_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${COPY_PASTE_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/form-autorun-output.canvas.md --port ${FORM_AUTORUN_OUTPUT_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${FORM_AUTORUN_OUTPUT_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/form-autorun-tty.canvas.md --port ${FORM_AUTORUN_TTY_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${FORM_AUTORUN_TTY_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/form-step.canvas.md --port ${FORM_STEP_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${FORM_STEP_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/list-form.canvas.md --port ${LIST_FORM_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${LIST_FORM_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/nullable.canvas.md --port ${NULLABLE_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${NULLABLE_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/reload-live-run.canvas.md --port ${RELOAD_LIVE_RUN_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${RELOAD_LIVE_RUN_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/${RELOAD_LIVE_RUN_FIREFOX_FIXTURE}.canvas.md --port ${RELOAD_LIVE_RUN_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${RELOAD_LIVE_RUN_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/drag-reorder.canvas.md --port ${DRAG_REORDER_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${DRAG_REORDER_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/drag-reorder-firefox.canvas.md --port ${DRAG_REORDER_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${DRAG_REORDER_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${EXTERNAL_EDIT_DIR}/external-edit.canvas.md --port ${EXTERNAL_EDIT_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${EXTERNAL_EDIT_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${EXTERNAL_EDIT_FIREFOX_DIR}/external-edit.canvas.md --port ${EXTERNAL_EDIT_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${EXTERNAL_EDIT_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${MCP_LIVE_DIRS.chrome}/mcp-live.canvas.md --port ${MCP_LIVE_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${MCP_LIVE_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${MCP_LIVE_DIRS.firefox}/mcp-live.canvas.md --port ${MCP_LIVE_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${MCP_LIVE_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/undo-redo.canvas.md --port ${UNDO_REDO_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${UNDO_REDO_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/${DEPS_FIREFOX_FIXTURE}.canvas.md --port ${DEPS_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${DEPS_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/${QUICK_RUN_FIREFOX_FIXTURE}.canvas.md --port ${QUICK_RUN_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${QUICK_RUN_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/${FORM_AUTORUN_OUTPUT_FIREFOX_FIXTURE}.canvas.md --port ${FORM_AUTORUN_OUTPUT_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${FORM_AUTORUN_OUTPUT_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/${UNDO_REDO_FIREFOX_FIXTURE}.canvas.md --port ${UNDO_REDO_FIREFOX_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${UNDO_REDO_FIREFOX_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/body-conflict.canvas.md --port ${BODY_CONFLICT_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${BODY_CONFLICT_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/ws-liveness.canvas.md --port ${WS_LIVENESS_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${WS_LIVENESS_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
    {
      command: `${MESHFOX_VIEW} ${FIXTURES_DIR}/path-picker.canvas.md --port ${PATH_PICKER_PORT} --no-open --no-auto-exit`,
      url: `http://127.0.0.1:${PATH_PICKER_PORT}/api/canvas`,
      reuseExistingServer: false,
      timeout: 60_000,
    },
  ],
});
