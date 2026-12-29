#!/usr/bin/env bash
# regress-run.sh: runs cases of libs/azci-tools/regress against the engines, on a runner (until the runner of the app agent exists).
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run of ingest.sh wasmer> ROLES="patched stock" CASES="hard-link readdir-large" bash libs/azci-tools/experiments/regress-run.sh'
# patched = the build of run $WASMER_RUN (artifact remote-Linux, file wasmer-7.6.0-*), stock = the 7.6.0 release,
# candidate = $CANDIDATE_URL (a tar.gz of a Wasmer release), when set. CASES defaults to every folder of regress/cases.
# Prints one VERDICT line per case and role, then the table. Nothing is kept or uploaded.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REGRESS="$HERE/../regress"
T="${RUNNER_TEMP:-$HOME}/azci-regress"
mkdir -p "$T"/{engines,work}
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
KEEP_TOKEN="${GH_TOKEN:-}"
unset GH_TOKEN GITHUB_TOKEN
echo "machine: $(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}'), $(python3 --version)"
# the cases are read with tomllib (Python 3.11); ubuntu-22.04-arm has Python 3.10, where the same parser is the package tomli
python3 -c 'import tomllib' 2>/dev/null || { sudo apt-get install -y -qq python3-tomli >/dev/null 2>&1; python3 -c 'import tomli' || { echo "INVALID | no tomllib and no tomli for $(python3 --version)"; exit 1; }; echo "python3-tomli installed: tomllib is not in $(python3 --version)"; }
case "$(uname -m)" in aarch64 | arm64) ASSET=wasmer-linux-aarch64 ;; *) ASSET=wasmer-linux-amd64 ;; esac
get "$T/stock.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v7.6.0/$ASSET.tar.gz"
mkdir -p "$T/engines/stock" && tar -xzf "$T/stock.tar.gz" -C "$T/engines/stock"
export AZCI_ENGINE_STOCK="$T/engines/stock/bin/wasmer"
if [ -n "${WASMER_RUN:-}" ] && GH_TOKEN="$KEEP_TOKEN" gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/engines/patched" >/dev/null 2>&1; then
  P="$(find "$T/engines/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$P"
  export AZCI_ENGINE_PATCHED="$P"
fi
if [ -n "${CANDIDATE_URL:-}" ]; then
  get "$T/candidate.tar.gz" "$CANDIDATE_URL" && mkdir -p "$T/engines/candidate" && tar -xzf "$T/candidate.tar.gz" -C "$T/engines/candidate"
  export AZCI_ENGINE_CANDIDATE="$T/engines/candidate/bin/wasmer"
fi
for e in PATCHED STOCK CANDIDATE; do v="AZCI_ENGINE_$e"; [ -n "${!v:-}" ] && echo "$e: ${!v} $("${!v}" --version)"; done
export AZCI_WORK="$T/work" AZCI_TOOLS_DIR="$T/tools"
# BUILD_TOOLS="awk diff jq git": the tools that ingest.sh builds from source are built first, and the cases of them run on the files (AZCI_FILES)
if [ -n "${BUILD_TOOLS:-}" ]; then
  echo "=================== ingest.sh $BUILD_TOOLS"
  (cd "$HERE/../../.." && AZCI_OUT="$T/ingest" WASMER="${AZCI_ENGINE_PATCHED:-$AZCI_ENGINE_STOCK}" AZCI_ENGINE_TRIAL=1 GH_TOKEN="$KEEP_TOKEN" bash libs/azci-tools/ingest.sh $BUILD_TOOLS 2>&1 | tail -n 30 | cut -c1-200)
  # the lines above are cut to 200 characters, and the reason of a failed tool (the error, or what its smoke test said) is behind the provenance: print the record of a failed tool without the provenance
  python3 -I - "$T/ingest/ingest.json" <<'PYX'
import json, sys
try:
    for r in json.load(open(sys.argv[1]))["tools"]:
        if not r.get("ok"):
            print("INGEST-FAILED | %s %s | %s" % (r["name"], r.get("version"), json.dumps({k: v for k, v in r.items() if k != "provenance"})[:1500]))
