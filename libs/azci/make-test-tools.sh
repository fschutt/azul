#!/usr/bin/env bash
# A small tool store for the smoke tests, as a folder: grep as a package, the same program
# as a single .wasm file under the name mygrep, recorded as patched, the bash and the coreutils
# of tools.json that every job runs from, and the given Wasmer as the build for this machine,
# recorded as patched too.
#   bash libs/azci/make-test-tools.sh <folder> <wasmer>
set -euo pipefail
folder="$1"
wasmer="$2"
digest=42a2dd5452990c94a51036cfb5eb9574899beccb5ce8f83f75995f7ac5e0e1ca
mkdir -p "$folder/blobs"
curl -sSfL -o "$folder/grep.webc" "https://cdn.wasmer.io/webcimages/$digest.webc"
if command -v sha256sum > /dev/null; then
  echo "$digest  $folder/grep.webc" | sha256sum -c -
else
  echo "$digest  $folder/grep.webc" | shasum -a 256 -c -
fi
# the packages every job runs from, as tools.json pins them
tools_json="$(cd "$(dirname "$0")" && pwd)/../azci-tools/tools.json"
for name in bash coreutils; do
  pinned=$(python3 -c 'import json, sys; t = next(t for t in json.load(open(sys.argv[1]))["tools"] if t["name"] == sys.argv[2]); print(t["url"], t["sha256"])' "$tools_json" "$name")
  url=${pinned% *}
  digest=${pinned#* }
  curl -sSfL -o "$folder/$name.webc" "$url"
  if command -v sha256sum > /dev/null; then
    echo "$digest  $folder/$name.webc" | sha256sum -c -
  else
    echo "$digest  $folder/$name.webc" | shasum -a 256 -c -
  fi
done
"$wasmer" package unpack "$folder/grep.webc" --out-dir "$folder/unpacked"
module=""
while IFS= read -r file; do
  if head -c 4 "$file" | grep -q asm; then module="$file"; break; fi
done < <(find "$folder/unpacked" -type f)
test -n "$module" || { echo "no wasm module in the package"; find "$folder/unpacked"; exit 1; }
python3 - "$folder" "$module" "$wasmer" "$tools_json" <<'PY'
import hashlib, json, os, platform, shutil, sys

folder, module, wasmer, tools_json = sys.argv[1:]
versions = {t["name"]: t["version"] for t in json.load(open(tools_json))["tools"]}
# the target of the Wasmer that this machine asks the store for
if platform.system() == "Darwin":
    target = "aarch64-apple-darwin"
else:
    target = platform.machine() + "-unknown-linux-gnu"
patch = {"file": "a.patch", "sha384": "", "upstream": None, "why": "only to show the warning"}
tools = []
for name, path, file, record in [
    ("grep", os.path.join(folder, "grep.webc"), "grep.webc", None),
    # grep under the name cargo: the settings for cargo apply to a job that uses it
    ("cargo", os.path.join(folder, "grep.webc"), "grep.webc", None),
    ("mygrep", module, "grep.wasm", json.dumps({"base": {}, "patches": [patch]})),
    ("bash", os.path.join(folder, "bash.webc"), "bash.webc", None),
    ("coreutils", os.path.join(folder, "coreutils.webc"), "coreutils.webc", None),
]:
    with open(path, "rb") as source:
        data = source.read()
    digest = hashlib.sha384(data).hexdigest()
    shutil.copy(path, os.path.join(folder, "blobs", "sha384-" + digest))
    tools.append({
        "name": name, "version": versions.get(name, "3.12.0"), "target": "wasm32-wasix",
        "digest": "sha384:" + digest, "size": len(data), "chunks": 1, "file": file,
        "source": "smoke", "smoke": "ok", "provenance": record,
        # the variables a tool reads: mygrep reads one the tests store and one they do not
        "env": json.dumps(["SMOKE_TOKEN", "SMOKE_NOT_THERE"]) if name == "mygrep" else "[]",
    })
with open(wasmer, "rb") as source:
    data = source.read()
digest = hashlib.sha384(data).hexdigest()
shutil.copy(wasmer, os.path.join(folder, "blobs", "sha384-" + digest))
tools.append({
    "name": "wasmer", "version": "7.6.0",
    "target": target,
    "digest": "sha384:" + digest, "size": len(data), "chunks": -(-len(data) // 524288),
    "file": "wasmer", "source": "smoke", "smoke": "ok", "env": "[]",
    "provenance": json.dumps({"base": {}, "patches": [dict(patch, file="test.patch", why="only a test")]}),
})
with open(os.path.join(folder, "index.json"), "w") as index:
    json.dump({"format": 1, "tools": tools, "tables": {}}, index)
PY
