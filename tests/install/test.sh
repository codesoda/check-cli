#!/bin/sh
# Run install.sh against the latest release in a throwaway HOME.
# Needs network access.
set -eu
cd "$(dirname "$0")/../.."

fail() { echo "FAIL: $*" >&2; exit 1; }
notes() { grep -cF '<!-- check-cli -->' "$1" || true; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
unset CHECK_VERSION CHECK_INSTALL_DIR CHECK_AGENT_NOTE

# Without agent folders or a terminal: binary and shared skill only, no edits.
# The script arrives on stdin, as with `curl | sh`.
export HOME="$tmp/plain"
mkdir -p "$HOME"
echo mine >"$HOME/AGENTS.md"
CHECK_AGENT_NOTE=no sh <install.sh
"$HOME/.local/bin/check" --version
[ -s "$HOME/.agents/skills/check/SKILL.md" ] || fail "no shared skill"
[ ! -e "$HOME/.claude" ] || fail "created ~/.claude"
[ ! -e "$HOME/.codex" ] || fail "created ~/.codex"
[ "$(cat "$HOME/AGENTS.md")" = mine ] || fail "edited AGENTS.md"

# With agent folders: skill in each, and one note per file however often it runs.
export HOME="$tmp/agents"
mkdir -p "$HOME/.claude" "$HOME/.codex"
echo mine >"$HOME/AGENTS.md"
echo mine >"$HOME/.claude/CLAUDE.md"
version=$(curl -fsSLI -o /dev/null -w '%{url_effective}' https://github.com/codesoda/check-cli/releases/latest)
for _ in 1 2; do
    CHECK_VERSION=${version##*/} CHECK_AGENT_NOTE=yes CHECK_INSTALL_DIR="$HOME/bin" sh <install.sh
done
"$HOME/bin/check" --version
for root in .agents .claude .codex; do
    [ -s "$HOME/$root/skills/check/SKILL.md" ] || fail "no skill in $root"
done
for file in AGENTS.md .claude/CLAUDE.md; do
    [ "$(notes "$HOME/$file")" = 1 ] || fail "$file has $(notes "$HOME/$file") notes"
    [ "$(head -1 "$HOME/$file")" = mine ] || fail "$file lost its content"
done
[ ! -e "$HOME/CLAUDE.md" ] || fail "created CLAUDE.md"

# A missing release fails and installs nothing.
export HOME="$tmp/missing"
mkdir -p "$HOME"
if CHECK_VERSION=v0.0.0 sh <install.sh; then fail "a missing release succeeded"; fi
[ -z "$(ls -A "$HOME")" ] || fail "a failed install left files"

# `check update` uses the installer built into the binary. It needs a local build.
if [ -n "${CHECK_BUILD:-}" ]; then
    export HOME="$tmp/update"
    mkdir -p "$HOME/bin"
    cp "$CHECK_BUILD" "$HOME/bin/check"
    "$HOME/bin/check" update --force
    cmp -s "$CHECK_BUILD" "$HOME/bin/check" && fail "update did not replace the binary"
    "$HOME/bin/check" --version
    [ -s "$HOME/.agents/skills/check/SKILL.md" ] || fail "update installed no skill"
fi

echo "install.sh: all checks passed"
