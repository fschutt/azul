#!/usr/bin/env bash
{ # The first part is one group, which bash reads to its end before it runs a line of it.
  # Stop with a clear message when a shell other than bash runs this script, for example "curl ... | sh".
  if [ -z "${BASH_VERSION:-}" ]; then
    echo "azlin install: this script needs bash: curl -fsSL <host>/install.sh | bash (exit 2)" >&2
    exit 2
  fi
  # bash runs a script from a pipe while it still arrives. When the download breaks off, bash sees the end of the script and ends
  # as if all were done. Everything that acts is therefore in the function main, and the last line of the script calls it. WHOLE
  # becomes yes in the first line of main. Example: the connection breaks at line 300, main is never called, and finish says so.
  WHOLE=no
  # TMP is the temporary folder and CHILD the program that runs just now. Both are empty while there is none.
  TMP=""
  CHILD=""
  # finish runs when the script ends, whatever the reason (the last line, a failed check, Ctrl-C). It stops the program that still
  # runs, with every process that it started, and removes the temporary folder with the downloads.
  finish() {
    if [ -n "$CHILD" ]; then kill -9 -- "-$CHILD" 2> /dev/null || true; fi # drop: it may have ended just now
    if [ -n "$TMP" ] && [ -d "$TMP" ]; then rm -rf -- "$TMP"; fi
    if [ "$WHOLE" = no ]; then
      echo "azlin install: the download of this script broke off before the install began: run the same line again (exit 3)" >&2
      exit 3
    fi
  }
  trap finish EXIT
}
#
# install.sh installs one Azlin program (azci or azproxy) from a signed manifest, as the current user.
#
#   curl -fsSL https://ci.azlin.io/install.sh | bash       installs azci
#   curl -fsSL https://proxy.azlin.io/install.sh | bash    installs azproxy
#
# The server writes three values into the copy it serves: the program of the host, the public key of the
# release and, for each platform, the SHA-256 of the check tool azlin-verify (the program that verifies the
# signature of the manifest). Windows uses install.ps1 instead.
#
# The five steps, in order. Each one prints a line that starts with [n/5].
#   1. Detect the system and the processor as <arch>-<os>, for example x86_64-linux.
#   2. Fetch the manifest, its signature and the check tool azlin-verify into a temporary folder.
#   3. Compare the SHA-256 of azlin-verify with the one in this script and run it to verify the signature of
#      the manifest with the public key in this script. Then read the manifest and apply the serial rule.
#   4. Fetch the program for this platform and compare its size and SHA-256 with the manifest.
#   5. Copy the program into the install folder and print the next command.
#
# Processor levels:
# - A manifest of format 2 lists, for an x86_64 platform, one file for each processor level (x86-64-v2, x86-64-v3, x86-64-v4):
#   the last word of the file line names the level. The script reads the features of the processor (/proc/cpuinfo on Linux,
#   sysctl on an Intel Mac), takes the best level that the processor runs, and runs the downloaded file once with --version.
#   When that run stops on an illegal instruction, the script says so in one line and takes the next lower level.
# - Every other build is run once with --version too, before it is installed. A build that does not start on this machine, or
#   that does not answer within a minute, is refused, and the program that was installed before stays.
# - The levels and the names of their features are written into this script from libs/azci/src/artifact.rs, where they exist once.
# - A manifest of format 1, and every file line without a level (arm64, a Mac with Apple silicon), names one file for the
#   platform.
#
# Time limits:
# - A server that does not answer within 20 seconds, or sends less than 1000 bytes a second for 30 seconds, is tried two or
#   three times more and then given up. A connection that breaks is tried again twice. Each try ends after an hour at the latest.
# - A download is stopped when the file grows clearly larger than it may be.
# - azlin-verify and the first run of the program have a minute each.
#
# Changes on this machine:
# - It creates the install folder if it is missing and writes the program there (mode 755). The default folder
#   is ~/.local/bin. When the manifest has a serial, it also writes .<program>.serial next to the program.
# - It makes a temporary folder under $TMPDIR (default /tmp) and removes it when the script ends.
# - It runs as the current user and does not use sudo.
# - It does not edit a shell profile or the PATH. If the install folder is not on the PATH, it prints a hint.
# - It runs the downloaded program azlin-verify, which reads the public key, the manifest and the signature,
#   prints one line and contacts no one. It runs only after its SHA-256 matches the one in this script.
# - It runs the program to install once with --version, after its size and SHA-256 match the manifest.
#
# Chain of trust:
# - TLS protects the connection to the host that served this script. Downloads are requested over https.
# - This script holds the SHA-256 of the check tool azlin-verify and the public key of the release.
# - azlin-verify checks the signature of the manifest against that public key. The signature has two parts,
#   Ed25519 and ML-DSA-87, and both must verify.
# - The signed manifest lists the SHA-256 and the size of the program, and this script compares both.
# - The download source needs no trust, because every file is checked against this script or the signed
#   manifest.
#
# Rollback protection:
# - After an install, the script stores the serial of the signed manifest ("serial N") next to the program and
#   rejects a later manifest with a lower serial, so an older signed manifest cannot replace a newer program.
# - A fresh install has no stored serial yet. The manifest therefore carries the time it was written ("issued N", seconds
#   since 1970, covered by the signature), and the script refuses a manifest issued more than 400 days ago, or one that lacks
#   an issued line. A manifest issued more than two days in the future points at a wrong clock and is refused too.
# - The id of the release key is printed at the start and again at the end of the install, so that a person can compare it
#   with the published id.
#
# Environment variables (all optional):
# - AZLIN_INSTALL_SOURCE is an https address or a folder with an absolute path (a file:// prefix is accepted).
#   The default is the folder of this script when it holds <program>/manifest, and the tools host otherwise.
# - AZLIN_INSTALL_DIR is the install folder. The default is $HOME/.local/bin.
# - AZLIN_INSTALL_PROGRAM is the program to install. The default is the one written into this script.
# - AZLIN_INSTALL_MAX_AGE_DAYS is the number of days (1 to 99999) that a manifest may be old. The default is 400.
# - AZLIN_INSTALL_PLATFORM is <arch>-<os> and replaces the detected system. It is meant for tests.
# - AZLIN_INSTALL_CPUINFO is a file in the format of /proc/cpuinfo that replaces it. It is meant for tests.
# - TMPDIR is the folder for the temporary files. The default is /tmp.
#
# Exit status:
# - 0 means the program is installed. 1 means an unexpected failure.
# - 2 means this system or this copy cannot install (unsupported system, missing tool, unfilled template, a processor that runs
#   none of the files of the manifest, a program that does not start here).
# - 3 means a file could not be fetched, or this script itself arrived only in part.
# - 5 means a file could not be written into the install folder.
# - 4 means a check failed (signature, SHA-256, size, manifest, age of the manifest or serial). The install folder is unchanged.

