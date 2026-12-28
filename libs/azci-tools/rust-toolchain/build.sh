#!/usr/bin/env bash
# Builds rustc, rustdoc, clippy-driver, rustfmt, cargo-clippy, cargo-fmt and the standard library of wasm32-wasip1 from the source of one Rust release, as
# WebAssembly programs of wasm32-wasip1-threads. usage, in the patched source folder, with wasi-sdk and rust-std unpacked next to it:
#   build.sh llvm | compiler | tools | install     one after the other; `install` writes the tree into $AZCI_STAGE
# A phase that stopped goes on where it was. About 30 GB, and 3 hours with 6 processes ($AZCI_JOBS). Needs python3, cmake, make, gcc, g++, curl, xz.
# The method and most of the patches come from homescoop (Apache-2.0, github.com/ai-ecoverse/homescoop, packages/wasi-rustc) and yukibana-cloud
# (github.com/tothambrus11/yukibana-cloud, light/packs/rust/toolchains/compilers).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC="$PWD"
TOP="$(dirname "$SRC")"
case "$(uname -m)" in aarch64 | arm64) SDK="$TOP/wasi-sdk-34.0-arm64-linux" ;; *) SDK="$TOP/wasi-sdk-34.0-x86_64-linux" ;; esac
S="$SDK/share/wasi-sysroot"
HOST=wasm32-wasip1-threads
NATIVE="$(uname -m)-unknown-linux-gnu"
[ -f "$SRC/x.py" ] && [ -d "$S" ] || { echo "build.sh runs in the source folder of Rust, with $SDK beside it" >&2; exit 1; }

# the programs of the computer that this build starts; the settings of its cargo and its language do not count
for program in python3 cmake make gcc g++ curl xz; do command -v "$program" > /dev/null || { echo "build.sh needs $program" >&2; exit 1; }; done
export CARGO_HOME="$TOP/cargo-home" LC_ALL=C TZ=UTC

cat > "$TOP/config.toml" <<EOF
profile = "compiler"
change-id = "ignore"
[build]
build = "$NATIVE"
host = ["$HOST"]
target = ["$NATIVE", "wasm32-wasip1", "$HOST"]
build-dir = "$TOP/build"
docs = false
compiler-docs = false
extended = false
tools = []
cargo-native-static = true
# The version string is that of the release, without "(built from a source tarball)": the standard libraries that Rust publishes for other targets
# load only into a compiler with the same string (E0514).
description = ""
[rust]
codegen-backends = ["llvm"]
deny-warnings = false
debug = false
debuginfo-level = 0
debuginfo-level-std = 1
incremental = false
remap-debuginfo = true
strip = false
llvm-bitcode-linker = false
llvm-tools = false
[llvm]
static-libstdcpp = true
ninja = false
download-ci-llvm = false
link-shared = false
targets = "WebAssembly;X86;AArch64"
experimental-targets = ""
[target.'wasm32-wasip1']
wasi-root = "$S"
linker = "$SDK/bin/clang"
codegen-backends = ["llvm"]
[target.'$HOST']
wasi-root = "$S"
linker = "$SDK/bin/clang++"
rustflags = ["-Clink-self-contained=no", "-Clink-arg=--sysroot=$S", "-Clink-arg=-pthread", "-Clink-arg=-lc++abi", "-Clink-arg=-ldl",
  "-Clink-arg=-lwasi-emulated-mman", "-Clink-arg=-Wl,--max-memory=4294967296"]
cc = "$SDK/bin/$HOST-clang"
cxx = "$SDK/bin/$HOST-clang++"
ar = "$SDK/bin/ar"
ranlib = "$SDK/bin/ranlib"
codegen-backends = ["llvm"]
[target.'$NATIVE']
cc = "gcc"
EOF
export WASI_SDK_PATH="$SDK" WASI_SYSROOT="$S" RUSTFLAGS_NOT_BOOTSTRAP="" AZ_NO_SCCACHE=1
# rustc asks LLVM about the processor of a target even for `cargo check`: without x86 and aarch64 it stops at `--target x86_64-unknown-linux-gnu`.
# The standard libraries of these targets are those that Rust publishes for the same release. The guest has no linker for them.
export RUSTC_LLVM_ONLY_TARGETS=webassembly,x86,aarch64
export CFLAGS_wasm32_wasip1_threads="--target=$HOST" CXXFLAGS_wasm32_wasip1_threads="--target=$HOST"
# ingest.sh names the compiler of the C rows in CC and AR
unset CC AR NM RANLIB CFLAGS CXXFLAGS RUSTC RUSTFLAGS RUSTC_WRAPPER CARGO_TARGET_DIR RUSTUP_TOOLCHAIN \
  CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS CARGO_TARGET_WASM32_WASIP1_THREADS_RUSTFLAGS || true
X() { ./x.py "$@" -j "${AZCI_JOBS:-5}" --config "$TOP/config.toml"; }

case "${1:-}" in
  llvm) X build src/llvm-project/llvm ;;
  compiler) X build --stage 2 compiler/rustc ;;
  tools) X build --stage 2 clippy rustfmt src/tools/rustdoc ;;
  install)
    OUT="${AZCI_STAGE:?the folder of the tree}"
    # last of all, since every other build makes the folder of the native compiler anew, without this library
    X build --stage 1 library
    # rustc has a path in the guest (/rust/bin/rustc.wasm, which azci puts into RUSTC); the other programs are only commands of the package
    mkdir -p "$OUT/bin" "$OUT/programs" "$OUT/lib/rustlib" "$OUT/share/licenses"
    BIN="$TOP/build/$HOST/stage2/bin"
    "$SDK/bin/llvm-strip" --strip-all -o "$OUT/bin/rustc.wasm" "$BIN/rustc.wasm"
    "$SDK/bin/llvm-strip" --strip-all -o "$OUT/bin/rustdoc.wasm" "$BIN/rustdoc.wasm"
    for c in clippy-driver rustfmt cargo-clippy cargo-fmt; do "$SDK/bin/llvm-strip" --strip-all -o "$OUT/programs/$c.wasm" "$BIN/$c.wasm"; done
    cp -RL "$TOP/build/$NATIVE/stage1/lib/rustlib/wasm32-wasip1" "$OUT/lib/rustlib/wasm32-wasip1"
    for a in wasm32-unknown-unknown x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
      cp -RL "$TOP/rust-std-1.100.1-$a/rust-std-$a/lib/rustlib/$a" "$OUT/lib/rustlib/"
    done
    cp COPYRIGHT LICENSE-MIT LICENSE-APACHE "$HERE/LICENSE-homescoop.txt" "$OUT/share/licenses/"
    cp src/llvm-project/llvm/LICENSE.TXT "$OUT/share/licenses/LICENSE-llvm.txt"
    (cd "$OUT" && find . -type f -name '*.wasm' -exec sha256sum {} +) ;;
  *) echo "usage: build.sh llvm | compiler | tools | install" >&2; exit 2 ;;
esac
echo "build.sh: $1 done"
