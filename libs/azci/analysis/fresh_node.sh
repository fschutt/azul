#!/usr/bin/env bash
# What the first job of a node costs when the node has nothing but a store folder: an empty
# home, an empty folder for the compiled modules, and AZCI_TOOLS naming a folder (the layout
# the Worker serves: index.json and blobs/sha384-<hex>). No network store is asked.
#
#   bash libs/azci/analysis/fresh_node.sh <azci>
#
# One store folder for each way the store keeps its bytes: as they are (identity), zstd, azc1.
# Each is made from the tools that ingest.sh proves, through upload.py and `azci tool replicate`
# (the scripts are the tools agent's, branch ci-wip/azci-tools: they are taken into this
# checkout and never written back). In each folder the first job runs three tools:
#
#   FRESH <encoding> store   the bytes of the folder, and the plain bytes of its tools
#   FRESH <encoding> first   seconds of the first job, the bytes it laid out, the modules it compiled
#   FRESH <encoding> second  the same job again, on the same node (the modules are cached now)
#   FRESH <encoding> digest  for each tool: its encoding, plain and stored bytes, and the sha384 of the file the node laid out
#                            (hashed by python) against the digest of the store; a store that does not keep its tools in
#                            the encoding of its arm, or a file that is not the tool, stops the script
#
# The three arms run in turn, ROUNDS times (default 3), each on an empty node.
#
# "Compiled" is the number of files (and bytes) that the job added to the cache folder of Wasmer
# (WASMER_CACHE_DIR): one for each module Wasmer had to compile. The goal of a node that is given
# precompiled artifacts is 0 in `first`. Also, PACK lines: seconds and bytes of `azci tool pack`
# on the biggest module and on this program.
set -u
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
W="${RUNNER_TEMP:-$HOME}/azci-fresh"
OUT=target/out/fresh
mkdir -p "$W" "$OUT"
now() { date +%s.%N; }
since() { awk -v a="$1" -v b="$(now)" 'BEGIN { printf "%.1f", b - a }'; }
bytes_of() { find "$1" -type f -printf '%s\n' 2>/dev/null | awk '{s += $1} END {print s + 0}'; }
count_of() { find "$1" -type f 2>/dev/null | wc -l | tr -d ' '; }

echo "FRESH machine: $(nproc) cpus $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //') $(free -m | awk '/Mem:/ {print $2}') MB"
# the upload of the checkout must know the encodings (AZCI_POLICY); if it does not, the scripts of the tools branch are taken
if [ ! -f libs/azci-tools/ingest.sh ] || [ ! -f libs/azci-tools/upload.py ] || ! grep -q AZCI_POLICY libs/azci-tools/upload.py; then
  git fetch -q --depth=1 origin ci-wip/azci-tools 2>&1 | head -n 3
  git checkout -q FETCH_HEAD -- libs/azci-tools 2>&1 | head -n 3
fi
INGEST="$W/ingest"
mkdir -p "$INGEST"
start=$(now)
AZCI_OUT="$INGEST" bash libs/azci-tools/ingest.sh bash coreutils tar awk 2>&1 | tail -n 25 | cut -c1-200 | sed 's/^/FRESH ingest: /'
echo "FRESH ingest took $(since "$start") s"
WASMER=
if [ -x "$INGEST/wasmer/bin/wasmer" ]; then WASMER="$INGEST/wasmer/bin/wasmer"; else WASMER=$(command -v wasmer || true); fi
echo "FRESH wasmer: ${WASMER:-none} $("$WASMER" --version 2>&1 | head -n 1)"
ls -l "$INGEST/files" 2>/dev/null | awk 'NR > 1 {print "FRESH ingested: " $5 " " $9}'

# the stores: one database for each encoding, then the folder the Worker would serve
printf '{"default":"zstd","kinds":{}}\n' > "$W/policy-zstd.json"
printf '{"default":"azc1","kinds":{}}\n' > "$W/policy-azc1.json"
make_store() {
  local arm=$1 policy=$2
  local db="$W/store-$arm.db" folder="$W/folder-$arm"
  start=$(now)
  if [ -n "$policy" ]; then
    AZCI_POLICY="$policy" AZCI_PACK="$AZCI" AZCI_SQLITE="$db" python3 -I libs/azci-tools/upload.py "$INGEST" 2>&1 | tail -n 12 | cut -c1-200 | sed "s/^/FRESH upload $arm: /"
  else
    AZCI_SQLITE="$db" python3 -I libs/azci-tools/upload.py "$INGEST" 2>&1 | tail -n 12 | cut -c1-200 | sed "s/^/FRESH upload $arm: /"
  fi
  HOME="$W/home-make" AZCI_HOME="$W/home-make" "$AZCI" tool replicate --from "$db" --to "$folder" 2>&1 | tail -n 8 | cut -c1-200 | sed "s/^/FRESH replicate $arm: /"
  echo "FRESH $arm made in $(since "$start") s"
  python3 -I - "$folder" "$arm" <<'EOF' || { echo "FRESH $arm store: the store does not keep its tools as $arm, the arm measures nothing"; exit 1; }
import json, os, sys
folder, arm = sys.argv[1], sys.argv[2]
index = json.load(open(os.path.join(folder, "index.json")))
rows = index["tools"]
stored = sum(int(r.get("stored_size") or r["size"]) for r in rows)
plain = sum(int(r["size"]) for r in rows)
blobs = sum(os.path.getsize(os.path.join(folder, "blobs", f)) for f in os.listdir(os.path.join(folder, "blobs")))
encodings = sorted({r.get("encoding") or "identity" for r in rows})
print(f"FRESH {arm} store: {len(rows)} tools, plain {plain} bytes, stored {stored} bytes, blobs {blobs} bytes, encodings {','.join(encodings)}")
sys.exit(0 if encodings == [arm] else 1)
EOF
}
make_store identity ""
make_store zstd "$W/policy-zstd.json"
make_store azc1 "$W/policy-azc1.json"

