#!/usr/bin/env bash
# Builds cargo of one Rust release as a WebAssembly program of wasm32-wasip1-threads. usage, in the patched source folder of Rust, with wasi-sdk unpacked
# next to it: cargo.sh       (writes cargo.wasm into the source folder; 10 minutes)
# The compiler is the official native rustc of the release; the standard library is built from the patched source, which starts programs on a WASIX host.
# The patches of cargo and of its crates come from homescoop (Apache-2.0, github.com/ai-ecoverse/homescoop, packages/wasi-cargo), moved to the folders of
# this release; processes go through std in place of its crate wasix-command.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC="$PWD"
TOP="$(dirname "$SRC")"
case "$(uname -m)" in aarch64 | arm64) SDK="$TOP/wasi-sdk-34.0-arm64-linux" ;; *) SDK="$TOP/wasi-sdk-34.0-x86_64-linux" ;; esac
S="$SDK/share/wasi-sysroot"
HOST=wasm32-wasip1-threads
RUST=1.100.1
export RUSTUP_TOOLCHAIN="$RUST"
[ "$(rustc -V)" = "rustc $RUST (20ddd0171 2026-11-25)" ] || { echo "cargo.sh needs the official rustc $RUST" >&2; exit 1; }
# a crate that a patch changed no longer has the checksum of the vendored one: cargo takes it as a folder of the workspace
C="$SRC/src/tools/cargo"
mkdir -p "$C/wasi" "$C/.cargo"
for spec in git2:0.21.0 home:0.5.12 filetime:0.2.29 tar:0.4.46 jobserver:0.1.34; do
  [ -d "$C/wasi/${spec%%:*}" ] && continue
  cp -R "$SRC/vendor/${spec%%:*}-${spec##*:}" "$C/wasi/${spec%%:*}"
  rm "$C/wasi/${spec%%:*}/.cargo-checksum.json"
done
sed "s|^directory = .*|directory = \"$SRC/vendor\"|" "$SRC/.cargo/config.toml" > "$C/.cargo/config.toml"
builtins="$SDK/lib/clang/23/lib/wasm32-unknown-wasip1-threads/libclang_rt.builtins.a"
unset CC AR NM RANLIB CFLAGS CXXFLAGS RUSTC RUSTFLAGS RUSTC_WRAPPER CARGO_TARGET_DIR || true
export RUSTC_BOOTSTRAP=1 CARGO_INCREMENTAL=0 AZ_NO_SCCACHE=1 __CARGO_TESTS_ONLY_SRC_ROOT="$SRC/library"
export WASI_SDK_PATH="$SDK" CC_wasm32_wasip1_threads="$HERE/cargo/wasi-compat/clang" AR_wasm32_wasip1_threads="$SDK/bin/llvm-ar"
export CFLAGS_wasm32_wasip1_threads="--target=$HOST --sysroot=$S -pthread -ffile-prefix-map=$TOP=/build"
export CARGO_TARGET_WASM32_WASIP1_THREADS_LINKER="$SDK/bin/clang"
export CARGO_TARGET_WASM32_WASIP1_THREADS_RUSTFLAGS="-C link-self-contained=no -C link-arg=--sysroot=$S -C link-arg=-pthread -C link-arg=$builtins \
-C link-arg=-lwasi-emulated-mman -C link-arg=-lwasi-emulated-getpid -C link-arg=-Wl,--max-memory=4294967296 -C link-arg=-Wl,--initial-memory=67108864 \
--remap-path-prefix=$TOP=/build"
export CFG_RELEASE="$RUST" CFG_RELEASE_CHANNEL=stable GIT_CEILING_DIRECTORIES="$TOP"
(cd "$C" && cargo build --release --locked --offline -Zbuild-std=std,panic_abort --target "$HOST" --target-dir "$TOP/build-cargo" -p cargo --bin cargo \
  --no-default-features -j "${AZCI_JOBS:-5}")
"$SDK/bin/llvm-strip" --strip-all -o "$SRC/cargo.wasm" "$TOP/build-cargo/$HOST/release/cargo.wasm"
sha256sum "$SRC/cargo.wasm"
echo "cargo.sh: done"
