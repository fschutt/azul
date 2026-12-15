#!/usr/bin/env bash
# install.sh: installs one program of Azlin from a signed manifest. No sudo, no root.
#
#   curl -fsSL ci.azlin.io/install.sh | bash       installs azci
#   curl -fsSL proxy.azlin.io/install.sh | bash    installs azproxy
#
# The server fills in the program that its host stands for (hosts.json). This file is a template:
# fill.sh writes the release key, the check of the helper and the program into a copy of it.
#
# The five steps, and what each one trusts:
#   1. It finds the system and the processor: <arch>-<os>, for example x86_64-linux.
#   2. It fetches the manifest of the program and its signature, and the check tool azlin-verify.
#   3. It compares the SHA-256 of azlin-verify with the one written in THIS script, then runs it: it
#      checks the signature of the manifest against the public key written in THIS script (azlin-crypto,
#      suite 3: Ed25519 and ML-DSA-87, both must be good).
#   4. It fetches the program of this platform and compares its SHA-256 and its size with the manifest.
#   5. It puts the program in ~/.local/bin (or AZLIN_INSTALL_DIR) and prints the next command.
# So the chain of trust is: the TLS connection to the host that served this script, then the SHA-256 of
# the check tool and the public key in the script, then the signed manifest, then the SHA-256 of the
# program. Where the files come from (the tools host or a folder) is no part of that chain.
# The manifest has a line "serial N" inside the signed text. The script writes N to a file next to the
# program (.<program>.serial) after the install, and refuses a manifest with a LOWER serial (a rollback
# is a new manifest with a higher serial that points at the older program). A manifest without a serial
# installs only where no serial file exists. What is NOT protected: a FRESH install (no serial file yet)
# can still be handed an old signed manifest; that needs an expiry date, which is not in version 1.
#
# Settings by environment (all optional): AZLIN_INSTALL_SOURCE (a folder, or an https address; the
# default is the folder of this script when it holds <program>/manifest, else the tools host),
# AZLIN_INSTALL_DIR, AZLIN_INSTALL_PROGRAM, AZLIN_INSTALL_PLATFORM (for a test).
#
# Exit status: 0 installed; 1 an unexpected failure; 2 this system or this copy of the script cannot
# install (unsupported system, no tool, a template that was not filled); 3 a download failed;
# 4 a check failed (signature, SHA-256, size, manifest, serial) and nothing was installed; 5 the program could
# not be put in place.
if [ -z "${BASH_VERSION:-}" ]; then
  echo "azlin install: this script needs bash: curl -fsSL <host>/install.sh | bash (exit 2)" >&2
  exit 2
fi
set -euo pipefail
export LC_ALL=C

PROGRAM="${AZLIN_INSTALL_PROGRAM:-__PROGRAM__}"
PUBLIC_KEY="__PUBLIC_KEY__"
TOOLS_SOURCE="__TOOLS_SOURCE__"
TEST_KEY_NOTE="__TEST_KEY_NOTE__"
KEY_ID="__KEY_ID__"
STEPS=5
STEP=0
TMP=""

note() { printf '%s\n' "$*"; }
step() { STEP=$((STEP + 1)); printf '[%s/%s] %s\n' "$STEP" "$STEPS" "$*"; }
die() {
  local code="$1"
  shift
  printf 'azlin install: %s (exit %s)\n' "$*" "$code" >&2
  exit "$code"
}
cleanup() {
  if [ -n "$TMP" ] && [ -d "$TMP" ]; then rm -rf -- "$TMP"; fi
}
trap cleanup EXIT

case "$PROGRAM" in
  __*) die 2 "this is the template of the script: the server fills in the program, or set AZLIN_INSTALL_PROGRAM" ;;
  '' | *[!a-z0-9-]*) die 2 "the program name '$PROGRAM' is not a name of a program" ;;
esac
case "$PUBLIC_KEY" in
  '' | __* | *[!0-9a-fA-F]*) die 2 "this copy of the script has no release key (it is a template)" ;;
