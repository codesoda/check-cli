import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setImmediate } from 'node:timers/promises';
import { choices, MAX_TEXT_CODE_POINTS, type CheckItem, type CheckList, type Mutation, type MutationResult, type Snapshot } from '../shared/checks.ts';
import { blocked, cacheDraft, partitionItems, progress, scopeKey, startSession, watchSelection, type ViewState } from './session.ts';

const scope = { hostId: 'local', workspaceId: 'A', tabId: 'checks' };
const item: CheckItem = {
  id: 'aaaaaa-0001', title: 'Ship?', revision: '1'.repeat(64), type: 'approval', status: 'open',
  response: null, resolution: null, detail: null, parent: null, assignee: null,
  comments: [], options: [], depends_on: [],
};
const list: CheckList = { prefix: 'aaaaaa', title: 'Release', archived: false, items: [item] };
const ready: Snapshot = { status: 'ready', lists: [list] };
const read = async () => ready;
const neverWrite = async () => { throw Error('unexpected write'); };
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}
function view() {
  const state: ViewState = {};
  return { state, publish: (patch: ViewState) => Object.assign(state, patch) };
}

test('only a mounted, visible Explorer with this selected tab polls, one second after completion', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const first = deferred<Snapshot>();
  let reads = 0;
  let listener = () => {};
  const explorer = { visible: false };
  const pane = { kind: 'explorer', activeTabId: 'checks' };
  const layout = {
    get: () => ({ explorer, panes: [pane] }),
    subscribe(fn: () => void) { listener = fn; return () => { listener = () => {}; }; },
  };
  const { state, publish } = view();
  const unmount = watchSelection(layout, scope.tabId, () => startSession(scope,
    async () => ++reads === 1 ? first.promise : ready, neverWrite, publish));
  assert.equal(reads, 0);
  explorer.visible = true;
  listener();
  listener();
  t.mock.timers.tick(10000);
  assert.equal(reads, 1);
  first.resolve(ready);
  await setImmediate();
  assert.ok(state.submit);
  t.mock.timers.tick(999);
  assert.equal(reads, 1);
  t.mock.timers.tick(1);
  assert.equal(reads, 2);
  pane.activeTabId = 'files';
  listener();
  await setImmediate();
  t.mock.timers.tick(10000);
  assert.equal(reads, 2);
  pane.activeTabId = 'checks';
  listener();
  assert.equal(reads, 3);
  await setImmediate();
  explorer.visible = false;
  listener();
  t.mock.timers.tick(10000);
  assert.equal(reads, 3);
  explorer.visible = true;
  listener();
  await setImmediate();
  unmount();
  listener();
  t.mock.timers.tick(10000);
  assert.equal(reads, 4);
});

test('surface unmount stops a still-selected Explorer and invalidates its ready actions', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let reads = 0;
  let writes = 0;
  let subscribed = false;
  const layout = {
    get: () => ({ explorer: { visible: true }, panes: [{ kind: 'explorer', activeTabId: scope.tabId }] }),
    subscribe() { subscribed = true; return () => { subscribed = false; }; },
  };
  const { state, publish } = view();
  const unmount = watchSelection(layout, scope.tabId, () => startSession(scope,
    async () => { reads++; return ready; }, async () => { writes++; return { status: 'applied' }; }, publish));
  await setImmediate();
  assert.ok(subscribed);
  assert.ok(state.submit);
  const submit = state.submit;
  unmount();
  assert.equal(subscribed, false);
  submit(item, 'comment', 'obsolete action');
  t.mock.timers.tick(10000);
  await setImmediate();
  assert.equal(writes, 0);
  assert.equal(reads, 1);
});

test('read errors keep stale data read-only, back off, then recover normal cadence', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { state, publish } = view();
  let reads = 0;
  t.after(startSession(scope, async () => {
    if (++reads === 2) throw Error('private details');
    if (reads === 3) return { status: 'error', code: 'unsafe' };
    return ready;
  }, neverWrite, publish));
  await setImmediate();
  t.mock.timers.tick(1000);
  await setImmediate();
  assert.equal(state.submit, undefined);
  assert.equal(state.lists, ready.lists);
  assert.doesNotMatch(state.error!, /private/);
  t.mock.timers.tick(1999);
  assert.equal(reads, 2);
  t.mock.timers.tick(1);
  await setImmediate();
  assert.match(state.error!, /Unsafe/);
  t.mock.timers.tick(3999);
  assert.equal(reads, 3);
  t.mock.timers.tick(1);
  await setImmediate();
  assert.ok(state.submit);
  assert.equal(state.error, undefined);
  t.mock.timers.tick(1000);
  assert.equal(reads, 5);
});

