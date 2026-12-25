# Check

**Your agent has a million-token context window. You don't.**

Questions, decisions, approvals and follow-ups scroll away in a long agent session. Check keeps them in one place that you and your agent share. You answer in a small browser panel. The agent uses the `check` command and reads your answers as JSON lines.

One binary, one JSON file, one [skill](skills/check/SKILL.md). No database, daemon, account or network service.

<p>
  <img src="docs/screenshots/questions.png" width="390" alt="Questions and approvals waiting for you">
  <img src="docs/screenshots/hierarchy.png" width="390" alt="Tree view with parents, dependencies and blocked items">
</p>

Check is not an issue tracker. It holds the working state of the session you are in now. When a follow-up should outlive the session, move it to your issue tracker and record the link. Check also does not orchestrate agents. It describes the work; your prompts decide what happens.

## Install

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/codesoda/check-cli/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/codesoda/check-cli/main/install.ps1 | iex
```

The script downloads the latest release, verifies its checksum and installs:

- `check` to `~/.local/bin`, or `%LOCALAPPDATA%\Programs\check\bin` on Windows, where it also adds that folder to your user `PATH`.
- The skill to `~/.agents/skills/check`, and also under `~/.claude` and `~/.codex` if those folders exist.

It then asks before it adds a short note about Check to each of `~/AGENTS.md`, `~/CLAUDE.md`, `~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md` that exists. The default is no. Without a terminal it adds nothing.

To upgrade later, run `check update`. It replaces the `check` binary you ran, wherever it is, and refreshes the skill. It does not ask about agent notes. A running server or watcher keeps the old version until you restart it.

| Variable | Effect |
|---|---|
| `CHECK_VERSION` | Release tag to install, for example `v0.1.0` |
| `CHECK_INSTALL_DIR` | Folder for the binary |
| `CHECK_AGENT_NOTE` | `yes` or `no` answers the question in advance |
| `CHECK_NO_PATH` | `1` leaves your `PATH` unchanged (Windows) |

Set variables on the shell, not on `curl`: `curl ... | CHECK_AGENT_NOTE=no sh`.

The Linux binaries need glibc 2.35 or later. You can also download an archive from [Releases](https://github.com/codesoda/check-cli/releases), or build from source with Rust 1.89 or later:

```sh
cargo install --git https://github.com/codesoda/check-cli --locked
# or, in a clone
cargo install --path . --locked
```

Check is not published to crates.io.

## Quick start

```sh
P=$(check init "Authentication redesign")          # prints the list prefix
check add "$P" "Which session store?" --type question --assign user --options SQLite,Postgres
check add "$P" "Run the migration tonight?" --type approval --assign user
check open "$P"                                    # browser panel; runs until Ctrl-C
```

## Example: a question, an answer, an event

The agent asks and then watches for your actions:

```console
$ check add 4be1c2 "Which session store?" --type question --assign user --options SQLite,Postgres
[4be1c2-0001] Which session store?
$ check watch 4be1c2 --actor user
```

You click **Postgres** in the browser. The watcher prints one line:

```json
{"seq":3,"at":"2026-12-25T04:32:14.120Z","actor":"user","action":"item.responded","prefix":"4be1c2","id":"4be1c2-0001","data":{"response":"Postgres"}}
```

An answer does not complete the item. The agent does that when it has acted:

```sh
check done 4be1c2-0001 "Use Postgres"
```

<img src="docs/screenshots/answered.png" width="390" alt="An answered question and an approval with a comment">

## Commands

| Command | What it does |
|---|---|
| `check init "Title"` | Creates a list, or returns the prefix of the list with that title |
| `check lists` | Shows each list as `prefix done/total title` |
| `check list [prefix]` | Shows open items |
| `check add <prefix> "Title"` | Adds an item (`--type`, `--assign`, `--parent`, `--depends-on`, `--options`, `--option`, `--detail`) |
| `check show <id>` | Shows one item as JSON, with blockers, dependents and children |
| `check edit <id> "Title"` | Changes the title |
| `check done <id> ["resolution"]` | Completes an item |
| `check reopen <id>` | Reopens it and clears the response and resolution |
| `check comment <id> "Text"` | Adds a comment |
| `check respond <id> "Text"` | Records an answer. The item stays open |
| `check assign <id> <name>` | Sets the assignee |
| `check type <id> <type>` | Sets the type |
| `check types [prefix]` | Counts items by type |
| `check parent <id> <parent-id>` | Sets the parent (`--clear` removes it) |
| `check depend <id> <ids>` | Replaces the dependencies (`--clear` removes them) |
| `check remove <id>` | Removes an item |
| `check clear <prefix>` | Removes every item in a list |
| `check rename <prefix> "Title"` | Renames a list |
| `check archive <prefix>` | Makes a list read-only |
| `check history [prefix-or-id]` | Prints past events as JSON lines (`--since N`) |
| `check watch [prefix-or-id]` | Follows new events as JSON lines (`--since N`) |
| `check open [prefix]` | Starts or reuses this workspace's server and opens the browser |
| `check serve` | Starts the server without opening a browser |
| `check update` | Installs the latest release over this binary and refreshes the skill (also `upgrade`, `--force`) |

Global flags:

- `--file <path>` or `CHECK_FILE`: use another state file.
- `--actor <name>`: who is acting. The default is `agent`. The browser always acts as `user`. On `watch` and `history` it filters by actor.
- `--json`: machine-readable output.

`list` takes `--type`, `--assign`, `--done`, `--all`, `--ready`, `--blocked`, `--tree` and `--group-by type|assignee`. Without a prefix it shows every list that is not archived.

Errors go to stderr with a non-zero exit code. Nothing prompts for input.

Titles, types and assignees are single lines (titles up to 500 characters, types and assignees up to 64). Details, comments, responses and resolutions can have several lines, up to 20,000 characters. An item takes up to 20 options and 100 dependencies.

## Browser panel

The panel is built to sit beside a terminal. Items that wait for you come first, and stay where they are after you answer, until you reload. An item waits for you when it has no response and it is assigned to `user`, or it is an unassigned `question` or `approval`.

You can answer in free text, pick a suggested option, approve or reject, comment, add items, complete and reopen, filter by type and assignee, view the tree, and read the history. Approvals without options get **Approve** and **Reject**. Follow-ups without options get **Do now**, **Create issue**, **Defer** and **Dismiss**. These buttons only record your choice. The agent acts on it.

The page updates by itself. Unsent text, focus, filters and open items stay as they are. Unsent text also survives a reload of the tab.

`check open` looks for a running server for the same state file on ports 7345–7360 and reuses it. Otherwise it starts one in the foreground on the first free port in that range, and fails if all are busy. `check serve --port 7345` fails if the port is busy; `--port 0` picks any free port. Set `CHECK_NO_BROWSER=1` to print the URL without opening a browser.

## Types

A type is any text. Common ones are `item`, `question`, `task`, `followup`, `decision`, `approval`, `concern`, `idea` and `assumption`. There is no registry. Describe your own types in `AGENTS.md`, for example:

```markdown
## Check types
- `spike`: time-boxed research. Resolve it with what you learned.
```

## Relationships

- **Parent** is for grouping. A parent must be in the same list.
- **Dependencies** say what must finish first. They can cross lists.

They are independent. Both reject cycles. An item is *blocked* while any dependency is not completed; a removed dependency stays blocking until you change the list of dependencies. Nothing completes or starts by itself.

## Follow-up triage

At the end of a session, go through open follow-ups and pick one: do it now, create an issue, defer it, or dismiss it. After an issue exists, record it:

```sh
check done 4be1c2-0006 "https://github.com/you/project/issues/12"
```

<img src="docs/screenshots/followups.png" width="390" alt="Follow-up triage buttons">

## Agent skill

The install script installs the skill for you. To do it by hand, copy [`skills/check/SKILL.md`](skills/check/SKILL.md) to your agent's skill directory, for example:

```sh
mkdir -p ~/.agents/skills/check && cp skills/check/SKILL.md ~/.agents/skills/check/
```

## Watching for answers

`check watch` prints each event exactly as it is stored, one per line, and nothing else on stdout. Without `--since` it starts at the present. With `--since N` it first replays everything after event `N`. To resume, pass the last `seq` you processed. It polls every 250 ms. It exits with status 0 on Ctrl-C, SIGTERM or a closed pipe. It exits with an error if the file becomes unreadable or its sequence goes backwards.

A watcher cannot wake an AI model by itself. Your agent tool must support a background command whose output it reads. If it does not, ask it to run `check history <prefix> --since N` at natural checkpoints.

## Storage and workspaces

The current directory is the workspace. State lives in `./.check.json`. Check does not search parent directories. Reading never creates files.

The file holds the current state and the full history, with one sequence number for the whole workspace. Writers take an exclusive lock on `.check.lock` and replace the file atomically. A command gives up after 10 seconds if another process holds the lock. A damaged or newer-version file is reported and left alone.

Add these to `.gitignore` to keep the state private:

```gitignore
.check.json
.check.lock
```

Git merges are not a way to sync this file.

## Security

Check is a local tool for one person on a trusted machine.

- The server listens on loopback only.
- It rejects requests whose `Host` is not `localhost`, `127.0.0.1` or `[::1]` on its port. This stops DNS rebinding.
- Changes need a matching `Origin` and a JSON body, so other websites cannot write. There is no CORS access.
- The page builds its content as text under a strict Content Security Policy.
- It serves only its own embedded assets and the one state file. Request bodies are limited to 128 KiB.

There is **no authentication**. Any program or user on the same machine can read and write through the port. `actor` is a label, not proof of identity, so an approval in Check does not replace your agent tool's permission checks. Do not expose the server through a proxy or tunnel.

## Limitations

- History grows without limit, and every change rewrites the whole file. This suits sessions with hundreds or a few thousand events, not a permanent archive.
- Use a local disk. Locking on network file systems is not reliable.
- The CLI cannot edit detail text, options or comments after the fact.
- There is no config file.
- Release binaries are not code-signed.

## Development and tests

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build --release
```

Browser tests drive the real binary, server and watcher with Playwright. Node is only needed for these tests.

```sh
cargo build --release
cd e2e
npm ci
npx playwright install
npx playwright test                  # Chromium, Firefox and WebKit
npx playwright test --project=chromium
npm run screenshots                  # refresh docs/screenshots
```

Set `CHECK_BIN` to test another binary.

CI also runs the install scripts against the latest release: `sh tests/install/test.sh` on Linux and macOS, and `tests/install/test.ps1` on Windows. The PowerShell test changes your user `PATH`, so it runs only in CI.

## License

[MIT](LICENSE)