# Stop at the first failed command or unset variable, and fail a pipeline when any part of it fails.
# The C locale makes the character ranges and the "<" comparison below follow ASCII order.
set -euo pipefail
export LC_ALL=C

# Values that the server writes into the copy it serves, and the state of the run.
# - PROGRAM is the program to install. AZLIN_INSTALL_PROGRAM replaces it.
# - PUBLIC_KEY is the hex public key of the release. The manifest signature must verify against it.
# - TOOLS_SOURCE is the https address that the files come from by default.
# - TEST_KEY_NOTE is empty for a release key and a short sentence for a test key.
# - KEY_ID identifies the public key.
# - STEPS is the number of steps, and STEP counts them.
# - SELF is the file of this script. It is empty for a script piped into bash.
# - TIMED_OUT tells whether the last call of limited ended at its time limit.
PROGRAM="${AZLIN_INSTALL_PROGRAM:-__PROGRAM__}"
PUBLIC_KEY="__PUBLIC_KEY__"
TOOLS_SOURCE="__TOOLS_SOURCE__"
TEST_KEY_NOTE="__TEST_KEY_NOTE__"
KEY_ID="__KEY_ID__"
STEPS=5
STEP=0
SELF="${BASH_SOURCE[0]:-}"
TIMED_OUT=no

# note prints a message line.
note() { printf '%s\n' "$*"; }
# step counts a step and prints "[n/5] text".
step() { STEP=$((STEP + 1)); printf '[%s/%s] %s\n' "$STEP" "$STEPS" "$*"; }
# die prints "azlin install: text (exit N)" to standard error and exits with the status N.
die() {
  local code="$1"
  shift
  printf 'azlin install: %s (exit %s)\n' "$*" "$code" >&2
  exit "$code"
}

# sha256_of prints the SHA-256 of a file, using sha256sum, shasum or openssl, whichever the system has.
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

