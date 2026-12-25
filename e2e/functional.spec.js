const { test, expect, card } = require("./fixtures");

test("overview, navigation, direct URLs, empty and missing lists", async ({ ws, page }) => {
  await page.goto(ws.url);
  await expect(page.getByText("No checklists in this workspace yet")).toBeVisible();
  const p = ws.run("init", "Release plan");
  await page.getByRole("link", { name: /Release plan/ }).click();
  await expect(page).toHaveURL(`${ws.url}/${p}`);
  await expect(page.getByRole("heading", { name: "Release plan" })).toBeVisible();
  await expect(page.getByText("No items yet.")).toBeVisible();
  await page.goto(`${ws.url}/nope`);
  await expect(page.getByRole("heading", { name: "Unknown checklist" })).toBeVisible();
  await page.getByRole("link", { name: "See all lists" }).click();
  await expect(page.getByRole("link", { name: /Release plan/ })).toBeVisible();
  for (const bad of ["/constructor", "/__proto__", "/%ZZ"]) {
    await page.goto(ws.url + bad).catch(() => {});
    if (bad !== "/%ZZ") await expect(page.getByRole("heading", { name: "Unknown checklist" })).toBeVisible();
  }
});

test("add, answer free text, choose, approve, reject, offer another answer", async ({ ws, page }) => {
  const p = ws.run("init", "Decisions");
  const choice = ws.add(p, "Which database?", "--type", "question", "--assign", "user", "--options", "SQLite,Postgres");
  const approval = ws.add(p, "Ship on Friday?", "--type", "approval");
  const reject = ws.add(p, "Delete the old API?", "--type", "approval");
  const watcher = ws.watch(p, "--actor", "user");
  await page.goto(`${ws.url}/${p}`);

  await card(page, choice).getByRole("button", { name: "SQLite" }).click();
  expect((await watcher.event("item.responded", choice)).data.response).toBe("SQLite");
  await expect(card(page, choice)).toContainText("Response: SQLite");
  expect(ws.show(choice).status).toBe("open");
  // An alternative free-text answer replaces the choice.
  await card(page, choice).locator("summary").click();
  await card(page, choice).getByRole("textbox").fill("DuckDB, actually");
  await card(page, choice).getByRole("button", { name: "Respond" }).click();
  await expect(card(page, choice)).toContainText("Response: DuckDB, actually");
  await expect(card(page, choice).getByRole("textbox")).toHaveValue("");

  await card(page, approval).getByRole("button", { name: "Approve" }).click();
  await card(page, reject).getByRole("button", { name: "Reject" }).click();
  await expect.poll(() => [ws.show(approval).response, ws.show(reject).response]).toEqual(["approved", "rejected"]);

  await page.getByText("Add item", { exact: true }).click();
  await page.getByRole("textbox", { name: "Title" }).fill("Added in browser");
  await page.getByRole("combobox", { name: "Type", exact: true }).fill("pineapple");
  await page.getByRole("textbox", { name: "Detail" }).fill("first\nsecond");
  await page.getByRole("button", { name: "Add", exact: true }).click();
  const added = await watcher.event("item.added");
  expect(added.actor).toBe("user");
  expect(added.data).toMatchObject({ title: "Added in browser", type: "pineapple", detail: "first\nsecond" });
  await expect(page.getByRole("heading", { name: "pineapple" })).toBeVisible();
});

