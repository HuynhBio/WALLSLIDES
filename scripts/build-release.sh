#!/usr/bin/env sh
# Builds the sub-100KB WallSlides Linux x86_64 GNU release binary using Rust Nightly + build-std.
# Keeps nightly -Z flags strictly outside .cargo/config.toml so stable `cargo check`/`cargo test` stay clean.
set -eu

TOOLCHAIN="${TOOLCHAIN:-nightly}"
TARGET="x86_64-unknown-linux-gnu"
MAX_BYTES=102400

export RUSTFLAGS="-C target-feature=-crt-static -C link-arg=-Wl,--gc-sections -C link-arg=-Wl,--as-needed -C link-arg=-Wl,--build-id=none -Z unstable-options -C panic=immediate-abort"

cargo "+${TOOLCHAIN}" build --release \
    -Z build-std=std,panic_abort \
    -Z build-std-features=optimize_for_size \
    --target "${TARGET}"

BIN="target/${TARGET}/release/wallslides"
SIZE="$(wc -c < "${BIN}" | tr -d ' ')"
echo "Built ${BIN}: ${SIZE} bytes"

if [ "${SIZE}" -ge "${MAX_BYTES}" ]; then
    echo "ERROR: binary size (${SIZE} bytes) exceeded the 100 KB (${MAX_BYTES} bytes) budget!" >&2
    exit 1
fi

