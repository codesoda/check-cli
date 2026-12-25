const { test, expect, card } = require("./fixtures");

test("agent and human complete a session, then replay it", async ({ ws, page }) => {
  const p = ws.run("init", "Check session");
  const watcher = ws.watch(p, "--actor", "user");
  const all = ws.watch(p);
  await page.goto(`${ws.url}/${p}`);

  // The agent creates work; the browser shows it without a reload.
  const question = ws.add(p, "Keep the v1 API?", "--type", "question", "--assign", "user");
  const approval = ws.add(p, "Run the migration?", "--type", "approval", "--assign", "user", "--options", "Yes,No,Later");
  const task = ws.add(p, "Write the migration", "--type", "task", "--assign", "agent");
  const custom = ws.add(p, "Odd latency", "--type", "rabbit-hole", "--parent", task);
  const follow = ws.add(p, "Flaky retry logic", "--type", "followup", "--depends-on", task);
  for (const id of [question, approval, task, custom, follow]) await expect(card(page, id)).toBeVisible();

  // The human answers; the watcher reports exactly what was persisted.
  await card(page, question).getByRole("textbox").fill("Keep it for one release");
  await card(page, question).getByRole("button", { name: "Respond" }).click();
  const answered = await watcher.event("item.responded", question);
  expect(answered).toMatchObject({ actor: "user", prefix: p, data: { response: "Keep it for one release" } });
  expect(answered).toEqual(ws.store().history.find((e) => e.seq === answered.seq));
  expect(ws.show(question).response).toBe("Keep it for one release");
  ws.run("done", question, "Keep v1 for one release");
  await expect(card(page, question)).toHaveCount(0);

  await card(page, approval).getByRole("button", { name: "No" }).click();
  expect((await watcher.event("item.responded", approval)).data.response).toBe("No");
  await card(page, approval).locator("summary").click();
  await card(page, approval).getByRole("textbox").fill("Not before backups");
  await card(page, approval).getByRole("button", { name: "Comment" }).click();
  await watcher.event("item.commented", approval);

  // The agent changes assignment, type and relationships.
  ws.run("assign", task, "sam");
  ws.run("type", custom, "concern");
  ws.run("parent", custom, "--clear");
  ws.run("depend", follow, custom);
  await expect(card(page, task)).toContainText("@sam");
  await expect(card(page, custom)).toContainText("concern");
  await card(page, follow).locator("summary").click();
  await expect(card(page, follow)).toContainText("Odd latency");

  // Follow-up triage: transfer to an issue, then record the link.
  await card(page, follow).getByRole("button", { name: "Create issue" }).click();
  expect((await watcher.event("item.responded", follow)).data.response).toBe("create issue");
  ws.run("done", follow, "Simulated transfer: https://github.com/example/repo/issues/1");
  ws.run("archive", p);
  await expect(page.getByText("archived (read-only)")).toBeVisible();
  await page.getByText("History", { exact: true }).click();
  await expect(page.locator("#events")).toContainText("issues/1");
  await expect(page.locator("#events")).toContainText("list.archived");

  await all.event("list.archived");
  const seqs = all.events().map((e) => e.seq);
  expect(seqs).toEqual([...Array(ws.seq()).keys()].map((n) => n + 1).filter((n) => n >= seqs[0]));
  expect(watcher.events().every((e) => e.actor === "user")).toBe(true);
  expect(watcher.events()).toHaveLength(4);

  // Restarted server and watcher see the same history.
  await ws.server.stop();
  await watcher.stop();
  await ws.serve(ws.port);
  const replay = ws.spawn("watch", p, "--actor", "user", "--since", "0");
  await expect.poll(() => replay.out.length).toBe(4);
  await page.reload();
  await expect(page.getByRole("heading", { name: "Check session" })).toBeVisible();
});

test("concurrent tabs, writers, watchers and rapid responses", async ({ ws, page, context }) => {
  const p = ws.run("init", "Busy");
  const ids = [...Array(8)].map((_, n) => ws.add(p, `Question ${n}`, "--type", "question"));
  const watchers = [ws.watch(p), ws.watch(p)];
  const second = await context.newPage();
  await page.goto(`${ws.url}/${p}`);
  await second.goto(`${ws.url}/${p}`);

  const { spawn } = require("node:child_process");
  const { BIN } = require("./fixtures");
  const writers = [...Array(20)].map((_, n) => new Promise((resolve) =>
    spawn(BIN, ["add", p, `parallel ${n}`], { cwd: ws.dir }).on("exit", resolve)));
  // One person per tab types at a time; the two tabs run at once.
  const answer = async (tab, parity) => {
    for (let n = parity; n < ids.length; n += 2) {
      await card(tab, ids[n]).getByRole("textbox").fill(`answer ${n}`);
      await card(tab, ids[n]).getByRole("button", { name: "Respond" }).click();
    }
  };
  const [results] = await Promise.all([Promise.all(writers), answer(page, 0), answer(second, 1)]);
  expect(results).toEqual(Array(20).fill(0));

  await expect.poll(() => ids.map((id) => ws.show(id).response)).toEqual(ids.map((_, n) => `answer ${n}`));
  const total = 1 + 8 + 20 + 8;
  expect(ws.seq()).toBe(total);
  for (const tab of [page, second]) await expect(tab.locator(".card")).toHaveCount(28);
  for (const w of watchers) {
    await expect.poll(() => w.out.length).toBe(total - 9);
    expect(w.events().map((e) => e.seq)).toEqual([...Array(total - 9).keys()].map((n) => n + 10));
  }

  // A double click acts once.
  const fresh = ws.add(p, "Click twice", "--type", "approval");
  await card(page, fresh).getByRole("button", { name: "Approve" }).dblclick();
  await expect(card(page, fresh)).toContainText("Response: approved");
  expect(ws.store().history.filter((e) => e.id === fresh && e.action === "item.responded")).toHaveLength(1);
});

test("independent workspaces never mix", async ({ ws, makeWorkspace, page, context }) => {
  const other = await makeWorkspace();
  await other.serve();
  const p = ws.run("init", "Same title");
  expect(other.run("init", "Same title")).toBe(p);
  const a = ws.add(p, "Only in A", "--type", "question");
  const b = other.add(p, "Only in B", "--type", "question");
  const second = await context.newPage();
  await page.goto(`${ws.url}/${p}`);
  await second.goto(`${other.url}/${p}`);
  await card(page, a).getByRole("textbox").fill("for A");
  await card(second, b).getByRole("textbox").fill("for B");
  await card(page, a).getByRole("button", { name: "Respond" }).click();
  await card(second, b).getByRole("button", { name: "Respond" }).click();
  await expect.poll(() => [ws.show(a).response, other.show(b).response]).toEqual(["for A", "for B"]);
  await expect(page.getByText("Only in B")).toHaveCount(0);
});