# A serial is 1 to 20 digits. That can exceed shell arithmetic, so serials are compared as digit strings.
# serial_valid succeeds when its argument is 1 to 20 digits.
serial_valid() {
  case "$1" in
    '' | *[!0-9]*) return 1 ;;
  esac
  [ "${#1}" -le 20 ]
}
# serial_norm prints a serial without leading zeros, so that 007 and 7 are the same serial.
serial_norm() {
  local s="$1"
  while [ "${#s}" -gt 1 ] && [ "${s:0:1}" = 0 ]; do
    s="${s:1}"
  done
  printf '%s' "$s"
}
# serial_less succeeds when serial A is lower than serial B. It compares the length first, then the digits.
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

# levels defines BASELINES, baseline_needs and mac_feature: the processor levels and the names of their features. The server writes
# them into the copy it serves.
levels() {
__BASELINES__
}

# cpu_flags prints the features of this processor, one per line, in the names of /proc/cpuinfo. It prints no line when the system
# does not tell them: Linux tells them in /proc/cpuinfo (AZLIN_INSTALL_CPUINFO names another file), an Intel Mac through sysctl.
cpu_flags() {
  local word
  case "$PLATFORM" in
    *-linux)
      [ -r "${AZLIN_INSTALL_CPUINFO:-/proc/cpuinfo}" ] || return 0
      awk -F: '$1 ~ /^(flags|Features)[ \t]*$/ { n = split($2, names, " "); for (i = 1; i <= n; i++) print names[i]; exit }' "${AZLIN_INSTALL_CPUINFO:-/proc/cpuinfo}"
      ;;
    *-macos)
      for word in $(sysctl -n machdep.cpu.features machdep.cpu.leaf7_features machdep.cpu.extfeatures 2> /dev/null || true); do
        mac_feature "$word"
      done
      ;;
  esac
  return 0
}
# missing_features BASELINE prints the features of the baseline that this processor lacks, on one line.
# FLAGS holds the features of the processor, each one between spaces.
missing_features() {
  local need list=""
  for need in $(baseline_needs "$1"); do
    case "$FLAGS" in
      *" $need "*) ;;
      *) list="$list $need" ;;
    esac
  done
  printf '%s' "${list# }"
}

# limited SECONDS OUT ERR COMMAND... runs a command with a time limit, without input, and with its output in the files OUT and ERR.
# It returns the exit status of the command. A command that takes longer is stopped together with every process it started, and
# TIMED_OUT is yes afterwards. The command gets a process group of its own (set -m), so that one signal reaches all of them.
# Example: limited 60 out.txt err.txt azci --version
limited() {
  local end=$((SECONDS + $1)) out="$2" err="$3" code=0
  shift 3
  TIMED_OUT=no
  # The braces keep the messages of the shell out of the output, for example "Illegal instruction" for a program that stopped so.
  {
    set -m
    "$@" < /dev/null > "$out" 2> "$err" &
    CHILD=$!
    set +m
    while kill -0 "$CHILD"; do
      if [ "$SECONDS" -ge "$end" ]; then
        TIMED_OUT=yes
        kill -9 -- "-$CHILD" || true # drop: it may have ended just now
        break
      fi
      # The sleep of some small systems takes whole seconds only.
      sleep 0.1 || sleep 1
    done
    wait "$CHILD" || code=$?
  } 2> /dev/null
  CHILD=""
  return "$code"
}
# capped BYTES COMMAND... runs a command that can write a file of about that size at most. The system stops it at the limit.
# ulimit counts in blocks of 512 or 1024 bytes, depending on the bash, so the limit lies between BYTES and twice that.
capped() {
  ulimit -f "$(($1 / 512 + 2))" 2> /dev/null || true # drop: a lower limit that is set already stays
  shift
  exec "$@"
}

