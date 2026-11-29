import { test, expect, type Page } from "@playwright/test";
import { clickFitViewAndWait } from "./helpers";

// Drives web/e2e/fixtures/quick-run.canvas.md — checks the title bar's
// "▷ run" quick-run button (see MeshNode.tsx) routes a `tty`-flagged
// default block through `onRunTty` (opens a TtyPanel), not `onRun`
// (which the server rejects for a `tty` block over `/api/run`).

function node(page: Page, id: string) {
  return page.locator(`.react-flow__node[data-id="${id}"]`);
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await page.waitForSelector(".mesh-node");
  await clickFitViewAndWait(page);
});

test("quick-run on a tty default block opens a terminal, not an error", async ({ page }) => {
  await node(page, "monitor").locator(".mesh-node-quick-run-icon").click();

  await expect(page.locator(".mesh-tty-panel")).toBeVisible();
  await expect(page.locator(".error")).toHaveCount(0);
  // Closing detaches; explicitly end this test's shell so later tests do
  // not inherit an unrelated live terminal in the global activity strip.
  await page.locator(".mesh-tty-panel").getByRole("button", { name: /kill/ }).click();
  await expect(page.locator(".mesh-tty-head-status")).toHaveText("■ Killed");
  await page.locator(".mesh-tty-head-actions button", { hasText: "✕" }).click();
});

test("starting a tty block again opens its previously minimized terminal", async ({ page }) => {
  const run = node(page, "monitor").getByTitle("Opens an interactive terminal for this block", { exact: true });
  const panel = page.locator(".mesh-tty-panel");
  const status = page.getByLabel("Current activity", { exact: true });
  await run.click();
  await expect(panel).toBeVisible();
  await expect(panel.locator(".mesh-tty-head-status")).toHaveText("interactive");
  await panel.getByTitle("Minimize — session keeps running", { exact: true }).click();
  await status.getByRole("button", { name: "■ Stop", exact: true }).click();
  await expect(status).toContainText("Killed: monitor/monitor");
  await expect(run).toBeEnabled();
  await run.click();
  await expect(panel).toBeVisible();
  await expect(panel.locator(".mesh-tty-head-status")).toHaveText("interactive");
  await panel.locator(".xterm-helper-textarea").fill("echo tty-restarted; exit");
  await panel.locator(".xterm-helper-textarea").press("Enter");
  await expect(panel).toContainText("tty-restarted");
  await expect(panel.locator(".mesh-tty-head-status")).toHaveText("✓ Completed · exit 0");
});

test("quick-run on a plain (non-tty) default block still streams output the normal way", async ({ page }) => {
  await node(page, "plain").locator(".mesh-node-quick-run-icon").click();

  await expect(node(page, "plain").locator(".mesh-code-block")).toContainText("hello");
  await expect(page.locator(".mesh-tty-panel")).toHaveCount(0);
  await expect(page.locator(".error")).toHaveCount(0);
});

test("quick-run on a default block with deps runs its dependency chain first, not just the block itself", async ({ page }) => {
  await node(page, "chained").locator(".mesh-node-quick-run-icon").click();

  await expect(node(page, "dep-source")).toContainText("output · exit 0");
  await expect(node(page, "chained").locator(".mesh-code-block")).toContainText("chained-ran");
  await expect(page.locator(".error")).toHaveCount(0);
});

test("confirm gates dependencies, cancellation and every repeated run", async ({ page }, testInfo) => {
  const target = node(page, "confirm-consumer");
  const modal = page.getByRole("dialog", { name: "Confirm run" });
  const nativeDialogs: string[] = [];
  page.on("dialog", async dialog => { nativeDialogs.push(dialog.message()); await dialog.dismiss(); });
  await target.locator(".mesh-node-quick-run-icon").click();
  await expect(modal).toBeVisible();
  await expect(modal).toContainText("confirm-cleanup/confirm-cleanup");
  await expect(modal.getByRole("button", { name: "cancel", exact: true })).toBeFocused();
  await expect(target.locator(".mesh-code-output")).toHaveCount(0);
  await page.screenshot({ path: testInfo.outputPath("confirm-run.png") });
  await page.keyboard.press("Enter");
  await expect(modal).toHaveCount(0);
  await expect(target.locator(".mesh-code-output")).toHaveCount(0);
  await target.locator(".mesh-node-quick-run-icon").click();
  await expect(modal).toBeVisible();
  await modal.getByRole("button", { name: "run", exact: true }).click();
  await expect(modal).toHaveCount(0);
  await expect(target.locator(".mesh-code-output")).toContainText("confirm-consumer-ran");
  await page.locator(".console-panel-close").click();
  await target.locator(".mesh-node-quick-run-icon").click();
  await expect(modal).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(modal).toHaveCount(0);
  await expect(page.locator(".error")).toHaveCount(0);
  expect(nativeDialogs).toEqual([]);
});

test("confirm tty waits for approval before opening a terminal", async ({ page }) => {
  const modal = page.getByRole("dialog", { name: "Confirm run" });
  const button = node(page, "confirm-terminal").locator(".mesh-node-quick-run-icon");
  await button.click();
  await expect(modal).toBeVisible();
  await expect(modal).toContainText("confirm-terminal/confirm-terminal");
  await expect(page.locator(".mesh-tty-panel")).toHaveCount(0);
  await modal.getByRole("button", { name: "cancel", exact: true }).click();
  await expect(modal).toHaveCount(0);
  await button.click();
  await modal.getByRole("button", { name: "run", exact: true }).click();
  await expect(page.locator(".mesh-tty-panel")).toBeVisible();
  await expect(page.locator(".mesh-tty-panel")).toContainText("confirm-terminal-ran");
  await page.locator(".mesh-tty-head-actions button", { hasText: "✕" }).click();
});

