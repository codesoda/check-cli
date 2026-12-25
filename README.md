# Check
Shared working memory for humans and agents. One Rust binary, one JSON state file, one embedded browser UI.

## Build
Requires stable Rust (1.85+ recommended) and Cargo with crates.io access.

```sh
cargo build --release
cargo test
cargo install --path .
```

## Example
```sh
P=$(check init 'Authentication redesign')
check add "$P" 'Choose database' --type question --assign user --options SQLite,Postgres
check add "$P" 'Benchmark pooling' --type followup
check open "$P" # foreground server; run in separate terminal or agent background process
check watch "$P" --actor user # JSONL only
```

`check --help` lists commands. State is `.check.json` in the exact current working directory; override with `--file` or `CHECK_FILE`. `.check.lock` is a stable advisory lock. Mutations are atomic replacements. Do not manually edit the file while processes are writing. Ignore these files in Git for private local state. Git merges are not supported as a synchronization mechanism.

`check list` defaults to open items; use `--all`, `--done`, `--type`, `--assign`, `--tree`, `--ready`, `--blocked`. `check history` emits JSONL. `check watch [prefix] --since N` replays events after N and follows new ones; without a cursor it starts at current state. It polls every 250 ms and flushes each event. Actor defaults to agent for mutations; browser mutations use user. `--actor user` filters watch. Actor is attribution, not authentication. `depend` replaces the dependency list; `--clear` removes it. Parent and dependency edges are independent, cycles rejected, removed dependencies remain blocking. Completion is advisory and never cascades. `clear` soft-removes all items, preserving history and counters. Responses do not complete items automatically.

## Browser
`check open [prefix]` starts a foreground loopback server and opens a browser. `check serve --port 7345` starts without opening. Ctrl-C stops it. If the requested port is occupied, open uses an ephemeral port rather than reusing an unknown server. Browser state polls every 500 ms. Respond, comment, choose an option, complete or reopen items. No external network or frontend build. This is a trusted local workspace utility, not a multi-user authenticated service. Do not expose it via a proxy. No TOML config in this version; use flags.

## Agent skill
Install `skills/check/SKILL.md` according to your harness. Background monitor support varies; polling history is the fallback.

## Verification
The included unit and integration tests and GitHub Actions workflow are intended to verify the build. The authoring environment lacked Rust/Cargo and network access; compilation and Rust test execution remain unverified.
