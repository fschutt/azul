#!/usr/bin/env bash
# engine-build.sh: the Wasmer for the benchmarks and the profiles. v7.6.0 (5684dea) with the nine patches of tools.json at TOOLS_SHA, the backends Cranelift,
# Singlepass and LLVM (LLVM 23 from apt.llvm.org), the symbols kept, frame pointers on, and the measuring knobs of local-patches.py.
# It is NOT the engine of the store (no LLVM there, stripped). The numbers of a compiler that the store engine has are taken with the store engine.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/wasmer-perf/engine-build.sh' --lineage wperf-build --artifacts $'azci-out/wasmer-perf/wasmer-perf-*'
#   PATCHES_EXTRA="<dir with *.patch applied after the nine>" EXTRA_NAME=<suffix> add a branch's patches (a candidate patch is built this way).
#   WASMER_REF (default v7.6.0), LOCAL (default "cranelift llvm"), SKIP_NINE=1 builds plain 7.6.0 without the nine.
# The result file is azci-out/wasmer-perf/wasmer-perf-<arch>[-<suffix>] and its log.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$HERE/common.sh"
wp_setup build
wp_tools_branch || { echo "RESULT | engine-build | blocked | no tools branch"; exit 0; }
ARCH="$(uname -m)"
echo "=================== LLVM 23"
wp_get "$T/dl/llvm.sh" https://apt.llvm.org/llvm.sh
sudo bash "$T/dl/llvm.sh" 23 > "$T/log/llvm-sh.log" 2>&1; echo "llvm.sh exit $?"
sudo apt-get install -y -qq llvm-23-dev libpolly-23-dev libzstd-dev zlib1g-dev libxml2-dev libffi-dev libedit-dev time >> "$T/log/llvm-sh.log" 2>&1; echo "apt dev exit $?"
LC="$(ls /usr/lib/llvm-23/bin/llvm-config 2>/dev/null || command -v llvm-config-23)"
[ -x "$LC" ] || { tail -n 5 "$T/log/llvm-sh.log"; echo "RESULT | engine-build | blocked | no llvm-config 23"; exit 0; }
echo "llvm-config: $LC $("$LC" --version)"
echo "RESULT | step time | LLVM installed | $((SECONDS - START)) s"
echo "=================== source"
WS="$T/wasmer-src"
git clone -q --depth 1 --branch "${WASMER_REF:-v7.6.0}" https://github.com/wasmerio/wasmer.git "$WS" 2>&1 | tail -n 2
(cd "$WS" && git submodule -q update --init --depth 1 lib/napi 2>&1 | tail -n 1; echo "RESULT | source | $(git rev-parse HEAD) | $(git describe --tags 2>/dev/null)")
if [ "${SKIP_NINE:-0}" != 1 ]; then
python3 -I - "$TB" "$WS" <<'PYX'
import json, os, subprocess, sys
tb, ws = sys.argv[1:3]
for t in json.load(open(tb + "/libs/azci-tools/tools.json"))["tools"]:
    if t["name"] != "wasmer":
        continue
    for p in t["patches"]:
        r = subprocess.run(["git", "apply", os.path.join(tb, p["file"])], cwd=ws, capture_output=True, text=True)
        print("%s %s %s" % ("applied" if r.returncode == 0 else "FAILED", p["file"].split("/")[-1], r.stderr.strip()[:200]))
PYX
fi
if [ -n "${PATCHES_EXTRA:-}" ]; then
  for p in "$PATCHES_EXTRA"/*.patch; do
    if (cd "$WS" && git apply "$p" 2>"$T/log/apply.err"); then echo "applied extra $(basename "$p")"; else echo "FAILED extra $(basename "$p"): $(head -c 300 "$T/log/apply.err")"; fi
  done
fi
python3 -I "$HERE/local-patches.py" "$WS" ${LOCAL:-cranelift llvm} || { echo "RESULT | engine-build | blocked | local patches"; exit 0; }
echo "=================== build"
(cd "$WS" && rustup toolchain install --profile minimal --no-self-update 2>&1 | tail -n 2; rustup show active-toolchain 2>&1 | head -n 2)
t0=$SECONDS
(cd "$WS" && LLVM_SYS_231_PREFIX=/usr/lib/llvm-23 CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=line-tables-only RUSTFLAGS="-C force-frame-pointers=yes" \
  timeout 5400 cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass,llvm --bin wasmer --locked > "$T/log/build.log" 2>&1; echo "cargo exit $?")
echo "RESULT | wasmer build | $((SECONDS - t0)) s | $(grep -a -m3 -E '^error' -A4 "$T/log/build.log" | cut -c1-200 | tr '\n' ' ')"
WX="$WS/target/release/wasmer"
[ -x "$WX" ] || { tail -n 30 "$T/log/build.log" | cut -c1-200; echo "RESULT | engine-build | failed | no binary"; exit 0; }
"$WX" --version; "$WX" compilers 2>&1 | head -n 6
SUFFIX="${EXTRA_NAME:+-$EXTRA_NAME}"
cp "$WX" "$OUTD/wasmer-perf-$ARCH$SUFFIX"
cp "$T/log/build.log" "$OUTD/build-$ARCH$SUFFIX.log"
echo "RESULT | engine-build | ok | wasmer-perf-$ARCH$SUFFIX | $(stat -c %s "$WX") bytes | sha384 $(sha384sum "$WX" | cut -c1-24) | symbols $(nm "$WX" 2>/dev/null | wc -l) | built in $((SECONDS - t0)) s | total $((SECONDS - START)) s"
echo "=================== smoke: a tiny module on each compiler"
cat > "$T/t.wat" <<'WAT'
(module (func (export "_start")))
WAT
for c in cranelift singlepass llvm; do
  WASMER_DIR="$T/home-$c" "$WX" run --$c "$T/t.wat" > "$T/log/smoke-$c.log" 2>&1; echo "RESULT | smoke | $c | exit $? | $(head -c 150 "$T/log/smoke-$c.log" | tr '\n' ' ')"
done
