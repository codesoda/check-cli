// Refresh the README images with `npm run screenshots`.
const { test, expect, card } = require("./fixtures");
const path = require("node:path");

test.skip(!process.env.SCREENSHOTS, "set SCREENSHOTS=1 to capture");

test("capture", async ({ ws, page }) => {
  const shot = async (name, width = 480, height = 800) => {
    await page.setViewportSize({ width, height });
    await page.screenshot({ path: path.join(__dirname, "../docs/screenshots", `${name}.png`), animations: "disabled" });
  };
  const p = ws.run("init", "Authentication redesign");
  const db = ws.add(p, "Which session store should we use?", "--type", "question", "--assign", "user", "--options", "SQLite,Postgres", "--detail", "Postgres is already deployed. SQLite would avoid a network hop.");
  const ship = ws.add(p, "Run the user table migration tonight?", "--type", "approval", "--assign", "user");
  const epic = ws.add(p, "Replace cookie sessions", "--type", "task", "--assign", "agent");
  const sub = ws.add(p, "Write the migration", "--type", "task", "--assign", "agent", "--parent", epic);
  const load = ws.add(p, "Load test the login path", "--type", "task", "--assign", "agent", "--parent", epic, "--depends-on", sub);
  const retry = ws.add(p, "Retry logic in the mailer is flaky", "--type", "followup", "--detail", "Found while testing. Out of scope for this change.");
  ws.add(p, "Old tokens expire within 24 hours", "--type", "assumption", "--parent", sub);

  ws.run("init", "Release 2.0");
  await page.goto(ws.url);
  await expect(page.locator(".listing")).toHaveCount(2);
  await shot("overview", 480, 300);
  await page.goto(`${ws.url}/${p}`);
  await expect(card(page, db)).toBeVisible();
  await shot("questions");
  await shot("desktop", 1440, 900);
  await shot("narrow", 390, 780);

  await card(page, db).getByRole("button", { name: "Postgres" }).click();
  await card(page, ship).getByRole("textbox").fill("Only after a verified backup.");
  await card(page, ship).getByRole("button", { name: "Comment" }).click();
  await card(page, ship).getByRole("button", { name: "Approve" }).click();
  await expect(card(page, ship)).toContainText("Response: approved");
  await card(page, db).locator("summary").click();
  await card(page, ship).locator("summary").click();
  await shot("answered");

  // Collapse the answered cards so the tree is in view.
  await card(page, db).locator("summary").click();
  await card(page, ship).locator("summary").click();
  await page.getByLabel("Tree").check();
  await card(page, load).locator("summary").click();
  await page.evaluate(() => window.scrollTo(0, 0));
  await shot("hierarchy", 480, 900);
  await page.getByLabel("Tree").uncheck();

  await page.getByLabel("Filter by type").selectOption("followup");
  await card(page, retry).locator("summary").click();
  await shot("followups", 480, 480);
  await page.getByLabel("Filter by type").selectOption("");

  ws.run("done", db, "Use Postgres");
  ws.run("done", sub, "Migration 0042, reversible");
  await page.getByLabel("Show resolved").check();
  await expect(page.locator(".card.done")).toHaveCount(2);
  await page.getByLabel("Tree").check();
  for (const id of [db, sub]) {
    if (!(await card(page, id).locator("details").evaluate((d) => d.open))) await card(page, id).locator("summary").click();
    await expect(card(page, id)).toContainText("Resolution:");
  }
  for (const id of [ship, load, retry]) {
    if (await card(page, id).locator("details").evaluate((d) => d.open)) await card(page, id).locator("summary").click();
  }
  await page.evaluate(() => window.scrollTo(0, 0));
  await shot("resolved", 480, 1100);
});
