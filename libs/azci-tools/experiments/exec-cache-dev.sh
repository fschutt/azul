#!/usr/bin/env bash
# exec-cache-dev.sh: makes the ninth Wasmer patch (wasmer-bugs/exec-cache.patch) on a runner and tests it.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/exec-cache-dev.sh' --lineage azci-exp
# Wasmer v7.6.0 with the patches of tools.json before exec-cache.patch, a base commit, the edits of exec-cache-make.py, then
#   the diff (printed between two marker lines, with its sha384), a release build (Cranelift and Singlepass), and the regress case exec-cache on this
#   build (patched) and on the 7.6.0 release (stock).
# Nothing is kept or uploaded.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-exec-cache"
mkdir -p "$T"
KEEP_TOKEN="${GH_TOKEN:-}"
unset GH_TOKEN GITHUB_TOKEN
echo "machine: $(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}'), $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')"
WS="$T/wasmer"
git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$WS" 2>&1 | tail -n 2
cd "$WS" || exit 1
git submodule update --init --depth 1 lib/napi 2>&1 | tail -n 1   # the workspace needs lib/napi, and two patches of tools.json change its files
python3 -I - "$REPO" "$HERE/../tools.json" <<'PYX'
import json, subprocess, sys
repo, spec = sys.argv[1:3]
for t in json.load(open(spec))["tools"]:
    if t["name"] == "wasmer":
        for p in t["patches"]:
            if p["file"].endswith("exec-cache.patch"):
                continue
            r = subprocess.run(["git", "apply", repo + "/" + p["file"]], capture_output=True, text=True)
            print("%s %s %s" % ("applied" if r.returncode == 0 else "FAILED", p["file"].split("/")[-1], r.stderr.strip()[:200]))
PYX
git add -A >/dev/null 2>&1
git -c user.name=azci -c user.email=azci@localhost commit -q -m "7.6.0 with the eight patches" 2>&1 | tail -n 1
python3 -I "$HERE/exec-cache-make.py" "$WS" || { echo "RESULT | exec-cache | the edits did not apply"; exit 0; }
git diff --ignore-submodules=all > "$T/exec-cache.patch"   # only the files of this repository; the napi patches changed the files of the submodule
echo "=================== the patch: $(wc -l < "$T/exec-cache.patch") lines, sha384 $(sha384sum "$T/exec-cache.patch" | cut -d' ' -f1)"
echo "=====PATCH BEGIN====="
cat "$T/exec-cache.patch"
echo "=====PATCH END====="
t0=$SECONDS
cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer > "$T/build.log" 2>&1
code=$?
echo "RESULT | exec-cache build | cargo exit $code after $((SECONDS - t0)) s"
if [ $code -ne 0 ]; then grep -a -m 6 -A14 '^error' "$T/build.log" | cut -c1-220 | head -n 90; exit 0; fi
grep -a -c '^warning' "$T/build.log" | sed 's/^/warnings in the build: /'
grep -a -A6 '^warning' "$T/build.log" | grep -a -B2 -A4 -E 'exec_hashes|executable_identity|host_identity|KnownWasm' | head -n 20 | cut -c1-200
export AZCI_ENGINE_PATCHED="$WS/target/release/wasmer"
"$AZCI_ENGINE_PATCHED" --version
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
case "$(uname -m)" in aarch64 | arm64) ASSET=wasmer-linux-aarch64 ;; *) ASSET=wasmer-linux-amd64 ;; esac
get "$T/stock.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v7.6.0/$ASSET.tar.gz"
mkdir -p "$T/stock" && tar -xzf "$T/stock.tar.gz" -C "$T/stock"
export AZCI_ENGINE_STOCK="$T/stock/bin/wasmer"
export AZCI_WORK="$T/work" AZCI_TOOLS_DIR="$T/tools"
mkdir -p "$AZCI_WORK"
export GITHUB_TOKEN="$KEEP_TOKEN"
for role in patched stock; do
  echo "=================== the case exec-cache, role $role"
  python3 -I "$REPO/libs/azci-tools/regress/run_case.py" "$role" exec-cache 2>&1 | tail -n 40 | cut -c1-240
done
echo "=================== done"
