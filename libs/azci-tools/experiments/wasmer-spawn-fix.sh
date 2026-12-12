#!/usr/bin/env bash
# wasmer-spawn-fix.sh: shows the spawn bug on stock Wasmer 7.6.0, builds Wasmer with the fix,
# shows it gone, then runs the cargo experiment on the fixed engine. Linux runner.
set -uo pipefail
REPO="$PWD"
HERE="$(cd "$(dirname "$0")" && pwd)"
BUGS="$HERE/../wasmer-bugs"
T="$REPO/azci-out/wasmer-fix"
mkdir -p "$T/stock" "$T/repro" "$T/wasixcc/dl" "$T/wasixcc/bin"
export GITHUB_TOKEN="${GH_TOKEN:-}"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }
get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/stock"
get "$T/wasixcc.tar.gz" https://github.com/wasix-org/wasixcc/releases/download/v0.4.7/wasixcc-x86_64-unknown-linux-gnu.tar.gz
echo "d39db81b6b76d9567e0f61955f390b8586d932ab683816989e23305f27099c2f  $T/wasixcc.tar.gz" | sha256sum -c - || exit 1
tar -xzf "$T/wasixcc.tar.gz" -C "$T/wasixcc/dl"
"$(find "$T/wasixcc/dl" -type f -name wasixccenv | head -n 1)" install-executables "$T/wasixcc/bin" >/dev/null
"$T/wasixcc/bin/wasixccenv" download-all >/dev/null 2>&1 || echo "wasixccenv download-all failed"
unset GITHUB_TOKEN GH_TOKEN

"$T/wasixcc/bin/wasixcc" "$BUGS/spawn-open-fd.c" -o "$T/repro/spawn-open-fd.wasm" || echo "the reproduction did not compile"
echo "=== stock wasmer"
WASMER_DIR="$T/stock" timeout 120 "$T/stock/bin/wasmer" run "$T/repro/spawn-open-fd.wasm" --volume "$T/repro:/app"
echo "exit $?"

echo "=== build wasmer with the fix"
git clone -q --depth 1 --recurse-submodules --shallow-submodules --branch v7.6.0 https://github.com/wasmerio/wasmer "$T/src"
for p in spawn-open-fd host-hard-link arm64-far-call; do git -C "$T/src" apply "$BUGS/$p.patch" || exit 1; done
(cd "$T/src" && CARGO_TARGET_DIR="$REPO/target/wasmer-fix" cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift --bin wasmer --locked) >"$T/build.log" 2>&1 ||
  { echo "wasmer did not build"; grep -E '^error' -A12 "$T/build.log" | head -n 40; tail -n 15 "$T/build.log"; exit 1; }
FIXED="$REPO/target/wasmer-fix/release/wasmer"
"$FIXED" --version

echo "=== fixed wasmer"
WASMER_DIR="$T/stock" timeout 120 "$FIXED" run "$T/repro/spawn-open-fd.wasm" --volume "$T/repro:/app"
echo "exit $?"

echo "=== hard link"
for engine in "released:$T/stock/bin/wasmer" "patched:$FIXED"; do
  d="$T/link-${engine%%:*}"
  mkdir -p "$d" && echo content >"$d/first.txt"
  WASMER_DIR="$T/stock" timeout 120 "${engine#*:}" run "$BUGS/hard-link.wat" --volume "$d:/app"
  code=$?
  echo "RESULT | ${engine%%:*} wasmer | path_link returned $code | second.txt on disk: $([ -f "$d/second.txt" ] && echo yes, links: $(stat -c %h "$d/second.txt") || echo NO)"
done

echo "=== the test fixture path/hard-link-on-disk"
get "$T/fixture.c" https://raw.githubusercontent.com/fschutt/wasmer/fix/host-fs-hard-link/lib/wasix/tests/wasm_tests/path/hard-link-on-disk/main.c
"$T/wasixcc/bin/wasixcc" "$T/fixture.c" -o "$T/fixture.wasm" || echo "the fixture did not compile"
for engine in "released:$T/stock/bin/wasmer" "patched:$FIXED"; do
  d="$T/fixture-${engine%%:*}"
  mkdir -p "$d"
  WASMER_DIR="$T/stock" timeout 120 "${engine#*:}" run "$T/fixture.wasm" --volume "$d:/data" --cwd /data
  code=$?
  echo "RESULT | ${engine%%:*} wasmer | fixture exit $code | second.txt on the host: $(cat "$d/second.txt" 2>/dev/null || echo MISSING)"
done

echo "=== cargo on the fixed wasmer"
WASMER_BIN="$FIXED" bash "$HERE/cargo-wasm.sh"
