#!/usr/bin/env bash
# build.sh [fetch]: the build line of the row `wasmer` of ../tools.json. ingest.sh calls it in the patched source, with CARGO_TARGET_DIR set: first with
# `fetch`, which loads V8 and the crates and compares them with their digests, then without a word and without a network, which builds.
#
#   AZCI_TARGET    x86_64-unknown-linux-gnu, aarch64-unknown-linux-gnu or aarch64-apple-darwin; without it: this computer
#   AZCI_SYSROOTS  the folder that sysroot.py made: the engine for Linux then runs with glibc 2.35 or newer, and one computer of
#                  either processor builds it for both. Without it the compiler and the libraries of this computer are used, and only its own processor is built:
#                  that is for tries, because the engine then runs only on systems as new as this one. upload.py takes only the engine
#                  that tools.json pins, and that one is built with AZCI_SYSROOTS.
#
# The compiler is Cranelift. The two others of Wasmer, Singlepass and LLVM, have a licence of their own (BUSL-1.1): only sponsors of Wasmer may use
# them in production. The build ends with an error when cargo would link one of them.
#
# The program comes to $CARGO_TARGET_DIR/release/wasmer. N-API (node) is in it on Linux for both processors: V8 is the library that Wasmer
# publishes, fetched here by its SHA-256 (the build script of wasmer-napi would take what the address gives, and knows none for ARM Linux).
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../fetch.sh"
die() { printf 'engine/build.sh: %s\n' "$*" >&2; exit 2; }
case "$*" in "" | fetch) ;; *) die "usage: build.sh [fetch]" ;; esac
[ -n "${CARGO_TARGET_DIR:-}" ] && [ -f lib/cli/Cargo.toml ] || die "ingest.sh wasmer calls this in the source of the engine"
own="$(rustc -vV | sed -n 's/^host: //p')"
target="${AZCI_TARGET:-$own}"
features=cranelift,wasm-c-api
v8=
case "$target" in
  x86_64-unknown-linux-gnu) v8="11.9.7/v8-linux-amd64.tar.xz 54e19938a034ee77888b10cf27704b19e317dfbfe8f68d7a5f8ad8968fe731ba" ;;
  aarch64-unknown-linux-gnu) v8="11.9.9/v8-linux-arm64.tar.xz 7c9643893cff65b8f9086e6288c56120521b638456d0674008d9b782523e32b6" ;;
  aarch64-apple-darwin) v8="11.9.7/v8-darwin-aarch64.tar.xz 564d32b3a3231d26bc1a377b5cdd098f8832c4e454d323fb84499893510d7aae" ;;
  *) die "no engine is made for $target" ;;
esac

read -r asset want <<< "$v8"
folder="$CARGO_TARGET_DIR/v8/${want:0:16}"
if [ ! -d "$folder" ]; then
  [ "$*" = fetch ] || die "V8 is not here: run build.sh fetch first"
  mkdir -p "$CARGO_TARGET_DIR/v8"
  archive="$folder.tar.xz"
  fetch "https://github.com/wasmerio/v8-custom-builds/releases/download/$asset" "$want" "$archive" || die "no V8 for $target"
  part="$(mktemp -d "$CARGO_TARGET_DIR/v8/part.XXXXXX")"
  tar -xf "$archive" -C "$part"
  mv "$part" "$folder"
fi
library="$folder/lib/libv8.a"
[ -f "$library" ] && [ -f "$folder/include/v8.h" ] || die "$asset has no lib/libv8.a or no include/v8.h"
if [ "$*" = fetch ]; then
  exec cargo fetch --locked --manifest-path lib/cli/Cargo.toml
fi
export NAPI_V8_INCLUDE_DIR="$folder/include" NAPI_V8_LIBRARY="$library"
[ "$target" != aarch64-apple-darwin ] || export NAPI_V8_EXTRA_LIBS=/System/Library/Frameworks/CoreFoundation.framework

if [ -n "${AZCI_SYSROOTS:-}" ]; then
  cpu="${target%%-*}"
  bin="$(cd "$AZCI_SYSROOTS" && pwd)/bin"
  [ -x "$bin/$cpu-clang" ] || die "$AZCI_SYSROOTS has no compiler for $target: run engine/sysroot.py"
  under="${target//-/_}"
  upper="$(printf '%s' "$under" | tr '[:lower:]' '[:upper:]')"
  export "CC_$under=$bin/$cpu-clang" "CXX_$under=$bin/$cpu-clang++" "AR_$under=llvm-ar" "CARGO_TARGET_${upper}_LINKER=$bin/$cpu-clang"
  command -v llvm-ar > /dev/null || export "AR_$under=ar"
elif [ "$target" != "$own" ]; then
  die "$target on $own needs AZCI_SYSROOTS"
elif [ "$target" != aarch64-apple-darwin ]; then
  echo "engine/build.sh: no AZCI_SYSROOTS: this engine is for tries, and runs only on systems as new as this one" >&2
fi
# V8 for ARM calls the atomics library of gcc; taken into the program, so no server needs a package for it
if [ "$target" = aarch64-unknown-linux-gnu ]; then
  compiler="CC_aarch64_unknown_linux_gnu"
  atomic="$("${!compiler:-cc}" -print-file-name=libatomic.a)"
  [ -f "$atomic" ] || die "no libatomic.a for ARM (package libgcc-12-dev or newer)"
  export NAPI_V8_EXTRA_LIBS="$atomic"
fi
chosen=(--locked --target "$target" --manifest-path lib/cli/Cargo.toml --features "$features,napi-v8")
linked="$(cargo tree "${chosen[@]}" --package wasmer-cli --edges normal,build --prefix none --format '{p}')" || die "cargo does not say what it would link"
case "$linked" in
  *wasmer-compiler-singlepass\ * | *wasmer-compiler-llvm\ *) die "Singlepass or LLVM would be in this engine: only sponsors of Wasmer may use them in production" ;;
  *wasmer-compiler-cranelift\ *) ;;
  *) die "no compiler would be in this engine" ;;
esac
cargo build --release "${chosen[@]}" --bin wasmer
mkdir -p "$CARGO_TARGET_DIR/release"
cp "$CARGO_TARGET_DIR/$target/release/wasmer" "$CARGO_TARGET_DIR/release/wasmer"
