#!/usr/bin/env bash
# grit-wasix.sh: grit (a Rust rewrite of git) as our git for WASM. Builds it for WASIX, then
# runs the git commands our CI calls beside real git (grit-compare.py). Everything happens in
# scratch copies: grit's author warns that it may corrupt data.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/grit-wasix.sh' \
#       --artifacts $'azci-out/grit/grit.wasm\nazci-out/grit/*.patch'
# GRIT_REPO, GRIT_REV, GRIT_PACKAGE and GRIT_BIN pick the version (the defaults are in this file).
# Patches for a version are in libs/azci-tools/grit-patches/<first 8 characters of its commit>/.
set -uo pipefail
REPO="$PWD"
GRIT_REPO="${GRIT_REPO:-https://github.com/gitbutlerapp/grit}"
GRIT_REV="${GRIT_REV:-119389db}"
GRIT_PACKAGE="${GRIT_PACKAGE:-grit-git}"
GRIT_BIN="${GRIT_BIN:-grit-git}"
export WASMER_RUN="${WASMER_RUN:-48628373793}" # the run that built our patched Wasmer
OUT="$REPO/azci-out/grit"
S="${RUNNER_TEMP:-$HOME}/azci-grit" # outside our repository, or cargo takes it for a member
mkdir -p "$OUT" "$S"
# GRIT_WASM_RUN=<run id> skips the build: the grit.wasm of that run goes straight to the comparison,
# with the Wasmer of WASMER_RUN. (The build is the long part.)
if [ -n "${GRIT_WASM_RUN:-}" ]; then
  mkdir -p "$S/wasm" "$S/patched" "$S/work"
  gh run download "$GRIT_WASM_RUN" --repo fschutt/azul -n remote-Linux -D "$S/wasm" >/dev/null 2>&1
  cp "$(find "$S/wasm" -name grit.wasm | head -n 1)" "$OUT/grit.wasm" || exit 1
  gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$S/patched" >/dev/null 2>&1
  W="$(find "$S/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"
  chmod +x "$W"
  "$W" --version
  echo "grit.wasm of run $GRIT_WASM_RUN: $(stat -c %s "$OUT/grit.wasm") bytes, sha256 $(sha256sum "$OUT/grit.wasm" | cut -c1-64)"
  git --version
  timeout 3000 python3 "$REPO/libs/azci-tools/experiments/grit-compare.py" "$W" "$OUT/grit.wasm" "$S/work"
  exit 0
fi
. "$REPO/libs/azci-tools/experiments/wasix-rust.sh"

echo "=================== setup"
wx_setup "$S" || exit 1
echo "--- cfg of the WASIX target"
"$(rustup which --toolchain wasix rustc)" --print cfg --target wasm32-wasmer-wasi | grep -E 'target_(os|family|env|vendor)|^unix|^wasm'

echo "=================== source: $GRIT_REPO $GRIT_REV"
# source_in <folder>: the pinned commit with our patches
source_in() {
  git clone -q --filter=blob:none "$GRIT_REPO" "$1" && git -C "$1" checkout -q "$GRIT_REV" || return 1
  local dir="$REPO/libs/azci-tools/grit-patches/${GRIT_REV:0:8}" list=() p
  if [ -f "$dir/order.txt" ]; then while read -r p; do list+=("$dir/$p"); done <"$dir/order.txt"; else list=("$dir"/*.patch); fi
  for p in "${list[@]}"; do
    [ -e "$p" ] || continue
    GIT_CEILING_DIRECTORIES="$S" git -C "$1" apply "$p" || { echo "RESULT | patch $(basename "$p") | does not apply"; return 1; }
    echo "applied $(basename "$p")"
  done
}

echo "=================== build"
export CARGO_BUILD_JOBS=4
args=(-p "$GRIT_PACKAGE" --bin "$GRIT_BIN" --no-default-features)
errors() { # the errors of a build, not its warnings; a linker error names the symbols that are missing
  grep -E '^error|rust-lld: error|^required by' -A6 "$1" | sed -E 's#/[^ ]*/(lib[a-z_0-9-]+\.rlib)#\1#g' | head -n "$2" | cut -c1-300
}
built=""
# 1. plain cargo with the WASIX rustc: the crates as they are on crates.io, the project's lock file
source_in "$S/plain" || exit 1
export CARGO_TARGET_DIR="$REPO/target/grit-plain"
if wx_plain "$S/plain" --keep-going "${args[@]}" >"$OUT/build-plain.log" 2>&1; then
  built="plain cargo with the WASIX rustc"
  src="$S/plain"
  export CARGO_TARGET_DIR="$REPO/target/grit-plain"
else
  echo "note | plain cargo failed:"
  errors "$OUT/build-plain.log" 90
  echo "--- count by file"
  grep -hE '^  --> ' "$OUT/build-plain.log" | sed 's/:[0-9]*:[0-9]*$//' | sort | uniq -c | sort -rn | head -n 20
  # 2. cargo wasix: the crates of the WASIX registry
  source_in "$S/wasix" || exit 1
  export CARGO_TARGET_DIR="$REPO/target/grit-wasix"
  if WX_LOG="$OUT/build-wasix.log" wx_wasix "$S/wasix" "${args[@]}"; then
    built="cargo wasix, the crates of its registry"
    src="$S/wasix"
  else
    echo "note | cargo wasix failed too:"
    errors "$OUT/build-wasix.log" 60
  fi
fi
if [ -z "$built" ]; then
  echo "RESULT | build | FAIL"
  exit 1
fi
f="$(find "$CARGO_TARGET_DIR" -path '*/release/*' -name "$GRIT_BIN.wasm" ! -path '*/deps/*' | head -n 1)"
[ -n "$f" ] || f="$(find "$CARGO_TARGET_DIR" -path '*/release/*' -name "$GRIT_BIN*.wasm" ! -name '*.rustc.wasm' | head -n 1)"
[ -n "$f" ] || { echo "RESULT | build | FAIL | no wasm file"; exit 1; }
cp "$f" "$OUT/grit.wasm"
echo "RESULT | build ($built) | ok | $(stat -c %s "$OUT/grit.wasm") bytes | sha256 $(sha256sum "$OUT/grit.wasm" | cut -c1-64)"
# what we changed in the lock file, to record as a patch
if [ -f "$src/Cargo.lock.upstream" ]; then
  diff -u "$src/Cargo.lock.upstream" "$src/Cargo.lock" >"$OUT/cargo-lock.patch"
  echo "the lock file changed: $(grep -c '^[-+]version' "$OUT/cargo-lock.patch") version lines"
fi

echo "=================== beside real git"
git --version
timeout 3000 python3 "$REPO/libs/azci-tools/experiments/grit-compare.py" "$W" "$OUT/grit.wasm" "$S/work"