esac
# The first line says which key this script holds: its id, to compare with the id the owner publishes, and when it is
# a test key (fill.sh with AZLIN_FILL_TEST_KEY=1) that it is one.
if [ -n "$TEST_KEY_NOTE" ]; then
  note "azlin install: $TEST_KEY_NOTE (key id $KEY_ID)"
else
  note "azlin install: release key id $KEY_ID"
fi

sha256_of() {
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum > /dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  elif command -v openssl > /dev/null 2>&1; then
    openssl dgst -sha256 "$1" | sed 's/^.*= //'
  else
    die 2 "no sha256sum, shasum or openssl on this system"
  fi
}

# A serial is 1 to 20 digits; two serials are compared as numbers, however long they are.
serial_valid() {
  case "$1" in
    '' | *[!0-9]*) return 1 ;;
  esac
  [ "${#1}" -le 20 ]
}
serial_norm() {
  local s="$1"
  while [ "${#s}" -gt 1 ] && [ "${s:0:1}" = 0 ]; do
    s="${s:1}"
  done
  printf '%s' "$s"
}
serial_less() { # serial_less A B: A is lower than B
  local a b
  a="$(serial_norm "$1")"
  b="$(serial_norm "$2")"
  if [ "${#a}" -ne "${#b}" ]; then
    [ "${#a}" -lt "${#b}" ]
  else
    [[ "$a" < "$b" ]]
  fi
}

# step 1: the system
if [ -n "${AZLIN_INSTALL_PLATFORM:-}" ]; then
  PLATFORM="$AZLIN_INSTALL_PLATFORM"
else
  case "$(uname -s)" in
    Linux) OS=linux ;;
    Darwin) OS=macos ;;
    MINGW* | MSYS* | CYGWIN*) die 2 "this is Windows: use install.ps1 in PowerShell" ;;
    *) die 2 "unsupported system: $(uname -s)" ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) ARCH=x86_64 ;;
    aarch64 | arm64) ARCH=aarch64 ;;
    *) die 2 "unsupported processor: $(uname -m)" ;;
  esac
  PLATFORM="$ARCH-$OS"
fi
step "system: $PLATFORM"
case "$PLATFORM" in
  x86_64-linux) VERIFY_SHA256="__VERIFY_SHA256_x86_64_linux__" ;;
  aarch64-linux) VERIFY_SHA256="__VERIFY_SHA256_aarch64_linux__" ;;
  x86_64-macos) VERIFY_SHA256="__VERIFY_SHA256_x86_64_macos__" ;;
  aarch64-macos) VERIFY_SHA256="__VERIFY_SHA256_aarch64_macos__" ;;
  *) die 2 "unsupported system and processor: $PLATFORM" ;;
esac
case "$VERIFY_SHA256" in
  none) die 2 "there is no signed install for $PLATFORM yet" ;;
  '' | __* | *[!0-9a-f]*) die 2 "this copy of the script has no check tool for $PLATFORM (it is a template)" ;;
esac

# where the files come from
SOURCE="${AZLIN_INSTALL_SOURCE:-}"
if [ -z "$SOURCE" ]; then
  HERE=""
  if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  fi
  if [ -n "$HERE" ] && [ -f "$HERE/$PROGRAM/manifest" ]; then
    SOURCE="$HERE"
  else
    SOURCE="$TOOLS_SOURCE"
  fi
fi
case "$SOURCE" in
  file://*) SOURCE="${SOURCE#file://}" ;;
