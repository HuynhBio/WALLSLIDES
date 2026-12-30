#!/usr/bin/env sh
# Builds the sub-100KB WallSlides Linux x86_64 GNU release binary using Rust Nightly + build-std.
# Keeps nightly -Z flags strictly outside .cargo/config.toml so stable `cargo check`/`cargo test` stay clean.
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(dirname -- "${SCRIPT_DIR}")"
cd "${REPO_ROOT}"

TOOLCHAIN="${TOOLCHAIN:-nightly}"
TARGET="x86_64-unknown-linux-gnu"
MAX_BYTES=102400

# Ensure ~/.cargo/bin is on PATH so rustup is discovered even when system /usr/bin/cargo exists.
if [ -d "${HOME:-}/.cargo/bin" ]; then
    PATH="${HOME}/.cargo/bin:${PATH}"
    export PATH
fi

if ! command -v rustup >/dev/null 2>&1; then
    echo "ERROR: 'rustup' is required for nightly -Z build-std (system /usr/bin/cargo does not support +nightly)." >&2
    echo "Install rustup, then install nightly + rust-src:" >&2
    echo "  Arch/Manjaro: sudo pacman -S rustup && rustup toolchain install nightly --component rust-src" >&2
    echo "  Other Linux:  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh && rustup toolchain install nightly --component rust-src" >&2
    exit 1
fi

if ! rustup toolchain list | grep -q "^${TOOLCHAIN}"; then
    echo "Installing Rust ${TOOLCHAIN} toolchain with rust-src..."
    rustup toolchain install "${TOOLCHAIN}" --component rust-src
fi

SYSROOT="$(rustup run "${TOOLCHAIN}" rustc --print sysroot)"
if [ ! -f "${SYSROOT}/lib/rustlib/src/rust/library/Cargo.lock" ]; then
    echo "Installing rust-src component for ${TOOLCHAIN}..."
    rustup component add rust-src --toolchain "${TOOLCHAIN}"
fi

export RUSTFLAGS="-C target-feature=-crt-static -C force-unwind-tables=no -C link-arg=-Wl,--gc-sections -C link-arg=-Wl,--as-needed -C link-arg=-Wl,--build-id=none -C link-arg=-Wl,-z,noseparate-code -C link-arg=-Wl,--strip-all -Z unstable-options -C panic=immediate-abort"

# Invoke via `rustup run` so nightly works even if /usr/bin/cargo precedes ~/.cargo/bin in PATH.
rustup run "${TOOLCHAIN}" cargo build --release \
    -Z build-std=std,panic_abort \
    -Z build-std-features=optimize_for_size \
    --target "${TARGET}"

BIN="target/${TARGET}/release/wallslides"
SIZE="$(wc -c < "${BIN}" | tr -d ' ')"
SIZE_KB="$(awk "BEGIN { printf \"%.1f\", ${SIZE} / 1024 }")"
echo "Built ${REPO_ROOT}/${BIN}: ${SIZE} bytes (${SIZE_KB} KB)"

if [ "${SIZE}" -ge "${MAX_BYTES}" ]; then
    echo "ERROR: binary size (${SIZE} bytes) exceeded the 100 KB (${MAX_BYTES} bytes) budget!" >&2
    exit 1
fi
