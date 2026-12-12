#!/usr/bin/env bash
# The real macOS keychain with an unsigned release build: can it store a key and read it in
# a job, and what does another build get? For CI runners only: it changes the default
# keychain.
#   bash libs/azci/keychain-check.sh <AzCI built without test-hooks>
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
azci="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
base="$PWD/target/azci-keychain-$$"
mkdir -p "$base/checkout"
export AZCI_HOME="$base/jobs"
keychain="$base/check.keychain-db"
security create-keychain -p check "$keychain"
security set-keychain-settings "$keychain"
security unlock-keychain -p check "$keychain"
security list-keychains -d user -s "$keychain" login.keychain-db
security default-keychain -d user -s "$keychain"
# nothing here may wait for a dialog nobody answers
limited() { perl -e 'alarm 90; exec @ARGV' "$@"; }

"$azci" setup
cd "$base/checkout"
git init -q .
echo hello > input.txt
git add input.txt

echo "== this build stores a secret and a job reads it"
printf 'keychain-value-6502' | limited "$azci" secret set KEYCHAIN_CHECK
job=$(limited "$azci" run --secret KEYCHAIN_CHECK -- 'printf %s "$KEYCHAIN_CHECK" > seen.txt')
"$azci" wait "$job"
test "$(cat "$AZCI_HOME/jobs/$job/work/seen.txt")" = keychain-value-6502
echo "KEYCHAIN same build: stores and reads, no dialog"

echo "== another build reads the same key"
cp "$azci" "$base/AzCI-other"
codesign --force --sign - --identifier io.azlin.ci.other "$base/AzCI-other"
if limited "$base/AzCI-other" run --secret KEYCHAIN_CHECK -- true > "$base/other.log" 2>&1; then
  echo "KEYCHAIN other build: reads it without a dialog"
else
  echo "KEYCHAIN other build: does not get it without a dialog (macOS would ask once)"
fi
cat "$base/other.log"
