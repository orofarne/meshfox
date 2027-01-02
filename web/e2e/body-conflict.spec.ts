import { test, expect, type Page } from "@playwright/test";
import { expectNever, nextFrames, selectNode, toolbarButton } from "./helpers";

// Drives web/e2e/fixtures/body-conflict.canvas.md — what the node's body
// editor does when the body is replaced by another client while it is open
// (TODO.canvas.md: "Оптимистичная конкурентность при записи файла"). The
// "other client" is a plain `PATCH /api/nodes/a` from the same page's
// request context: the server can't tell it from a second tab, an agent or
// the CLI, which is the point.

test.skip(({ browserName }) => browserName !== "chromium", "Monaco typing is only driven in Chromium here");

async function serverBody(page: Page): Promise<{ text: string; rev: string }> {
  const canvas = await page.evaluate(() => fetch("/api/canvas").then((r) => r.json()));
  const node = canvas.nodes.find((n: { id: string }) => n.id === "a");
  return { text: node.text, rev: node.bodyRev };
}

/** Replaces node a's body the way another client would: against the
 * revision it currently has. */
async function replaceBodyElsewhere(page: Page, text: string) {
  const { rev } = await serverBody(page);
  const res = await page.request.patch("/api/nodes/a", { data: { text, baseRev: rev } });
  expect(res.ok(), await res.text()).toBe(true);
}

async function openEditor(page: Page) {
  await selectNode(page.locator('.react-flow__node[data-id="a"]'));
  await toolbarButton(page, "Edit this node's Markdown text").click();
  const editor = page.locator(".mesh-text-editor-source .monaco-editor");
  await expect(editor).toBeVisible();
  return editor.locator(".view-lines");
}

/** Types at the end of the buffer, slowly — Monaco's EditContext surface can
 * drop keystrokes at Playwright's default rate (see undo-redo.spec.ts). */
async function typeAtEnd(page: Page, lines: ReturnType<Page["locator"]>, text: string) {
  await lines.click();
  await page.keyboard.press("ControlOrMeta+End");
  await page.keyboard.type(text, { delay: 80 });
}

/** Types at the end of the line that contains `anchor` — a real edit of that
 * line, unlike the end of the buffer, which in Source mode is past the
 * blank line the file ends with. */
async function typeAtEndOfLine(page: Page, lines: ReturnType<Page["locator"]>, anchor: string, text: string) {
  await lines.locator(".view-line", { hasText: anchor }).first().click();
  await page.keyboard.press("End");
  await page.keyboard.type(text, { delay: 80 });
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await page.waitForSelector(".mesh-node");
  // Every test starts from the same body, whatever the previous one left.
  await replaceBodyElsewhere(page, "body a");
  await page.reload();
  await page.waitForSelector(".mesh-node");
  await page.getByRole("button", { name: "Edit" }).click();
});

test("an editor with no unsaved edits quietly adopts a body changed elsewhere", async ({ page }) => {
  const lines = await openEditor(page);
  await expect(lines).toContainText("body a");

  await replaceBodyElsewhere(page, "changed elsewhere");

  await expect(lines).toContainText("changed elsewhere");
  await expect(page.locator(".mesh-text-editor-conflict")).toHaveCount(0);
});

/** Applies without moving focus out of the editor. */
async function applyWithKeyboard(page: Page) {
  await page.keyboard.press("ControlOrMeta+s");
}

const MULTI = "line 1\nline 2\nline 3\nline 4\nline 5\nline 6";

/** Starts a test from a body with several separate lines, with the editor
 * open on it. */
async function openEditorOnMultiLineBody(page: Page) {
  await replaceBodyElsewhere(page, MULTI);
  await page.reload();
  await page.waitForSelector(".mesh-node");
  await page.getByRole("button", { name: "Edit" }).click();
  const lines = await openEditor(page);
  await expect(lines).toContainText("line 6");
  return lines;
}

