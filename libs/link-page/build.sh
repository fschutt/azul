#!/bin/sh
# Makes the site: the files of page/ and the module link_page.wasm, in the folder OUT.
#
#     libs/link-page/build.sh OUT [HOST [STORAGE]]
#     azproxy package OUT shared-files.sdt      # or put OUT on any web server
#
# The links of a storage are /l/ID, and a web server without azproxy.json has to answer them with link.html. Their files come
# over a WebSocket of the same host, /_azl/storage. Where there is none, the page opens the link in AzDrive.
#
# HOST is where the page will be (open.azlin.io). It shows files of other people: nothing else belongs on that host.
# STORAGE is where the files may come from (https://*.azlin.io), so that nobody shows files of another storage under your
# name.
#
# Needs Rust with the target wasm32-unknown-unknown (rustup target add wasm32-unknown-unknown) and a clang that knows
# wasm32 (the zstd of libs/compress is written in C).
set -eu
export LC_ALL=C   # `[0-9]` below is the ten digits only; in en_US.UTF-8 bash takes the digits of other writings too

out=${1:?usage: build.sh OUT [HOST [STORAGE]]}
host=${2:-open.azlin.io}
storage=${3:-https://*.azlin.io}
case "$host$storage" in *[!A-Za-z0-9.:/*-]*) echo "build.sh: HOST and STORAGE have letters, digits and .:/*- only" >&2; exit 2 ;; esac
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}

# The module has no random source and imports nothing: the getrandom under crypto-common gets the backend that always
# says "unsupported".
RUSTFLAGS='--cfg getrandom_backend="unsupported"' \
CARGO_PROFILE_RELEASE_OPT_LEVEL=3 \
CARGO_PROFILE_RELEASE_LTO=fat \
CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
CARGO_PROFILE_RELEASE_DEBUG=0 \
CARGO_PROFILE_RELEASE_PANIC=abort \
CARGO_PROFILE_RELEASE_STRIP=symbols \
    cargo build --manifest-path "$root/Cargo.toml" --locked --release --package azlin-link-page --lib --target wasm32-unknown-unknown

mkdir -p "$out"
for file in azproxy.json index.html page.css page.js worker.js; do
    sed -e "s|open\.azlin\.io|$host|" -e "s|https://\*\.azlin\.io|$storage|" "$here/page/$file" > "$out/$file"
done
# The same page at /l/ID and /r/ID, one folder further down.
sed -e 's|href="page\.css"|href="../page.css"|' -e 's|src="page\.js"|src="../page.js"|' "$out/index.html" > "$out/link.html"
cp "$target/wasm32-unknown-unknown/release/azlin_link_page.wasm" "$out/link_page.wasm"
ls -l "$out"
