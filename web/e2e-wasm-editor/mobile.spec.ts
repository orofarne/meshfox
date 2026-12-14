import { expect, test } from "@playwright/test";
import path from "node:path";

test.use({ hasTouch: true });

for (const key of ["Enter", "Space"]) {
  test(`mobile menu actions work with ${key}`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("/");
    await page.locator("input[type=file]:not([webkitdirectory])").setInputFiles(path.resolve("../examples/hello.canvas.md"));
    const more = page.getByRole("button", { name: "More actions", exact: true });
    await more.focus();
    await more.press(key);
    await expect(more).toHaveAttribute("aria-expanded", "true");
    const edit = page.getByRole("button", { name: "Edit", exact: true });
    await edit.focus();
    await edit.press(key);
    await expect(page.getByRole("button", { name: "done", exact: true })).toBeVisible();
    await expect(more).toHaveAttribute("aria-expanded", "false");
    await more.focus();
    await more.press(key);
    const source = page.getByRole("button", { name: "Source", exact: true });
    await source.focus();
    await source.press(key);
    await expect(page.locator(".monaco-editor")).toBeVisible();
    await expect(more).toHaveAttribute("aria-expanded", "false");
  });
}

for (const viewport of [{ width: 320, height: 568 }, { width: 390, height: 844 }, { width: 844, height: 390 }]) {
  test(`mobile actions and file bar fit ${viewport.width}×${viewport.height}`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await page.route("**/api/**", route => route.abort());
    await page.goto("/");
    await page.locator("input[type=file]:not([webkitdirectory])").setInputFiles(path.resolve("../examples/hello.canvas.md"));
    const more = page.getByRole("button", { name: "More actions", exact: true });
    if (viewport.width <= 700) {
      await expect(page.getByRole("button", { name: "Document", exact: true })).toBeVisible();
      await expect(page.getByRole("button", { name: "Edit", exact: true })).toBeHidden();
      await more.click();
      await expect(page.getByRole("button", { name: "Edit", exact: true })).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(more).toBeFocused();
      await more.click();
    }
    await page.getByRole("button", { name: "Edit", exact: true }).click();
    await expect(page.getByRole("button", { name: "done", exact: true })).toBeVisible();
    if (viewport.width <= 700) await more.click();
    await page.getByRole("button", { name: "Source", exact: true }).click();
    await expect(page.locator(".monaco-editor")).toBeVisible();
    await expect(page.getByRole("button", { name: "Cancel", exact: true })).toBeVisible();
    // Wait for ResizeObserver reservations, rather than accepting a transient overlap.
    await expect.poll(() => page.evaluate(() => {
      const pill = document.getElementById("wasm-pill")!.getBoundingClientRect();
      const area = document.querySelector(".canvas-area")!.getBoundingClientRect();
      return area.bottom <= pill.top + 1;
    })).toBe(true);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(viewport.width);
    await page.locator("#wasm-pill summary").click();
    const openAnother = page.getByRole("button", { name: "open another", exact: true });
    await expect(openAnother).toBeVisible();
    const bounds = await openAnother.boundingBox();
    expect(bounds!.y).toBeGreaterThanOrEqual(0);
    await openAnother.click();
    await expect(page.locator("#launcher")).toBeVisible();
  });
}

test("desktop toolbar retains its actions without a mobile menu", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await page.locator("input[type=file]:not([webkitdirectory])").setInputFiles(path.resolve("../examples/hello.canvas.md"));
  await expect(page.getByRole("button", { name: "Edit", exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Document", exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "More actions", exact: true })).toBeHidden();
});