test("unsaved edits are never written over a body changed elsewhere: Apply reports the overlap", async ({ page }) => {
  const lines = await openEditor(page);
  await typeAtEnd(page, lines, " MINE");
  await expect(lines).toContainText("body a MINE");

  // Lands while the editor holds an unsaved local draft: only a note, and
  // nothing is written by itself.
  await replaceBodyElsewhere(page, "theirs");
  await expect(page.locator(".mesh-text-editor-note")).toContainText("changed elsewhere");
  await expect(page.locator(".mesh-text-editor-conflict")).toHaveCount(0);
  await expectNever(1500, async () => (await serverBody(page)).text !== "theirs", "the draft was written over the other body");
  expect((await serverBody(page)).text).toBe("theirs");
  await expect(lines).toContainText("body a MINE");

  // The draft and the new body replace the same line: Apply can't combine them.
  await page.getByRole("button", { name: "Apply", exact: true }).click();
  await expect(page.locator(".mesh-text-editor-conflict")).toBeVisible();
  expect((await serverBody(page)).text).toBe("theirs");
  await expect(lines).toContainText("body a MINE");

  await page.locator(".mesh-text-editor-conflict button", { hasText: "compare" }).click();
  const diff = page.locator(".mesh-text-editor-conflict .mesh-conflict-diff");
  await expect(diff).toBeVisible();
  await expect(diff).toContainText("theirs");
  await expect(diff).toContainText("body a MINE");
});

test("Apply merges edits to different lines with a change made elsewhere, keeping the cursor", async ({ page }) => {
  const lines = await openEditorOnMultiLineBody(page);
  // Two local edits: the end of line 6, then the end of line 3 (cursor stays there).
  await typeAtEndOfLine(page, lines, "line 6", " MINE");
  await typeAtEndOfLine(page, lines, "line 3", " MID");
  await expect(lines).toContainText("line 3 MID");

  // Elsewhere: a new first line — a different place, and it shifts every line.
  await replaceBodyElsewhere(page, `intro\n${MULTI}`);
  await expect(page.locator(".mesh-text-editor-note")).toContainText("changed elsewhere");

  await applyWithKeyboard(page);

  await expect(page.locator(".mesh-text-editor-note")).toContainText("Merged");
  await expect(page.locator(".mesh-text-editor-conflict")).toHaveCount(0);
  await expect(lines).toContainText("intro");
  await expect(lines).toContainText("line 3 MID");
  await expect(lines).toContainText("line 6 MINE");
  const stored = (await serverBody(page)).text;
  expect(stored).toBe("intro\nline 1\nline 2\nline 3 MID\nline 4\nline 5\nline 6 MINE");
  await expect(page.getByRole("button", { name: "Apply", exact: true })).toBeDisabled();

  // The cursor is still where it was (end of line 3), not reset to the end.
  await page.keyboard.type("!", { delay: 80 });
  await expect(lines).toContainText("line 3 MID!");
  await expect(lines).not.toContainText("line 6 MINE!");
});

// The editor once handed Monaco its text as a controlled value. A keystroke
// that landed before React caught up made the wrapper put the older text back
// over the whole buffer, which threw the cursor to the end of it.
test("typing on a slow machine stays where the cursor is", async ({ page }) => {
  const typed = " abcdefghij klmnopqrst uvwxyz";
  const bufferLine = async (lines: ReturnType<Page["locator"]>) =>
    (await lines.locator(".view-line").allInnerTexts()).map((line) => line.replace(/\u00a0/g, " "));
  const lines = await openEditorOnMultiLineBody(page);
  await lines.locator(".view-line", { hasText: "line 3" }).click();
  await page.keyboard.press("End");

  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 20 });
  await page.keyboard.type(typed, { delay: 80 });
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 1 });

  await expect.poll(() => bufferLine(lines)).toEqual(["line 1", "line 2", `line 3${typed}`, "line 4", "line 5", "line 6"]);
});

