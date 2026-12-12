#!/bin/sh
# Builds the suite 5 module of the Worker: examples/azlin-drop-wasm for wasm32-unknown-unknown,
# copied to src/azlin_drop.wasm (src/entry.js imports it). Needs Rust and the wasm32 target:
#
#     rustup target add wasm32-unknown-unknown
#
# The build is made for speed and size together (a Worker has a CPU limit and a size limit):
# optimised, one codegen unit, link-time optimisation, no debug info and no symbols.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}

# The module is given its random bytes and asks for none: the getrandom under crypto-common gets the
# backend that always says "unsupported", so no browser glue (wasm-bindgen) is in the module.
RUSTFLAGS='--cfg getrandom_backend="unsupported"' \
CARGO_PROFILE_RELEASE_OPT_LEVEL=3 \
CARGO_PROFILE_RELEASE_LTO=fat \
CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
CARGO_PROFILE_RELEASE_DEBUG=0 \
CARGO_PROFILE_RELEASE_STRIP=symbols \
    cargo build --manifest-path "$root/Cargo.toml" --locked --release \
        --package azlin-drop-wasm --target wasm32-unknown-unknown

cp "$target/wasm32-unknown-unknown/release/azlin_drop_wasm.wasm" "$here/src/azlin_drop.wasm"
ls -l "$here/src/azlin_drop.wasm"