test("confirmation traps focus and backdrop cancellation does not run a block", async ({ page }) => {
  const launches: string[] = [];
  page.on("websocket", socket => {
    if (new URL(socket.url()).pathname === "/api/run") launches.push(socket.url());
  });
  const target = node(page, "confirm-cleanup");
  const modal = page.getByRole("dialog", { name: "Confirm run" });
  await target.locator(".mesh-node-quick-run-icon").click();
  await expect(modal).toBeVisible();
  await page.keyboard.press("Shift+Tab");
  await expect(modal.getByRole("button", { name: "run", exact: true })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(modal.getByRole("button", { name: "cancel", exact: true })).toBeFocused();
  await page.locator(".vars-modal-backdrop").click({ position: { x: 5, y: 5 } });
  await expect(modal).toHaveCount(0);
  await expect(target.locator(".mesh-node-quick-run-icon")).toBeFocused();
  expect(launches).toEqual([]);
});

test("a runnable file node gets the controls of a fence: run, chain, history and source", async ({ page }) => {
  const target = node(page, "file-block");
  const block = target.locator(".mesh-code-block");
  await expect(block.locator(".mesh-code-block-head button", { hasText: "run file-block" })).toBeVisible();
  await expect(block.locator("button.mesh-run-chain")).toHaveText("⛓ run chain: file-block");
  await expect(block.locator('button[aria-label="Run history"]')).toBeVisible();
  // Dependencies are listed like a fence's.
  await expect(block).toContainText("dep-source/setup");

  // Source is the file's content, folded until asked for.
  await expect(block).not.toContainText("echo file-block-ran");
  await block.locator(".mesh-code-source-toggle", { hasText: "‹/›" }).click();
  await expect(block).toContainText("echo file-block-ran");

  // Plain run: just the file, its output right under the block. The source is
  // unfolded and already contains "file-block-ran", so wait for the finished
  // run's own status line — a second run started while the first process is
  // still alive would hit the "already running elsewhere" dialog.
  await block.locator(".mesh-code-block-head button", { hasText: "run file-block" }).click();
  await expect(block).toContainText("output · exit 0");

  // Chain run goes through the ordinary run path (deps first).
  await block.locator("button.mesh-run-chain").click();
  await expect(node(page, "dep-source")).toContainText("output · exit 0");
  await expect(block).toContainText("output · exit 0");
  await expect(page.locator(".error")).toHaveCount(0);
  await expect(page.locator(".vars-modal-backdrop")).toHaveCount(0);

  // Both runs are in the block's history. The chain run is still finishing
  // when its output first reads "exit 0" (the plain run's status is already
  // there), and its completion re-renders the node and can close a dialog
  // opened in the meantime — so reopen it until it lists both runs.
  const history = page.getByRole("dialog", { name: /Run history/ });
  await expect(async () => {
    if (!(await history.isVisible())) await block.getByRole("button", { name: "Run history" }).click();
    await expect(history.getByRole("option")).toHaveCount(2, { timeout: 1000 });
  }).toPass();
  await expect(history).toContainText("file-block");
});


test("tty chain keeps ordinary steps on canvas and transmits Shift+Enter", async ({ page }) => {
  const target = node(page, "terminal-chain");
  await target.locator("button.mesh-run-chain").filter({ hasText: "terminal" }).click();
  await expect(target.locator(".mesh-code-output")).toContainText("preparing-terminal");
  await expect(page.locator(".mesh-tty-panel")).toHaveCount(0);
  const panel = page.locator(".mesh-tty-panel");
  await expect(panel).toBeVisible();
  await expect(panel).toContainText("input-ready");
  await expect(page.getByLabel("Current activity", { exact: true })).toContainText("Interactive: terminal-chain/terminal");
  await expect(panel.locator(".mesh-tty-head-status")).toHaveText("interactive");
  await expect(panel).not.toContainText("preparing-terminal");
  await panel.locator(".xterm-helper-textarea").press("Shift+Enter");
  await expect(panel).toContainText("KEY:1b5b31333b3275");
  await expect(page.getByLabel("Current activity", { exact: true })).toContainText("Completed: terminal-chain/terminal");
  await expect(panel.locator(".mesh-tty-head-status")).toHaveText("✓ Completed · exit 0");
});


test("output folds independently of code and survives a new run", async ({ page }) => {
  const target = node(page, "plain");
  const block = target.locator(".mesh-code-block");
  await target.locator(".mesh-node-quick-run-icon").click();
  await expect(block.locator(".mesh-code-output")).toContainText("hello");
  await block.getByTitle("Hide output (code stays visible)", { exact: true }).click();
  await expect(block.locator(".mesh-code-output")).toHaveCount(0);
  await expect(block).toContainText("echo hello");
  await target.locator(".mesh-node-quick-run-icon").click();
  await expect(block.locator(".mesh-code-output")).toHaveCount(0);
  await block.getByTitle("Show output", { exact: true }).click();
  await expect(block.locator(".mesh-code-output")).toContainText("hello");
  await block.getByTitle("Hide the code (output stays visible)", { exact: true }).click();
  await expect(block.locator(".mesh-code-output")).toContainText("hello");
  await expect(block).not.toContainText("echo hello");
});