test("Apply with overlapping edits keeps the draft, marks the lines and writes nothing", async ({ page }) => {
  const lines = await openEditorOnMultiLineBody(page);
  await typeAtEnd(page, lines, " MINE");
  await replaceBodyElsewhere(page, MULTI.replace("line 6", "line six"));

  await page.getByRole("button", { name: "Apply", exact: true }).click();

  await expect(page.locator(".mesh-text-editor-conflict")).toBeVisible();
  await expect(page.locator(".mesh-text-editor-conflict")).toContainText("overlap");
  expect((await serverBody(page)).text).toBe(MULTI.replace("line 6", "line six"));
  await expect(lines).toContainText("line 6 MINE");

  await page.locator(".mesh-text-editor-conflict button", { hasText: "compare" }).click();
  const diff = page.locator(".mesh-text-editor-conflict .mesh-conflict-diff");
  await expect(diff).toContainText("line six");
  await expect(diff).toContainText("line 6 MINE");
  // The overlapping line is marked on both sides.
  await expect(diff.locator(".mesh-conflict-line").first()).toBeVisible();
});

test("'take theirs' drops the unsaved edits and shows the other body", async ({ page }) => {
  const lines = await openEditor(page);
  await typeAtEnd(page, lines, " MINE");
  await replaceBodyElsewhere(page, "theirs");
  await page.getByRole("button", { name: "Apply", exact: true }).click();
  await expect(page.locator(".mesh-text-editor-conflict")).toBeVisible();

  await page.locator(".mesh-text-editor-conflict button", { hasText: "take theirs" }).click();

  await expect(page.locator(".mesh-text-editor-conflict")).toHaveCount(0);
  await expect(lines).toContainText("theirs");
  await expect(lines).not.toContainText("MINE");
  await expectNever(1200, async () => (await serverBody(page)).text !== "theirs", "the dropped draft was written to the server");
  expect((await serverBody(page)).text).toBe("theirs");
});

test("'keep mine' writes the editor's text over the other body, against its revision", async ({ page }) => {
  const lines = await openEditor(page);
  await typeAtEnd(page, lines, " MINE");
  await replaceBodyElsewhere(page, "theirs");
  await page.getByRole("button", { name: "Apply", exact: true }).click();
  await expect(page.locator(".mesh-text-editor-conflict")).toBeVisible();

  await page.locator(".mesh-text-editor-conflict button", { hasText: "keep mine" }).click();

  await expect(page.locator(".mesh-text-editor-conflict")).toHaveCount(0);
  await expect.poll(async () => (await serverBody(page)).text).toBe("body a MINE");
});

// ---- Source mode: the whole-file editor writes against the file's ETag ----

/** Replaces the whole file the way another client would: against the ETag
 * the file currently has. */
async function replaceFileElsewhere(page: Page, edit: (text: string) => string) {
  const read = await page.request.get("/api/canvas/raw");
  const etag = read.headers()["etag"];
  expect(etag, "GET /api/canvas/raw carries an ETag").toBeTruthy();
  const res = await page.request.put("/api/canvas/raw", {
    headers: { "if-match": etag, "content-type": "text/plain" },
    data: edit(await read.text()),
  });
  expect(res.status(), await res.text()).toBe(204);
}

async function fileText(page: Page): Promise<string> {
  return (await page.request.get("/api/canvas/raw")).text();
}

async function openSourceEditor(page: Page) {
  await page.getByRole("button", { name: "Source" }).click();
  const editor = page.locator(".mesh-source-editor-body .monaco-editor");
  await expect(editor).toBeVisible();
  return editor.locator(".view-lines");
}

