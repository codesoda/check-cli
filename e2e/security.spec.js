const { test, expect, card } = require("./fixtures");
const http = require("node:http");
const fs = require("node:fs");

const evil = `<img src=x onerror="alert(1)"><script>alert(2)</script>`;

test("markup in every text field stays text", async ({ ws, page }) => {
  const p = ws.run("init", evil);
  const id = ws.add(p, evil, "--type", evil.slice(0, 60), "--assign", "<b>me</b>", "--detail", `${evil}\njavascript:alert(3)`, "--option", evil);
  const child = ws.add(p, `[link](javascript:alert(4))`, "--parent", id, "--depends-on", id);
  ws.run("comment", id, evil, "--actor", "<i>actor</i>");
  ws.run("respond", id, evil);
  await page.goto(`${ws.url}/${p}`);
  await card(page, id).locator("summary").click();
  await expect(card(page, id)).toContainText(`Response: ${evil}`);
  await page.getByText("History", { exact: true }).click();
  await expect(page.locator("#events li")).toHaveCount(5);
  await card(page, child).locator("summary").click();
  await expect(page.locator("main img, main script, main b, main i, #events img")).toHaveCount(0);
  await expect(page.locator('a[href^="javascript"]')).toHaveCount(0);
  await page.goto(ws.url);
  await expect(page.locator("main img, main script")).toHaveCount(0);
  await expect(page.getByRole("link", { name: evil })).toBeVisible();
});

test("another origin cannot read or write the workspace", async ({ ws, context }) => {
  // An unguarded page: the browser is expected to log the requests it blocks.
  const page = await context.newPage();
  const p = ws.run("init", "Private");
  const id = ws.add(p, "Secret question", "--type", "question");
  const before = fs.readFileSync(`${ws.dir}/.check.json`, "utf8");
  const attacker = http.createServer((_, res) => res.end("<!doctype html><title>attacker</title>"));
  await new Promise((r) => attacker.listen(0, "127.0.0.1", r));
  try {
    await page.goto(`http://127.0.0.1:${attacker.address().port}/`);
    const outcome = await page.evaluate(async ({ url, id }) => {
      const body = JSON.stringify({ action: "respond", id, text: "forged" });
      const attempt = (init) => fetch(`${url}/api/action`, init).then((r) => r.status, () => "blocked");
      const read = await fetch(`${url}/api/state`).then((r) => r.text(), () => "blocked");
      const simple = await attempt({ method: "POST", mode: "no-cors", headers: { "Content-Type": "text/plain" }, body });
      const json = await attempt({ method: "POST", headers: { "Content-Type": "application/json" }, body });
      const frame = document.createElement("iframe");
      frame.src = url;
      document.body.append(frame);
      await new Promise((r) => setTimeout(r, 500));
      let framed = "";
      try { framed = frame.contentDocument?.body?.innerText || ""; } catch { framed = ""; }
      return { read, simple, json, framed };
    }, { url: ws.url, id });
    expect(outcome.read).toBe("blocked");
    expect(outcome.json).toBe("blocked");
    expect(outcome.framed).not.toContain("Secret");
    expect(fs.readFileSync(`${ws.dir}/.check.json`, "utf8")).toBe(before);
  } finally {
    attacker.closeAllConnections();
    attacker.close();
  }
});
