import React from 'react';
import { Text } from 'react-native';
import { type PluginClientContext, type PluginHostProps, useActionScope, useRpc, useWorkspaceLayout } from '@getpaseo/plugin/client';
import { z } from 'zod';
import { mutate, snapshot } from './shared/checks.ts';
import { Checks } from './client/checks.tsx';
import { scopeKey, watchSelection, startSession, type Scope, type ViewState } from './client/session.ts';

function Panel({ hostId, workspaceId, tabId, theme, drafts }: Scope & Pick<PluginHostProps, 'theme'> & {
  drafts: Map<string, string>;
}) {
  const layout = useWorkspaceLayout(workspaceId);
  const read = useRpc(snapshot);
  const write = useRpc(mutate);
  const [state, setState] = React.useState<ViewState>({});

  React.useLayoutEffect(() => watchSelection(layout, tabId, () =>
    startSession({ hostId, workspaceId, tabId }, read, write,
      patch => setState(previous => ({ ...previous, ...patch })))),
  [hostId, workspaceId, tabId, layout, read, write]);

  return <Checks state={state} colors={theme.colors} drafts={drafts} />;
}

export default function contribute(client: PluginClientContext) {
  const removePanel = client.addWorkspacePanel({
    id: 'checks', title: 'Workspace Checks', icon: 'ListChecks', locations: ['explorer'],
    params: z.object({ hostId: z.string(), workspaceId: z.string() }),
    Component({ workspaceId, host, theme, tab, params }) {
      const active = useActionScope('checks') !== null;
      const scope = { hostId: host.id, workspaceId, tabId: tab.id };
      const key = scopeKey(scope);
      // Keep only drafts across surface suspension, never snapshots or live handlers.
      const drafts = React.useMemo(() => new Map<string, string>(), [key]);
      if (!active) return null;
      if (params.hostId !== host.id || params.workspaceId !== workspaceId) {
        return <Text style={{ color: theme.colors.foreground }}>Workspace changed. Open Workspace Checks again.</Text>;
      }
      return <Panel key={key} {...scope} theme={theme} drafts={drafts} />;
    },
  });
  const removeAction = client.addAction({
    id: 'open', title: 'Workspace Checks', context: 'workspace', icon: 'ListChecks',
    run({ workspace, workspaceLayout }) {
      workspaceLayout.open(
        { panelId: 'checks', params: { hostId: workspace.hostId, workspaceId: workspace.id } },
        { placement: { type: 'explorer' }, intent: 'reveal' },
      );
    },
  });
  const removeCommand = client.addCommandCenterItem({ id: 'open-checks', action: 'open' });
  return async () => {
    await removeCommand();
    await removeAction();
    await removePanel();
  };
}