test("a Source-mode save over a file changed elsewhere is refused: the editor asks first", async ({ page }) => {
  const lines = await openSourceEditor(page);
  await typeAtEndOfLine(page, lines, "body a", " MINE");
  await expect(lines).toContainText("MINE");

  await replaceFileElsewhere(page, (t) => t.replace("body a", "body a, theirs"));

  await page.locator(".mesh-source-editor-actions button", { hasText: "Save" }).click();
  await expect(page.locator(".mesh-source-editor-conflict")).toBeVisible();
  const onDisk = await fileText(page);
  expect(onDisk).toContain("body a, theirs");
  expect(onDisk).not.toContain("MINE");

  await page.locator(".mesh-source-editor-conflict button", { hasText: "compare" }).click();
  await expect(page.locator(".mesh-source-editor-conflict-compare")).toContainText("body a, theirs");

  await page.locator(".mesh-source-editor-conflict button", { hasText: "take theirs" }).click();
  await expect(page.locator(".mesh-source-editor-conflict")).toHaveCount(0);
  await expect(lines).toContainText("theirs");
  await expect(lines).not.toContainText("MINE");
  // Nothing of this editor's was written, and there is nothing left to save.
  expect(await fileText(page)).not.toContain("MINE");
  await expect(page.locator(".mesh-source-editor-actions button", { hasText: "Save" })).toBeDisabled();
});

test("a Source-mode save over a change made elsewhere to a different line is merged", async ({ page }) => {
  await replaceBodyElsewhere(page, MULTI);
  await page.reload();
  await page.waitForSelector(".mesh-node");
  await page.getByRole("button", { name: "Edit" }).click();
  const lines = await openSourceEditor(page);
  await expect(lines).toContainText("line 6");
  await typeAtEnd(page, lines, " MINE");

  // Elsewhere: the first body line, far from where this editor typed.
  await replaceFileElsewhere(page, (t) => t.replace("line 1", "line one"));

  await page.locator(".mesh-source-editor-actions button", { hasText: "Save" }).click();

  // Saved (no conflict): Source mode closes, and the file holds both edits.
  await expect(page.locator(".mesh-source-editor")).toHaveCount(0);
  const onDisk = await fileText(page);
  expect(onDisk).toContain("line one");
  expect(onDisk).toContain("MINE");
});

test("'keep mine' in Source mode writes the editor's text over the file, against its current ETag", async ({ page }) => {
  const lines = await openSourceEditor(page);
  await typeAtEndOfLine(page, lines, "body a", " MINE");
  await replaceFileElsewhere(page, (t) => t.replace("body a", "body a, theirs"));
  await page.locator(".mesh-source-editor-actions button", { hasText: "Save" }).click();
  await expect(page.locator(".mesh-source-editor-conflict")).toBeVisible();

  await page.locator(".mesh-source-editor-conflict button", { hasText: "keep mine" }).click();

  // Saved: Source mode closes, and the file now holds this editor's text.
  await expect(page.locator(".mesh-source-editor")).toHaveCount(0);
  const onDisk = await fileText(page);
  expect(onDisk).toContain("MINE");
  expect(onDisk).not.toContain("body a, theirs");
});

// Explicit saves and ordering regressions. All writes use the real worker;
// routes only control response timing or simulate a failed connection.
test("title and body remain local until Apply; Cancel discards subsequent changes", async ({ page }) => {
  const lines = await openEditor(page);
  await typeAtEnd(page, lines, " DRAFT");
  const title = page.locator(".mesh-text-editor-title-input");
  await title.fill("Local title");
  await title.blur();
  await expectNever(1000, async () => (await serverBody(page)).text !== "body a", "a local draft was written before Apply");
  expect((await serverBody(page)).text).toBe("body a");
  const initial = await (await page.request.get("/api/canvas")).json();
  expect(initial.nodes.find((n: { id: string }) => n.id === "a").title).not.toBe("Local title");
  await page.getByRole("button", { name: "Apply", exact: true }).click();
  await expect(page.getByRole("button", { name: "Apply", exact: true })).toBeDisabled();
  const applied = await (await page.request.get("/api/canvas")).json();
  expect(applied.nodes.find((n: { id: string }) => n.id === "a")).toMatchObject({ title: "Local title", text: "body a DRAFT" });
  await typeAtEnd(page, lines, " CANCELLED");
  await title.fill("Cancelled title");
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(page.locator(".mesh-text-editor")).toHaveCount(0);
  expect((await serverBody(page)).text).toBe("body a DRAFT");
});

