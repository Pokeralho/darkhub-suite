#!/bin/bash
# Prepares a Claude Code cloud machine (Ubuntu 24.04) to check the Rust edition of DarkHub for Windows.
# Paste the whole file in the environment: claude.ai/code -> environment -> Setup script. The `cloud` job of
# .github/workflows/rust.yml runs this same file, so a green job means that the environment works.
# It needs, besides the package managers: aka.ms and download.visualstudio.microsoft.com (headers of Windows).
# Nothing here may stop the session from opening: each step says what failed and goes on.
export DEBIAN_FRONTEND=noninteractive XWIN_ARCH=x86_64 PATH="$HOME/.cargo/bin:$PATH"
XWIN=0.25.0
XWIN_SHA=0f09f9df77889309550cf868f38172b3adc103f6509078c1130c145fc3016a85
ROOT=; [ "$(id -u)" = 0 ] || ROOT=sudo

try() { "$@" || echo "cloud-setup: FAILED: $*" >&2; }

packages() { $ROOT apt-get update -qq; try $ROOT apt-get install -y -qq clang clang-tools lld llvm ninja-build; }

rust() {
  command -v rustup >/dev/null || curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal
  try rustup toolchain install stable --profile minimal -c clippy -c rustfmt -t x86_64-pc-windows-msvc
  try rustup default stable
}

xwin() {
  local d; d=$(mktemp -d)
  curl -fsSL -o "$d/x.tar.gz" "https://github.com/rust-cross/cargo-xwin/releases/download/v$XWIN/cargo-xwin-v$XWIN.x86_64-unknown-linux-musl.tar.gz" &&
    echo "$XWIN_SHA  $d/x.tar.gz" | sha256sum -c - && mkdir -p "$HOME/.cargo/bin" && tar -xzf "$d/x.tar.gz" -C "$HOME/.cargo/bin" cargo-xwin
  rm -rf "$d"
}

packages & rust & try xwin & wait
try cargo xwin cache xwin # headers and libraries of Windows
exit 0