# the first job of a node that has nothing
ROUNDS="${ROUNDS:-3}"
job() {
  local arm=$1 when=$2 round=$3
  local home="$W/home-$arm-$round" cache="$W/wasmer-cache-$arm-$round"
  start=$(now)
  HOME="$home" AZCI_HOME="$home/azci" WASMER_CACHE_DIR="$cache" AZCI_WASMER="$WASMER" AZCI_TOOLS="$W/folder-$arm" \
    "$AZCI" run --and-wait --timeout 30m --tool coreutils --tool tar --tool awk -- \
    'ls --version | head -n 1; tar --version | head -n 1; awk --version 2>&1 | head -n 1' > "$OUT/$arm-$when-$round.txt" 2>&1
  local code=$?
  local took inside
  took=$(since "$start")
  # the seconds of the job itself (the modules are compiled in it), apart from the wall seconds that include the tools
  inside=$(grep -o -m 1 '^job [0-9]*: [a-z]*, [0-9.]* s' "$OUT/$arm-$when-$round.txt" | grep -o '[0-9.]* s$')
  # the modules Wasmer compiled: the files in its cache folder, and in the cache of its own home if it used that
  echo "FRESH $arm $when $round: exit $code, $took s (the job itself ${inside:-?}), laid out $(bytes_of "$home/azci/tools/blobs") bytes in $(count_of "$home/azci/tools/blobs") files, compiled $(count_of "$cache") modules ($(bytes_of "$cache") bytes), $(count_of "$home/.wasmer") files in ~/.wasmer"
  [ "$round" = 1 ] && cut -c1-200 "$OUT/$arm-$when-$round.txt" | head -n 14 | sed "s/^/FRESH $arm $when: | /"
  local id
  id=$(grep -o '^job [0-9]*' "$OUT/$arm-$when-$round.txt" | head -n 1 | cut -d' ' -f2)
  if [ -n "$id" ] && [ "$round" = 1 ]; then
    HOME="$home" AZCI_HOME="$home/azci" "$AZCI" log "$id" 2>&1 | head -n 6 | cut -c1-160 | sed "s/^/FRESH $arm $when: log: /"
  fi
}
# the digest of each tool of the arm against the file the node laid out (hashed here by python, not by azci)
digests() {
  local arm=$1 round=$2
  python3 -I - "$W/folder-$arm" "$W/home-$arm-$round/azci/tools/blobs" "$arm" <<'EOF' || { echo "FRESH $arm digest: a tool of the node is not the tool of the store"; exit 1; }
import hashlib, json, os, sys
folder, blobs, arm = sys.argv[1], sys.argv[2], sys.argv[3]
bad = 0
for row in json.load(open(os.path.join(folder, "index.json")))["tools"]:
    hexdigest = row["digest"].split(":", 1)[1]
    path = os.path.join(blobs, "sha384-" + hexdigest)
    if not os.path.isfile(path):
        result = "missing"
    else:
        h = hashlib.sha384()
        with open(path, "rb") as f:
            for block in iter(lambda: f.read(1 << 20), b""):
                h.update(block)
        result = "ok" if h.hexdigest() == hexdigest else "WRONG"
    if result != "ok":
        bad += 1
    print(f"FRESH {arm} digest: {row['name']} {row.get('encoding') or 'identity'}, plain {row['size']} bytes, stored {row.get('stored_size') or row['size']} bytes, sha384:{hexdigest[:16]}: the file laid out by the node is {result}")
sys.exit(1 if bad else 0)
EOF
}
for round in $(seq 1 "$ROUNDS"); do
  for arm in identity zstd azc1; do
    mkdir -p "$W/home-$arm-$round" "$W/wasmer-cache-$arm-$round"
    job "$arm" first "$round"
    [ "$round" = 1 ] && digests "$arm" "$round"
    job "$arm" second "$round"
  done
done

# the encoder, on the biggest module and on this program
big=$(ls -S "$INGEST"/files/* 2>/dev/null | head -n 1)
for file in "$big" "$AZCI"; do
  [ -n "$file" ] && [ -f "$file" ] || continue
  for enc in zstd azc1; do
    start=$(now)
    line=$("$AZCI" tool pack "$file" --encoding "$enc" --out "$W/packed.bin" 2>&1 | tail -n 1 | cut -c1-200)
    echo "FRESH PACK $(basename "$file") $(bytes_of "$file") bytes: $enc $(since "$start") s, $line"
  done
done
