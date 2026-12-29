#!/usr/bin/env bash
# make-manifest.sh: writes the signed manifest of one program, and the program files next to it.
#
#   AZLIN_SIGN=PATH_TO_azlin_sign make-manifest.sh OUT_DIR PROGRAM VERSION SERIAL NEXT SECRET_FILE PLATFORM[@LEVEL]=FILE...
#
#   OUT_DIR      the folder that install.sh and install.ps1 read as their local source; it gets
#                OUT_DIR/PROGRAM/manifest, OUT_DIR/PROGRAM/manifest.sig and one file per platform
#   SERIAL       required: 1 to 20 digits, higher with every release. The install scripts refuse a
#                manifest with a lower serial than the one installed. To go back to an older program,
#                publish a NEW manifest with a higher serial that points at the older program.
#   NEXT         the text of the last line the install script prints: the next command for the user
#   SECRET_FILE  the secret key of azlin_sign keygen (the release key is the owner's: a test uses a key
#                of its own and throws it away). - writes the manifest without a signature: the holder of the release key signs
#                the file OUT_DIR/PROGRAM/manifest into OUT_DIR/PROGRAM/manifest.sig as the last step (release.sh). AZLIN_SIGN is not needed then.
#   PLATFORM[@LEVEL]=FILE  the program for that platform (x86_64-linux, aarch64-linux, x86_64-macos,
#                aarch64-macos, x86_64-windows, aarch64-windows; server-x86_64-linux and server-aarch64-linux for the
#                program of azproxy that `azproxy install` copies to a server, runner-... for its app runner, root-... for the program that carries out the orders of a server's owner, engine-... and package-php for a server that gets the runner, package-php-browser for the sites whose PHP a browser runs, no LEVEL); it is copied to
#                OUT_DIR/PROGRAM/PROGRAM-PLATFORM[-LEVEL] (with .exe on Windows). A platform of x86_64
#                takes a LEVEL, the processor level the file is built for (x86-64-v2, x86-64-v3 or
#                x86-64-v4: the baselines of libs/azci/src/artifact.rs), and one file for each level;
#                the install script takes the best level that the processor runs. Any other platform
#                takes no LEVEL: one file.
#
# The manifest records the time it was written as an issued line, in seconds since 1970 (the clock of this machine). The
# install scripts refuse a manifest older than their limit (400 days), so a fresh install takes a recent signed manifest
# only. AZLIN_MANIFEST_ISSUED replaces the clock; the tests use it.
#
# holes/PROGRAM.txt beside this script (AZLIN_MANIFEST_HOLES names another file) lists the holes of the program that are mended, one line for each:
# `ID WEIGHT FROM BELOW WORDS`. FROM is the first version with the hole (-: all before), BELOW the first one without it. Each becomes a line
# `hole ...` of the manifest, and a machine with one of these versions tells it (libs/watch). A line goes in with the release that mends it, never before.
#
# The manifest is text, signed as it is (the exact bytes) under the domain "azlin-install-manifest v1".
# Format 2 is what this script writes:
#
#   azlin-install-manifest 2
#   program azci
#   version 0.1.1
#   serial 7
#   issued 1797500000
#   next azci --help
#   file x86_64-linux azci-x86_64-linux-x86-64-v2 <sha256> <size in bytes> x86-64-v2
#   file x86_64-linux azci-x86_64-linux-x86-64-v3 <sha256> <size in bytes> x86-64-v3
#   file aarch64-linux azci-aarch64-linux <sha256> <size in bytes>
#
# AZLIN_MANIFEST_FORMAT=1 writes a manifest of format 1 instead (one file for each platform, no level): the tests of the install scripts use it to
# check that a manifest of that format still installs. The default is 2.
#
# The file line has a last word, the level, on every file line of an x86_64 platform and on no other. Format 1 is the same
# manifest without the last word (and with the first line azlin-install-manifest 1): the install scripts still read it and
# install the file of the platform as it is. A script of format 1 refuses a manifest of format 2.
#
# The signature file is the signature set of azlin-crypto (suite 3, Ed25519 and ML-DSA-87).
set -euo pipefail
export LC_ALL=C