except (OSError, ValueError, KeyError) as e:
    print("no ingest.json to read: %s" % e)
PYX
  export AZCI_FILES="$T/ingest/files"
  echo "files: $(ls "$AZCI_FILES" 2>/dev/null | tr '\n' ' ')"
fi
export GITHUB_TOKEN="$KEEP_TOKEN" # the downloads of wasixcc ask the GitHub API; a case never gets it
CASES="${CASES:-$(ls "$REGRESS/cases")}"
ROLES="${ROLES:-patched stock}"
[ -z "${AZCI_ENGINE_PATCHED:-}" ] && ROLES="${ROLES//patched/}" # no patched build for this machine: its cases are run on stock only
: > "$T/verdicts.txt"
for c in $CASES; do
  for r in $ROLES; do
    before="$(wc -l < "$T/verdicts.txt")"
    python3 -I "$REGRESS/run_case.py" "$r" "$c" 2>&1 | tee -a "$T/run.log" | grep -a -E '^(VERDICT|INVALID)' >> "$T/verdicts.txt"
    # a case script that died prints no verdict: that is an error, never silence
    [ "$(wc -l < "$T/verdicts.txt")" -gt "$before" ] || echo "INVALID | $c | $r | the case script printed no verdict: $(tail -n 1 "$T/run.log" | cut -c1-200)" >> "$T/verdicts.txt"
    tail -n 1 "$T/verdicts.txt" | cut -c1-300
  done
done
# FAILS-ON-BOTH: the patched engine fails a case and the stock engine fails it too (STILL-NEEDED or FAIL). REGRESSION says the patch broke something that
# stock does; that is not what happened here, and STILL-NEEDED would claim the patch fixes the case. Both lines get the word FAILS-ON-BOTH.
python3 -I - "$T/verdicts.txt" <<'PYX'
import sys
path = sys.argv[1]
lines = open(path, errors="replace").read().splitlines()
words = {}
for l in lines:
    f = [x.strip() for x in l.split("|")]
    if f[0] == "VERDICT" and len(f) > 3:
        words[(f[1], f[2])] = f[3]
out = []
for l in lines:
    f = [x.strip() for x in l.split("|")]
    if f[0] == "VERDICT" and len(f) > 3 and words.get((f[1], "patched")) == "REGRESSION" and words.get((f[1], "stock")) in ("STILL-NEEDED", "FAIL") and f[2] in ("patched", "stock"):
        l = l.replace(f"| {f[3]} |", "| FAILS-ON-BOTH |", 1)
    out.append(l)
open(path, "w").write("\n".join(out) + ("\n" if out else ""))
PYX
echo "=================== verdicts"
cut -c1-300 "$T/verdicts.txt"
echo "=================== the output of the cases that did not pass"
grep -a -B1 -A28 -E 'last lines of the output' "$T/run.log" | head -n 400 | cut -c1-240
# the exit code: 1 when a case is REGRESSION, FAIL or FAILS-ON-BOTH in the role patched or candidate, or INVALID in any role. The role stock is the
# comparison, not the subject: a stock engine that fails a case that does not guard a patch (cargo-fetch-proxy, rustc-lto-false on x86, tool-rustc on Arm)
# is the FAIL word in the table and no error. known-gap, STILL-NEEDED, SKIP, ok and NEWS are not errors either.
if grep -a -q -E '^(VERDICT \| [^|]+ \| (patched|candidate) \| (REGRESSION|FAIL|FAILS-ON-BOTH)( |$)|INVALID)' "$T/verdicts.txt"; then
  echo "RESULT | regress | at least one case is REGRESSION, FAIL or FAILS-ON-BOTH in the role patched or candidate, or INVALID"; exit 1
fi
echo "RESULT | regress | no case is REGRESSION, FAIL or FAILS-ON-BOTH in the role patched or candidate, and none is INVALID"
exit 0
