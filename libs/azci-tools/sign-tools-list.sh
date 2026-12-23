#!/usr/bin/env bash
# sign-tools-list.sh: makes the signed list of the tools and compiled modules of the store.
#
#   AZCI=PATH_TO_azci sign-tools-list.sh OUT_DIR SERIAL            writes the list text and prints what it holds
#   AZCI=PATH_TO_azci RELEASE_SIGN=PATH_TO_release_sign.sh sign-tools-list.sh OUT_DIR SERIAL sign
#                                                                  the same, then signs the text with the release key
#
#   OUT_DIR   a folder that is there; it gets tools-list, and with `sign` also tools-list.sig and rows.json
#   SERIAL    1 to 20 digits, higher than the serial of the list in the store (a node keeps the highest serial it saw)
#   AZCI      the azci program; the list is made by `azci tool list-text`, which reads the index of the master store
#   REPO_URL  the repository that the rows name as their source (default: origin of this checkout)
#
# Step 1. `azci tool list-text` reads the index of the master store (read-only) and writes OUT_DIR/tools-list. It prints the number of
#         tool lines, the number of module lines and the SHA-384 of the text. Read these before step 2.
#         Then store_held.py takes the lines of tools-gone.json out, and refuses a list with a tool that neither the last signed list nor a build in
#         store-held.json accounts for, and a list that lost a tool of the last signed one that tools-gone.json does not name.
# Step 2. With `sign`, RELEASE_SIGN (tools/release_sign.sh of the machine that holds the release key) signs OUT_DIR/tools-list into
#         OUT_DIR/tools-list.sig (suite 3, the domain of the install manifests, the same key as the install manifests). The script prints
#         both files and writes OUT_DIR/rows.json.
# Step 3. The rows go to the store under the hands of the owner of the store:
#           python3 libs/azci-tools/install/store-rows.py ROWS_DIR OUT_DIR/rows.json
#           python3 libs/azci-tools/upload.py --dry-run --list LIST_FILE ROWS_DIR
#           python3 libs/azci-tools/upload.py --list LIST_FILE ROWS_DIR
#         The rows are (azlin-tools-list, SERIAL, list) and (azlin-tools-list, SERIAL, list.sig). The Worker serves the highest serial
#         that has both rows at https://tools.azlin.io/v1/tools-list and https://tools.azlin.io/v1/tools-list.sig.
set -euo pipefail
export LC_ALL=C

die() {
  printf 'sign-tools-list.sh: %s\n' "$*" >&2
  exit 2
}

[ $# -ge 2 ] && [ $# -le 3 ] || die "usage: AZCI=PATH sign-tools-list.sh OUT_DIR SERIAL [sign]"
OUT_DIR="$1"
SERIAL="$2"
MODE="${3:-}"
[ -z "$MODE" ] || [ "$MODE" = sign ] || die "the third word is sign or left out, got '$MODE'"
[ -d "$OUT_DIR" ] || die "$OUT_DIR is a folder that has to be there"
case "$SERIAL" in
  '' | *[!0-9]*) die "the serial '$SERIAL' is digits only" ;;
esac
[ "${#SERIAL}" -le 20 ] || die "the serial '$SERIAL' has more than 20 digits"
AZCI="${AZCI:-}"
[ -n "$AZCI" ] && [ -x "$AZCI" ] || die "AZCI names the azci program"
LIST="$OUT_DIR/tools-list"
[ ! -e "$LIST" ] || die "$LIST exists: a list is never replaced here"

"$AZCI" tool list-text --serial "$SERIAL" --out "$LIST" --withdrawn "$(dirname "${BASH_SOURCE[0]}")/tools-withdrawn.json"
[ -f "$LIST" ] || die "azci wrote no list"
# The tools of tools-gone.json stay in the store and are left off the list: this digest is the one of the text that is signed.
python3 "$(dirname "${BASH_SOURCE[0]}")/store_held.py" leave-out "$LIST" || die "the list is not to be signed"
# The list comes from the index of the store. A new tool counts only with its build in store-held.json.
python3 "$(dirname "${BASH_SOURCE[0]}")/store_held.py" prove "$LIST" || die "the list is not to be signed"
if [ -z "$MODE" ]; then
  printf 'the list is %s: read the counts and the digest, then run again with the word sign in a new folder\n' "$LIST"
  exit 0
fi

SIGN="${RELEASE_SIGN:-}"
[ -n "$SIGN" ] && [ -x "$SIGN" ] || die "RELEASE_SIGN names tools/release_sign.sh of the machine with the release key"
SIG="$OUT_DIR/tools-list.sig"
[ ! -e "$SIG" ] || die "$SIG exists: a signature is never replaced here"
"$SIGN" "$LIST" "$SIG"
[ -s "$SIG" ] || die "the signature file is empty"

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
COMMIT="$(git -C "$HERE" rev-parse HEAD)"
REF="$(git -C "$HERE" rev-parse --abbrev-ref HEAD)"
REPO="${REPO_URL:-$(git -C "$HERE" config --get remote.origin.url | sed -E 's#//[^/@]*@#//#')}"
SMOKE="the list of serial $SERIAL, made by azci tool list-text from the index of the master store and signed with the release key"
ROWS="$OUT_DIR/rows.json"
[ ! -e "$ROWS" ] || die "$ROWS exists"
python3 -I - "$ROWS" "$REPO" "$REF" "$COMMIT" "$SERIAL" "$LIST" "$SIG" "$SMOKE" << 'PYEOF'
import json, sys
out, repo, ref, commit, serial, text, sig, smoke = sys.argv[1:]
rows = [
    {"name": "azlin-tools-list", "version": serial, "target": "list", "file": f"tools-list-{serial}", "path": text, "smoke": smoke},
    {"name": "azlin-tools-list", "version": serial, "target": "list.sig", "file": f"tools-list-{serial}.sig", "path": sig, "smoke": smoke},
]
open(out, "w").write(json.dumps({"repo": repo, "commit": commit, "ref": ref, "rows": rows}, indent=1) + "\n")
PYEOF

printf '\nfiles (%s):\n' "$OUT_DIR"
ls -l "$LIST" "$SIG" "$ROWS"
printf '\nthe digest of the signed text, as the store will show it:\n'
shasum -a 384 "$LIST" | cut -d' ' -f1 | sed 's/^/sha384:/'
printf '\nnext: the owner of the store runs the three commands of step 3 with %s\n' "$ROWS"
