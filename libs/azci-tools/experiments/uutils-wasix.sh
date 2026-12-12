#!/usr/bin/env bash
# uutils-wasix.sh: what is the coreutils package we use, and can we build the current uutils
# coreutils, findutils (find, xargs) and diffutils (diff) for WASIX? For a Linux runner:
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/uutils-wasix.sh' \
#       --artifacts 'azci-out/uutils/files/*.wasm'
set -uo pipefail
REPO="$PWD"
T="$REPO/azci-out/uutils"
SRC="${RUNNER_TEMP:-$HOME}/azci-uutils"
mkdir -p "$T/files" "$T/data/sub" "$T/wasmer" "$T/wasixcc/dl" "$T/wasixcc/bin"
export GITHUB_TOKEN="${GH_TOKEN:-}"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }
get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer" PATH="$T/wasmer/bin:$PATH"

echo "=================== the package in tools.json today"
url="$(python3 -c 'import json; print(next(t["url"] for t in json.load(open("libs/azci-tools/tools.json"))["tools"] if t["name"] == "coreutils"))')"
get "$T/packaged.webc" "$url"
for util in ls sha256sum sort; do wasmer run "$T/packaged.webc" --entrypoint $util -- --version 2>&1 | head -n 1; done

sudo apt-get install -y -qq lld >/dev/null 2>&1
cargo install cargo-wasix --version 0.1.34 --locked >/dev/null 2>&1
cargo wasix download-toolchain "v2026-09-18.1+rust-1.97" >/dev/null 2>&1
get "$T/wasixcc.tar.gz" https://github.com/wasix-org/wasixcc/releases/download/v0.4.7/wasixcc-x86_64-unknown-linux-gnu.tar.gz
echo "d39db81b6b76d9567e0f61955f390b8586d932ab683816989e23305f27099c2f  $T/wasixcc.tar.gz" | sha256sum -c - || exit 1
tar -xzf "$T/wasixcc.tar.gz" -C "$T/wasixcc/dl"
"$(find "$T/wasixcc/dl" -type f -name wasixccenv | head -n 1)" install-executables "$T/wasixcc/bin" >/dev/null
"$T/wasixcc/bin/wasixccenv" download-all >/dev/null 2>&1 || echo "wasixccenv download-all failed"
unset GITHUB_TOKEN GH_TOKEN

set_aside() { local f; for f in "$1/rust-toolchain.toml" "$1/rust-toolchain"; do [ -e "$f" ] && mv -f "$f" "$f.off"; done; return 0; }

# build <repo> <tag> <binary> [cargo args]: first `cargo wasix` (WASIX registry and its patched
# crates); if that fails, plain cargo with the WASIX rustc.
build() {
  # outside our repository: inside it, cargo takes a clone for a member of our workspace
  local repo="$1" tag="$2" bin="$3" src="$SRC/$1" how=""
  shift 3
  echo "=================== $repo $tag"
  git clone -q --depth 1 --branch "$tag" "https://github.com/uutils/$repo" "$src" || return
  set_aside "$src" # in this throwaway clone: use the WASIX rustc, not the project's pin
  if (cd "$src" && cargo wasix build --release "$@") >"$T/$repo-wasix.log" 2>&1; then
    how="cargo wasix"
  else
    echo "cargo wasix failed:"
    grep -E '^error' -A6 "$T/$repo-wasix.log" | head -n 24 | cut -c1-220
    (cd "$src" && git checkout -q -- .) && set_aside "$src"
    if (cd "$src" && RUSTC="$(rustup which --toolchain wasix rustc)" RUSTC_BOOTSTRAP=1 \
      CC_wasm32_wasmer_wasi="$T/wasixcc/bin/wasixcc" AR_wasm32_wasmer_wasi="$T/wasixcc/bin/wasixar" \
      CARGO_TARGET_WASM32_WASMER_WASI_RUSTFLAGS='--cfg target_env="p1" -Aexplicit_builtin_cfgs_in_flags' \
      cargo +stable build --release --target wasm32-wasmer-wasi --keep-going "$@") >"$T/$repo-plain.log" 2>&1; then
      how="plain cargo"
    else
      echo "plain cargo failed:"
      grep -E '^error|could not compile' "$T/$repo-plain.log" | sort | uniq -c | head -n 15 | cut -c1-220
      grep -E '^error' -A10 "$T/$repo-plain.log" | head -n 40 | cut -c1-220
      echo "RESULT | $repo | build | FAIL"
      return 1
    fi
  fi
  local wasm
  wasm="$(find "$src/target" -path '*wasm32*release*' -name "$bin*.wasm" ! -name '*.rustc.wasm' ! -name '*.wasi.wasm' | head -n 1)"
  cp "$wasm" "$T/files/$bin.wasm" && echo "RESULT | $repo | build ($how) | ok | $(stat -c %s "$T/files/$bin.wasm") bytes | sha256 $(sha256sum "$T/files/$bin.wasm" | cut -d' ' -f1)"
}

# check <label> <expected text> <module> <args...>: under wasmer, with the test data at /data.
check() {
  local label="$1" expect="$2" module="$3" out code
  shift 3
  out="$(timeout 120 wasmer run "$T/files/$module.wasm" --volume "$T/data:/data" -- "$@" 2>&1)"
  code=$?
  if grep -qF -- "$expect" <<<"$out"; then
    echo "RESULT | $label | ok"
  else
    echo "RESULT | $label | FAIL | exit $code: $(head -n 3 <<<"$out" | tr '\n' ' ' | cut -c1-220)"
  fi
}
printf 'one\ntwo\n' >"$T/data/a.txt"
printf 'one\nthree\n' >"$T/data/b.txt"
printf 'hello' >"$T/data/sub/c.rs"

if build coreutils 0.13.0 coreutils --no-default-features --features feat_wasm; then
  check "coreutils --version" "0.13.0" coreutils --version
  wasmer run "$T/files/coreutils.wasm" -- --list 2>/dev/null | tr '\n' ' ' | head -c 700; echo
  check "echo" "ok 42" coreutils echo ok 42
  check "cat" "two" coreutils cat /data/a.txt
  check "sort -r" "two" coreutils sort -r /data/a.txt
  check "sha256sum" "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824" coreutils sha256sum /data/sub/c.rs
  check "ls" "a.txt" coreutils ls /data
  check "cp then cat" "two" coreutils cp /data/a.txt /data/copy.txt
  check "cat the copy" "two" coreutils cat /data/copy.txt
  check "wc -l" "2" coreutils wc -l /data/a.txt
fi
if build findutils 0.11.0 find; then
  cp "$(find "$SRC/findutils/target" -path '*wasm32*release*' -name 'xargs*.wasm' ! -name '*.rustc.wasm' ! -name '*.wasi.wasm' | head -n 1)" "$T/files/xargs.wasm"
  check "find -name" "/data/sub/c.rs" find /data -name '*.rs'
  check "find -type d" "/data/sub" find /data -type d
  check "xargs --version" "xargs" xargs --version
fi
if build diffutils v0.6.0 diffutils; then
  check "diff" "three" diffutils diff /data/a.txt /data/b.txt
  check "cmp" "differ" diffutils cmp /data/a.txt /data/b.txt
fi
