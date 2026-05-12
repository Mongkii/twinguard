#!/bin/sh
# TwinGuard one-shot runner.
#
# Detects the OS + architecture, downloads the matching prebuilt binary from
# the latest GitHub Release into a temp directory, runs it, and cleans up.
# Nothing is installed system-wide.
#
# Usage:  curl -fsSL https://raw.githubusercontent.com/Jasperhino/twinguard/main/install.sh | sh

set -eu

REPO="Jasperhino/twinguard"

err() {
    printf 'twinguard: %s\n' "$*" >&2
    exit 1
}

detect_asset() {
    os="$(uname -s)"
    arch="$(uname -m)"

    case "$os" in
        Linux)
            case "$arch" in
                x86_64|amd64) printf 'twinguard-linux-x86_64' ;;
                aarch64|arm64) printf 'twinguard-linux-aarch64' ;;
                *) err "unsupported Linux architecture: $arch" ;;
            esac
            ;;
        Darwin)
            case "$arch" in
                x86_64) printf 'twinguard-macos-x86_64' ;;
                arm64) printf 'twinguard-macos-aarch64' ;;
                *) err "unsupported macOS architecture: $arch" ;;
            esac
            ;;
        *)
            err "unsupported OS: $os — on Windows use the PowerShell installer instead"
            ;;
    esac
}

asset="$(detect_asset)"
url="https://github.com/${REPO}/releases/latest/download/${asset}"

tmp="$(mktemp -d 2>/dev/null || mktemp -d -t twinguard)"
trap 'rm -rf "$tmp"' EXIT INT TERM

bin="$tmp/twinguard"
printf 'Downloading %s ...\n' "$asset" >&2
if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$url" -o "$bin"
elif command -v wget >/dev/null 2>&1; then
    wget -q "$url" -O "$bin"
else
    err "neither curl nor wget is available"
fi

chmod +x "$bin"

# If we were piped from a pipeline (stdin is not a TTY), grab the real TTY for
# the wizard's interactive prompts. Otherwise dialoguer can't read input.
if [ -t 0 ]; then
    "$bin" "$@"
else
    "$bin" "$@" </dev/tty
fi
