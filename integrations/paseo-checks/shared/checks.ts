import { defineRpc } from '@getpaseo/plugin';
import { z } from 'zod';

const workspaceId = z.string().min(1).max(2048);
const revision = z.string().regex(/^[a-f0-9]{64}$/);
export const prefix = z.string().regex(/^[a-f0-9]{6,64}$/);
export const itemId = z.string().regex(/^[a-f0-9]{6,64}-[0-9]{4,20}$/);

export const MAX_TEXT_CODE_POINTS = 20_000;

// Rust str::trim uses Unicode White_Space, unlike JS trim (notably U+FEFF).
export const text = z.string().max(2 * MAX_TEXT_CODE_POINTS).refine(value =>
  /\P{White_Space}/u.test(value) && !/[\p{Cs}\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/u.test(value)
  && Array.from(value).length <= MAX_TEXT_CODE_POINTS);

const line = (max: number) => z.string().min(1).max(2 * max).refine(value =>
  !/[\p{Cc}\p{Cs}\u2028\u2029]/u.test(value) && /\P{White_Space}/u.test(value)
  && Array.from(value).length <= max);
export const title = line(500);
export const name = line(64);

export const item = z.object({
  id: itemId, revision, title, type: name, assignee: name.nullable(),
  status: z.enum(['open', 'done']), detail: text.nullable(), parent: itemId.nullable(),
  depends_on: z.array(itemId).max(100), options: z.array(title).max(20),
  comments: z.array(z.object({ actor: name, text })),
  response: text.nullable(), resolution: text.nullable(),
});
const list = z.object({ prefix, title, archived: z.boolean(), items: z.array(item) });
const error = z.enum(['workspace', 'unconfigured', 'missing', 'unsafe', 'unreadable', 'timeout', 'unavailable', 'too_large', 'invalid']);
export const snapshotInput = z.strictObject({ workspaceId });
export const snapshotOutput = z.discriminatedUnion('status', [
  z.object({ status: z.literal('ready'), lists: z.array(list) }),
  z.object({ status: z.literal('error'), code: error }),
]);
export const mutationInput = z.strictObject({
  workspaceId, itemId, expectedItem: revision, action: z.enum(['choice', 'respond', 'comment']), text,
});
export const mutationOutput = z.discriminatedUnion('status', [
  z.object({ status: z.literal('applied') }),
  z.object({ status: z.literal('rejected'), code: z.union([error, z.enum(['stale', 'not_allowed'])]) }),
  z.object({ status: z.literal('unknown') }),
]);

export type CheckItem = z.infer<typeof item>;
export type CheckList = z.infer<typeof list>;
export function choices({ options, type }: Pick<CheckItem, 'type' | 'options'>): [string, string][] {
  if (options.length) return options.map(option => [option, option]);
  if (type === 'approval') return [['Approve', 'approved'], ['Reject', 'rejected']];
  if (type === 'followup') return [['Do now', 'do now'], ['Create issue', 'create issue'], ['Defer', 'defer'], ['Dismiss', 'dismiss']];
  return [];
}
export type Snapshot = z.infer<typeof snapshotOutput>;
export type Mutation = z.infer<typeof mutationInput>;
export type MutationResult = z.infer<typeof mutationOutput>;
export const snapshot = defineRpc({ name: 'checks.snapshot', input: snapshotInput, output: snapshotOutput });
export const mutate = defineRpc({ name: 'checks.mutate', input: mutationInput, output: mutationOutput });
