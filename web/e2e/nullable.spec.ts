import { test, expect, type Locator, type Page } from "@playwright/test";
import { clickFitViewAndWait } from "./helpers";

// Drives web/e2e/fixtures/nullable.canvas.md — `nullable` fields in a `form`
// (SPEC.md, "Nullable variables"): the "no value" checkbox of each type, and
// what the block gets with it ticked and unticked.

// One server, shared by both browsers' projects: Firefox is skipped.
test.skip(({ browserName }) => browserName === "firefox", "single shared server — Chrome only");

function block(page: Page, nodeId: string, blockName: string): Locator {
  return page.locator(`#mesh-block-${nodeId}\\:\\:${blockName}`);
}

test("the no-value checkbox takes a value away and brings it back", async ({ page }) => {
  await page.goto("/");
  await page.waitForSelector(".mesh-node");
  await clickFitViewAndWait(page);

  const form = block(page, "fields", "ask");
  const output = block(page, "fields", "show").locator(".mesh-code-output");
  const apply = form.getByRole("button", { name: "Apply" });
  const noValue = (name: string) => form.getByRole("checkbox", { name: `${name}: no value` });

  // `default=null` starts ticked, with no control; a real default does not.
  for (const name of ["Day", "Flag", "Env", "Tags"]) await expect(noValue(name)).toBeChecked();
  await expect(noValue("Count")).not.toBeChecked();
  await expect(form.locator('input[type="date"]')).toHaveCount(0);

  await noValue("Count").check();
  await apply.click();
  await expect(output).toContainText("day=unset count=unset flag=unset env=unset tags=unset");

  // Unticked, each control appears; the int gets its earlier value back.
  for (const name of ["Day", "Count", "Flag", "Env", "Tags"]) await noValue(name).uncheck();
  await expect(form.locator('input[type="number"]')).toHaveValue("3");
  await form.locator('input[type="date"]').fill("2027-03-04");
  await form.getByRole("textbox", { name: "Tags" }).fill("a\nb");
  await apply.click();
  await expect(output).toContainText('day=2027-03-04 count=3 flag=false env=dev tags=["a","b"]');

  // And back to no value after having had one.
  await noValue("Day").check();
  await apply.click();
  await expect(output).toContainText("day=unset count=3");
});