esac
case "$SOURCE" in
  https://*) ;;
  /*) ;;
  *) die 2 "the source must be an https address or a folder with an absolute path: $SOURCE" ;;
esac

fetch() { # fetch NAME DEST: NAME below the source, into DEST
  local name="$1" dest="$2"
  case "$SOURCE" in
    https://*)
      if command -v curl > /dev/null 2>&1; then
        curl -fsSL --retry 3 --proto '=https' --tlsv1.2 -o "$dest" "$SOURCE/$name" || die 3 "download failed: $SOURCE/$name"
      elif command -v wget > /dev/null 2>&1; then
        wget -q --https-only -O "$dest" "$SOURCE/$name" || die 3 "download failed: $SOURCE/$name"
      else
        die 2 "neither curl nor wget is installed"
      fi
      ;;
    *)
      [ -f "$SOURCE/$name" ] || die 3 "not in the local source: $SOURCE/$name"
      cp "$SOURCE/$name" "$dest" || die 3 "cannot copy $SOURCE/$name"
      ;;
  esac
}

TMP="$(mktemp -d "${TMPDIR:-/tmp}/azlin-install.XXXXXX")" || die 1 "cannot make a temporary folder"

# step 2: the manifest and the check tool
step "fetching the manifest of $PROGRAM and the check tool"
fetch "$PROGRAM/manifest" "$TMP/manifest"
fetch "$PROGRAM/manifest.sig" "$TMP/manifest.sig"
fetch "azlin-verify-$PLATFORM" "$TMP/azlin-verify"

# step 3: the check tool, then the signature
step "checking the check tool and the signature of the manifest"
GOT="$(sha256_of "$TMP/azlin-verify")"
[ "$GOT" = "$VERIFY_SHA256" ] || die 4 "azlin-verify-$PLATFORM has the sha256 $GOT, this script expects $VERIFY_SHA256"
chmod 755 "$TMP/azlin-verify"
"$TMP/azlin-verify" "$PUBLIC_KEY" "$TMP/manifest" "$TMP/manifest.sig" > "$TMP/verify.out" 2> "$TMP/verify.err" && RC=0 || RC=$?
if [ "$RC" != 0 ]; then
  case "$RC" in
    126 | 127) die 2 "cannot run the check tool: $(head -n 1 "$TMP/verify.err") (if $TMP is mounted noexec, set TMPDIR to another folder)" ;;
  esac
  die 4 "the signature of the manifest is not good: $(head -n 1 "$TMP/verify.err")"
fi

# the manifest is signed: now it can be read
[ "$(sed -n '1p' "$TMP/manifest")" = "azlin-install-manifest 1" ] || die 4 "the manifest has an unknown format"
MANIFEST_PROGRAM="$(awk '$1 == "program" { print $2; exit }' "$TMP/manifest")"
[ "$MANIFEST_PROGRAM" = "$PROGRAM" ] || die 4 "the manifest is for '$MANIFEST_PROGRAM', not for '$PROGRAM'"
VERSION="$(awk '$1 == "version" { print $2; exit }' "$TMP/manifest")"
case "$VERSION" in
  '' | *[!0-9A-Za-z._+-]*) die 4 "the manifest has no usable version" ;;
esac
NEXT="$(awk '$1 == "next" { sub(/^next +/, ""); print; exit }' "$TMP/manifest")"
[ -n "$NEXT" ] || NEXT="$PROGRAM --help"
case "$NEXT" in
  *[![:print:]]*) die 4 "the next command in the manifest has characters that are not text" ;;
esac
LINE="$(awk -v p="$PLATFORM" '$1 == "file" && $2 == p { print $3, $4, $5; exit }' "$TMP/manifest")"
[ -n "$LINE" ] || die 2 "there is no build of $PROGRAM for $PLATFORM yet"
read -r FILE WANT_SHA WANT_SIZE <<< "$LINE"
case "$FILE" in
  '' | */* | .*) die 4 "the manifest names a file that is not a plain name: $FILE" ;;
esac
case "$WANT_SHA" in
  *[!0-9a-f]*) die 4 "the manifest has a sha256 that is not hex" ;;
esac
[ "${#WANT_SHA}" = 64 ] || die 4 "the manifest has a sha256 of the wrong length"
case "$WANT_SIZE" in
  '' | *[!0-9]*) die 4 "the manifest has a size that is not a number" ;;
esac

