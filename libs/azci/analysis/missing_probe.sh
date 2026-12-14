#!/usr/bin/env bash
# What a workflow really lacks, with the deep reading of the apt packages. For each workflow file of the repository: `azci check --json
# --apt --deep --image <image> --manifest libs/azci-tools/tools.json`, which holds the programs that are not ok for each job (`blockers`),
# what each job needs besides its programs (`ready`) and what its apt packages are by their files (`apt_deep`). The text of the same reading
# is kept too. The indexes of the image are fetched once (about 400 MB for amd64, about 500 MB for arm64) and kept by digest.
#   bash libs/azci/analysis/missing_probe.sh <azci>
# One MISSING line for each command (the exit code). Output in target/out/missing. CI runners only (it downloads the package indexes).
set -u
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
W="${RUNNER_TEMP:-$PWD/target}/azci-missing-probe"
OUT=target/out/missing
mkdir -p "$W/nomaster" "$OUT"
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster" AZCI_APT_CACHE="$W/apt"
TOOLS=libs/azci-tools/tools.json
echo "MISSING machine $(uname -m) $(nproc) cpus"

deep() { # deep <name> <file> <image> [more options]
  local name=$1 file=$2 image=$3
  shift 3
  "$AZCI" check "$file" --json --apt --deep --image "$image" --manifest "$TOOLS" "$@" > "$OUT/$name.json" 2> "$OUT/$name.err"
  echo "MISSING $name json exit $? ($image) $(wc -c < "$OUT/$name.json") bytes"
  "$AZCI" check "$file" --apt --deep --image "$image" --manifest "$TOOLS" --all "$@" > "$OUT/$name.txt" 2>&1
  echo "MISSING $name text exit $?"
}

for file in rust demos demos-publish post-release; do
  deep "$file.amd64" ".github/workflows/$file.yml" ubuntu-22.04
done
deep rust-called.amd64 .github/workflows/rust.yml ubuntu-22.04 --called
# the arm64 image: the same file read with the packages of Ubuntu on arm64
deep rust.arm64 .github/workflows/rust.yml ubuntu-22.04-arm
deep demos.arm64 .github/workflows/demos.yml ubuntu-22.04-arm
# the jobs that run on ubuntu-24.04 read the other release
deep rust.amd64-24 .github/workflows/rust.yml ubuntu-24.04

# the programs that are not ok and are not a program of any machine: a name that a script of the repository defines as a function
{
  grep -rhoE '^[[:space:]]*(function[[:space:]]+)?[A-Za-z_][A-Za-z0-9_.-]*[[:space:]]*\(\)[[:space:]]*\{?' .github scripts 2>/dev/null \
    | sed -E 's/^[[:space:]]*(function[[:space:]]+)?//; s/[[:space:]]*\(\).*//' | sort -u
} > "$OUT/function-names.txt"
echo "MISSING function names defined in .github and scripts: $(wc -l < "$OUT/function-names.txt")"