test("Apply preserves the cursor and local whitespace; Ctrl/Cmd+S applies without closing", async ({ page }) => {
  const lines = await openEditor(page);
  await lines.click();
  await page.keyboard.press("End");
  await page.keyboard.press("Enter");
  await expect(lines.locator(".view-line")).toHaveCount(2);
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Home");
  await page.keyboard.type("X ", { delay: 80 });
  await expect(lines).toContainText("X body a");
  await page.keyboard.press("ControlOrMeta+s");
  await expect.poll(async () => (await serverBody(page)).text).toBe("X body a");
  await expect(page.getByRole("button", { name: "Apply", exact: true })).toBeDisabled();
  // The server trimmed the trailing newline; the local model keeps it.
  await expect(lines.locator(".view-line")).toHaveCount(2);
  await page.keyboard.type("Y", { delay: 80 });
  await expect(lines).toContainText("X Ybody a");
  await expect(page.locator(".mesh-text-editor-conflict")).toHaveCount(0);
  await page.getByRole("button", { name: "Save & close", exact: true }).click();
  await expect(page.locator(".mesh-text-editor")).toHaveCount(0);
  expect((await serverBody(page)).text).toBe("X Ybody a");
});

test("typing while Apply awaits its response stays unsaved and never self-conflicts", async ({ page }) => {
  const lines = await openEditor(page);
  await typeAtEnd(page, lines, " FIRST");
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  let arrived!: () => void;
  const pending = new Promise<void>((resolve) => { arrived = resolve; });
  await page.route("**/api/nodes/a", async (route) => {
    const response = await route.fetch();
    arrived();
    await held;
    await route.fulfill({ response });
  });
  await page.getByRole("button", { name: "Apply", exact: true }).click();
  await pending;
  await typeAtEnd(page, lines, " SECOND");
  release();
  await expect(page.getByRole("button", { name: "Apply", exact: true })).toBeEnabled();
  await expect(lines).toContainText("body a FIRST SECOND");
  expect((await serverBody(page)).text).toBe("body a FIRST");
  await expect(page.locator(".mesh-text-editor-conflict")).toHaveCount(0);
  await page.unroute("**/api/nodes/a");
  await page.getByRole("button", { name: "Save & close", exact: true }).click();
  await expect(page.locator(".mesh-text-editor")).toHaveCount(0);
  expect((await serverBody(page)).text).toBe("body a FIRST SECOND");
});

test("an older GET arriving after Apply cannot roll back the canvas or editor", async ({ page }) => {
  const lines = await openEditor(page);
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  let arrived!: () => void;
  const pending = new Promise<void>((resolve) => { arrived = resolve; });
  let delivered!: () => void;
  const stale = new Promise<void>((resolve) => { delivered = resolve; });
  let first = true;
  await page.route("**/api/canvas", async (route) => {
    if (!first) { await route.continue(); return; }
    first = false;
    const response = await route.fetch();
    arrived();
    await held;
    await route.fulfill({ response });
    delivered();
  });
  // An unrelated operation starts a reload holding the old body of a.
  const changed = await page.request.patch("/api/nodes/root", { data: { title: `Other ${Date.now()}` } });
  expect(changed.ok()).toBe(true);
  await pending;
  await typeAtEnd(page, lines, " NEW");
  await page.getByRole("button", { name: "Apply", exact: true }).click();
  await expect(page.getByRole("button", { name: "Apply", exact: true })).toBeDisabled();
  release();
  await stale;
  await nextFrames(page);
  await expect(lines).toContainText("body a NEW");
  await expect(page.locator('.react-flow__node[data-id="a"] .mesh-node-body')).toContainText("body a NEW");
  await expect(page.locator(".mesh-text-editor-conflict")).toHaveCount(0);
  expect((await serverBody(page)).text).toBe("body a NEW");
});