# download fetches one https address into a file with the tool of this system. It returns 0 when the file is there. Otherwise
# WHY says what happened, and AGAIN is yes when another try can help, for example after a connection that broke in the middle.
# - curl: https only, also after a redirect, and TLS 1.2 or newer. It tries a server that does not answer three times more itself.
# - GNU wget: https only. The wget of busybox has fewer options. Every file is checked afterwards, whoever sent it.
download() { # download ADDRESS DEST BYTES
  local address="$1" dest="$2" max="$3" out="$TMP/fetch.out" err="$TMP/fetch.err" code=0
  WHY=""
  AGAIN=no
  if command -v curl > /dev/null 2>&1; then
    limited 3600 "$out" "$err" capped "$max" curl -fsSL --connect-timeout 20 --speed-limit 1000 --speed-time 30 --retry 3 \
      --max-filesize "$max" --proto '=https' --tlsv1.2 -o "$dest" "$address" || code=$?
    case "$code" in
      0) return 0 ;;
      18 | 52 | 55 | 56 | 92) WHY="the connection broke before the file was complete" AGAIN=yes ;;
      28) WHY="the server did not answer, or sent less than 1000 bytes a second for 30 seconds" ;;
      63 | 153) WHY="the file is larger than the $max bytes that it may have" ;;
    esac
  elif command -v wget > /dev/null 2>&1; then
    case "$(wget --help 2>&1)" in
      *--https-only*) limited 3600 "$out" "$err" capped "$max" wget -nv --https-only --timeout=30 --tries=1 -O "$dest" "$address" || code=$? ;;
      *) limited 3600 "$out" "$err" capped "$max" wget -q -T 30 -O "$dest" "$address" || code=$? ;;
    esac
    case "$code" in
      0) return 0 ;;
      1) AGAIN=yes ;;
      4) WHY="the server did not answer, sent no data for 30 seconds, or the connection broke" AGAIN=yes ;;
      153) WHY="the file is larger than the $max bytes that it may have" ;;
    esac
  else
    die 2 "neither curl nor wget is installed"
  fi
  if [ "$TIMED_OUT" = yes ]; then WHY="it took longer than an hour" AGAIN=no; fi
  [ -n "$WHY" ] || WHY="$(tail -n 1 "$err")"
  return 1
}
# fetch copies one file from the source to a local path, from an https address or from a folder.
fetch() { # fetch NAME DEST BYTES: NAME below the source, into DEST. BYTES is the largest size that the file may have
  local name="$1" dest="$2" max="$3" try=1
  case "$SOURCE" in
    https://*)
      until download "$SOURCE/$name" "$dest" "$max"; do
        { [ "$AGAIN" = yes ] && [ "$try" -lt 3 ]; } || die 3 "download failed: $SOURCE/$name: $WHY"
        try=$((try + 1))
        note "azlin install: $WHY; fetching $name again (try $try of 3)"
        sleep 1
      done
      ;;
    *)
      [ -f "$SOURCE/$name" ] || die 3 "not in the local source: $SOURCE/$name"
      cp "$SOURCE/$name" "$dest" || die 3 "cannot copy $SOURCE/$name"
      ;;
  esac
}

