#!/bin/sh
# Install the Check CLI and its agent skill on macOS or Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/codesoda/check-cli/main/install.sh | sh
#
# Optional environment variables:
#   CHECK_VERSION      release tag, for example v0.1.0 (default: latest)
#   CHECK_INSTALL_DIR  where to put the binary (default: ~/.local/bin)
#   CHECK_AGENT_NOTE   yes or no, to skip the question about agent instructions
set -eu

REPO=https://github.com/codesoda/check-cli
MARKER='<!-- check-cli -->'

say() { printf '%s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

target() {
    os=$(uname -s)
    arch=$(uname -m)
    case $arch in
        x86_64 | amd64) arch=x86_64 ;;
        arm64 | aarch64) arch=aarch64 ;;
        *) die "no binary for $arch; build from source: cargo install --git $REPO --locked" ;;
    esac
    case $os in
        Darwin)
            # A Rosetta shell reports x86_64 on Apple Silicon.
            if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then arch=aarch64; fi
            say "$arch-apple-darwin"
            ;;
        Linux) say "$arch-unknown-linux-gnu" ;;
        *) die "unsupported system: $os (on Windows use install.ps1)" ;;
    esac
}

latest() {
    url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$REPO/releases/latest") || die "cannot find the latest release"
    case $url in
        */tag/*) say "${url##*/}" ;;
        *) die "cannot find the latest release" ;;
    esac
}

verify() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum -c "$1" >/dev/null
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 -c "$1" >/dev/null
    else
        die "need sha256sum or shasum to verify the download"
    fi
}

install_skill() {
    mkdir -p "$2"
    cp "$1" "$2/SKILL.md"
    say "Installed the skill to $2"
}

# Ask on the terminal, because stdin is the script when piped from curl.
confirm() {
    case ${CHECK_AGENT_NOTE:-} in
        yes) return 0 ;;
        no) return 1 ;;
    esac
    (: </dev/tty >/dev/tty) 2>/dev/null || return 1
    printf '%s [y/N] ' "$1" >/dev/tty
    read -r answer </dev/tty || return 1
    case $answer in
        [yY] | [yY][eE][sS]) return 0 ;;
        *) return 1 ;;
    esac
}

agent_notes() {
    found=
    for file in "$HOME/AGENTS.md" "$HOME/CLAUDE.md" "$HOME/.claude/CLAUDE.md" "$HOME/.codex/AGENTS.md"; do
        [ -f "$file" ] || continue
        found=yes
        if grep -qF -e "$MARKER" "$file"; then
            say "$file already has the Check note"
            continue
        fi
        confirm "Add a short note about Check to $file?" || continue
        cat >>"$file" <<EOF

$MARKER
## Check

Use the \`check\` CLI for questions, approvals, decisions and follow-ups that must outlive the conversation. Follow the \`check\` skill. Run \`check\` from the workspace root.
EOF
        say "Added the note to $file"
    done
    if [ -z "$found" ]; then say "No AGENTS.md or CLAUDE.md found, so no note was added"; fi
}

main() {
    [ -n "${HOME:-}" ] || die "HOME is not set"
    command -v curl >/dev/null 2>&1 || die "curl is required"
    command -v tar >/dev/null 2>&1 || die "tar is required"

    platform=$(target)
    version=${CHECK_VERSION:-$(latest)}
    if [ "$version" = "${CHECK_CURRENT_VERSION:-}" ]; then
        say "Check $version is already the latest release. Use --force to reinstall."
        return 0
    fi
    name=check-$version-$platform
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    trap 'exit 1' INT TERM

    say "Downloading Check $version for $platform"
    for file in "$name.tar.gz" "$name.tar.gz.sha256"; do
        curl -fsSL -o "$tmp/$file" "$REPO/releases/download/$version/$file" || die "cannot download $file"
    done
    (cd "$tmp" && verify "$name.tar.gz.sha256") || die "checksum mismatch"
    tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
    "$tmp/$name/check" --version >/dev/null 2>&1 ||
        die "the binary does not run here (Linux needs glibc 2.35 or later); build from source: cargo install --git $REPO --locked"

    bin=${CHECK_INSTALL_DIR:-$HOME/.local/bin}
    mkdir -p "$bin"
    # Rename into place so that a running check is not disturbed.
    cp "$tmp/$name/check" "$bin/.check.new"
    chmod 755 "$bin/.check.new"
    mv -f "$bin/.check.new" "$bin/check"
    say "Installed $bin/check"

    install_skill "$tmp/$name/SKILL.md" "$HOME/.agents/skills/check"
    for agent in "$HOME/.claude" "$HOME/.codex"; do
        if [ -d "$agent" ]; then install_skill "$tmp/$name/SKILL.md" "$agent/skills/check"; fi
    done

    agent_notes

    case ":$PATH:" in
        *":$bin:"*)
            first=$(command -v check || true)
            if [ "$first" != "$bin/check" ]; then say "Warning: another 'check' comes first on your PATH: $first"; fi
            ;;
        *) say "Add $bin to your PATH, for example: export PATH=\"$bin:\$PATH\"" ;;
    esac
}

# Run only after the whole script has arrived.
main "$@"
