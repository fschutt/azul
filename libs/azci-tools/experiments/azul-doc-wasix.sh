#!/usr/bin/env bash
# azul-doc-wasix.sh: build azul-doc (our codegen) for WASIX, then run it under wasmer.
#
# `cargo wasix` cannot: it swaps crates.io for the WASIX registry, which has no build of the
# getrandom 0.2.17 in our Cargo.lock. So this uses plain cargo with the WASIX rustc, and our
# lock file stays as it is. For a Linux x86_64 runner:
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/azul-doc-wasix.sh'
set -uo pipefail
REPO="$PWD"
T="$REPO/azci-out/azul-doc"
mkdir -p "$T/wasixcc/dl" "$T/wasixcc/bin" "$T/wasmer"
export GITHUB_TOKEN="${GH_TOKEN:-}"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }

# The WASIX toolchain ships no linker for the host's build scripts; the system's lld serves.
sudo apt-get install -y -qq lld >/dev/null
cargo install cargo-wasix --version 0.1.34 --locked >/dev/null 2>&1
cargo wasix download-toolchain "v2026-09-18.1+rust-1.97" >/dev/null 2>&1
get "$T/wasixcc.tar.gz" https://github.com/wasix-org/wasixcc/releases/download/v0.4.7/wasixcc-x86_64-unknown-linux-gnu.tar.gz
echo "d39db81b6b76d9567e0f61955f390b8586d932ab683816989e23305f27099c2f  $T/wasixcc.tar.gz" | sha256sum -c - || exit 1
tar -xzf "$T/wasixcc.tar.gz" -C "$T/wasixcc/dl"
"$(find "$T/wasixcc/dl" -type f -name wasixccenv | head -n 1)" install-executables "$T/wasixcc/bin" >/dev/null
"$T/wasixcc/bin/wasixccenv" download-all >/dev/null 2>&1 || echo "wasixccenv download-all failed"

# Four more things in the way, none needs a change in the repository:
# 1. getrandom 0.3 and 0.4 know WASI by target_env "p1"/"p2"; wasm32-wasmer-wasi sets none.
# 2. The WASIX rustc is 1.97, our pin is 1.100: Result::map_or_default was not stable yet.
# 3. The `open` crate (opens a browser) has no arm for WASI: it gets the one of Haiku, in the
#    runner's copy of the crate.
# 4. rust-fontconfig also builds a cdylib, which WASIX cannot link (no scrt1.o): rlib only.
cargo metadata --format-version 1 >/dev/null # unpacks the crates (no --filter-platform: the host rustc does not know the target)
ls -d "$HOME"/.cargo/registry/src/*/open-5.* "$HOME"/.cargo/registry/src/*/rust-fontconfig-5.* || exit 1
sed -i 's/target_os = "haiku"/any(target_os = "haiku", target_os = "wasi")/g' "$HOME"/.cargo/registry/src/*/open-5.*/src/lib.rs
python3 - "$HOME"/.cargo/registry/src/*/rust-fontconfig-5.*/Cargo.toml <<'PY'
import re, sys
for p in sys.argv[1:]:
    s = re.sub(r'crate-type\s*=\s*\[[^\]]*\]', 'crate-type = ["rlib"]', open(p).read())
    open(p, "w").write(s)
PY
export RUSTC_BOOTSTRAP=1
export CARGO_TARGET_WASM32_WASMER_WASI_RUSTFLAGS='--cfg target_env="p1" -Aexplicit_builtin_cfgs_in_flags -Zcrate-attr=feature(result_option_map_or_default)'

echo "=== build"
RUSTC="$(rustup which --toolchain wasix rustc)" \
CC_wasm32_wasmer_wasi="$T/wasixcc/bin/wasixcc" AR_wasm32_wasmer_wasi="$T/wasixcc/bin/wasixar" \
  cargo build --release --target wasm32-wasmer-wasi -p azul-doc --keep-going 2>"$T/build.log"
code=$?
if [ $code -ne 0 ]; then
  echo "build failed ($code). The errors:"
  grep -E '^error|could not compile' "$T/build.log" | sort | uniq -c | sort -rn | head -30
  # each error with its first lines, once per message
  awk '/^error/ { if (!seen[$0]++ && n++ < 8) p = 14 } p > 0 { print; p-- }' "$T/build.log" | cut -c1-300
  exit 1
fi
WASM="$(find "$REPO/target/wasm32-wasmer-wasi/release" -maxdepth 4 -name 'azul-doc*.wasm' ! -name '*.rustc.wasm' | head -n 1)"
ls -l "$WASM"

echo "=== run"
get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer"
unset GITHUB_TOKEN GH_TOKEN
# It finds the repository through the path it was compiled in, so mount it there.
timeout 900 "$T/wasmer/bin/wasmer" run "$WASM" --volume "$REPO:$REPO" --cwd "$REPO" -- codegen all >"$T/run.log" 2>&1
echo "codegen all under wasmer: exit $?"
tail -n 30 "$T/run.log" | cut -c1-250
ls "$REPO/target/codegen" 2>/dev/null | head
find "$REPO/target/codegen" -type f 2>/dev/null | wc -l
