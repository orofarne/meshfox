import { expect, test, type Locator, type Page } from "@playwright/test";

async function insideViewport(page: Page, locator: Locator) {
  await expect(locator).toBeVisible();
  const rect = await locator.boundingBox();
  const viewport = page.viewportSize()!;
  expect(rect!.x).toBeGreaterThanOrEqual(-1);
  expect(rect!.y).toBeGreaterThanOrEqual(-1);
  expect(rect!.x + rect!.width).toBeLessThanOrEqual(viewport.width + 1);
  expect(rect!.y + rect!.height).toBeLessThanOrEqual(viewport.height + 1);
}

async function expectNoHorizontalOverflow(page: Page) {
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(page.viewportSize()!.width);
}

for (const viewport of [{ width: 320, height: 568 }, { width: 390, height: 844 }, { width: 844, height: 390 }]) {
  test(`mobile reading, editing and console fit ${viewport.width}×${viewport.height}`, async ({ page, request }) => {
    const errors: string[] = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.setViewportSize(viewport);
    const before = await (await request.get("/api/canvas")).json();
    await page.goto("/");
    const more = page.getByRole("button", { name: "More actions", exact: true });
    const edit = page.getByRole("button", { name: "Edit", exact: true });
    const document = page.getByRole("button", { name: "Document", exact: true });
    await insideViewport(page, document);
    if (viewport.width <= 700) {
      await expect(edit).toBeHidden();
      await insideViewport(page, more);
      await more.tap();
      await insideViewport(page, edit);
      await page.keyboard.press("Escape");
      await expect(more).toBeFocused();
      await expect(edit).toBeHidden();
    }

    await document.tap();
    await expect(page.locator(".mesh-canvas-document")).toBeVisible();
    await expect(page.getByRole("heading", { name: "Document mode fixture", exact: true })).toBeVisible();
    await expectNoHorizontalOverflow(page);
    await page.getByRole("button", { name: "Canvas", exact: true }).tap();
    await expect(page.locator(".react-flow")).toBeVisible();

    if (viewport.width <= 700) await more.tap();
    await edit.tap();
    const done = page.getByRole("button", { name: "done", exact: true });
    await insideViewport(page, done);
    if (viewport.width <= 700) await more.tap();
    await page.getByRole("button", { name: "Source", exact: true }).tap();
    await expect(page.locator(".monaco-editor")).toBeVisible();
    await insideViewport(page, page.getByRole("button", { name: "Cancel", exact: true }));
    await expectNoHorizontalOverflow(page);
    await page.getByRole("button", { name: "Cancel", exact: true }).tap();
    await done.tap();

    const activity = page.getByLabel("Current activity", { exact: true });
    const consoleButton = activity.getByRole("button", { name: "Console", exact: true });
    await insideViewport(page, consoleButton);
    await consoleButton.tap();
    const console = page.locator(".console-panel");
    await expect(console).toHaveAttribute("aria-hidden", "false");
    await expect.poll(async () => {
      const panel = await console.boundingBox();
      const bar = await activity.boundingBox();
      return panel!.y + panel!.height <= bar!.y + 1;
    }).toBe(true);
    await insideViewport(page, console);
    await insideViewport(page, console.getByTitle("Collapse the console", { exact: true }));
    await console.getByTitle("Collapse the console", { exact: true }).tap();
    await expect(console).toHaveAttribute("aria-hidden", "true");
    await expectNoHorizontalOverflow(page);
    const after = await (await request.get("/api/canvas")).json();
    expect(after.nodes).toEqual(before.nodes); // Reading and cancelling Source must not write.
    expect(errors).toEqual([]);
  });
}

test("resizing between smartphone and desktop preserves access to toolbar actions", async ({ page }) => {
  await page.goto("/");
  const more = page.getByRole("button", { name: "More actions", exact: true });
  const edit = page.getByRole("button", { name: "Edit", exact: true });
  await expect(edit).toBeHidden();
  await more.tap();
  await edit.tap();
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect(more).toBeHidden();
  await expect(page.getByRole("button", { name: "Source", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "done", exact: true }).tap();
  await expect(edit).toBeVisible();
  await page.setViewportSize({ width: 320, height: 568 });
  await expect(edit).toBeHidden();
  await insideViewport(page, page.getByRole("button", { name: "Document", exact: true }));
  await insideViewport(page, more);
  await expectNoHorizontalOverflow(page);
});
