import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { chmod, mkdir, mkdtemp, readFile, readdir, rename, rm, symlink, truncate, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test, type TestContext } from 'node:test';
import type { PluginServerContext } from '@getpaseo/plugin/server';
import contribute from '../index.server.ts';
import { choices, mutate, snapshot, text, type CheckItem, type Mutation } from '../shared/checks.ts';
import { readChecks, submit } from './checks.ts';

const realCheck = process.env.CHECK_PASEO_EXECUTABLE;
const workspaceId = 'fixture';
const id = 'abc123-0001';
const raw = {
  id, type: 'approval', title: 'Ship?', status: 'open', assignee: null, parent: null, detail: null,
  depends_on: [], options: [], comments: [], response: null, resolution: null, created_at: '2026-03-01',
};
const lists = { abc123: { title: 'Release', archived: false, items: { [id]: raw } } };

async function fixture(t: TestContext) {
  const dir = await mkdtemp(join(tmpdir(), 'paseo checks '));
  const cwd = join(dir, 'workspace');
  const state = join(cwd, '.check.json');
  const lock = join(cwd, '.check.lock');
  const executable = join(dir, 'fake check');
  const log = join(dir, 'calls');
  const previous = process.env.CHECK_PASEO_EXECUTABLE;
  t.after(async () => {
    if (previous === undefined) delete process.env.CHECK_PASEO_EXECUTABLE;
    else process.env.CHECK_PASEO_EXECUTABLE = previous;
    await rm(dir, { recursive: true, force: true });
  });
  await mkdir(cwd);
  const resolve = async (id: string) => ({ id, workspaceDirectory: cwd });
  const read = () => readChecks(workspaceId, resolve);
  async function current() {
    const result = snapshot.output.parse(await read());
    assert.equal(result.status, 'ready');
    return result.lists[0].items[0];
  }
  async function fake(body: string) {
    process.env.CHECK_PASEO_EXECUTABLE = executable;
    await writeFile(executable, `#!${process.execPath}\nconst fs = require('node:fs');
      const args = process.argv.slice(2);
      fs.appendFileSync(${JSON.stringify(log)}, JSON.stringify(args) + '\\n');
      ${body}`, { mode: 0o700 });
  }
  return { cwd, state, lock, dir, log, resolve, read, current, fake };
}

function request(item: CheckItem, action: Mutation['action'], text: string): Mutation {
  return { workspaceId, itemId: item.id, expectedItem: item.revision, action, text };
}

test('RPC accepts only workspace selectors and supported actions; text matches Rust scalar limits', () => {
  assert(!snapshot.input.safeParse({ workspaceId, file: '/etc/passwd' }).success);
  const input = { workspaceId, itemId: id, expectedItem: 'a'.repeat(64), text: 'hi', action: 'comment' };
  for (const extra of [{ actor: 'agent' }, { path: '/' }, { action: 'done' }, { itemId: '--help' }]) {
    assert(!mutate.input.safeParse({ ...input, ...extra }).success);
  }
  for (const value of ['', ' \t\n', '\u3000', '\ud800', 'x\0y', 'x\x7f', 'x\x85', '𐐀'.repeat(20_001)]) {
    assert(!text.safeParse(value).success);
  }
  assert(text.safeParse('𐐀'.repeat(20_000)).success);
  assert(text.safeParse('--\nline\r\n\t').success);
});

test('choices use the web values, including option precedence and empty defaults', () => {
  assert.deepEqual(choices(raw), [['Approve', 'approved'], ['Reject', 'rejected']]);
  assert.deepEqual(choices({ type: 'followup', options: [] }).map(c => c[1]), ['do now', 'create issue', 'defer', 'dismiss']);
  assert.deepEqual(choices({ type: 'approval', options: ['Yes'] }), [['Yes', 'Yes']]);
  assert.deepEqual(choices({ type: 'task', options: [] }), []);
});