test("failed Save & close keeps the entire draft open", async ({ page }) => {
  const lines = await openEditor(page);
  await typeAtEnd(page, lines, " RETRY");
  await page.locator(".mesh-text-editor-title-input").fill("Retry title");
  await page.route("**/api/nodes/a", (route) => route.fulfill({ status: 500, body: "simulated failure" }));
  await page.getByRole("button", { name: "Save & close", exact: true }).click();
  await expect(page.locator(".mesh-text-editor-error")).toBeVisible();
  await expect(lines).toContainText("body a RETRY");
  expect((await serverBody(page)).text).toBe("body a");
  await page.unroute("**/api/nodes/a");
  await page.getByRole("button", { name: "Save & close", exact: true }).click();
  await expect(page.locator(".mesh-text-editor")).toHaveCount(0);
  expect((await serverBody(page)).text).toBe("body a RETRY");
});

test("adjacent ordinary fences have a visible gap in the editor preview", async ({ page }) => {
  await replaceBodyElsewhere(page, '```\necho "# Hello!"\n```\n\n```\necho "# Hello!"\n```');
  await openEditor(page);
  const blocks = page.locator(".mesh-text-editor-preview .mesh-node-body > .mesh-code-block-source");
  await expect(blocks).toHaveCount(2);
  const first = await blocks.nth(0).boundingBox();
  const second = await blocks.nth(1).boundingBox();
  expect(second!.y - (first!.y + first!.height)).toBeGreaterThan(4);
});

test("slug suggestion appears even for a manually assigned ID", async ({ page }) => {
  await openEditor(page);
  await page.locator(".mesh-text-editor-header button").click();
  const settings = page.locator(".node-settings-modal");
  await settings.locator('.vars-modal-field', { hasText: "Title" }).locator("input").fill("Test Node");
  await settings.locator('.vars-modal-field', { hasText: "ID" }).locator("input").fill("random123");
  await expect(settings.locator(".node-settings-id-hint")).toContainText('test-node');
  await settings.locator(".node-settings-id-hint button").click();
  await expect(settings.locator('.vars-modal-field', { hasText: "ID" }).locator("input")).toHaveValue("test-node");
  await expect(settings.locator(".node-settings-id-hint")).toHaveCount(0);
});


test("backdrop close offers save, discard, or continued editing", async ({ page }) => {
  const lines = await openEditor(page);
  await typeAtEnd(page, lines, " DRAFT");
  await page.locator(".mesh-text-editor-backdrop").click({ position: { x: 5, y: 5 } });
  const prompt = page.getByRole("alertdialog", { name: "Unsaved changes" });
  await expect(prompt).toBeVisible();
  await prompt.getByRole("button", { name: "Keep editing" }).click();
  await expect(prompt).toHaveCount(0);
  await expect(lines).toContainText("body a DRAFT");
  await page.locator(".mesh-text-editor-backdrop").click({ position: { x: 5, y: 5 } });
  await prompt.getByRole("button", { name: "Save & close", exact: true }).click();
  await expect(page.locator(".mesh-text-editor")).toHaveCount(0);
  expect((await serverBody(page)).text).toBe("body a DRAFT");
});

test("a title changed elsewhere conflicts with the local title/body draft", async ({ page }) => {
  const lines = await openEditor(page);
  await typeAtEnd(page, lines, " MINE");
  await page.locator(".mesh-text-editor-title-input").fill("My title");
  const changed = await page.request.patch("/api/nodes/a", { data: { title: "Their title" } });
  expect(changed.ok()).toBe(true);
  await expect(page.locator(".mesh-text-editor-note")).toContainText("changed elsewhere");
  // Both sides renamed the node differently: no merge can settle that.
  await page.getByRole("button", { name: "Apply", exact: true }).click();
  await expect(page.locator(".mesh-text-editor-conflict")).toBeVisible();
  expect((await serverBody(page)).text).toBe("body a");
  await page.getByRole("button", { name: "keep mine", exact: true }).click();
  await expect(page.locator(".mesh-text-editor-conflict")).toHaveCount(0);
  await expect.poll(async () => (await serverBody(page)).text).toBe("body a MINE");
  const canvas = await (await page.request.get("/api/canvas")).json();
  expect(canvas.nodes.find((n: { id: string }) => n.id === "a").title).toBe("My title");
});
