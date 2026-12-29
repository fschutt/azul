#!/usr/bin/env bash
# The Wasmer inside AzCI against the Wasmer of the tool store, on the cases of the regress suite:
#   bash libs/azci/engine-compare.sh <AzCI built with --features embedded> <the wasmer of the tool store> [--case ID]...
#
# Both engines run the same cases. A case whose verdict or output hash differs between them is listed, and the script ends with 1.
# A case that one of them skips (the N-API cases: the embedded engine has no N-API) is listed as skipped and does not count. When no case
# ran on both, nothing was compared, and the script ends with 1.
# The script uploads no file and fetches only what the cases fetch from the tool store.
set -euo pipefail

if [ "$#" -lt 2 ]; then
  echo "usage: engine-compare.sh <azci with --features embedded> <wasmer of the tool store> [--case ID]..." >&2
  exit 2
fi
azci="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
binary="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
shift 2
cases="$(cd "$(dirname "$0")" && pwd)/regress"

base="$PWD/target/engine-compare-$$"
mkdir -p "$base"
# a link named azci-wasmer is a wasmer: AzCI started under that name runs Wasmer with the arguments it is given
ln -s "$azci" "$base/azci-wasmer"
embedded="$base/azci-wasmer"
"$embedded" --version

note() { printf '== %s\n' "$1"; }

# 1 says that a case failed or that none was checked: the comparison below shows it. Any other code means that the cases did not run, and the script ends with it.
cases_with() {
  local engine="$1" to="$2" code=0; shift 2
  "$azci" regress run --json --dir "$cases" --engine "$engine" "$@" > "$to" || code=$?
  [ "$code" -le 1 ] || exit "$code"
}
note "binary engine: $binary"
cases_with "$binary" "$base/binary.json" "$@"
note "embedded engine: $embedded"
cases_with "$embedded" "$base/embedded.json" "$@"

python3 -B -I - "$base/binary.json" "$base/embedded.json" <<'PY'
import json, sys

def load(path):
    with open(path) as handle:
        text = handle.read()
    # the suite may print lines before the JSON object
    start = text.index("{")
    return {r["case"]: r for r in json.loads(text[start:])["results"]}

binary, embedded = load(sys.argv[1]), load(sys.argv[2])
different, skipped, same = [], [], 0
for case in sorted(set(binary) | set(embedded)):
    a, b = binary.get(case), embedded.get(case)
    if a is None or b is None:
        different.append((case, "only one engine ran it", "", ""))
    elif "SKIP" in (a["verdict"], b["verdict"]):
        skipped.append((case, a["verdict"], b["verdict"], (b if b["verdict"] == "SKIP" else a)["detail"]))
    elif (a["verdict"], a["hash"]) != (b["verdict"], b["hash"]):
        different.append((case, "verdict or output hash", f'{a["verdict"]} {a["hash"]}', f'{b["verdict"]} {b["hash"]}'))
    else:
        same += 1
print(f"{same} cases the same, {len(skipped)} skipped by one engine or both, {len(different)} different")
for case, a, b, why in skipped:
    print(f"  skipped: {case}: binary {a}, embedded {b}: {why}")
for case, what, a, b in different:
    print(f"  DIFFERENT: {case}: {what}: binary [{a}] embedded [{b}]")
if not same and not different:
    print("no case ran on both engines: nothing was compared")
sys.exit(1 if different or not same else 0)
PY