test('A → B → A waits for the obsolete read without publishing it; host and tab isolate identical IDs', async t => {
  const old = deferred<Snapshot>();
  const previous = view();
  startSession(scope, () => old.promise, neverWrite, previous.publish)();
  for (const other of [{ ...scope, workspaceId: 'B' }, { ...scope, hostId: 'remote' }, { ...scope, tabId: 'other' }]) {
    assert.notEqual(scopeKey(scope), scopeKey(other));
    const panel = view();
    const stop = startSession(other, read, neverWrite, panel.publish);
    await setImmediate();
    assert.equal(panel.state.lists, ready.lists);
    stop();
  }
  const current = view();
  let reads = 0;
  t.after(startSession(scope, async () => { reads++; return ready; }, neverWrite, current.publish));
  assert.equal(reads, 0);
  old.resolve({ status: 'ready', lists: [] });
  await setImmediate();
  assert.equal(previous.state.lists, undefined);
  assert.equal(reads, 1);
  assert.equal(current.state.lists, ready.lists);
});

test('pending writes stay on the original RPC, suppress double sends and discard obsolete completion', async t => {
  const pending = deferred<MutationResult>();
  const writes: Mutation[] = [];
  const { state, publish } = view();
  const stop = startSession(scope, read, async input => { writes.push(input); return pending.promise; }, publish);
  await setImmediate();
  const submit = state.submit!;
  let cleared = false;
  const send = () => submit(item, 'comment', '--yes\n世界', () => { cleared = true; });
  send();
  send();
  stop();
  send();
  const current = view();
  t.after(startSession(scope, read, neverWrite, current.publish));
  await setImmediate();
  assert.equal(current.state.submit, undefined);
  pending.resolve({ status: 'applied' });
  await setImmediate();
  assert.ok(current.state.submit);
  assert.equal(current.state.notice, undefined);
  assert.equal(cleared, false);
  assert.deepEqual(writes, [{ workspaceId: 'A', itemId: item.id, action: 'comment', expectedItem: item.revision, text: '--yes\n世界' }]);
});

test('a pre-submit poll cannot replace the post-submit snapshot or re-enable actions', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const old = deferred<Snapshot>();
  const { state, publish } = view();
  let reads = 0;
  let applied = 0;
  t.after(startSession(scope, async () => ++reads === 2 ? old.promise : ready,
    async () => ({ status: 'applied' }), publish));
  await setImmediate();
  t.mock.timers.tick(1000);
  state.submit!(item, 'choice', 'approved', () => { applied++; });
  await setImmediate();
  assert.equal(applied, 1);
  assert.equal(state.submit, undefined);
  assert.equal(reads, 2);
  old.resolve({ status: 'error', code: 'missing' });
  await setImmediate();
  assert.equal(state.error, undefined);
  assert.ok(state.submit);
  assert.equal(reads, 3);
});

test('unknown, disconnect and rejection keep drafts, reread once and never replay writes', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { state, publish } = view();
  let reads = 0;
  let cleared = 0;
  let writes = 0;
  t.after(startSession(scope, async () => { reads++; return ready; }, async () => {
    if (++writes === 1) throw Error('disconnected');
    return writes === 2 ? { status: 'unknown' } : { status: 'rejected', code: 'stale' };
  }, publish));
  await setImmediate();
  for (let i = 1; i <= 3; i++) {
    state.submit!(item, 'respond', 'draft', () => { cleared++; });
    assert.equal(state.submit, undefined);
    await setImmediate();
    assert.match(state.notice!, i < 3 ? /unknown/ : /Not saved/);
    assert.equal(reads, i + 1);
  }
  t.mock.timers.tick(10000);
  await setImmediate();
  assert.equal(writes, 3);
  assert.equal(cleared, 0);
});

test('only current options and valid Unicode drafts reach the three action routes', async t => {
  assert.deepEqual(choices(item), [['Approve', 'approved'], ['Reject', 'rejected']]);
  assert.deepEqual(choices({ type: 'followup', options: [] }).map(([, value]) => value), ['do now', 'create issue', 'defer', 'dismiss']);
  assert.deepEqual(choices({ type: 'approval', options: ['Custom'] }), [['Custom', 'Custom']]);
  const { state, publish } = view();
  const writes: Mutation[] = [];
  t.after(startSession(scope, read, async input => { writes.push(input); return { status: 'applied' }; }, publish));
  await setImmediate();
  const valid = '𐀀'.repeat(20000);
  for (const invalid of [' ', '\u0000', '\ud800', valid + 'x']) state.submit!(item, 'respond', invalid, () => {});
  state.submit!(item, 'choice', 'Approve', () => {});
  state.submit!({ ...item, revision: '2'.repeat(64) }, 'comment', 'old', () => {});
  assert.equal(writes.length, 0);
  state.submit!(item, 'choice', 'approved', () => {});
  await setImmediate();
  state.submit!(item, 'respond', valid, () => {});
  await setImmediate();
  assert.deepEqual(writes.map(i => [i.action, i.text]), [['choice', 'approved'], ['respond', valid]]);
});

