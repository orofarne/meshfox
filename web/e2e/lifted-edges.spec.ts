import { test, expect, type Page } from "@playwright/test";
import { clickFitViewAndWait } from "./helpers";

// Drives web/e2e/fixtures/lifted-edges.canvas.md: a group-root board with
// Backend (API, Database > Schema) and Frontend (UI, Widgets > Form), and
// two arrows across them (API -> UI "HTTP", Schema -> Form "validates
// against"). Groups start folded (the fixture declares no `unfold`), so
// App.tsx's `visibleEdges` has to lift both arrows to the folded groups.

function node(page: Page, id: string) {
  return page.locator(`.react-flow__node[data-id="${id}"]`);
}
function edge(page: Page, id: string) {
  return page.locator(`.react-flow__edge[data-id="${id}"]`);
}
function badge(page: Page, id: string) {
  return page.locator(`.mesh-edge-label-badge[data-edge-id="${id}"]`);
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  // The root board's own frame is a hidden `.mesh-node`, so wait for a member.
  await page.waitForSelector('.react-flow__node[data-id="backend"]');
  await clickFitViewAndWait(page);
});

test("folded groups keep their arrows, merged into one marked with a count", async ({ page }) => {
  await expect(node(page, "backend")).toBeVisible();
  await expect(node(page, "frontend")).toBeVisible();
  await expect(node(page, "api")).toHaveCount(0);
  await expect(edge(page, "lift:backend->frontend")).toHaveCount(1);
  await expect(badge(page, "lift:backend->frontend")).toHaveText("×2");
  // The tooltip lists the real edges behind the merged one.
  const title = (await badge(page, "lift:backend->frontend").getAttribute("title")) ?? "";
  expect(title).toContain("API → UI");
  expect(title).toContain("Schema → Form");
  // The real edges are not drawn while their ends are hidden.
  await expect(edge(page, "api->ui:extra")).toHaveCount(0);
});

test("clicking a lifted arrow opens the groups it leads into", async ({ page }) => {
  await edge(page, "lift:backend->frontend").dispatchEvent("click");
  await expect(node(page, "api")).toBeVisible();
  await expect(node(page, "ui")).toBeVisible();
  await expect(edge(page, "lift:backend->frontend")).toHaveCount(0);
  await expect(edge(page, "api->ui:extra")).toHaveCount(1);
  await expect(badge(page, "api->ui:extra")).toHaveText("HTTP");
});

test("a lone lifted arrow keeps its own label", async ({ page }) => {
  await edge(page, "lift:backend->frontend").dispatchEvent("click");
  // Database and Widgets are still folded: Schema -> Form lifts to them.
  await expect(node(page, "schema")).toHaveCount(0);
  await expect(edge(page, "lift:db->widgets")).toHaveCount(1);
  await expect(badge(page, "lift:db->widgets")).toHaveText("validates against");
});

test("unfolding the ends of a lifted arrow draws the real one", async ({ page }) => {
  await edge(page, "lift:backend->frontend").dispatchEvent("click");
  await edge(page, "lift:db->widgets").dispatchEvent("click");
  await expect(node(page, "schema")).toBeVisible();
  await expect(node(page, "form")).toBeVisible();
  await expect(edge(page, "lift:db->widgets")).toHaveCount(0);
  await expect(edge(page, "schema->form:extra")).toHaveCount(1);
});