test("comment, complete, show resolved, reopen, history", async ({ ws, page }) => {
  const p = ws.run("init", "Work");
  const id = ws.add(p, "Write docs", "--type", "task", "--assign", "user");
  await page.goto(`${ws.url}/${p}`);
  const item = card(page, id);
  await item.getByRole("button", { name: "Comment" }).click(); // empty: focuses the box
  await expect(item.getByRole("textbox")).toBeFocused();
  await item.getByRole("textbox").fill("Started");
  await item.getByRole("button", { name: "Comment" }).click();
  await expect(item).toContainText("user: Started");
  await item.getByRole("textbox").fill("Published in README");
  await item.getByRole("button", { name: "Complete" }).click();
  await expect(item).toHaveCount(0);
  await expect(page.getByText("Everything is resolved.")).toBeVisible();
  expect(ws.show(id)).toMatchObject({ status: "done", resolution: "Published in README" });
  await page.getByLabel("Show resolved").check();
  await item.locator("summary").click();
  await expect(item).toContainText("Resolution: Published in README");
  await item.getByRole("button", { name: "Reopen" }).click();
  await expect.poll(() => ws.show(id).status).toBe("open");
  await page.getByText("History", { exact: true }).click();
  await expect(page.locator("#events li")).toHaveCount(5);
  await expect(page.locator("#events li").first()).toContainText("item.reopened");
});

test("filters, hierarchy, dependencies, ready and blocked", async ({ ws, page }) => {
  const p = ws.run("init", "Graph");
  const parent = ws.add(p, "Parent task", "--type", "task", "--assign", "agent");
  const child = ws.add(p, "Child task", "--type", "banana", "--parent", parent);
  const waits = ws.add(p, "Waits for child", "--type", "task", "--depends-on", child);
  await page.goto(`${ws.url}/${p}`);
  await expect(card(page, waits)).toContainText("blocked");
  await page.getByLabel("Filter by type").selectOption("banana");
  await expect(page.locator(".card")).toHaveCount(1);
  await page.getByLabel("Filter by type").selectOption("");
  await page.getByLabel("Filter by assignee").selectOption("agent");
  await expect(page.locator(".card")).toHaveCount(1);
  await page.getByLabel("Filter by assignee").selectOption("");
  await page.getByLabel("Tree").check();
  await expect(card(page, child)).toHaveCSS("margin-left", "16px");
  await card(page, waits).locator("summary").click();
  await expect(card(page, waits)).toContainText("Depends on");
  await card(page, waits).getByRole("link", { name: "Child task (open)" }).click();
  await expect(card(page, child)).toContainText("Parent");
  ws.run("done", child);
  await expect(card(page, waits).locator(".blocked")).toHaveCount(0);
  await expect(card(page, waits)).toContainText("Child task (done)");
});

test("state persists across refresh and server restart; drafts survive reload", async ({ ws, page }) => {
  const p = ws.run("init", "Restart");
  const id = ws.add(p, "Still here?", "--type", "question");
  await page.goto(`${ws.url}/${p}`);
  await card(page, id).getByRole("textbox").fill("half typed");
  await page.reload();
  await expect(card(page, id).getByRole("textbox")).toHaveValue("half typed");

  await ws.server.stop();
  await expect(page.locator("#connection")).toContainText("Disconnected");
  await expect(page.getByRole("alert")).toContainText("unsent text is kept");
  await card(page, id).getByRole("button", { name: "Respond" }).click();
  await expect(card(page, id).getByRole("textbox")).toHaveValue("half typed");
  ws.run("comment", id, "written while the server was down");
  await ws.serve(ws.port);
  await expect(page.locator("#connection")).toContainText("Live");
  await expect(card(page, id)).toContainText("written while the server was down");
  await expect(card(page, id).getByRole("textbox")).toHaveValue("half typed");
});

test("damaged and archived workspaces are clear", async ({ ws, page }) => {
  const fs = require("node:fs");
  const p = ws.run("init", "Old");
  const id = ws.add(p, "Left over");
  await page.goto(`${ws.url}/${p}`);
  ws.run("archive", p);
  await expect(page.getByText("archived (read-only)")).toBeVisible();
  await expect(page.getByText("Add item", { exact: true })).toBeHidden();
  await card(page, id).locator("summary").click();
  await expect(card(page, id).getByRole("button")).toHaveCount(0);
  const file = `${ws.dir}/.check.json`;
  const good = fs.readFileSync(file);
  fs.writeFileSync(file, "junk");
  await expect(page.getByRole("alert")).toContainText("invalid check file");
  fs.writeFileSync(file, good);
  await expect(page.getByRole("alert")).toBeHidden();
});
