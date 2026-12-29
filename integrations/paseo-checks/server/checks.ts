import { createHash } from 'node:crypto';
import { z } from 'zod';
import {
  choices, item, itemId, name, prefix, title, mutationInput,
  type CheckList, type Mutation, type MutationResult, type Snapshot,
} from '../shared/checks.ts';
import { Failure, invoke, preflight, root, type ResolveWorkspace } from './cli.ts';

const cliItem = item.omit({ revision: true }).extend({
  status: z.enum(['open', 'done', 'removed']), created_at: name,
  comments: z.array(item.shape.comments.element.extend({ at: name })),
});
const cliLists = z.record(prefix, z.object({
  title, archived: z.boolean(), items: z.record(itemId, cliItem),
}));

async function inspect(workspaceId: string, resolve: ResolveWorkspace) {
  const cwd = await root(workspaceId, resolve);
  const file = await preflight(cwd);
  const lists: CheckList[] = [];
  if (!file) return { cwd, file, lists };
  const parsed = cliLists.safeParse(await invoke(cwd, file, ['lists']));
  if (!parsed.success) throw new Failure('invalid');
  for (const [prefix, list] of Object.entries(parsed.data)) {
    const items: CheckList['items'] = [];
    for (const [id, current] of Object.entries(list.items)) {
      if (id !== current.id || !id.startsWith(`${prefix}-`)) throw new Failure('invalid');
      if (current.status === 'removed') continue;
      // Hash the schema-ordered item, not the whole store: unrelated edits are safe.
      const revision = createHash('sha256')
        .update(JSON.stringify([workspaceId, cwd, file, current])).digest('hex');
      const { created_at, comments, ...visible } = current;
      items.push({ ...visible, status: current.status, comments: comments.map(({ actor, text }) => ({ actor, text })), revision });
    }
    lists.push({ prefix, title: list.title, archived: list.archived, items });
  }
  return { cwd, file, lists };
}

function failure(error: unknown) {
  return error instanceof Failure ? error.code : 'unavailable';
}

export async function readChecks(workspaceId: string, resolve: ResolveWorkspace): Promise<Snapshot> {
  try {
    const { lists } = await inspect(workspaceId, resolve);
    return { status: 'ready', lists };
  } catch (error) {
    return { status: 'error', code: failure(error) };
  }
}

export async function submit(input: Mutation, resolve: ResolveWorkspace): Promise<MutationResult> {
  const parsed = mutationInput.safeParse(input);
  if (!parsed.success) return { status: 'rejected', code: 'invalid' };
  const { workspaceId, itemId, expectedItem, action, text } = parsed.data;
  try {
    const { cwd, file, lists } = await inspect(workspaceId, resolve);
    const list = lists.find(list => itemId.startsWith(`${list.prefix}-`));
    const current = list?.items.find(item => item.id === itemId);
    if (!file || !current || current.revision !== expectedItem) return { status: 'rejected', code: 'stale' };
    if (list?.archived || current.status !== 'open'
      || (action === 'choice' && !choices(current).some(([, value]) => value === text))) {
      return { status: 'rejected', code: 'not_allowed' };
    }
    // Neither the filesystem preflight nor the item check is atomic with the CLI transaction.
    if (await preflight(cwd) !== file) return { status: 'rejected', code: 'stale' };
    const command = action === 'comment' ? 'comment' : 'respond';
    try {
      const result = await invoke(cwd, file, [command, '--actor', 'user', '--', itemId, text]);
      const ack = cliItem.safeParse(result);
      if (ack.success && ack.data.id === itemId) {
        const last = ack.data.comments.at(-1);
        if (command === 'comment' ? last?.actor === 'user' && last.text === text : ack.data.response === text) {
          return { status: 'applied' };
        }
      }
    } catch {
      // Even a non-zero exit can follow a successful rename. Never retry a write.
    }
    return { status: 'unknown' };
  } catch (error) {
    return { status: 'rejected', code: failure(error) };
  }
}
