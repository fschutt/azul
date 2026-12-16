#!/usr/bin/env bash
# engine-load-smoke.sh: does the engine of a run load and run the stored LLVM artifacts?
#   scripts/remote.sh run <ref> <runner> 'WASMER_RUN=<run of ingest.sh wasmer> ARTIFACT_RUN=<run of artifact-llvm.sh> bash libs/azci-tools/experiments/engine-load-smoke.sh'
#   (ubuntu-22.04-arm for aarch64: the script reads the machine type.) Nothing is built and nothing is uploaded.
# The artifacts are the ones that the first engine compiled (the LLVM runs of upload 1). The engine is the one that tools.json pins after an engine round. A patch of the
# runtime does not change an artifact (store-rekey.json), but the loader of the engine (lib/compiler/src/engine/link.rs, patched by arm64-far-call) reads every artifact
# when it starts, so one start of each artifact under the new engine is the proof that the old bytes still load and run.
# For each artifact of artifacts.json: `wasmer run --cranelift <artifact> -- --version`, once, on a new WASMER_DIR (no cache of a former start), with a limit of
# LOAD_LIMIT seconds (default 300). The module passes when it exits 0 and prints a line. A module that fails runs once more on the stock Wasmer 7.6.0, so one run says
# whether the new engine broke it. The verdict line says pass when the six modules that matter pass: rustc, cargo, the python atom, clang-16, coreutils and grep.
# The modules are our own output; the only code that runs besides the engine is the version line of each tool. The run needs no token for the modules (they get none).
set -uo pipefail
T="${RUNNER_TEMP:-$HOME}/azci-load-smoke"
mkdir -p "$T/engine" "$T/arts" "$T/out"
: "${WASMER_RUN:?WASMER_RUN (a run of ingest.sh wasmer)}" "${ARTIFACT_RUN:?ARTIFACT_RUN (a run of artifact-llvm.sh on this architecture)}"
KEEP_TOKEN="${GH_TOKEN:-}"
unset GH_TOKEN GITHUB_TOKEN
LIMIT="${LOAD_LIMIT:-300}"
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')$(grep -m1 -E '^CPU part' /proc/cpuinfo | sed 's/^/ /' | tr -s ' \t') | kernel $(uname -r) | $(. /etc/os-release 2>/dev/null; echo "${PRETTY_NAME:-unknown}")"
echo "RESULT | libgcc | $(dpkg-query -W -f='${Package} ${Version}' libgcc-s1 2>/dev/null || echo unknown)"
GH_TOKEN="$KEEP_TOKEN" gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/engine" > /dev/null 2>&1 || { echo "RESULT | load-smoke | blocked | no files of run $WASMER_RUN"; exit 1; }
GH_TOKEN="$KEEP_TOKEN" gh run download "$ARTIFACT_RUN" --repo fschutt/azul -n remote-Linux -D "$T/arts" > /dev/null 2>&1 || { echo "RESULT | load-smoke | blocked | no files of run $ARTIFACT_RUN"; exit 1; }
case "$(uname -m)" in aarch64 | arm64) PAT='wasmer-7.6.0-aarch64*'; ASSET=wasmer-linux-aarch64 ;; *) PAT='wasmer-7.6.0-x86_64*'; ASSET=wasmer-linux-amd64 ;; esac
W="$(find "$T/engine" -type f -name "$PAT" | head -n 1)"
[ -n "$W" ] || { echo "RESULT | load-smoke | blocked | no engine file $PAT in run $WASMER_RUN"; find "$T/engine" -type f | head -n 5; exit 1; }
chmod +x "$W"
echo "RESULT | engine | run $WASMER_RUN | $(stat -c %s "$W") bytes | sha256 $(sha256sum "$W" | cut -d' ' -f1) | sha384 $(sha384sum "$W" | cut -d' ' -f1) | $("$W" --version 2>&1 | head -n 1)"
LIST="$(find "$T/arts" -name artifacts.json | head -n 1)"
[ -n "$LIST" ] || { echo "RESULT | load-smoke | blocked | no artifacts.json in run $ARTIFACT_RUN"; exit 1; }
STOCK=""
stock_engine() { # downloads the stock release once, prints its path
  if [ -z "$STOCK" ]; then
    mkdir -p "$T/stock"
    curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$T/stock.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v7.6.0/$ASSET.tar.gz" \
      && tar -xzf "$T/stock.tar.gz" -C "$T/stock" && STOCK="$T/stock/bin/wasmer"
  fi
  printf '%s' "$STOCK"
}
# one start: <engine> <file>; sets R_CODE, R_SECS and R_LINE (the first line that the module printed)
start_one() {
  local home out t0
  home="$(mktemp -d "$T/home-XXXXXX")"
  t0=$SECONDS
  out="$(cd "$T/out" && WASMER_DIR="$home" timeout "$LIMIT" "$1" run --cranelift "$2" -- --version < /dev/null 2>&1)"
  R_CODE=$?
  R_SECS=$((SECONDS - t0))
  R_LINE="$(printf '%s\n' "$out" | grep -a -v '^[[:space:]]*$' | head -n 1 | tr -d '\r' | cut -c1-120)"
}
python3 -I - "$LIST" > "$T/modules.tsv" <<'PYX'
import json, os, sys
listing = sys.argv[1]
base = os.path.dirname(listing)
for a in sorted(json.load(open(listing))["artifacts"], key=lambda a: (os.path.getsize(os.path.join(base, a["file"])), a["name"])):
    print("\t".join([a["name"], os.path.join(base, a["file"]), a["target"], a["cpu"], a["compiler"]]))
PYX
echo "artifacts: $(wc -l < "$T/modules.tsv") ($(cut -f3,4 "$T/modules.tsv" | sort -u | tr '\t' ' ' | tr '\n' ';'))"
MUST="rustc cargo python:python clang:clang-16 coreutils:coreutils grep:grep"
total=0; passed=0; must_total=0; must_passed=0
while IFS=$'\t' read -r name file target cpu compiler; do
  total=$((total + 1))
  start_one "$W" "$file"
  ok=no; { [ "$R_CODE" = 0 ] && [ -n "$R_LINE" ]; } && ok=yes
  ismust=no; for m in $MUST; do { [ "$name" = "$m" ] || [ "$name" = "$m.wasm" ]; } && ismust=yes; done
  [ "$ismust" = yes ] && must_total=$((must_total + 1))
  if [ "$ok" = yes ]; then
    passed=$((passed + 1)); [ "$ismust" = yes ] && must_passed=$((must_passed + 1))
    echo "RESULT | load-smoke | $name | $(stat -c %s "$file") bytes | exit $R_CODE | $R_SECS s | $R_LINE"
  else
    ctl="no stock engine"; S="$(stock_engine)"
    if [ -n "$S" ]; then
      c0="$R_CODE"; s0="$R_SECS"; l0="$R_LINE"
      start_one "$S" "$file"
      ctl="stock 7.6.0: exit $R_CODE, $R_SECS s, $R_LINE"
      R_CODE="$c0"; R_SECS="$s0"; R_LINE="$l0"
    fi
    echo "RESULT | load-smoke | $name | $(stat -c %s "$file") bytes | FAIL exit $R_CODE | $R_SECS s | $R_LINE | control: $ctl"
  fi
done < "$T/modules.tsv"
verdict=FAIL; [ "$must_total" -ge 6 ] && [ "$must_passed" = "$must_total" ] && verdict=pass
echo "RESULT | load-smoke | $verdict | $passed of $total artifacts start | $must_passed of the $must_total that matter ($MUST) | engine run $WASMER_RUN | artifacts of run $ARTIFACT_RUN"
