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
#                     is written into the script. FILE can also be sha256:<64 hex digits>, the pin
#                     of install/check-tools.json. A platform without a file gets "none": the script
#                     then says there is no signed install for it.
#
# A line of the template that holds only __BASELINES__ is replaced by the baselines of x86_64 (the processor levels of the files in
# a manifest): worker/make-baselines.mjs reads them from libs/azci/src/artifact.rs, so they exist once. That needs node.
#
# The release key is the owner's. A test makes its own key with azlin_sign keygen and throws it away.
# The script prints one line at its start with the key id (the id that azlin_sign keygen prints), so that a person can
# compare it with the id the owner publishes. With AZLIN_FILL_TEST_KEY=1 the line also says that it holds a test key only.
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

# The key id of azlin-crypto for a suite 3 key: the first 16 bytes (32 hex digits) of SHA-384 over the suite number
# 0x0003 (two bytes, big endian) and the key bytes. It is what `azlin_sign keygen` prints as "key <id>".
key_id_of() {
  local escaped
  escaped="$(printf '0003%s' "$1" | sed 's/../\\x&/g')"
  # shellcheck disable=SC2059 # the escapes are the bytes
  if command -v sha384sum > /dev/null 2>&1; then
    printf "$escaped" | sha384sum | cut -c1-32
  elif command -v shasum > /dev/null 2>&1; then
    printf "$escaped" | shasum -a 384 | cut -c1-32
  else
    die "no sha384sum or shasum on this system"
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
KEY_ID="$(key_id_of "$KEY")"
case "$KEY_ID" in
  *[!0-9a-f]* | '') die "could not make the key id" ;;
esac
[ "${#KEY_ID}" = 32 ] || die "could not make the key id"

PLATFORMS="x86_64-linux aarch64-linux x86_64-macos aarch64-macos x86_64-windows aarch64-windows"
TEST_KEY_NOTE=""
if [ "${AZLIN_FILL_TEST_KEY:-}" = 1 ]; then
  TEST_KEY_NOTE="this script holds a test key only; the release key is not made yet"
fi
SED_ARGS=(-e "s|__PUBLIC_KEY__|$KEY|g" -e "s|__TOOLS_SOURCE__|$TOOLS_SOURCE|g" -e "s|__TEST_KEY_NOTE__|$TEST_KEY_NOTE|g" -e "s|__KEY_ID__|$KEY_ID|g")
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
  case "$file" in
    sha256:*)
      sum="${file#sha256:}"
      case "$sum" in
        *[!0-9a-f]*) die "the sha256 for $platform is not lower case hex" ;;
      esac
      [ "${#sum}" = 64 ] || die "the sha256 for $platform has ${#sum} digits, not 64"
      ;;
    *)
      [ -f "$file" ] || die "no check tool file for $platform: $file"
      sum="$(sha256_of "$file")"
      ;;
  esac
  GIVEN="$GIVEN$platform "
  SED_ARGS+=(-e "s|__VERIFY_SHA256_${platform//-/_}__|$sum|g")
done
for platform in $PLATFORMS; do
  case "$GIVEN" in
    *" $platform "*) ;;
    *) SED_ARGS+=(-e "s|__VERIFY_SHA256_${platform//-/_}__|none|g") ;;
  esac
done

if grep -q '^__BASELINES__$' "$TEMPLATE"; then
  case "$TEMPLATE" in
    *.ps1) KIND=ps1 ;;
    *) KIND=sh ;;
  esac
  command -v node > /dev/null 2>&1 || die "node is needed to write the baselines into $TEMPLATE"
  BASELINES_PART="$(node "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/../worker/make-baselines.mjs" "$KIND")" || die "make-baselines.mjs stopped"
  sed "${SED_ARGS[@]}" "$TEMPLATE" | PART="$BASELINES_PART" awk '$0 == "__BASELINES__" { print ENVIRON["PART"]; next } { print }' > "$OUT"
else
  sed "${SED_ARGS[@]}" "$TEMPLATE" > "$OUT"
fi

if grep -nE '__(PUBLIC_KEY|KEY_ID|TOOLS_SOURCE|TEST_KEY_NOTE|BASELINES|VERIFY_SHA256_[a-z0-9_]+)__' "$OUT" > /dev/null; then
  rm -f -- "$OUT"
  die "a placeholder is left in the output (the template has one that fill.sh does not know)"
fi
if [ "$PROGRAM" != "-" ] && grep -n '__PROGRAM__' "$OUT" > /dev/null; then
  rm -f -- "$OUT"
  die "__PROGRAM__ is left in the output"
fi
printf 'fill.sh: wrote %s (program %s, platforms with a check tool:%s)\n' "$OUT" "$PROGRAM" "$GIVEN"
