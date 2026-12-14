#!/usr/bin/env bash
# fill.sh: writes a copy of an install script (install.sh or install.ps1) with its placeholders filled.
#
#   fill.sh TEMPLATE OUT PROGRAM PUBLIC_KEY_FILE TOOLS_SOURCE [PLATFORM=CHECK_TOOL_FILE]...
#
#   PROGRAM           the program the script installs (a name from hosts.json), or - to leave
#                     __PROGRAM__ for the server, which fills it by the host that asks
#   PUBLIC_KEY_FILE   the file of azlin_sign keygen: the public key of the release, 5,248 hex digits
#   TOOLS_SOURCE      where the script fetches from when no folder sits next to it (an https address)
#   PLATFORM=FILE     the check tool azlin-verify of that platform (x86_64-linux, aarch64-linux,
#                     x86_64-macos, aarch64-macos, x86_64-windows, aarch64-windows): its SHA-256
#                     is written into the script. A platform without a file gets "none": the script
#                     then says there is no signed install for it.
#
# The release key is the owner's. A test makes its own key with azlin_sign keygen and throws it away.
# fill.sh reads nothing but the files it is given and never overwrites its output.
set -euo pipefail
export LC_ALL=C

die() {
  printf 'fill.sh: %s\n' "$*" >&2
  exit 2
}

[ $# -ge 5 ] || die "usage: fill.sh TEMPLATE OUT PROGRAM PUBLIC_KEY_FILE TOOLS_SOURCE [PLATFORM=CHECK_TOOL_FILE]..."
TEMPLATE="$1"
OUT="$2"
PROGRAM="$3"
KEY_FILE="$4"
TOOLS_SOURCE="$5"
shift 5

sha256_of() {
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum > /dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  else
    die "no sha256sum or shasum on this system"
  fi
}

[ -f "$TEMPLATE" ] || die "no template: $TEMPLATE"
[ -f "$KEY_FILE" ] || die "no public key file: $KEY_FILE"
[ ! -e "$OUT" ] || die "$OUT exists: fill.sh never overwrites"
case "$PROGRAM" in
  -) ;;
  '' | *[!a-z0-9-]*) die "the program name '$PROGRAM' is not a name of a program" ;;
esac
case "$TOOLS_SOURCE" in
  '' | *[!A-Za-z0-9:/._-]*) die "the tools source has characters that are not allowed: $TOOLS_SOURCE" ;;
esac
KEY="$(tr -d ' \r\n' < "$KEY_FILE")"
case "$KEY" in
  '' | *[!0-9a-f]*) die "the public key file is not lower case hex" ;;
esac
[ "${#KEY}" = 5248 ] || die "the public key has ${#KEY} hex digits, a suite 3 key has 5248"

PLATFORMS="x86_64-linux aarch64-linux x86_64-macos aarch64-macos x86_64-windows aarch64-windows"
SED_ARGS=(-e "s|__PUBLIC_KEY__|$KEY|g" -e "s|__TOOLS_SOURCE__|$TOOLS_SOURCE|g")
if [ "$PROGRAM" != "-" ]; then
  SED_ARGS+=(-e "s|__PROGRAM__|$PROGRAM|g")
fi

GIVEN=" "
for entry in "$@"; do
  platform="${entry%%=*}"
  file="${entry#*=}"
  [ "$platform" != "$entry" ] || die "'$entry' is not PLATFORM=FILE"
  case " $PLATFORMS " in
    *" $platform "*) ;;
    *) die "unknown platform '$platform' (one of: $PLATFORMS)" ;;
  esac
  [ -f "$file" ] || die "no check tool file for $platform: $file"
  GIVEN="$GIVEN$platform "
  SED_ARGS+=(-e "s|__VERIFY_SHA256_${platform//-/_}__|$(sha256_of "$file")|g")
done
for platform in $PLATFORMS; do
  case "$GIVEN" in
    *" $platform "*) ;;
    *) SED_ARGS+=(-e "s|__VERIFY_SHA256_${platform//-/_}__|none|g") ;;
  esac
done

sed "${SED_ARGS[@]}" "$TEMPLATE" > "$OUT"

if grep -nE '__(PUBLIC_KEY|TOOLS_SOURCE|VERIFY_SHA256_[a-z0-9_]+)__' "$OUT" > /dev/null; then
  rm -f -- "$OUT"
  die "a placeholder is left in the output (the template has one that fill.sh does not know)"
fi
if [ "$PROGRAM" != "-" ] && grep -n '__PROGRAM__' "$OUT" > /dev/null; then
  rm -f -- "$OUT"
  die "__PROGRAM__ is left in the output"
fi
printf 'fill.sh: wrote %s (program %s, platforms with a check tool:%s)\n' "$OUT" "$PROGRAM" "$GIVEN"
