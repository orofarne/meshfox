import { test, expect } from "@playwright/test";

test("Document button shows the whole canvas as a flat page with edges as links", async ({ page, request }) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  const before = await (await request.get("/api/canvas")).json();
  await page.goto("/");
  await expect(page.locator(".react-flow")).toBeVisible();

  await page.getByRole("button", { name: "Document", exact: true }).click();
  const doc = page.locator(".mesh-canvas-document");
  await expect(doc).toBeVisible();
  await expect(page.locator(".react-flow")).toHaveCount(0);

  // Sections follow tree order, not coordinates (Deploy sits far from Setup).
  await expect(doc.locator(".mesh-doc-section")).toHaveCount(5);
  await expect(doc.getByRole("heading", { level: 1, name: "Document mode fixture" })).toBeVisible();
  await expect(doc.getByRole("heading", { level: 2, name: "Setup" })).toBeVisible();
  await expect(doc.getByRole("heading", { level: 3, name: "Inside a group" })).toBeVisible();
  await expect(doc.locator("#doc-setup")).toContainText("Install the tools first.");
  // A group is just its heading.
  await expect(doc.locator("#doc-groups")).not.toContainText("Child of a group");

  // The edge is listed on both ends, with its label.
  await expect(doc.locator("#doc-setup .mesh-doc-links")).toContainText("Leads to");
  await expect(doc.locator("#doc-setup").getByRole("link", { name: "needs: Deploy" })).toBeVisible();
  await expect(doc.locator("#doc-deploy").getByRole("link", { name: "needs: Setup" })).toBeVisible();
  // Plain structural edges are the heading hierarchy, not links.
  await expect(doc.locator("#doc-root .mesh-doc-links")).toHaveCount(0);

  // Following a link moves focus to the target heading.
  await doc.locator("#doc-setup").getByRole("link", { name: "needs: Deploy" }).click();
  await expect(page.locator("#doc-h-deploy")).toBeFocused();

  // Reading never writes: layout is untouched.
  const after = await (await request.get("/api/canvas")).json();
  expect(after.nodes.map((n: { x?: number; y?: number }) => [n.x, n.y])).toEqual(before.nodes.map((n: { x?: number; y?: number }) => [n.x, n.y]));

  // Edit returns to the graph; the toggle goes back too.
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await expect(page.locator(".react-flow")).toBeVisible();
  await expect(doc).toHaveCount(0);
  await page.getByRole("button", { name: "done", exact: true }).click();
  await expect(doc).toBeVisible();
  await page.getByRole("button", { name: "Canvas", exact: true }).click();
  await expect(page.locator(".react-flow")).toBeVisible();
  expect(errors).toEqual([]);
});

test("the contents stay pinned on the left while the document scrolls", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Document", exact: true }).click();
  const doc = page.locator(".mesh-canvas-document");
  const toc = doc.getByRole("navigation", { name: "Contents" });
  await expect(toc).toBeVisible();

  // Make the page long enough to scroll, whatever the fixture's size.
  await page.evaluate(() => {
    const spacer = document.createElement("div");
    spacer.style.height = "4000px";
    document.querySelector(".mesh-document-content")!.append(spacer);
  });

  const before = (await toc.boundingBox())!;
  const content = (await doc.locator(".mesh-document-content").boundingBox())!;
  expect(before.x + before.width).toBeLessThanOrEqual(content.x + 1); // beside the text, not above it

  await doc.evaluate((el) => { el.scrollTop = el.scrollHeight; });
  const docBox = (await doc.boundingBox())!;
  const after = (await toc.boundingBox())!;
  expect(after.x).toBeCloseTo(before.x, 0);
  // Still inside the visible part of the page after scrolling to the bottom.
  expect(after.y).toBeGreaterThanOrEqual(docBox.y - 1);
  expect(after.y + after.height).toBeLessThanOrEqual(docBox.y + docBox.height + 1);
});

test("the contents mark the section being read", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Document", exact: true }).click();
  const doc = page.locator(".mesh-canvas-document");
  const toc = doc.getByRole("navigation", { name: "Contents" });
  const current = toc.locator('[aria-current="location"]');
  await expect(toc).toBeVisible();

  // Room below the last section, so every heading can reach the top.
  await page.evaluate(() => {
    const spacer = document.createElement("div");
    spacer.style.height = "4000px";
    document.querySelector(".mesh-document-content")!.append(spacer);
  });

  // At the top, the first section is the current one.
  await expect(current).toHaveCount(1);
  await expect(current).toHaveText("Document mode fixture");

  // Jumping to a section makes it current.
  await toc.getByRole("link", { name: "Deploy", exact: true }).click();
  await expect(current).toHaveText("Deploy");
  await toc.getByRole("link", { name: "Setup", exact: true }).click();
  await expect(current).toHaveText("Setup");

  // Scrolled to the very bottom, the last section is current.
  await doc.evaluate((el) => { el.scrollTop = el.scrollHeight; });
  await expect(current).toHaveCount(1);
  const last = await toc.getByRole("link").last().textContent();
  await expect(current).toHaveText(last!);
});

test("the `document` option opens the page first, and the toggle still switches", async ({ page }) => {
  // Served as if the file declared it, so the shared fixture stays untouched.
  await page.route("**/api/canvas", async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), options: ["document"] } });
  });
  await page.goto("/#deploy");
  const doc = page.locator(".mesh-canvas-document");
  await expect(doc).toBeVisible();
  await expect(page.locator(".react-flow")).toHaveCount(0);
  await expect(page.locator("#doc-h-deploy")).toBeInViewport();

  await page.getByRole("button", { name: "Canvas", exact: true }).click();
  await expect(page.locator(".react-flow")).toBeVisible();
  await expect(page.locator('.react-flow__node[data-id="deploy"]')).toBeInViewport();
  await expect(doc).toHaveCount(0);
});
