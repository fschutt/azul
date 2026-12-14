#!/usr/bin/env bash
# make-manifest.sh: writes the signed manifest of one program, and the program files next to it.
#
#   AZLIN_SIGN=PATH_TO_azlin_sign make-manifest.sh OUT_DIR PROGRAM VERSION SERIAL NEXT SECRET_FILE PLATFORM=FILE...
#
#   OUT_DIR      the folder that install.sh and install.ps1 read as their local source; it gets
#                OUT_DIR/PROGRAM/manifest, OUT_DIR/PROGRAM/manifest.sig and one file per platform
#   SERIAL       required: 1 to 20 digits, higher with every release. The install scripts refuse a
#                manifest with a lower serial than the one installed. To go back to an older program,
#                publish a NEW manifest with a higher serial that points at the older program.
#   NEXT         the text of the last line the install script prints: the next command for the user
#   SECRET_FILE  the secret key of azlin_sign keygen (the release key is the owner's: a test uses a key
#                of its own and throws it away)
#   PLATFORM=FILE  the program for that platform (x86_64-linux, aarch64-linux, x86_64-macos,
#                aarch64-macos, x86_64-windows, aarch64-windows); it is copied to
#                OUT_DIR/PROGRAM/PROGRAM-PLATFORM (with .exe on Windows)
#
# The manifest is text, signed as it is (the exact bytes) under the domain "azlin-install-manifest v1":
#
#   azlin-install-manifest 1
#   program azci
#   version 0.1.0
#   serial 7
#   next azci --help
#   file x86_64-linux azci-x86_64-linux <sha256> <size in bytes>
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

[ -n "$SIGN" ] && [ -x "$SIGN" ] || die "AZLIN_SIGN must name the azlin_sign program"
[ -f "$SECRET_FILE" ] || die "no secret key file: $SECRET_FILE"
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

sha256_of() {
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum > /dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  else
    die "no sha256sum or shasum on this system"
  fi
}

DIR="$OUT_DIR/$PROGRAM"
[ ! -e "$DIR/manifest" ] || die "$DIR/manifest exists: make-manifest.sh never overwrites"
mkdir -p "$DIR"

MANIFEST="$DIR/manifest"
{
  printf 'azlin-install-manifest 1\n'
  printf 'program %s\n' "$PROGRAM"
  printf 'version %s\n' "$VERSION"
  printf 'serial %s\n' "$SERIAL"
  printf 'next %s\n' "$NEXT"
} > "$MANIFEST"

for entry in "$@"; do
  platform="${entry%%=*}"
  file="${entry#*=}"
  [ "$platform" != "$entry" ] || die "'$entry' is not PLATFORM=FILE"
  case "$platform" in
    x86_64-linux | aarch64-linux | x86_64-macos | aarch64-macos) name="$PROGRAM-$platform" ;;
    x86_64-windows | aarch64-windows) name="$PROGRAM-$platform.exe" ;;
    *) die "unknown platform '$platform'" ;;
  esac
  [ -f "$file" ] || die "no program file for $platform: $file"
  cp "$file" "$DIR/$name"
  size="$(wc -c < "$DIR/$name" | tr -d ' ')"
  printf 'file %s %s %s %s\n' "$platform" "$name" "$(sha256_of "$DIR/$name")" "$size" >> "$MANIFEST"
done

"$SIGN" sign "$SECRET_FILE" "$MANIFEST" "$DIR/manifest.sig"
printf 'make-manifest.sh: wrote %s and %s\n' "$MANIFEST" "$DIR/manifest.sig"
