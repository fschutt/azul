#!/usr/bin/env bash
# get.sh: the downloads of the experiments and measurements. A script reads it in and gets
#
#   get FILE URL            FILE holds what lies at URL. Its SHA-256 has to be the one that tools.json or get-pins.txt names for this address; another file
#                           ends with 1 before anybody unpacks or starts it, and so does an address without a line in either of them. A script that works
#                           with the tools.json of an older commit names that file too, in GET_TOOLS_JSON
#   get_npm NAME@VERSION    the package of the npm registry as a .tgz in the current folder, by its line in get-pins.txt. No program of npm runs
#   get_llvm VERSION        LLVM from apt.llvm.org for this Ubuntu or Debian: apt checks each package against the key whose SHA-256 is in get-pins.txt. (The
#                           publisher's own way is a script that is downloaded and started as root.)
#   get_wasix_rust FOLDER   the Rust compiler for WASIX by the pin "wasix_build" of tools.json, also under the name that `cargo wasix` asks rustup for
#   azci_pin_wasixcc FOLDER the clang, binaryen and sysroots of wasixcc (pin_wasixcc.sh)
#
# These scripts run on the same machines as the builds of the store, with their caches of ~/.cargo and target: a compiler that somebody exchanged at its
# publisher would reach the tools of the store over them.
_get_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$_get_dir/../pins.sh"
. "$_get_dir/../pin_wasixcc.sh"

get() {
  local sha256
  sha256="$(python3 -I - "$2" "$_get_dir/get-pins.txt" "$_get_dir/../tools.json" ${GET_TOOLS_JSON:+"$GET_TOOLS_JSON"} <<'PY'
import json, sys

known = {}


def walk(value):
    if isinstance(value, list):
        for one in value: walk(one)
    elif isinstance(value, dict):
        for key, url in value.items():
            if key == "url" or key.endswith("_url"): known.setdefault(url, value.get(key[:-3] + "sha256"))
            walk(url)


wanted, pins, *tools = sys.argv[1:]
for path in tools: walk(json.load(open(path)))
for line in open(pins):
    if line.strip() and not line.startswith("#"): sha256, url = line.split(); known[url] = sha256
if not known.get(wanted): sys.exit(f"get: no SHA-256 is known for {wanted}: add a line to {pins}")
print(known[wanted])
PY
)" || return 1
  mkdir -p "$(dirname "$1")" && fetch "$2" "$sha256" "$1"
}

get_npm() {
  local name="${1%@*}" version="${1##*@}"
  get "${name##*/}-$version.tgz" "https://registry.npmjs.org/$name/-/${name##*/}-$version.tgz"
}

get_llvm() {
  local key=/etc/apt/keyrings/llvm-snapshot.asc folder codename
  folder="$(mktemp -d)" && codename="$(. /etc/os-release && echo "$VERSION_CODENAME")" || return 1
  get "$folder/key" https://apt.llvm.org/llvm-snapshot.gpg.key && sudo install -D -m 644 "$folder/key" "$key" || return 1
  echo "deb [signed-by=$key] https://apt.llvm.org/$codename/ llvm-toolchain-$codename-$1 main" | sudo tee "/etc/apt/sources.list.d/llvm-$1.list" > /dev/null
  sudo apt-get update -qq && sudo apt-get install -y -qq "clang-$1" "lld-$1" "llvm-$1-dev"
}

get_wasix_rust() {
  azci_wasix_rust "$1" && rustup toolchain link wasix "$(dirname "$(dirname "$AZCI_WASIX_RUSTC")")"
}