die() {
  printf 'make-manifest.sh: %s\n' "$*" >&2
  exit 2
}

[ $# -ge 7 ] || die "usage: AZLIN_SIGN=PATH make-manifest.sh OUT_DIR PROGRAM VERSION SERIAL NEXT SECRET_FILE PLATFORM=FILE... (the serial is required)"
OUT_DIR="$1"
PROGRAM="$2"
VERSION="$3"
SERIAL="$4"
NEXT="$5"
SECRET_FILE="$6"
shift 6
SIGN="${AZLIN_SIGN:-}"
FORMAT="${AZLIN_MANIFEST_FORMAT:-2}"
case "$FORMAT" in
  1 | 2) ;;
  *) die "AZLIN_MANIFEST_FORMAT is 1 or 2, not '$FORMAT'" ;;
esac

if [ "$SECRET_FILE" != - ]; then
  [ -n "$SIGN" ] && [ -x "$SIGN" ] || die "AZLIN_SIGN must name the azlin_sign program"
  [ -f "$SECRET_FILE" ] || die "no secret key file: $SECRET_FILE"
fi
case "$PROGRAM" in
  '' | *[!a-z0-9-]*) die "the program name '$PROGRAM' is not a name of a program" ;;
esac
case "$VERSION" in
  '' | *[!0-9A-Za-z._+-]*) die "the version '$VERSION' has characters that are not allowed" ;;
esac
case "$SERIAL" in
  '' | *[!0-9]*) die "the serial '$SERIAL' is not digits: it is 1 to 20 digits, higher with every release" ;;
esac
[ "${#SERIAL}" -le 20 ] || die "the serial '$SERIAL' has more than 20 digits"
case "$NEXT" in
  '' | *[![:print:]]*) die "the next text must be printable ASCII and not empty" ;;
esac
NEEDS_CLIENT="${AZLIN_MANIFEST_NEEDS_CLIENT:-}"
case "$NEEDS_CLIENT" in
  *[!0-9]*) die "AZLIN_MANIFEST_NEEDS_CLIENT is a number, not '$NEEDS_CLIENT'" ;;
esac
WORKSPACE="${AZLIN_MANIFEST_WORKSPACE:-}"
case "$WORKSPACE" in
  *[!0-9A-Za-z._+-]*) die "AZLIN_MANIFEST_WORKSPACE is a version, not '$WORKSPACE'" ;;
esac
ISSUED="${AZLIN_MANIFEST_ISSUED:-$(date +%s)}"
case "$ISSUED" in
  '' | *[!0-9]*) die "the issued time '$ISSUED' is not seconds since 1970 (digits)" ;;
esac
[ "${#ISSUED}" -le 12 ] || die "the issued time '$ISSUED' has more than 12 digits"

sha256_of() {
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum > /dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  else
    die "no sha256sum or shasum on this system"
  fi
}

HOLES="${AZLIN_MANIFEST_HOLES:-$(dirname "$0")/holes/$PROGRAM.txt}"
if [ -f "$HOLES" ]; then
  CODE=0
  BAD="$(grep -Ev '^(#.*)?$|^[A-Z0-9-]{3,40} (low|medium|high|critical) (-|[0-9][0-9A-Za-z.]*) [0-9][0-9A-Za-z.]* [[:print:]]{1,250}$' "$HOLES")" || CODE=$?
  # 1: every line fits
  [ "$CODE" = 1 ] || die "$HOLES: not ID WEIGHT FROM BELOW WORDS (at most 250 characters): $BAD"
elif [ -n "${AZLIN_MANIFEST_HOLES:-}" ]; then
  die "no file $HOLES"
fi

DIR="$OUT_DIR/$PROGRAM"
[ ! -e "$DIR/manifest" ] || die "$DIR/manifest exists: make-manifest.sh never overwrites"
mkdir -p "$DIR"

