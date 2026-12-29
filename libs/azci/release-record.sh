#!/usr/bin/env bash
# release-record.sh: the signed record that lets a program of AzCI go to a node (`azci node add`, `azci node update`).
#
#   bash libs/azci/release-record.sh key DIR
#   bash libs/azci/release-record.sh sign --key DIR [--platform ARCH-OS] FILE...
#   bash libs/azci/release-record.sh sign --with RELEASE_SIGN [--platform ARCH-OS] FILE...
#
# sign   writes FILE.release and FILE.release.sig beside each FILE. The record is five lines (update_record.rs reads and checks it):
#          azlin-azci-program 1
#          os linux
#          arch x86_64
#          bytes 18432000
#          sha384 <96 hex digits>
#        The signature covers the exact bytes of FILE.release (suite 3, the domain of the install manifests).
#        --with RELEASE_SIGN signs with the release key, and no build for tests (scripts/check_no_test_hooks.py): one of them, and nothing
#          is signed. RELEASE_SIGN is tools/release_sign.sh of the machine that holds the key,
#          called as `RELEASE_SIGN FILE.release FILE.release.sig`. The secret of the release key stays in the keychain of that
#          machine and this script only calls the signer. The release step of a build:
#            bash libs/azci/release-record.sh sign --with tools/release_sign.sh OUT/azci-x86_64-unknown-linux-musl OUT/azci-aarch64-apple-darwin
#        --key DIR signs with the throw-away test key of DIR (see key).
#        ARCH-OS is x86_64 or aarch64, then linux or macos. It comes from the name of FILE (azci-x86_64-unknown-linux-musl,
#        azci-aarch64-apple-darwin and azci-x86_64-linux-x86-64-v3 are read), then from --platform, then from this machine.
#        A FILE for Windows is skipped with a line that says so: a node runs a program for Linux or macOS.
# key    makes DIR (mode 0700) with a test release key for one run: release.secret, release.pub (the public key as 5,248 hex
#        digits, the text of AZCI_RELEASE_PUBLIC_KEY) and azlin_sign (a copy of the signer). AZLIN_SIGN names a built azlin_sign;
#        else the script builds it from libs/crypto with cargo. The AzCI that checks a record is built with
#          AZCI_RELEASE_PUBLIC_KEY="$(cat DIR/release.pub)" cargo build ...
#        and the record of the program that it sends is made with --key DIR. The smoke scripts of libs/azci take the folder from
#        AZCI_TEST_RELEASE_KEY.
set -euo pipefail
export LC_ALL=C
umask 022

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

die() {
  printf 'release-record.sh: %s\n' "$*" >&2
  exit 2
}

sha384_of() {
  if command -v sha384sum > /dev/null 2>&1; then
    sha384sum "$1" | cut -d' ' -f1
  else
    shasum -a 384 "$1" | cut -d' ' -f1
  fi
}

this_machine() {
  local os arch
  case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    *) die "this machine is $(uname -s): name the platform with --platform ARCH-OS" ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) die "this machine is $(uname -m): name the platform with --platform ARCH-OS" ;;
  esac
  printf '%s-%s' "$arch" "$os"
}

# platform_of FILE OVERRIDE: ARCH-OS from the name of FILE, else OVERRIDE, else this machine
platform_of() {
  local name rest arch os
  name="$(basename "$1")"
  case "$name" in
    azci-*)
      rest="${name#azci-}"
      arch="${rest%%-*}"
      case "$arch" in
        x86_64 | aarch64)
          case "$rest" in
            *linux*) os=linux ;;
            *darwin* | *macos*) os=macos ;;
            *windows*) os=windows ;;
            *) os="" ;;
          esac
          if [ -n "$os" ]; then
            printf '%s-%s' "$arch" "$os"
            return 0
          fi
          ;;
      esac
      ;;
  esac
  if [ -n "$2" ]; then
    printf '%s' "$2"
  else
    this_machine
  fi
}