test('both registered RPCs refresh the workspace on their own handler context', async t => {
  const f = await fixture(t);
  const handlers = new Map<unknown, (input: unknown, ctx: unknown) => Promise<unknown>>();
  const cleanup = contribute({ handle: handlers.set.bind(handlers) } as unknown as PluginServerContext);
  t.after(cleanup);
  const refreshed: string[] = [];
  const ctx = { paseo: { workspaces: { ref: (id: string) => ({ refresh() {
    refreshed.push(id);
    return f.resolve(id);
  } }) } } };
  assert.deepEqual(await handlers.get(snapshot)!({ workspaceId }, ctx), { status: 'ready', lists: [] });
  const input = { workspaceId, itemId: id, expectedItem: 'a'.repeat(64), action: 'comment', text: 'hello' };
  assert.deepEqual(await handlers.get(mutate)!(input, ctx), { status: 'rejected', code: 'stale' });
  assert.deepEqual(refreshed, [workspaceId, workspaceId]);
  assert.deepEqual(await readdir(f.cwd), []);
});

test('missing state is empty before configuration; SDK mismatches and exceptions are sanitized', async t => {
  const f = await fixture(t);
  process.env.CHECK_PASEO_EXECUTABLE = 'check';
  assert.deepEqual(await f.read(), { status: 'ready', lists: [] });
  assert.deepEqual(await readdir(f.cwd), []);
  for (const resolve of [async () => null, async () => f.resolve('wrong'), async () => { throw Error(f.dir); }]) {
    assert.deepEqual(await readChecks(workspaceId, resolve), { status: 'error', code: 'workspace' });
  }
  await writeFile(f.state, '{}');
  assert.deepEqual(await f.read(), { status: 'error', code: 'unconfigured' });
  process.env.CHECK_PASEO_EXECUTABLE = join(f.dir, 'missing');
  assert.deepEqual(await f.read(), { status: 'error', code: 'missing' });
  assert.deepEqual(await readdir(f.cwd), ['.check.json']);
});

test('outside state, escaping effective lock and non-files rejected before spawn', async t => {
  const f = await fixture(t);
  await f.fake('console.log("{}")');
  const outside = join(f.dir, 'outside');
  await writeFile(outside, '{}');
  await symlink(outside, f.state);
  assert.deepEqual(await f.read(), { status: 'error', code: 'unsafe' });
  await rm(f.state);
  const target = join(f.cwd, 'actual.json');
  await writeFile(target, '{}');
  await symlink(target, f.state);
  const effective = join(f.cwd, 'actual.lock');
  await symlink(outside, effective);
  assert.deepEqual(await f.read(), { status: 'error', code: 'unsafe' });
  await rm(effective);
  await mkdir(effective);
  assert.deepEqual(await f.read(), { status: 'error', code: 'unsafe' });
  await assert.rejects(readFile(f.log), { code: 'ENOENT' });
  await rm(effective, { recursive: true });
  assert.deepEqual(await f.read(), { status: 'ready', lists: [] });
  assert.deepEqual((await readdir(f.cwd)).sort(), ['.check.json', 'actual.json']);
});

test('existing unreadable state or lock does not silently become unlocked', {
  skip: process.getuid?.() === 0 || process.platform === 'win32',
}, async t => {
  const f = await fixture(t);
  await f.fake('console.log("{}")');
  for (const path of [f.state, f.lock]) {
    await writeFile(path, '', { mode: 0 });
    assert.deepEqual(await f.read(), { status: 'error', code: 'unreadable' });
    await chmod(path, 0o600);
  }
  await assert.rejects(readFile(f.log), { code: 'ENOENT' });
  assert.deepEqual(await f.read(), { status: 'ready', lists: [] });
});

test('bounded reads reject malformed or oversized data and suppress process diagnostics', async t => {
  const f = await fixture(t);
  await writeFile(f.state, '{}');
  for (const [body, code] of [
    ['console.log("not json")', 'invalid'],
    ['console.log(JSON.stringify({abc123:{title:"x",archived:false,items:{"abc123-0002":' + JSON.stringify(raw) + '}}}))', 'invalid'],
    ['console.error(process.cwd()); process.exit(1)', 'unavailable'],
    ['process.stdout.write("x".repeat(3 * 1024 * 1024))', 'too_large'],
    ['setInterval(() => {}, 1000)', 'timeout'],
  ]) {
    await f.fake(body);
    assert.deepEqual(await f.read(), { status: 'error', code });
  }
  await truncate(f.state, 5 * 1024 * 1024);
  assert.deepEqual(await f.read(), { status: 'error', code: 'too_large' });
});

