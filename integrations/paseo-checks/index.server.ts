import type { PluginServerContext } from '@getpaseo/plugin/server';
import { mutate, snapshot } from './shared/checks.ts';
import { readChecks, submit } from './server/checks.ts';

export default function contribute(server: PluginServerContext) {
  server.handle(snapshot, ({ workspaceId }, { paseo }) =>
    readChecks(workspaceId, id => paseo.workspaces.ref(id).refresh()));
  server.handle(mutate, (input, { paseo }) =>
    submit(input, id => paseo.workspaces.ref(id).refresh()));
  return () => {};
}