MANIFEST="$DIR/manifest"
{
  printf 'azlin-install-manifest %s\n' "$FORMAT"
  printf 'program %s\n' "$PROGRAM"
  printf 'version %s\n' "$VERSION"
  printf 'serial %s\n' "$SERIAL"
  printf 'issued %s\n' "$ISSUED"
  printf 'next %s\n' "$NEXT"
  # what a program that updates servers must be able to do (CLIENT_LEVEL in libs/azproxy/src/server_program.rs), and the
  # AzWorkspace that goes with the release; the install scripts read neither line
  if [ -n "$NEEDS_CLIENT" ]; then printf 'needs-client %s\n' "$NEEDS_CLIENT"; fi
  if [ -n "$WORKSPACE" ]; then printf 'azworkspace %s\n' "$WORKSPACE"; fi
  # awk ends each line, also the last one of a file that stops without a line end: the line behind it stays a line of its own
  if [ -f "$HOLES" ]; then awk '!/^(#.*)?$/ { print "hole " $0 }' "$HOLES"; fi
} > "$MANIFEST"

SEEN=" "
for entry in "$@"; do
  spec="${entry%%=*}"
  file="${entry#*=}"
  [ "$spec" != "$entry" ] || die "'$entry' is not PLATFORM[@LEVEL]=FILE"
  platform="${spec%%@*}"
  level=""
  if [ "$platform" != "$spec" ]; then level="${spec#*@}"; fi
  case "$platform" in
    x86_64-linux | aarch64-linux | x86_64-macos | aarch64-macos) suffix="" ;;
    # the program of azproxy for a server (static musl), which `azproxy install` fetches; the install scripts take no such line
    server-x86_64-linux | server-aarch64-linux) suffix="" ;;
    # the app runner (azrun) that belongs to it: an update of a server takes both
    runner-x86_64-linux | runner-aarch64-linux) suffix="" ;;
    # azlin-root, which AzWorkspace brings to a server: it carries out the signed orders of the owner
    root-x86_64-linux | root-aarch64-linux) suffix="" ;;
    # what the runner needs on a server that had none: the engine (wasmer) and the package with PHP, which is one for every CPU
    engine-x86_64-linux | engine-aarch64-linux | package-php) suffix="" ;;
    # PHP for the browsers of visitors (libs/php-client/runtime/build.sh), one file for every processor: `azproxy package` and `deploy` fetch it
    package-php-browser) suffix="" ;;
    # the notice with the licences of all these files (licences/make.py)
    licences) suffix="" ;;
    x86_64-windows | aarch64-windows) suffix=".exe" ;;
    *) die "unknown platform '$platform'" ;;
  esac
  case "$platform" in
    x86_64-*) [ "$FORMAT" = 1 ] || [ -n "$level" ] || die "$platform needs a processor level: $platform@x86-64-v2=FILE" ;;
    *) [ -z "$level" ] || die "$platform takes no processor level (got '$level')" ;;
  esac
  [ "$FORMAT" = 2 ] || [ -z "$level" ] || die "a manifest of format 1 has no processor levels (got '$level')"
  case "$level" in
    *[!a-z0-9-]*) die "the processor level '$level' has characters that are not allowed" ;;
  esac
  [ "${#level}" -le 20 ] || die "the processor level '$level' is longer than 20 characters"
  case "$SEEN" in
    *" $platform@$level "*) die "$platform${level:+ at $level} is there twice" ;;
  esac
  SEEN="$SEEN$platform@$level "
  [ -f "$file" ] || die "no program file for $platform: $file"
  name="$PROGRAM-$platform${level:+-$level}$suffix"
  cp "$file" "$DIR/$name"
  size="$(wc -c < "$DIR/$name" | tr -d ' ')"
  printf 'file %s %s %s %s%s\n' "$platform" "$name" "$(sha256_of "$DIR/$name")" "$size" "${level:+ $level}" >> "$MANIFEST"
done

if [ "$SECRET_FILE" = - ]; then
  printf 'make-manifest.sh: wrote %s, NOT SIGNED\n' "$MANIFEST"
  exit 0
fi
"$SIGN" sign "$SECRET_FILE" "$MANIFEST" "$DIR/manifest.sig"
printf 'make-manifest.sh: wrote %s and %s\n' "$MANIFEST" "$DIR/manifest.sig"