test('blank, control-only and unpaired surrogate drafts do not keep completed items visible', () => {
  const done = { ...item, status: 'done' as const };
  for (const draft of ['', ' \t\n\u0085\u2003', '\u0000\u001f\u007f\u009f', '\ud800', ' \udfff\u0000']) {
    assert.deepEqual(partitionItems([done], new Map([[done.id, draft]])), { visible: [], folded: [done] });
  }
});

test('completed items retain copyable text even when it cannot be sent', () => {
  const done = { ...item, status: 'done' as const };
  for (const draft of ['𐀀', '\u0000notes\ud800', 'x'.repeat(MAX_TEXT_CODE_POINTS + 1)]) {
    const drafts = new Map([[done.id, draft]]);
    assert.deepEqual(partitionItems([done], drafts), { visible: [done], folded: [] });
    assert.equal(drafts.get(done.id), draft);
  }
});

test('cached drafts drop blank replacements but retain substantive invalid text', () => {
  const drafts = new Map<string, string>();
  for (const blank of ['', ' \t\n\u0085\u2003', '\u0000\u001f\u007f\u009f', '\ud800', ' \udfff\u0000']) {
    cacheDraft(drafts, item.id, 'saved answer');
    cacheDraft(drafts, item.id, blank);
    assert.equal(drafts.has(item.id), false);
  }
  for (const substantive of ['\u0000notes\ud800', 'x'.repeat(MAX_TEXT_CODE_POINTS + 1)]) {
    cacheDraft(drafts, item.id, substantive);
    assert.equal(drafts.get(item.id), substantive);
  }
});

test('a completed item stays in source order until its draft is discarded', () => {
  const drafted = { ...item, id: 'aaaaaa-0002' };
  const ordinary = { ...item, id: 'aaaaaa-0003', status: 'done' as const };
  const later = { ...item, id: 'aaaaaa-0004' };
  const items = [item, ordinary, drafted, later];
  const drafts = new Map([[drafted.id, 'Unsent answer'], [ordinary.id, '']]);
  const before = partitionItems(items, drafts);
  assert.deepEqual(before.visible.map(i => i.id), [item.id, drafted.id, later.id]);
  assert.deepEqual(before.folded.map(i => i.id), [ordinary.id]);

  const completed = items.map(i => i.id === drafted.id ? { ...i, status: 'done' as const } : i);
  const after = partitionItems(completed, drafts);
  assert.deepEqual(after.visible.map(i => i.id), before.visible.map(i => i.id));
  assert.deepEqual(after.folded.map(i => i.id), [ordinary.id]);
  assert.deepEqual(progress({ ...list, items: completed }), { done: 2, total: 4, waiting: 2 });

  drafts.delete(drafted.id);
  const discarded = partitionItems(completed, drafts);
  assert.deepEqual(discarded.visible.map(i => i.id), [item.id, later.id]);
  assert.deepEqual(discarded.folded.map(i => i.id), [ordinary.id, drafted.id]);
});

test('progress, blocked dependencies, answered, done and archived states', async () => {
  const done = { ...item, id: 'bbbbbb-0001', status: 'done' as const };
  const dependent = { ...item, depends_on: [done.id] };
  assert.ok(blocked(dependent, new Map()));
  assert.ok(!blocked(dependent, new Map([[done.id, done]])));
  assert.deepEqual(progress({ ...list, items: [item, done, { ...item, response: 'yes' }] }), { done: 1, total: 3, waiting: 1 });
  assert.equal(progress({ ...list, archived: true }).waiting, 0);
  let writes = 0;
  for (const locked of [{ ...list, archived: true }, { ...list, items: [done] }, { ...list, items: [] }]) {
    const { state, publish } = view();
    const stop = startSession(scope, async () => ({ status: 'ready', lists: [locked] }),
      async () => { writes++; return { status: 'applied' }; }, publish);
    await setImmediate();
    state.submit!(locked.items[0] ?? item, 'comment', 'comment', () => {});
    stop();
  }
  assert.equal(writes, 0);
});
