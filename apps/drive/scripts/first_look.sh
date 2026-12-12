#!/bin/sh
# AzDrive's first look: the window as it opens at 1280 x 800 over the sample files, ONE picture, for the pair of the redesign's BEFORE and
# AFTER (examples/azul-drive/e2e/first_look.json: the five steps of QA's qa_probe_azdrive_first_look.json and a caption).
#
#   examples/azul-drive/scripts/first_look.sh <AzDrive binary> <picture folder> [app argument ...]
#
# The arguments after the folder are the app's own: the old AzDrive (before the sidebar family) takes `--screen home --sample`, the new one
# `--screen home --sample --form desktop`. Home, the drives file, the caches and the keyring lie in a folder of their own, so the run stays
# off the computer's drives. The binary is a desktop QA build (the shipped libazul with the debug server, the e2e executor and the test
# hooks: `bash scripts/ci/desktop_e2e_build.sh linux AzDrive`). The folder gets the picture, captions.txt and first_look.log. Exit status:
# the app's, or 1 when no picture was taken.
set -eu

bin=$1
out=$2
shift 2
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/azdrive-first-look.XXXXXX")
mkdir -p "$out" "$tmp/data" "$tmp/home" "$tmp/downloads" "$tmp/cache" "$tmp/systemp"
status=0
AZ_BACKEND=headless \
AZ_E2E="$here/e2e/first_look.json" \
AZ_E2E_SHOT_DIR="$out" \
AZLIN_DATA="$tmp/data" \
AZLIN_CONFIG="$tmp/no-azlin-config.json" \
AZUL_DRIVES="$tmp/drives.json" \
AZDRIVE_HOME="$tmp/home" \
AZDRIVE_DOWNLOADS="$tmp/downloads" \
AZDRIVE_CACHE="$tmp/cache" \
AZDRIVE_DIALOGS=inline \
AZDRIVE_SYNC_POLL=3600 \
AZDRIVE_SYNC_SETTLE_MS=0 \
TMPDIR="$tmp/systemp" \
AZ_KEYRING_FILE="$tmp/keyring.json" \
    "$bin" "$@" > "$out/first_look.log" 2>&1 || status=$?

esc=$(printf '\033')
sed "s/${esc}\[[0-9;]*m//g" "$out/first_look.log" | sed -n 's/^.*\[e2e\] SHOT \(.*\)$/\1/p' |
    awk '{ printf "%02d %s\n", NR, $0 }' > "$out/captions.txt"
echo "first look of $bin (exit $status): $(sed "s/${esc}\[[0-9;]*m//g" "$out/first_look.log" | grep '^test result:' | tail -n 1)"
pictures=$(find "$out" -name '*.png' | wc -l | tr -d ' ')
echo "first look: $pictures picture(s) in $out"
[ "$pictures" -gt 0 ] || exit 1
exit "$status"
