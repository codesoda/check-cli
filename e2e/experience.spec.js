const { test, expect, card } = require("./fixtures");

const viewports = [[1440, 900], [768, 900], [480, 900], [390, 844]];

function fill(ws) {
  const p = ws.run("init", "A long checklist title that has to wrap on narrow companion windows");
  const first = ws.add(p, "Should we adopt the new scheduler?", "--type", "question", "--assign", "user");
  ws.add(p, `unbroken-${"x".repeat(300)}`, "--type", "t".repeat(60), "--assign", "a".repeat(60), "--detail", "y".repeat(600));
  let parent = first;
  for (let n = 0; n < 8; n++) parent = ws.add(p, `Nested level ${n}`, "--parent", parent);
  for (let n = 0; n < 100; n++) ws.add(p, `Backlog item ${n}`, "--type", n % 2 ? "task" : "followup");
  for (let n = 0; n < 12; n++) ws.run("init", `Another list ${n}`);
  return { p, first };
}

for (const [width, height] of viewports) {
  test(`usable at ${width}x${height} with 100+ items`, async ({ ws, page }) => {
    const { p, first } = fill(ws);
    await page.setViewportSize({ width, height });
    await page.goto(`${ws.url}/${p}`);
    await expect(page.locator(".card")).toHaveCount(110);
    await expect(card(page, first).getByRole("button", { name: "Respond" })).toBeInViewport();
    const overflow = () => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    expect(await overflow()).toBeLessThanOrEqual(0);
    await page.getByLabel("Tree").check();
    expect(await overflow()).toBeLessThanOrEqual(0);
    await page.goto(ws.url);
    await expect(page.locator(".listing")).toHaveCount(13);
    expect(await overflow()).toBeLessThanOrEqual(0);
  });
}

test("live updates keep focus, caret, draft, scroll, filters and expanded cards", async ({ ws, page }) => {
  const p = ws.run("init", "Stable");
  const ids = [...Array(30)].map((_, n) => ws.add(p, `Item ${n}`, "--type", "task"));
  await page.goto(`${ws.url}/${p}`);
  await page.getByLabel("Filter by type").selectOption("task");
  const item = card(page, ids[20]);
  await item.locator("summary").click();
  const box = item.getByRole("textbox");
  await box.fill("unfinished thought");
  await box.evaluate((el) => el.setSelectionRange(3, 7));
  const top = async () => Math.round((await item.boundingBox()).y);
  const before = await top();

  // Changes above, below and on the card itself.
  ws.run("comment", ids[0], "above");
  ws.run("edit", ids[1], "A much longer title ".repeat(12));
  ws.add(p, "A new question", "--type", "task", "--assign", "user"); // appears in "Waiting for you", above
  ws.run("add", p, "Other type", "--type", "idea");
  ws.run("comment", ids[20], "on this card");
  await expect(item).toContainText("on this card");
  await expect(page.getByText("A new question")).toBeAttached();

  await expect(box).toHaveValue("unfinished thought");
  await expect(box).toBeFocused();
  expect(await box.evaluate((el) => [el.selectionStart, el.selectionEnd])).toEqual([3, 7]);
  expect(Math.abs((await top()) - before)).toBeLessThanOrEqual(30);
  await expect(page.getByLabel("Filter by type")).toHaveValue("task");

  // Completed elsewhere while typing: the text is not lost.
  ws.run("done", ids[20], "handled by the agent");
  await expect(item).toContainText("unsent text is kept");
  await expect(box).toHaveValue("unfinished thought");
  await item.getByRole("button", { name: "Comment" }).click();
  await expect(item).toHaveCount(0);
  expect(ws.show(ids[20]).comments.at(-1).text).toBe("unfinished thought");
});

test("a rejected action explains itself and keeps the draft", async ({ ws, page }) => {
  const p = ws.run("init", "Stale");
  const id = ws.add(p, "Old news", "--type", "question");
  await page.goto(`${ws.url}/${p}`);
  await card(page, id).getByRole("textbox").fill("too late");
  // Hold back polling so the page is stale when the click lands.
  await page.route("**/api/state", (route) => route.abort());
  ws.run("done", id);
  await card(page, id).getByRole("button", { name: "Respond" }).click();
  await expect(page.getByRole("alert")).toBeVisible();
  await page.unroute("**/api/state");
  await expect(card(page, id).getByRole("textbox")).toHaveValue("too late");
  expect(ws.show(id).response).toBeNull();
});

test("answering works from the keyboard", async ({ ws, page, browserName }) => {
  test.skip(browserName === "webkit", "WebKit does not tab to every control by default");
  const p = ws.run("init", "Keys");
  const id = ws.add(p, "Keyboard?", "--type", "question");
  await page.goto(`${ws.url}/${p}`);
  const box = card(page, id).getByRole("textbox");
  await expect(box).toBeVisible();
  for (let n = 0; n < 15 && !(await box.evaluate((el) => el === document.activeElement)); n++) await page.keyboard.press("Tab");
  await page.keyboard.type("yes");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect.poll(() => ws.show(id).response).toBe("yes");
});

test("controls are labelled and text meets contrast in both themes", async ({ ws, page }) => {
  const p = ws.run("init", "Contrast");
  ws.add(p, "Base");
  ws.add(p, "Approve me?", "--type", "approval", "--depends-on", `${p}-0001`);
  await page.goto(`${ws.url}/${p}`);
  await expect(page.locator(".blocked")).toBeVisible();
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    const ratios = await page.evaluate(() => {
      const canvas = document.createElement("canvas").getContext("2d");
      const rgb = (c) => { canvas.clearRect(0, 0, 1, 1); canvas.fillStyle = c; canvas.fillRect(0, 0, 1, 1); return [...canvas.getImageData(0, 0, 1, 1).data]; };
      const lum = ([r, g, b]) => [r, g, b].map((v) => (v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
        .reduce((s, v, i) => s + v * [0.2126, 0.7152, 0.0722][i], 0);
      const dark = matchMedia("(prefers-color-scheme: dark)").matches;
      return [".title", ".meta", ".blocked", "button.primary", ".options button", "h2", "#connection"].map((sel) => {
        const node = document.querySelector(sel);
        const fg = rgb(getComputedStyle(node).color);
        let bg = null;
        for (let n = node; n && !bg; n = n.parentElement) { const c = rgb(getComputedStyle(n).backgroundColor); if (c[3] > 0) bg = c; }
        bg ||= dark ? [18, 18, 18] : [255, 255, 255];
        const [a, b] = [lum(fg), lum(bg)].sort((x, y) => y - x);
        return [sel, (a + 0.05) / (b + 0.05)];
      });
    });
    for (const [selector, ratio] of ratios) expect(ratio, `${scheme} ${selector}`).toBeGreaterThanOrEqual(4.5);
  }
  for (const control of await page.locator("input:visible, select:visible, textarea:visible, button:visible").all()) {
    await expect(control).toHaveAccessibleName(/\S/);
  }
});