test('stale and invalid actions are rejected; dispatched failures are unknown and never retried', async t => {
  const f = await fixture(t);
  await writeFile(f.state, '{}');
  await f.fake(`if (args.includes('lists')) console.log(JSON.stringify(${JSON.stringify(lists)}));
    else { console.error('sensitive'); process.exit(1); }`);
  const item = await f.current();
  const input = request(item, 'comment', '--actor\n$(echo nope)');
  assert.deepEqual(await submit({ ...input, workspaceId: 'different' }, f.resolve), { status: 'rejected', code: 'stale' });
  assert.deepEqual(await submit(request(item, 'choice', 'Approve'), f.resolve), { status: 'rejected', code: 'not_allowed' });
  assert.deepEqual(await submit(input, f.resolve), { status: 'unknown' });
  const calls: string[][] = (await readFile(f.log, 'utf8')).trim().split('\n').map(line => JSON.parse(line));
  assert.deepEqual(calls.map(args => args[3]), ['lists', 'lists', 'lists', 'lists', 'comment']);
  assert.deepEqual(calls.at(-1)?.slice(3), ['comment', '--actor', 'user', '--', id, input.text]);
});

test('a lost write acknowledgment after a side effect never causes a second attempt', async t => {
  const f = await fixture(t);
  await writeFile(f.state, '{}');
  await f.fake(`if (args.includes('lists')) console.log(JSON.stringify(${JSON.stringify(lists)}));
    else { fs.appendFileSync('effects', 'written'); setInterval(() => {}, 1000); }`);
  const input = request(await f.current(), 'choice', 'approved');
  assert.deepEqual(await submit(input, f.resolve), { status: 'unknown' });
  assert.equal(await readFile(join(f.cwd, 'effects'), 'utf8'), 'written');
});

test('real Check: replacements, history, actions, stale edits, done, removed, archived', {
  skip: !realCheck && 'Set CHECK_PASEO_EXECUTABLE to a built Check binary',
}, async t => {
  const f = await fixture(t);
  const run = (...args: string[]) => execFileSync(realCheck!, ['--file', f.state, ...args], { cwd: f.cwd, encoding: 'utf8' }).trim();
  const p = run('init', 'Release');
  run('add', p, 'Ship?', '--type', 'approval');
  await rm(f.lock);
  const first = await f.current();
  assert.deepEqual(await readdir(f.cwd), ['.check.json']);
  assert.deepEqual(await submit(request(first, 'choice', 'approved'), f.resolve), { status: 'applied' });
  assert.deepEqual(await submit(request(first, 'comment', 'stale'), f.resolve), { status: 'rejected', code: 'stale' });
  const answer = '--file\n𐐀\tanswer';
  for (const [action, value] of [['respond', answer], ['comment', '--actor']] as const) {
    assert.deepEqual(await submit(request(await f.current(), action, value), f.resolve), { status: 'applied' });
  }
  const updated = await f.current();
  assert.equal(updated.status, 'open');
  assert.equal(updated.response, answer);
  assert.deepEqual(updated.comments, [{ actor: 'user', text: '--actor' }]);
  assert(!('created_at' in updated));
  const history = run('history', '--actor', 'user').split('\n').map(line => JSON.parse(line));
  assert.deepEqual(history.map(e => e.action), ['item.responded', 'item.responded', 'item.commented']);
  run('done', first.id);
  assert.deepEqual(await submit(request(await f.current(), 'comment', 'late'), f.resolve), { status: 'rejected', code: 'not_allowed' });
  run('remove', first.id);
  run('add', p, 'New');
  const next = await f.current();
  assert.notEqual(next.id, first.id);
  run('archive', p);
  assert.deepEqual(await submit(request(next, 'respond', 'late'), f.resolve), { status: 'rejected', code: 'not_allowed' });
  await rename(f.state, join(f.cwd, 'backup'));
  await writeFile(f.state, '{');
  assert.deepEqual(await f.read(), { status: 'error', code: 'invalid' });
  await rename(join(f.cwd, 'backup'), f.state);
  assert.deepEqual(await f.current(), next);
});