# where it goes, and the serial of what is installed there
if [ -n "${AZLIN_INSTALL_DIR:-}" ]; then
  DEST_DIR="$AZLIN_INSTALL_DIR"
else
  [ -n "${HOME:-}" ] || die 2 "HOME is not set: set AZLIN_INSTALL_DIR"
  DEST_DIR="$HOME/.local/bin"
fi
SERIAL_FILE="$DEST_DIR/.$PROGRAM.serial"
SERIAL_LINE="$(awk '$1 == "serial" { if (NF == 2) print "serial=" $2; else print "serial=bad"; exit }' "$TMP/manifest")"
MANIFEST_SERIAL=""
if [ -n "$SERIAL_LINE" ]; then
  MANIFEST_SERIAL="${SERIAL_LINE#serial=}"
  serial_valid "$MANIFEST_SERIAL" || die 4 "the manifest has a serial that is not digits (1 to 20)"
fi
if [ -e "$SERIAL_FILE" ]; then
  [ -f "$SERIAL_FILE" ] || die 4 "$SERIAL_FILE is not a file"
  INSTALLED_SERIAL="$(head -c 64 "$SERIAL_FILE")"
  serial_valid "$INSTALLED_SERIAL" || die 4 "$SERIAL_FILE holds something else than a serial (1 to 20 digits): look at it, and move it away to install again"
  [ -n "$MANIFEST_SERIAL" ] || die 4 "the manifest has no serial, but $PROGRAM is installed with serial $INSTALLED_SERIAL: a manifest without a serial installs only where no serial file exists"
  if serial_less "$MANIFEST_SERIAL" "$INSTALLED_SERIAL"; then
    die 4 "the manifest has serial $MANIFEST_SERIAL, lower than the installed serial $INSTALLED_SERIAL: to go back to an older program, publish a new manifest with a higher serial that points at the older program"
  fi
fi

# step 4: the program
step "fetching $PROGRAM $VERSION for $PLATFORM and checking its sha256"
fetch "$PROGRAM/$FILE" "$TMP/program"
GOT_SIZE="$(wc -c < "$TMP/program" | tr -d ' ')"
[ "$GOT_SIZE" = "$WANT_SIZE" ] || die 4 "$FILE has $GOT_SIZE bytes, the manifest says $WANT_SIZE"
GOT="$(sha256_of "$TMP/program")"
[ "$GOT" = "$WANT_SHA" ] || die 4 "$FILE has the sha256 $GOT, the manifest says $WANT_SHA"

# step 5: in place; the serial file is written last, when the program is in place and checked
step "installing into $DEST_DIR"
mkdir -p "$DEST_DIR" || die 5 "cannot make the folder $DEST_DIR"
cp "$TMP/program" "$DEST_DIR/.$PROGRAM.new" || die 5 "cannot write into $DEST_DIR"
chmod 755 "$DEST_DIR/.$PROGRAM.new" || die 5 "cannot make $DEST_DIR/.$PROGRAM.new executable"
mv -f "$DEST_DIR/.$PROGRAM.new" "$DEST_DIR/$PROGRAM" || die 5 "cannot put the program in place: $DEST_DIR/$PROGRAM"
if [ -n "$MANIFEST_SERIAL" ]; then
  printf '%s\n' "$MANIFEST_SERIAL" > "$SERIAL_FILE.new" || die 5 "the program is in place, but $SERIAL_FILE could not be written"
  mv -f "$SERIAL_FILE.new" "$SERIAL_FILE" || die 5 "the program is in place, but $SERIAL_FILE could not be written"
fi

note "Installed $PROGRAM $VERSION: $DEST_DIR/$PROGRAM (sha256 $WANT_SHA)"
case ":${PATH:-}:" in
  *":$DEST_DIR:"*) ;;
  *) note "$DEST_DIR is not in your PATH. Add it to your shell profile: export PATH=\"$DEST_DIR:\$PATH\"" ;;
esac
printf 'Next: %s\n' "$NEXT"