# main installs the program. The last line of this script calls it, when the whole script has arrived.
main() {
  WHOLE=yes
  # Reject an unfilled template, and a program name that is not made of lowercase letters, digits and hyphens.
  # The name goes into file names and addresses, so this keeps slashes and dots out of them.
  case "$PROGRAM" in
    __*) die 2 "this is the template of the script: the server fills in the program, or set AZLIN_INSTALL_PROGRAM" ;;
    '' | *[!a-z0-9-]*) die 2 "the program name '$PROGRAM' is not a name of a program" ;;
  esac
  # Reject a copy that has no release key. The key must be a hex number.
  case "$PUBLIC_KEY" in
    '' | __* | *[!0-9a-fA-F]*) die 2 "this copy of the script has no release key (it is a template)" ;;
  esac
  # Print the id of the public key first, so that a person can compare it with the published id.
  # A script that holds a test key says so in this line.
  if [ -n "$TEST_KEY_NOTE" ]; then
    note "azlin install: $TEST_KEY_NOTE (key id $KEY_ID)"
  else
    note "azlin install: release key id $KEY_ID"
  fi
  levels

  # step 1: find the platform as <arch>-<os>, unless AZLIN_INSTALL_PLATFORM names it.
  # A shell on Windows (MinGW, MSYS or Cygwin) stops here and names install.ps1 in its message.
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
  # Select the SHA-256 that this script pins for the check tool of this platform.
  case "$PLATFORM" in
    x86_64-linux) VERIFY_SHA256="__VERIFY_SHA256_x86_64_linux__" ;;
    aarch64-linux) VERIFY_SHA256="__VERIFY_SHA256_aarch64_linux__" ;;
    x86_64-macos) VERIFY_SHA256="__VERIFY_SHA256_x86_64_macos__" ;;
    aarch64-macos) VERIFY_SHA256="__VERIFY_SHA256_aarch64_macos__" ;;
    *) die 2 "unsupported system and processor: $PLATFORM" ;;
  esac
  # Reject a platform without a signed install (the value none) and a copy that is not filled in.
  case "$VERIFY_SHA256" in
    none) die 2 "there is no signed install for $PLATFORM yet" ;;
    '' | __* | *[!0-9a-f]*) die 2 "this copy of the script has no check tool for $PLATFORM (it is a template)" ;;
  esac

  # Choose where the files come from. The first one that applies wins:
  # - AZLIN_INSTALL_SOURCE
  # - the folder of this script, when it holds <program>/manifest (a script piped into bash has no folder)
  # - the tools host
  SOURCE="${AZLIN_INSTALL_SOURCE:-}"
  if [ -z "$SOURCE" ]; then
    HERE=""
    if [ -n "$SELF" ] && [ -f "$SELF" ]; then
      HERE="$(cd "$(dirname "$SELF")" && pwd)"
    fi
    if [ -n "$HERE" ] && [ -f "$HERE/$PROGRAM/manifest" ]; then
      SOURCE="$HERE"
    else
      SOURCE="$TOOLS_SOURCE"
    fi
  fi
  # A folder may be given as a file:// address.
  case "$SOURCE" in
    file://*) SOURCE="${SOURCE#file://}" ;;
  esac
  # Accept only an https address or an absolute folder. Plain http and relative folders are rejected.
  case "$SOURCE" in
    https://*) ;;
    /*) ;;
    *) die 2 "the source must be an https address or a folder with an absolute path: $SOURCE" ;;
  esac

  # Make the temporary folder for all downloads. It is private to this user (mode 700), so no other user can
  # replace a file after it was checked.
  TMP="$(mktemp -d "${TMPDIR:-/tmp}/azlin-install.XXXXXX")" || die 1 "cannot make a temporary folder"

  # step 2: fetch the manifest, its signature and the check tool for this platform.
  step "fetching the manifest of $PROGRAM and the check tool"
  fetch "$PROGRAM/manifest" "$TMP/manifest" 1048576
  fetch "$PROGRAM/manifest.sig" "$TMP/manifest.sig" 1048576
  fetch "azlin-verify-$PLATFORM" "$TMP/azlin-verify" 67108864

  # step 3: the check tool must match the SHA-256 in this script before it runs. This protects against a
  # replaced check tool, which could report any signature as valid.
  step "checking the check tool and the signature of the manifest"
  GOT="$(sha256_of "$TMP/azlin-verify")"
  [ "$GOT" = "$VERIFY_SHA256" ] || die 4 "azlin-verify-$PLATFORM has the sha256 $GOT, this script expects $VERIFY_SHA256"
  chmod 755 "$TMP/azlin-verify"
  # Run the check tool with the public key, the manifest and the signature.
  # - The && and || pair records the exit status without letting set -e stop the script.
  # - Status 126 or 127 means the tool could not start, for example when the temporary folder is mounted noexec.
  # - Any other non-zero status means the signature did not verify, and the manifest is not read.
  limited 60 "$TMP/verify.out" "$TMP/verify.err" "$TMP/azlin-verify" "$PUBLIC_KEY" "$TMP/manifest" "$TMP/manifest.sig" && RC=0 || RC=$?
  [ "$TIMED_OUT" = no ] || die 2 "the check tool azlin-verify gave no answer within a minute"
  if [ "$RC" != 0 ]; then
    case "$RC" in
      126 | 127) die 2 "cannot run the check tool: $(head -n 1 "$TMP/verify.err") (if $TMP is mounted noexec, set TMPDIR to another folder)" ;;
    esac
    die 4 "the signature of the manifest is not good: $(head -n 1 "$TMP/verify.err")"
  fi

  # The signature verified, so the manifest can be read. Each field is checked before it is used.
  # The first line must name the manifest format: 1 (one file for each platform) or 2 (the file lines of an x86_64 platform name a
  # processor level as their last word).
  case "$(sed -n '1p' "$TMP/manifest")" in
    "azlin-install-manifest 1") FORMAT=1 ;;
    "azlin-install-manifest 2") FORMAT=2 ;;
    *) die 4 "the manifest has an unknown format" ;;
  esac
  # The manifest must be for this program, so a signed manifest of another program is rejected.
  MANIFEST_PROGRAM="$(awk '$1 == "program" { print $2; exit }' "$TMP/manifest")"
  [ "$MANIFEST_PROGRAM" = "$PROGRAM" ] || die 4 "the manifest is for '$MANIFEST_PROGRAM', not for '$PROGRAM'"
  # The version is printed, so it may hold only letters, digits and the characters . _ + -
  VERSION="$(awk '$1 == "version" { print $2; exit }' "$TMP/manifest")"
  case "$VERSION" in
    '' | *[!0-9A-Za-z._+-]*) die 4 "the manifest has no usable version" ;;
  esac
  # The next command is printed at the end. It must be printable text, with no terminal control codes.
  NEXT="$(awk '$1 == "next" { sub(/^next +/, ""); print; exit }' "$TMP/manifest")"
  [ -n "$NEXT" ] || NEXT="$PROGRAM --help"
  case "$NEXT" in
    *[![:print:]]*) die 4 "the next command in the manifest has characters that are not text" ;;
  esac
  # The manifest carries the time it was written, a line "issued N" (seconds since 1970). The signature covers it, so a fresh
  # install takes a recent signed manifest only: a manifest is refused when it is older than MAX_AGE_DAYS, when it lacks an
  # issued line, and when it is issued more than two days after the clock of this machine.
  MAX_AGE_DAYS="${AZLIN_INSTALL_MAX_AGE_DAYS:-400}"
  case "$MAX_AGE_DAYS" in
    '' | *[!0-9]*) die 2 "AZLIN_INSTALL_MAX_AGE_DAYS is a number of days (digits), and it is '$MAX_AGE_DAYS'" ;;
  esac
  { [ "${#MAX_AGE_DAYS}" -le 5 ] && [ "$MAX_AGE_DAYS" -gt 0 ]; } || die 2 "AZLIN_INSTALL_MAX_AGE_DAYS is 1 to 99999 days, and it is '$MAX_AGE_DAYS'"
  ISSUED="$(awk '$1 == "issued" { if (NF == 2) print $2; else print "bad"; exit }' "$TMP/manifest")"
  [ -n "$ISSUED" ] || die 4 "the manifest has no issued time, so its age is unknown: fetch the current manifest from the publisher"
  case "$ISSUED" in
    *[!0-9]*) die 4 "the manifest has an issued time that is not digits" ;;
  esac
  [ "${#ISSUED}" -le 12 ] || die 4 "the manifest has an issued time of more than 12 digits"
  NOW_S="$(date +%s)"
  if [ "$((10#$ISSUED))" -gt "$((NOW_S + 172800))" ]; then
    die 4 "the manifest is issued in the future: check the date and time of this machine"
  fi
  AGE_DAYS=$(((NOW_S - 10#$ISSUED) / 86400))
  if [ "$AGE_DAYS" -gt "$((10#$MAX_AGE_DAYS))" ]; then
    die 4 "the manifest was issued $AGE_DAYS days ago, over the limit of $MAX_AGE_DAYS days: fetch the current manifest, or set AZLIN_INSTALL_MAX_AGE_DAYS to a higher number"
  fi
  # Find the lines for this platform (file <platform> <name> <sha256> <size> [<level>]), one for each build. Without one, there is no
  # build. Each field is checked: the name has no slash and no leading dot, so it cannot refer to another path; the SHA-256 is 64
  # lowercase hex digits; the size is digits; the level is a short name. BUILDS holds "name sha256 size level" for each build, with
  # the level - for a build that has none.
  FILE_LINES="$(awk -v p="$PLATFORM" '$1 == "file" && $2 == p { print NF, $3, $4, $5, $6 }' "$TMP/manifest")"
  [ -n "$FILE_LINES" ] || die 2 "there is no build of $PROGRAM for $PLATFORM yet"
  BUILDS=""
  COUNT=0
  LEVELS=0
  while read -r FIELDS FILE WANT_SHA WANT_SIZE LEVEL; do
    case "$FIELDS" in
      5) LEVEL="-" ;;
      6) LEVELS=$((LEVELS + 1)) ;;
      *) die 4 "the manifest has a file line for $PLATFORM with $((FIELDS - 1)) words after 'file'" ;;
    esac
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
    [ "${#WANT_SIZE}" -le 12 ] || die 4 "the manifest has a size of more than 12 digits"
    case "$LEVEL" in
      - ) ;;
      '' | *[!a-z0-9-]*) die 4 "the manifest names a processor level that is not a name: $LEVEL" ;;
    esac
    [ "${#LEVEL}" -le 20 ] || die 4 "the manifest names a processor level that is not a name: $LEVEL"
    BUILDS="$BUILDS$FILE $WANT_SHA $WANT_SIZE $LEVEL"$'\n'
    COUNT=$((COUNT + 1))
  done <<< "$FILE_LINES"
  # A level is allowed in a manifest of format 2 only. The file lines of one platform all have one or none, and those of an x86_64
  # platform have one in a manifest of format 2.
  [ "$LEVELS" = 0 ] || [ "$FORMAT" = 2 ] || die 4 "the manifest has a processor level in a file line, but its format is 1"
  [ "$LEVELS" = 0 ] || [ "$LEVELS" = "$COUNT" ] || die 4 "the manifest has file lines for $PLATFORM with and without a processor level"
  case "$PLATFORM" in
    x86_64-*) [ "$FORMAT" = 1 ] || [ "$LEVELS" != 0 ] || die 4 "the manifest has a file line for $PLATFORM without a processor level" ;;
  esac

  # Choose the builds to try, the best first. Without levels it is the first build. With levels, only an x86_64 platform has a table
  # here: the builds of the levels that the processor runs, the best level first. A processor that does not tell its features gets
  # the lowest level of the manifest, and the run of the file decides.
  TRY="$(printf '%s' "$BUILDS" | head -n 1)"
  if [ "$LEVELS" != 0 ]; then
    case "$PLATFORM" in
      x86_64-*) ;;
      *) die 4 "the manifest has processor levels for $PLATFORM, which this script cannot pick from" ;;
    esac
    FLAGS=" $(cpu_flags | tr '\n' ' ') "
    TRY=""
    OFFERED=""
    for baseline in $BASELINES; do
      line="$(printf '%s' "$BUILDS" | awk -v l="$baseline" '$4 == l { print; exit }')"
      [ -z "$line" ] || OFFERED="$baseline"
      if [ "$FLAGS" != "  " ] && [ -n "$line" ] && [ -z "$(missing_features "$baseline")" ]; then
        TRY="$TRY$line"$'\n'
      fi
    done
    if [ "$FLAGS" = "  " ]; then
      [ -n "$OFFERED" ] || die 4 "the manifest names no processor level that this script knows"
      note "azlin install: this system does not tell the features of the processor, so $OFFERED is tried first"
      TRY="$(printf '%s' "$BUILDS" | awk -v l="$OFFERED" '$4 == l { print; exit }')"
    elif [ -z "$TRY" ]; then
      [ -n "$OFFERED" ] || die 4 "the manifest names no processor level that this script knows"
      die 2 "this processor runs no build of $PROGRAM: the lowest is $OFFERED, and the processor lacks $(missing_features "$OFFERED")"
    fi
  fi

  # Choose the install folder. AZLIN_INSTALL_DIR replaces the default, $HOME/.local/bin.
  if [ -n "${AZLIN_INSTALL_DIR:-}" ]; then
    DEST_DIR="$AZLIN_INSTALL_DIR"
  else
    [ -n "${HOME:-}" ] || die 2 "HOME is not set: set AZLIN_INSTALL_DIR"
    DEST_DIR="$HOME/.local/bin"
  fi
  # Name the serial file, and read the serial of the manifest (a line "serial N", or none).
  # A serial that is not 1 to 20 digits is rejected.
  SERIAL_FILE="$DEST_DIR/.$PROGRAM.serial"
  SERIAL_LINE="$(awk '$1 == "serial" { if (NF == 2) print "serial=" $2; else print "serial=bad"; exit }' "$TMP/manifest")"
  MANIFEST_SERIAL=""
  if [ -n "$SERIAL_LINE" ]; then
    MANIFEST_SERIAL="${SERIAL_LINE#serial=}"
    serial_valid "$MANIFEST_SERIAL" || die 4 "the manifest has a serial that is not digits (1 to 20)"
  fi
  # Compare with the serial of the installed program, when there is one. This protects against an older signed
  # manifest replacing a newer program.
  # - A serial file that is not a regular file, or that holds no serial, is rejected and left as it is.
  # - A manifest without a serial is rejected where a serial file exists.
  # - A manifest with a lower serial is rejected.
  if [ -e "$SERIAL_FILE" ]; then
    [ -f "$SERIAL_FILE" ] || die 4 "$SERIAL_FILE is not a file"
    INSTALLED_SERIAL="$(head -c 64 "$SERIAL_FILE")"
    serial_valid "$INSTALLED_SERIAL" || die 4 "$SERIAL_FILE holds something else than a serial (1 to 20 digits): look at it, and move it away to install again"
    [ -n "$MANIFEST_SERIAL" ] || die 4 "the manifest has no serial, but $PROGRAM is installed with serial $INSTALLED_SERIAL: a manifest without a serial installs only where no serial file exists"
    if serial_less "$MANIFEST_SERIAL" "$INSTALLED_SERIAL"; then
      die 4 "the manifest has serial $MANIFEST_SERIAL, lower than the installed serial $INSTALLED_SERIAL: to go back to an older program, publish a new manifest with a higher serial that points at the older program"
    fi
  fi

  # step 4: fetch the program and compare its size and SHA-256 with the manifest. A damaged or replaced file
  # fails here, before anything is installed. The build is then run once with --version. When it stops on an illegal instruction
  # (the exit status 132), the next build of TRY is taken, which is the next lower level.
  FIRST_LEVEL="$(printf '%s' "$TRY" | awk 'NR == 1 { print $4 }')"
  if [ "$FIRST_LEVEL" = "-" ]; then
    step "fetching $PROGRAM $VERSION for $PLATFORM and checking its sha256"
  else
    step "fetching $PROGRAM $VERSION for $PLATFORM ($FIRST_LEVEL) and checking its sha256"
  fi
  FAILED=""
  CHOSEN=0
  while read -r FILE WANT_SHA WANT_SIZE LEVEL; do
    [ -n "$FILE" ] || continue
    if [ -n "$FAILED" ]; then
      note "azlin install: $PROGRAM for $FAILED stopped on an illegal instruction; taking $LEVEL"
    fi
    fetch "$PROGRAM/$FILE" "$TMP/program" "$((10#$WANT_SIZE))"
    GOT_SIZE="$(wc -c < "$TMP/program" | tr -d ' ')"
    [ "$GOT_SIZE" = "$WANT_SIZE" ] || die 4 "$FILE has $GOT_SIZE bytes, the manifest says $WANT_SIZE"
    GOT="$(sha256_of "$TMP/program")"
    [ "$GOT" = "$WANT_SHA" ] || die 4 "$FILE has the sha256 $GOT, the manifest says $WANT_SHA"
    chmod 755 "$TMP/program"
    BUILD="$PROGRAM for $LEVEL"
    [ "$LEVEL" != "-" ] || BUILD="$PROGRAM for $PLATFORM"
    limited 60 "$TMP/run.out" "$TMP/run.err" "$TMP/program" --version && RC=0 || RC=$?
    [ "$TIMED_OUT" = no ] || die 2 "$BUILD gave no answer to --version within a minute, so it was not installed"
    case "$RC" in
      0)
        CHOSEN=1
        break
        ;;
      132) FAILED="$LEVEL" ;;
      126 | 127) die 2 "cannot run $BUILD: $(head -n 1 "$TMP/run.err") (if $TMP is mounted noexec, set TMPDIR to another folder)" ;;
      *) die 2 "$BUILD stops with exit $RC when it runs here: $(head -n 1 "$TMP/run.err")" ;;
    esac
  done <<< "$TRY"
  [ "$CHOSEN" = 1 ] || die 2 "this processor runs no build of $PROGRAM: ${BUILD#"$PROGRAM for "} stopped on an illegal instruction"

  # step 5: put the program in place. It is copied under a .new name in the install folder and then renamed, so
  # the final name never holds a half-written program.
  step "installing into $DEST_DIR"
  mkdir -p "$DEST_DIR" || die 5 "cannot make the folder $DEST_DIR"
  cp "$TMP/program" "$DEST_DIR/.$PROGRAM.new" || die 5 "cannot write into $DEST_DIR"
  chmod 755 "$DEST_DIR/.$PROGRAM.new" || die 5 "cannot make $DEST_DIR/.$PROGRAM.new executable"
  mv -f "$DEST_DIR/.$PROGRAM.new" "$DEST_DIR/$PROGRAM" || die 5 "cannot put the program in place: $DEST_DIR/$PROGRAM"
  # The serial file is written last, after the program is in place, again under a .new name and then renamed.
  # A failed install therefore does not raise the stored serial.
  if [ -n "$MANIFEST_SERIAL" ]; then
    printf '%s\n' "$MANIFEST_SERIAL" > "$SERIAL_FILE.new" || die 5 "the program is in place, but $SERIAL_FILE could not be written"
    mv -f "$SERIAL_FILE.new" "$SERIAL_FILE" || die 5 "the program is in place, but $SERIAL_FILE could not be written"
  fi

  # Report the result and print the next command from the manifest.
  # The script only checks the PATH and prints a hint. It does not change the PATH or a shell profile.
  note "Installed $PROGRAM $VERSION: $DEST_DIR/$PROGRAM (sha256 $WANT_SHA)"
  case ":${PATH:-}:" in
    *":$DEST_DIR:"*) ;;
    *) note "$DEST_DIR is not in your PATH. Add it to your shell profile: export PATH=\"$DEST_DIR:\$PATH\"" ;;
  esac
  if [ -n "$TEST_KEY_NOTE" ]; then
    note "azlin install: $TEST_KEY_NOTE (key id $KEY_ID)"
  else
    note "azlin install: signed with release key id $KEY_ID: compare it with the published id"
  fi
  printf 'Next: %s\n' "$NEXT"
}
main < /dev/null
