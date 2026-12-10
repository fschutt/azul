#!/bin/sh
# Builds the signature module of the room Worker: examples/azul-room-wasm for wasm32-unknown-unknown,
# copied to the path given as the first argument (default: azul_room.wasm next to this script).
# Needs Rust and the wasm32 target:
#
#     rustup target add wasm32-unknown-unknown
#
# The build is made for speed and size together (a Worker has a CPU limit and a size limit):
# optimised, one codegen unit, link-time optimisation, no debug info and no symbols.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
out=${1:-$here/azul_room.wasm}

# The module draws no random bytes: the getrandom under crypto-common gets the backend that always
# says "unsupported", so no browser glue (wasm-bindgen) is in the module and it imports nothing.
RUSTFLAGS='--cfg getrandom_backend="unsupported"' \
CARGO_PROFILE_RELEASE_OPT_LEVEL=3 \
CARGO_PROFILE_RELEASE_LTO=fat \
CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
CARGO_PROFILE_RELEASE_DEBUG=0 \
CARGO_PROFILE_RELEASE_STRIP=symbols \
    cargo build --manifest-path "$root/Cargo.toml" --locked --release \
        --package azul-room-wasm --target wasm32-unknown-unknown

cp "$target/wasm32-unknown-unknown/release/azul_room_wasm.wasm" "$out"
ls -l "$out"
