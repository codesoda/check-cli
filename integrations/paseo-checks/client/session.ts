import { choices, mutationInput, type CheckItem, type CheckList, type Mutation,
  type MutationResult, type Snapshot } from '../shared/checks.ts';

export type Scope = { hostId: string; workspaceId: string; tabId: string };
export function scopeKey({ hostId, workspaceId, tabId }: Scope) {
  return JSON.stringify([hostId, workspaceId, tabId]);
}

interface Layout {
  get(): {
    explorer: { visible: boolean };
    panes: readonly { kind: string; activeTabId: string | null }[];
  };
  subscribe(listener: () => void): () => void;
}

// Listen directly so even a close/reopen between React renders ends the session.
export function watchSelection(layout: Layout, tabId: string, start: () => () => void) {
  let stop: (() => void) | undefined;
  function sync() {
    const { explorer, panes } = layout.get();
    if (explorer.visible && panes.some(p => p.kind === 'explorer' && p.activeTabId === tabId)) {
      stop ??= start();
    } else {
      stop?.();
      stop = undefined;
    }
  }
  const unsubscribe = layout.subscribe(sync);
  sync();
  return () => {
    unsubscribe();
    stop?.();
  };
}

export function waiting(item: CheckItem) {
  return item.status === 'open' && item.response === null && (item.assignee === 'user'
    || (!item.assignee && (item.type === 'approval' || item.type === 'question')));
}

export function progress(list: CheckList) {
  return {
    done: list.items.filter(i => i.status === 'done').length,
    total: list.items.length, // Removed items never enter the snapshot.
    waiting: list.archived ? 0 : list.items.filter(waiting).length,
  };
}

// Keep text worth copying even when it cannot be sent as-is.
export function hasDraftText(draft: string | undefined) {
  return /[^\p{White_Space}\p{Cc}\p{Cs}]/u.test(draft ?? '');
}

export function cacheDraft(drafts: Map<string, string>, id: string, draft: string) {
  if (hasDraftText(draft)) drafts.set(id, draft);
  else drafts.delete(id);
}

export function partitionItems(items: readonly CheckItem[], drafts: ReadonlyMap<string, string>) {
  const visible: CheckItem[] = [];
  const folded: CheckItem[] = [];
  for (const item of items) {
    (item.status === 'done' && !hasDraftText(drafts.get(item.id)) ? folded : visible).push(item);
  }
  return { visible, folded };
}

export function blocked(item: CheckItem, items: Map<string, CheckItem>) {
  return item.status === 'open' && item.depends_on.some(id => items.get(id)?.status !== 'done');
}

const errors = {
  workspace: 'Workspace unavailable on this host.',
  unconfigured: 'Configure Check on this host.',
  missing: 'The configured Check executable was not found on this host.',
  unsafe: 'Unsafe Check state or lock path.',
  unreadable: 'Cannot read Check state. Check permissions.',
  timeout: 'Check timed out.',
  unavailable: 'Check unavailable. Check the daemon and connection.',
  too_large: 'Check state is too large.',
  invalid: 'Invalid Check state.',
  stale: 'Item changed. Review it before submitting again.',
  not_allowed: 'Action no longer available.',
};

export type Submit = (item: CheckItem, action: Mutation['action'], text: string,
  onApplied?: () => void) => void;
export type ViewState = {
  lists?: CheckList[];
  error?: string;
  notice?: string;
  submit?: Submit;
};

// A remount of the same tab must wait for old RPCs, but never consume their results.
// Only the mounted panel holds snapshots and drafts. No persistent client storage.
const pending = new Map<string, Set<Promise<unknown>>>();
function track<T>(key: string, request: Promise<T>) {
  const requests = pending.get(key) ?? new Set();
  pending.set(key, requests);
  requests.add(request);
  return request.finally(() => {
    requests.delete(request);
    if (!requests.size) pending.delete(key);
  });
}

// One lifetime per uninterrupted selection. Cleanup invalidates even a return to
// exactly the same host/workspace/tab, including handlers on a prior render.
export function startSession(scope: Scope, read: (input: { workspaceId: string }) => Promise<Snapshot>,
  write: (input: Mutation) => Promise<MutationResult>, publish: (patch: ViewState) => void) {
  const key = scopeKey(scope);
  const { workspaceId } = scope;
  let stopped = false;
  let generation = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let failures = 0;
  let fresh: CheckList[] | undefined;

  async function refresh() {
    const token = generation;
    const current = () => !stopped && generation === token;
    while (current() && pending.has(key)) await Promise.allSettled(pending.get(key)!);
    if (!current()) return;
    let result: Snapshot;
    try {
      result = await track(key, read({ workspaceId }));
    } catch {
      result = { status: 'error', code: 'unavailable' };
    }
    if (!current()) return;
    if (result.status === 'ready') {
      failures = 0;
      fresh = result.lists;
      publish({ lists: fresh, error: undefined, submit });
    } else {
      failures++;
      fresh = undefined;
      publish({ error: errors[result.code], submit: undefined });
    }
    timer = setTimeout(refresh, Math.min(1000 * 2 ** failures, 30000));
  }

  const submit: Submit = async (item, action, text, onApplied) => {
    if (stopped || !fresh || !fresh.some(list => !list.archived && list.items.some(i =>
      i.id === item.id && i.revision === item.revision && i.status === 'open'
      && (action !== 'choice' || choices(i).some(([, value]) => value === text))))) return;
    const input = mutationInput.safeParse({ workspaceId, itemId: item.id,
      expectedItem: item.revision, action, text });
    if (!input.success) return;

    fresh = undefined;
    generation++; // Invalidate any read started before the write.
    clearTimeout(timer);
    publish({ submit: undefined, notice: `Sending ${item.id}. Check history before sending again.` });
    let result: MutationResult;
    try {
      result = await track(key, write(input.data));
    } catch {
      result = { status: 'unknown' };
    }
    if (stopped) return;
    if (result.status === 'applied') onApplied?.();
    const message = result.status === 'applied' ? (action === 'comment' ? 'Comment saved.' : 'Response saved.')
      : result.status === 'rejected' ? `Not saved. ${errors[result.code]}`
      : 'Outcome unknown. Check history before sending again.';
    publish({ notice: `${item.id}: ${message}` });
    void refresh();
  };

  publish({ submit: undefined, error: undefined, notice: undefined });
  void refresh();
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}
