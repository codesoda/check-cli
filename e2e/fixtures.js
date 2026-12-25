// Real binary, real server, real files, real watcher. Nothing is mocked.
const base = require("@playwright/test");
const { execFileSync, spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const readline = require("node:readline");

const root = path.resolve(__dirname, "..");
const exe = process.platform === "win32" ? "check.exe" : "check";
const BIN = process.env.CHECK_BIN ||
  [path.join(root, "target/release", exe), path.join(root, "target/debug", exe)].find((p) => fs.existsSync(p));
if (!BIN) throw new Error("Build the binary first: cargo build --release");

const env = { ...process.env, CHECK_NO_BROWSER: "1" };
delete env.CHECK_FILE;

async function until(what, predicate, timeout = 10_000) {
  const end = Date.now() + timeout;
  for (;;) {
    const value = predicate();
    if (value) return value;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 20));
  }
}

class Process {
  constructor(dir, args) {
    this.out = [];
    this.err = [];
    this.child = spawn(BIN, args, { cwd: dir, env });
    readline.createInterface({ input: this.child.stdout }).on("line", (l) => this.out.push(l));
    readline.createInterface({ input: this.child.stderr }).on("line", (l) => this.err.push(l));
    this.exited = new Promise((r) => this.child.on("exit", r));
  }
  events() { return this.out.map((l) => JSON.parse(l)); }
  async event(action, id) {
    return until(`${action} ${id || ""}\n${this.out.join("\n")}`, () =>
      this.events().find((e) => e.action === action && (!id || e.id === id)));
  }
  async stop() {
    if (this.child.exitCode === null && this.child.signalCode === null) this.child.kill();
    await this.exited;
  }
}

class Workspace {
  constructor() {
    this.dir = fs.mkdtempSync(path.join(os.tmpdir(), "check-e2e-"));
    this.processes = [];
  }
  run(...args) {
    return execFileSync(BIN, args, { cwd: this.dir, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trimEnd();
  }
  add(prefix, title, ...args) { return JSON.parse(this.run("add", prefix, title, "--json", ...args)).id; }
  show(id) { return JSON.parse(this.run("show", id)); }
  seq() { return this.store().seq; }
  store() { return JSON.parse(fs.readFileSync(path.join(this.dir, ".check.json"), "utf8")); }
  spawn(...args) {
    const p = new Process(this.dir, args);
    this.processes.push(p);
    return p;
  }
  async serve(port = 0) {
    const server = this.spawn("serve", "--port", String(port));
    const line = await until("server URL", () => server.err.find((l) => l.startsWith("http://")));
    this.server = server;
    this.port = Number(new URL(line).port);
    this.url = `http://localhost:${this.port}`;
    return server;
  }
  // `watch` without --since starts at "now", so pin the cursor to avoid a race.
  watch(...args) { return this.spawn("watch", ...args, "--since", String(this.seq())); }
  async close() {
    for (const p of this.processes) await p.stop();
    fs.rmSync(this.dir, { recursive: true, force: true });
  }
}

const test = base.test.extend({
  makeWorkspace: async ({}, use, info) => {
    const made = [];
    await use(async () => {
      const ws = new Workspace();
      made.push(ws);
      return ws;
    });
    for (const ws of made) {
      if (info.status !== info.expectedStatus) {
        const log = ws.processes.map((p) => [...p.err, ...p.out].join("\n")).join("\n---\n");
        await info.attach("processes.log", { body: log, contentType: "text/plain" });
        const state = path.join(ws.dir, ".check.json");
        if (fs.existsSync(state)) await info.attach("check.json", { path: state, contentType: "application/json" });
      }
      await ws.close();
    }
  },
  ws: async ({ makeWorkspace }, use) => {
    const ws = await makeWorkspace();
    await ws.serve();
    await use(ws);
  },
  // Any script error, console error or dialog fails the test.
  page: async ({ page }, use) => {
    const problems = [];
    page.on("pageerror", (e) => problems.push(e.message));
    page.on("dialog", (d) => { problems.push(`dialog: ${d.message()}`); d.dismiss(); });
    page.on("console", (m) => {
      if (m.type() === "error" && !/Failed to load resource|NetworkError|access control|CORS|frame-ancestors|Could not connect/i.test(m.text())) problems.push(m.text());
    });
    await use(page);
    base.expect(problems).toEqual([]);
  },
});

const card = (page, id) => page.locator(`[id="${id}"]`);

module.exports = { test, expect: base.expect, card, until, BIN };
