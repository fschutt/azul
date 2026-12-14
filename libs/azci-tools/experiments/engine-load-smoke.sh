#!/usr/bin/env bash
# engine-load-smoke.sh: does the engine of a run load and run the stored LLVM artifacts?
#   scripts/remote.sh run <ref> <runner> 'WASMER_RUN=<run of ingest.sh wasmer> ARTIFACT_RUN=<run of artifact-llvm.sh> bash libs/azci-tools/experiments/engine-load-smoke.sh'
#   (ubuntu-22.04-arm for aarch64: the script reads the machine type.) Nothing is built and nothing is uploaded.
# The artifacts are the ones that the first engine compiled (the LLVM runs of upload 1). The engine is the one that tools.json pins after an engine round. A patch of the
# runtime does not change an artifact (store-rekey.json), but the loader of the engine (lib/compiler/src/engine/link.rs, patched by arm64-far-call) reads every artifact
# when it starts, so one start of each artifact under the new engine is the proof that the old bytes still load and run.
# For each artifact of artifacts.json: `wasmer run --cranelift <artifact> -- --version`, once, on a new WASMER_DIR (no cache of a former start), with a limit of
# LOAD_LIMIT seconds (default 300). Three tools choose what they do by the name they are started under, so they are started under it: coreutils as coreutils, llvm-ar as
# llvm-ar, lld as wasm-ld (a link of that name to the artifact). cargo gets HOME. A module that exits 0 and prints a line started and ran. A module that fails runs once
# more on the stock Wasmer 7.6.0 with the same arguments: when the exit code and the first line are the same, the module started and ran its own code, and its own error
# (a node without N-API on Arm: "Spawn failed") is not the engine's. Anything else is a FAIL. The verdict line says pass when no module is a FAIL and the six modules
# that matter (rustc, cargo, the python atom, clang-16, coreutils and grep) started and the engine needs no newer glibc than 2.35 and no newer libstdc++ than GCC 12
# (engine-glibc.py reads the ELF version table; GLIBC_LIMIT and GLIBCXX_LIMIT change the limits). The check runs on the machine that starts the engine, before the start.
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
# the system the engine needs, read before it is started: a loader error then has its reason in the log (GLIBC_LIMIT 2.35 = Ubuntu 22.04, GLIBCXX_LIMIT 3.4.30 = GCC 12)
if [ "${GLIBC_CHECK:-yes}" = no ]; then
  echo "RESULT | glibc | skipped (GLIBC_CHECK=no)"; glibc_status=0; glibc_word=skipped
else
  python3 -I "$(dirname "${BASH_SOURCE[0]}")/engine-glibc.py" "$W" "${GLIBC_LIMIT:-2.35}" "${GLIBCXX_LIMIT:-3.4.30}"; glibc_status=$?
  glibc_word=pass; [ "$glibc_status" = 0 ] || glibc_word=FAIL
fi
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
# one start: <engine> <file> [engine flags]; sets R_CODE, R_SECS and R_LINE (the first line that the module printed)
start_one() {
  local home out t0 eng="$1" f="$2"
  shift 2
  home="$(mktemp -d "$T/home-XXXXXX")"
  t0=$SECONDS
  out="$(cd "$T/out" && WASMER_DIR="$home" timeout "$LIMIT" "$eng" run --cranelift "$@" "$f" -- --version < /dev/null 2>&1)"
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
total=0; zero=0; same=0; bad=0; must_total=0; must_started=0
while IFS=$'\t' read -r name file target cpu compiler; do
  total=$((total + 1))
  runfile="$file"; flags=()
  case "$name" in
    coreutils:coreutils) invoke=coreutils ;;
    clang:llvm-ar) invoke=llvm-ar ;;
    clang:lld) invoke=wasm-ld ;;
    *) invoke="" ;;
  esac
  [ "$name" = cargo ] && flags=(--env HOME=/home)
  if [ -n "$invoke" ]; then mkdir -p "$T/names/$invoke"; runfile="$T/names/$invoke/$invoke.wasmu"; ln -sf "$file" "$runfile"; fi
  start_one "$W" "$runfile" ${flags[@]+"${flags[@]}"}
  ismust=no; for m in $MUST; do { [ "$name" = "$m" ] || [ "$name" = "$m.wasm" ]; } && ismust=yes; done
  [ "$ismust" = yes ] && must_total=$((must_total + 1))
  as=""; [ -n "$invoke" ] && as=" (as $invoke)"
  if [ "$R_CODE" = 0 ] && [ -n "$R_LINE" ]; then
    zero=$((zero + 1)); [ "$ismust" = yes ] && must_started=$((must_started + 1))
    echo "RESULT | load-smoke | $name | $(stat -c %s "$file") bytes | exit 0 | $R_SECS s | $R_LINE$as"
  else
    c0="$R_CODE"; s0="$R_SECS"; l0="$R_LINE"
    S="$(stock_engine)"
    if [ -z "$S" ]; then
      bad=$((bad + 1))
      echo "RESULT | load-smoke | $name | $(stat -c %s "$file") bytes | FAIL exit $c0 | $s0 s | $l0$as | no stock engine to compare with"
    else
      start_one "$S" "$runfile" ${flags[@]+"${flags[@]}"}
      if [ "$R_CODE" = "$c0" ] && [ "$R_LINE" = "$l0" ]; then
        same=$((same + 1)); [ "$ismust" = yes ] && must_started=$((must_started + 1))
        echo "RESULT | load-smoke | $name | $(stat -c %s "$file") bytes | own error, the same on stock 7.6.0 | exit $c0 | $s0 s | $l0$as"
      else
        bad=$((bad + 1))
        echo "RESULT | load-smoke | $name | $(stat -c %s "$file") bytes | FAIL exit $c0 | $s0 s | $l0$as | stock 7.6.0: exit $R_CODE, $R_SECS s, $R_LINE"
      fi
    fi
  fi
done < "$T/modules.tsv"
verdict=FAIL; [ "$bad" = 0 ] && [ "$must_total" -ge 6 ] && [ "$must_started" = "$must_total" ] && [ "$glibc_status" = 0 ] && verdict=pass
echo "RESULT | load-smoke | $verdict | $total artifacts: $zero exit 0, $same own error as stock 7.6.0, $bad other | $must_started of the $must_total that matter started ($MUST) | glibc check $glibc_word | engine run $WASMER_RUN | artifacts of run $ARTIFACT_RUN"
