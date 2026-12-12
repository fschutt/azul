#!/usr/bin/env bash
# wasmer-tests.sh: Wasmer's own test runner (lib/wasix/tests/wasm_tests) on two fix branches
# of github.com/fschutt/wasmer: the new tests, and the existing spawn and link tests.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/wasmer-tests.sh'
set -uo pipefail
REPO="$PWD"
T="$REPO/azci-out/wasmer-tests"
mkdir -p "$T/wasixcc/dl" "$T/wasixcc/bin"
export GITHUB_TOKEN="${GH_TOKEN:-}" # wasixccenv and cargo-wasix ask the GitHub API
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }

# wasixcc as .github/workflows/test.yaml sets it up.
get "$T/wasixcc.tar.gz" https://github.com/wasix-org/wasixcc/releases/download/v0.4.3/wasixcc-x86_64-unknown-linux-gnu.tar.gz
echo "3c55abbe0490d0a4736dfe0caaf0763597ae3e50e587c447bf6397b841a0b096  $T/wasixcc.tar.gz" | sha256sum -c - || exit 1
tar -xzf "$T/wasixcc.tar.gz" -C "$T/wasixcc/dl"
"$(find "$T/wasixcc/dl" -type f -name wasixccenv | head -n 1)" install-executables "$T/wasixcc/bin" >/dev/null
export PATH="$T/wasixcc/bin:$PATH"
wasixccenv download-all >"$T/setup.log" 2>&1 || { echo "wasixccenv download-all failed"; tail -n 5 "$T/setup.log"; }
wasixccenv download-sysroot v2026-10-02.1 >>"$T/setup.log" 2>&1 || echo "no sysroot v2026-10-02.1"
WASIXCC_SYSROOT_PREFIX=~/.wasixcc/sysroot-v2026-05-12.1 wasixccenv download-sysroot v2026-05-12.1 >>"$T/setup.log" 2>&1 || echo "no old sysroot"
command -v cargo-wasix >/dev/null || cargo install cargo-wasix --version 0.1.34 --locked >>"$T/setup.log" 2>&1 || echo "no cargo-wasix"
cargo wasix download-toolchain v2026-09-18.1+rust-1.97 >>"$T/setup.log" 2>&1 || echo "no WASIX Rust toolchain"

git clone -q --filter=blob:none https://github.com/fschutt/wasmer "$T/src" || exit 1
cd "$T/src" || exit 1
export CARGO_TARGET_DIR="$REPO/target/wasmer-tests"

checkout() { # checkout <ref>
  git checkout -q "$1" && git submodule update -q --init --recursive --depth 1 || exit 1
  rustup target add wasm32-wasip1 >>"$T/setup.log" 2>&1 || true
  echo "at $(git log --oneline -1 | cut -c1-90)"
}

# tests <label> <filter> [more arguments of the test program]
tests() {
  local label="$1" log="$T/$1.log"
  shift
  cargo test -p wasmer-wasix --test wasm_tests --locked -- "$@" >"$T/one.log" 2>&1
  local code=$?
  cat "$T/one.log" >>"$log"
  if ! grep -q '^test result' "$T/one.log"; then
    echo "RESULT | $label | '$1' did not run (exit $code)"
    grep -E '^error' -A8 "$T/one.log" | head -n 30
    tail -n 10 "$T/one.log"
    return
  fi
  grep -E '^test .* \.\.\. ' "$T/one.log" | sed -E "s/^test +(.*) \.\.\. +(.*)$/RESULT | $label | \1 | \2/" | sed 's/  */ /g'
  grep '^test result' "$T/one.log"
}

for pair in "spawn:fix/wasix-spawn-open-action" "link:fix/host-fs-hard-link"; do
  word="${pair%%:*}"
  echo "=================== $word tests on ${pair#*:}"
  checkout "origin/${pair#*:}"
  tests "$word" "$word"
  # Tests that call link() under another name.
  if [ "$word" = link ]; then
    for name in $(cd lib/wasix/tests/wasm_tests && grep -rlE '\b(link|linkat|path_link|hard_link)\(' --include=main.c --include=main.cpp --include='*.rs' . | sed -E 's|^\./||; s|/main\.c(pp)?$||; s|\.rs$||' | grep -v link | grep -v '^mod$'); do
      tests "$word" "$name"
    done
  fi
done

# What fails on a branch is run again without the fix.
failed="$(cat "$T/spawn.log" "$T/link.log" 2>/dev/null | grep -E '^test .* \.\.\. +FAILED' | sed -E 's/^test +(.*) \.\.\. +FAILED.*/\1/; s/ +$//' | sort -u)"
if [ -n "$failed" ]; then
  echo "=================== the failed tests again, without the fixes (main)"
  checkout "$(git merge-base origin/fix/wasix-spawn-open-action origin/fix/host-fs-hard-link)"
  while read -r name; do tests "without-fix" "$name" --exact; done <<<"$failed"
else
  echo "no test failed"
fi
echo "=================== failures with their messages"
grep -hE -A12 '^---- ' "$T/spawn.log" "$T/link.log" 2>/dev/null | cut -c1-250 | head -n 80
[ -z "$failed" ] # the exit status: did every test pass?
