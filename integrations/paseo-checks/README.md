# Workspace Checks for Paseo

Workspace Checks shows the workspace’s Check lists in Paseo’s Explorer, next to Files and Changes. On compact screens, use the Explorer overlay. Chats in the same workspace share checks. Separate worktrees use separate files.

Each item shows its status and assignee. Open items and completed items with unsent drafts appear together in list order. Expand **Completed** to see the other finished items.

If someone completes an item or archives its list, expand the item marked **Unsent draft** to copy your read-only text. Choose **Discard draft** to clear the local draft without changing Check. A completed item then moves into **Completed**. Blank drafts and drafts containing only control characters do not keep items visible.

Choose a response option, type a response, or post a comment. Responding does not complete an item. The panel does not create, complete, reopen, or edit items. Use the Check CLI for those actions.

## Requirements

- Paseo desktop and daemon v0.22.4.
- Check v0.1.1 installed on the daemon’s machine.
- Paseo plugins enabled on that daemon. Plugins are trusted, unsandboxed code; review the source before installing it.

## Install

Set `CHECK_PASEO_EXECUTABLE` in the daemon’s startup environment to the absolute path of a trusted Check executable, such as `/home/you/.local/bin/check`. Setting it in a chat shell or only for `paseo plugin install` does not configure a running daemon. Restart the daemon through its normal launcher after updating its environment.

With plugins enabled on the daemon, install this directory using its absolute path on the daemon’s machine:

```sh
paseo plugin install /absolute/path/to/check-cli/integrations/paseo-checks
paseo plugin ls paseo-checks
```

For a daemon on another machine, the plugin directory and Check executable must be accessible on that machine. Do not pass a path that exists only on the desktop client. See [Paseo’s plugin CLI reference](https://github.com/getpaseo/paseo/blob/c0accf5796c054f3c5a7efb20db2e85ea9af049e/public-docs/reference/plugins.md#cli-reference) for host selection and plugin settings.

In a workspace, run **Workspace Checks** from the command center to open the tab. The plugin reads `.check.json` at that workspace’s root. It does not use `CHECK_FILE`, CLI overrides, or the current directory of an agent’s shell. A missing file is an empty workspace; opening the panel does not create Check state.

If the panel is empty but the CLI shows items, run `check --file /absolute/workspace/root/.check.json lists` with the path to the workspace opened in Paseo. If Paseo says Check is not configured or cannot find the executable, verify `CHECK_PASEO_EXECUTABLE` in the daemon launcher’s environment, not in the workspace terminal.

To remove the panel, run `paseo plugin remove paseo-checks` against the daemon where you installed it. Removing the plugin does not remove your Check items.

## Refresh and writes

The panel refreshes about once per second while Paseo reports the Explorer open and the tab selected. A workspace that Paseo retains off screen can still report those states and keep polling. Read errors back off. The panel does not automatically repeat a write.

If a submission’s outcome is unknown, refresh and inspect the item before deciding whether to submit again. A request already queued by Paseo can finish in its original workspace after you navigate away. Check records panel actions as `user`; this is an audit label, not proof of identity.

The plugin rereads the item before writing, but Check does not provide an atomic compare-and-set operation. Another client can update the item between the read and the write. Path and lock checks are a preflight, not protection against concurrent changes by an untrusted local process.

## Development

Use Node.js 24 and Check v0.1.1. From this directory:

```sh
npm ci --ignore-scripts
npm run typecheck
CHECK_PASEO_EXECUTABLE="$(command -v check)" npm test
npm pack --dry-run
```
