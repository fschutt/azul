#!/usr/bin/env bash
# release.sh: a release of a program of the install hosts, in three steps, so that the release key is asked for once and last.
#
#   release.sh prepare OUT_DIR PROGRAM VERSION SERIAL COMMIT NEXT PLATFORM[@LEVEL]=FILE...
#       Makes OUT_DIR (it must not exist): PROGRAM/manifest (format 2, with its issued line), the program files, the text of the record of each
#       program for Linux and macOS (FILE.release, what `azci node add` checks), and rows.json. Signs nothing, needs no key and no network.
#       An azci for a Mac gets the flag `restrict` in its ad hoc signature (mac_restrict.py), and it is read back from the file of the release: with it
#       no other program of the user reads the environment of azci. A file that is signed with a certificate has to have the flag already.
#       It stops before it writes anything when a file is missing for one of the two processors of Linux, is built for the other one, or is a
#       test build (release_rows.py: a release of azproxy has server, runner, root and engine for both, the PHP package and the licences).
#   release.sh finish OUT_DIR RELEASE_SIGN
#       For the holder of the release key. It looks once more for test builds (scripts/check_no_test_hooks.py): one of them, and nothing is signed.
#       RELEASE_SIGN FILE SIG signs the manifest and each record. Then every signature is checked with
#       azlin-verify and the release key (release_check.py), and the folder of the upload is made (OUT_DIR/upload). It uploads nothing and prints the commands.
#
#   release.sh fetched OUT_DIR PROGRAM
#       After the upload: downloads the manifest and every file of it from the public address, as a visitor does, and compares each with what
#       `prepare` made. The release is out when this step is green.
#
# The issued time is the one of `prepare`. The install scripts refuse a manifest that is over 400 days old, or that has a lower serial than the one
# that is installed.
set -euo pipefail
export LC_ALL=C
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"

die() {
  printf 'release.sh: %s\n' "$*" >&2
  exit 2
}

sha384_of() {
  if command -v sha384sum > /dev/null 2>&1; then sha384sum "$1" | cut -d' ' -f1; else shasum -a 384 "$1" | cut -d' ' -f1; fi
}

# Every azci for a Mac in the release has the flag: read from the file that people get, before it is signed for and again before the upload.
restricted() { # OUT PROGRAM
  local file
  [ "$2" = azci ] || return 0
  for file in "$1/azci/azci-"*-macos; do
    [ ! -f "$file" ] || python3 -I "$HERE/mac_restrict.py" check "$file" || die "$file does not hide its environment: the flag restrict is missing"
  done
}

prepare() {
  [ $# -ge 7 ] || die "usage: release.sh prepare OUT_DIR PROGRAM VERSION SERIAL COMMIT NEXT PLATFORM[@LEVEL]=FILE..."
  local out="$1" program="$2" version="$3" serial="$4" commit="$5" next="$6"
  shift 6
  [ ! -e "$out" ] || die "$out exists: a release is never written over another one"
  [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || die "the commit is 40 hex digits, not '$commit'"
  python3 -B -I "$HERE/release_rows.py" whole "$program" "$@" # before anything is written
  mkdir -p "$out"
  local one platform files=()
  for one in "$@"; do
    platform="${one%%=*}"
    case "$program-$platform" in
      azci-*-macos)
        # a copy: the file of the build stays what it is
        cp "${one#*=}" "$out/$platform.signed"
        python3 -I "$HERE/mac_restrict.py" check "$out/$platform.signed" > /dev/null 2>&1 || python3 -I "$HERE/mac_restrict.py" sign "$out/$platform.signed" || die "the azci for $platform does not get the flag restrict"
        files+=("$platform=$out/$platform.signed") ;;
      *) files+=("$one") ;;
    esac
  done
  bash "$HERE/make-manifest.sh" "$out" "$program" "$version" "$serial" "$next" - "${files[@]}"
  for one in "$out"/*.signed; do
    [ ! -f "$one" ] || rm -- "$one"
  done
  restricted "$out" "$program"
  python3 -B -I "$HERE/release_rows.py" rows "$out" "$program" "$version" "$serial" "$commit"
  # what is signed later is what was made here
  (cd "$out" && while read -r file; do printf '%s  %s\n' "$(sha384_of "$file")" "$file"; done < to-sign.txt > to-sign.sha384)
  cat "$out/$program/manifest"
  printf 'next, by the holder of the release key: bash %s/release.sh finish %s RELEASE_SIGN\n' "$HERE" "$out"
}

finish() {
  [ $# -eq 2 ] || die "usage: release.sh finish OUT_DIR RELEASE_SIGN"
  local out="$1" sign="$2" file want
  [ -f "$out/to-sign.sha384" ] || die "$out holds no prepared release"
  [ -x "$sign" ] || die "$sign is not a program"
  [ ! -e "$out/upload" ] || die "$out/upload exists"
  [ ! -d "$out/azci" ] || restricted "$out" azci
  while read -r want file; do
    [ "$(sha384_of "$out/$file")" = "$want" ] || die "$file changed after it was prepared: nothing was signed"
  done < "$out/to-sign.sha384"
  # a manifest that is signed says that everybody can start these files as root
  find "$out" -type f -exec python3 -B -I "$REPO/scripts/check_no_test_hooks.py" {} + || die "a file of the release is a test build: nothing was signed"
  while read -r want file; do
    [ -e "$out/$file.sig" ] || "$sign" "$out/$file" "$out/$file.sig"
    python3 "$REPO/libs/azci-tools/release_check.py" ${RELEASE_KEY_FILE:+--key "$RELEASE_KEY_FILE"} file "$out/$file" "$out/$file.sig"
  done < "$out/to-sign.sha384"
  python3 "$HERE/store-rows.py" "$out/upload" "$out/rows.json"
  cat << TXT
signed and checked. The upload, with AZCI_TURSO_URL and AZCI_TURSO_TOKEN in the environment only:
  python3 $REPO/libs/azci-tools/upload.py --dry-run --list $out/upload-list.json $out/upload
  python3 $REPO/libs/azci-tools/upload.py --list $out/upload-list.json $out/upload
and after it, the check that a visitor gets every file as it was made:
  bash $HERE/release.sh fetched $out PROGRAM
TXT
}

fetched() {
  [ $# -ge 2 ] || die "usage: release.sh fetched OUT_DIR PROGRAM [ADDRESS]"
  python3 -B -I "$HERE/release_rows.py" fetched "$@"
}

case "${1:-}" in
  prepare | finish | fetched) step="$1"; shift; "$step" "$@" ;;
  *) die "usage: release.sh prepare ... | release.sh finish ... | release.sh fetched ..." ;;
esac