make_key() {
  [ $# -eq 1 ] || die "usage: release-record.sh key DIR"
  local dir="$1" signer="${AZLIN_SIGN:-}" root
  [ ! -e "$dir" ] || die "$dir exists: a test key folder is made once for each run"
  if [ -z "$signer" ]; then
    root="$(cd "$HERE/../.." && pwd)"
    signer="$(cd "$root" && cargo build --release --locked -p azlin-crypto --features os-rng --example azlin_sign --message-format=json | python3 -I -c '
import json, sys
for line in sys.stdin:
    try:
        message = json.loads(line)
    except ValueError:
        continue
    if message.get("reason") == "compiler-artifact" and message.get("executable"):
        print(message["executable"])
' | tail -n 1)"
  fi
  [ -n "$signer" ] && [ -x "$signer" ] || die "azlin_sign is missing: AZLIN_SIGN names the built program"
  (umask 077 && mkdir -p "$dir")
  chmod 700 "$dir"
  cp "$signer" "$dir/azlin_sign"
  chmod 700 "$dir/azlin_sign"
  "$dir/azlin_sign" keygen "$dir/release.secret" "$dir/release.pub" > /dev/null
  [ -s "$dir/release.pub" ] || die "the public half of the key pair of $dir is missing"
  printf 'test release key in %s: build AzCI with AZCI_RELEASE_PUBLIC_KEY="$(cat %s/release.pub)"\n' "$dir" "$dir"
}

sign_files() {
  local key_dir="" with="" platform="" files=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --key) [ $# -ge 2 ] || die "--key names a folder"; key_dir="$2"; shift 2 ;;
      --with) [ $# -ge 2 ] || die "--with names the signer"; with="$2"; shift 2 ;;
      --platform) [ $# -ge 2 ] || die "--platform names ARCH-OS"; platform="$2"; shift 2 ;;
      --*) die "the word $1 is unknown: usage is sign --key DIR|--with RELEASE_SIGN [--platform ARCH-OS] FILE..." ;;
      *) files+=("$1"); shift ;;
    esac
  done
  [ ${#files[@]} -gt 0 ] || die "sign names one FILE or more"
  if [ -n "$key_dir" ] && [ -n "$with" ]; then die "sign takes --key or --with, one of the two"; fi
  if [ -z "$key_dir" ] && [ -z "$with" ]; then die "sign takes --key DIR (a test key) or --with RELEASE_SIGN (the release key)"; fi
  if [ -n "$key_dir" ]; then
    [ -x "$key_dir/azlin_sign" ] && [ -f "$key_dir/release.secret" ] || die "$key_dir holds a test key when bash libs/azci/release-record.sh key DIR made it: azlin_sign and release.secret are missing"
  else
    [ -x "$with" ] || die "$with is the signer of the release key (tools/release_sign.sh) and has to be a program"
  fi
  local file where os arch bytes sha record sig
  if [ -n "$with" ]; then
    # before the first record: a record of the release key lets a program on to every node
    python3 -B -I "$HERE/../../scripts/check_no_test_hooks.py" "${files[@]}" > /dev/null || die "the line above names a file that the release key does not sign: nothing was signed"
  fi
  for file in "${files[@]}"; do
    [ -f "$file" ] || die "$file is a file that has to be there"
    where="$(platform_of "$file" "$platform")"
    arch="${where%%-*}"
    os="${where#*-}"
    case "$arch" in x86_64 | aarch64) ;; *) die "$file: the architecture $arch is x86_64 or aarch64" ;; esac
    case "$os" in
      linux | macos) ;;
      windows)
        printf '%s: skipped, a node runs a program for linux or macos\n' "$file"
        continue
        ;;
      *) die "$file: the system $os is linux or macos" ;;
    esac
    record="$file.release"
    sig="$file.release.sig"
    [ ! -e "$record" ] && [ ! -e "$sig" ] || die "$record or $sig exists: a record is written once, for the file it describes"
    bytes="$(wc -c < "$file" | tr -d ' ')"
    sha="$(sha384_of "$file")"
    printf 'azlin-azci-program 1\nos %s\narch %s\nbytes %s\nsha384 %s\n' "$os" "$arch" "$bytes" "$sha" > "$record"
    if [ -n "$key_dir" ]; then
      "$key_dir/azlin_sign" sign "$key_dir/release.secret" "$record" "$sig" > /dev/null || die "the signature of $record failed (the record stays beside the file)"
    else
      "$with" "$record" "$sig" || die "the signer of the release key stopped (the record $record stays beside the file)"
    fi
    [ -s "$sig" ] || die "the signature file $sig is empty"
    printf '%s: %s %s, %s bytes, sha384 %s, record %s and %s\n' "$file" "$os" "$arch" "$bytes" "$sha" "$(basename "$record")" "$(basename "$sig")"
  done
}

[ $# -ge 1 ] || die "usage: release-record.sh key DIR | sign --key DIR|--with RELEASE_SIGN [--platform ARCH-OS] FILE..."
mode="$1"
shift
case "$mode" in
  key) make_key "$@" ;;
  sign) sign_files "$@" ;;
  *) die "the first word is key or sign, got '$mode'" ;;
esac
