#!/usr/bin/env bash
# pins.sh: the downloads of tools.json that depend on the machine (Wasmer and wasixcc), chosen by uname -sm.
#   bash libs/azci-tools/pins.sh platform | wasmer-url | wasmer-sha256 | wasixcc-url | wasixcc-sha256
#   . libs/azci-tools/pins.sh     (the functions azci_platform, azci_has_pin, azci_pin, azci_check_sha, fetch_pin, azci_wasix_rust and those of fetch.sh)
# The key of a machine: linux_amd64 (Linux x86_64), linux_aarch64 (Linux aarch64 or arm64), darwin_arm64 (macOS arm64). tools.json holds
# <key>_url and <key>_sha256 in "wasmer" and "wasixcc". AZCI_PLATFORM=<key> overrides the machine (to read the pin of another one).
# A machine without a pin gets an empty platform and a message on stderr: Wasmer 7.6.0 has no macOS x86_64 build, and wasixcc 0.4.7 has
# no build for Linux riscv64 or Windows.
_pins_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$_pins_dir/fetch.sh"

azci_platform() {
  [ -n "${AZCI_PLATFORM:-}" ] && { echo "$AZCI_PLATFORM"; return; }
  case "$(uname -sm)" in
    "Linux x86_64") echo linux_amd64 ;;
    "Linux aarch64" | "Linux arm64") echo linux_aarch64 ;;
    "Darwin arm64") echo darwin_arm64 ;;
    *) echo "" ;;
  esac
}

# azci_has_pin <section>: is there a pin of <section> (wasmer or wasixcc) for this machine?
azci_has_pin() {
  local plat; plat="$(azci_platform)"
  [ -n "$plat" ] && python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); sys.exit(0 if sys.argv[3]+"_url" in d.get(sys.argv[2], {}) else 1)' \
    "$_pins_dir/tools.json" "$1" "$plat"
}

# azci_pin <section> <url|sha256>: the pinned value for this machine; a message and status 2 when there is none
azci_pin() {
  local plat; plat="$(azci_platform)"
  if [ -z "$plat" ] || ! azci_has_pin "$1"; then
    echo "no $1 is pinned for this machine ($(uname -sm)${plat:+, key $plat}); tools.json has: $(python3 -c 'import json,sys; print(", ".join(k[:-4] for k in json.load(open(sys.argv[1])).get(sys.argv[2], {}) if k.endswith("_url")))' "$_pins_dir/tools.json" "$1")" >&2
    return 2
  fi
  python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))[sys.argv[2]][sys.argv[3] + "_" + sys.argv[4]])' "$_pins_dir/tools.json" "$1" "$plat" "$2"
}

# azci_check_sha <sha256> <file>: sha256sum on Linux, shasum on macOS
azci_check_sha() {
  if command -v sha256sum >/dev/null; then echo "$1  $2" | sha256sum -c -; else echo "$1  $2" | shasum -a 256 -c -; fi
}

# fetch_pin <section> <file>: the pinned download of <section> for this machine
fetch_pin() {
  local url sha256
  url="$(azci_pin "$1" url)" && sha256="$(azci_pin "$1" sha256)" || return 2
  fetch "$url" "$sha256" "$2"
}

# azci_wasix_rust <folder>: the Rust compiler for WASIX (the archive "wasix_build" of tools.json) below <folder>, and its rustc in AZCI_WASIX_RUSTC. The
# archive is compared with its SHA-256 before it is unpacked: what this compiler makes gets our signature, so another file under the same address ends here.
azci_wasix_rust() {
  local rustc
  mkdir -p "$1/unpacked" && fetch_pin wasix_build "$1/archive.tar.gz" && tar -xzf "$1/archive.tar.gz" -C "$1/unpacked" || return 1
  find "$1/unpacked" -type f -path '*/bin/*' -exec chmod u+rx {} + # the archive keeps no execute bit: rustc, rustdoc and rust-lld need it
  rustc="$(find "$1/unpacked" -type f -path '*/bin/rustc')"
  [ -f "$rustc" ] || { echo "the WASIX toolchain archive does not hold one bin/rustc" >&2; return 1; }
  export AZCI_WASIX_RUSTC="$rustc"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  case "${1:-}" in
    platform) azci_platform ;;
    wasmer-url) azci_pin wasmer url ;;
    wasmer-sha256) azci_pin wasmer sha256 ;;
    wasixcc-url) azci_pin wasixcc url ;;
    wasixcc-sha256) azci_pin wasixcc sha256 ;;
    *) echo "usage: pins.sh platform|wasmer-url|wasmer-sha256|wasixcc-url|wasixcc-sha256" >&2; exit 2 ;;
  esac
fi
