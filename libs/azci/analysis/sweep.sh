#!/usr/bin/env bash
# sweep.sh <group>: which flags lower the peak memory of the two crates that need the most (azul_layout and azul), measured on
# the shared library of the release (as Build lean libazul). The flags are added at run time by the compiler wrapper of AzCI
# (AZCI_RUSTC_FLAGS, see libs/azci/src/rustc_flags.rs): nothing in a Cargo.toml changes.
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash libs/azci/analysis/sweep.sh layout1' --codegen --artifacts 'target/sweep/*'
#
# A group builds the library once (the cold build), then for each variant removes the build of one package and builds it
# again with the flags of the variant: azul_layout (and azul above it) for the groups layout*, azul alone for the group azul.
#
#   layout1  cgu4, cgu16, opt-level 2, opt-level s, -Ztime-passes (phases of azul_layout and azul)
#   layout2  debuginfo 1, -Zshare-generics, lto off, embed-bitcode off, -Zthreads=1, jobs 1, cgu16 with jobs 1
#   azul     the same flags for the crate azul, and its -Ztime-passes
#   cold     each variant as a whole build from nothing: bash sweep.sh cold 'name|crate=flags;crate=flags|ENV=1 ENV2=2' ...
#
# The files are in target/sweep: records.jsonl.gz (one line per compiler call, with the flags added), sizes.tsv, the end of
# each variant's log, passes/ (the messages of the compiles with -Ztime-passes), machine.json and table/table.{json,md}.
set -u
group="${1:-layout1}"
OUT=target/sweep
WORK="${RUNNER_TEMP:-$HOME}/azci-sweep"
TARGET="$WORK/target"
LOGS="$WORK/logs"
mkdir -p "$OUT/passes" "$OUT/tails" "$WORK" "$LOGS"
: > "$OUT/records.jsonl"
: > "$OUT/sizes.tsv"

if [ ! -x /usr/bin/time ]; then
  sudo apt-get update -qq || true
  sudo apt-get install -y time
fi

echo "=== the wrapper"
cargo build --profile e2e-dll -p azlin-azci --no-default-features 2>&1 | tail -3
AZCI="$PWD/target/e2e-dll/azci"
[ -x "$AZCI" ] || { echo "no $AZCI"; exit 1; }

MACHINE_CPU="$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ *//')" \
MACHINE_CORES="$(nproc)" \
MACHINE_RAM_KB="$(awk '/^MemTotal/ {print $2}' /proc/meminfo)" \
MACHINE_KERNEL="$(uname -sr)" \
MACHINE_OS="$(. /etc/os-release && echo "$PRETTY_NAME")" \
MACHINE_RUSTC="$(rustc -vV | grep '^release')" \
MACHINE_IMAGE="${ImageVersion:-}" \
python3 -I - > "$OUT/machine.json" <<'PY'
import json, os
e = os.environ
print(json.dumps({
    "cpu_model": e["MACHINE_CPU"], "cores_logical": int(e["MACHINE_CORES"]), "ram_mb": int(e["MACHINE_RAM_KB"]) // 1024,
    "kernel": e["MACHINE_KERNEL"], "os": e["MACHINE_OS"], "rustc": e["MACHINE_RUSTC"], "runner_image": e["MACHINE_IMAGE"],
}))
PY
cat "$OUT/machine.json"; echo

# size_of <folder> <name pattern>: the size of the newest file of that name below the folder, or 0
size_of() {
  local f
  f="$(find "$1" -name "$2" -printf '%T@ %p\n' 2>/dev/null | sort -n | tail -1 | cut -d' ' -f2-)"
  if [ -n "$f" ]; then stat -c %s "$f"; else echo 0; fi
}

# build <name> <package to remove first, or - for none> <AZCI_RUSTC_FLAGS> [VAR=value ...]
build() {
  local name="$1" pkg="$2" flags="$3" start code
  shift 3
  echo "=== variant: $name  flags: ${flags:-none}  env: $*"
  if [ "$pkg" != "-" ]; then
    CARGO_TARGET_DIR="$TARGET" cargo clean --profile prod-release -p "$pkg" 2>&1 | tail -1
  fi
  start=$(date +%s)
  env "$@" RUSTC_WRAPPER="$AZCI" AZCI_RUSTC_MEASURE="$PWD/$OUT/records.jsonl" AZCI_MEASURE_LABEL="$name" \
    AZCI_RUSTC_FLAGS="$flags" AZCI_RUSTC_STDERR_DIR="$PWD/$OUT/passes/$name" CARGO_TARGET_DIR="$TARGET" \
    timeout 3000 cargo rustc --profile prod-release -p azul-dll --features=dist --lib --crate-type cdylib --crate-type rlib \
    > "$LOGS/$name.log" 2>&1
  code=$?
  tail -n 25 "$LOGS/$name.log" > "$OUT/tails/$name.txt"
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$flags" "$*" \
    "$(size_of "$TARGET/prod-release" 'libazul_layout-*.rlib')" \
    "$(size_of "$TARGET/prod-release" 'libazul.so')" \
    "$(size_of "$TARGET/prod-release" 'libazul.rlib')" "$code" >> "$OUT/sizes.tsv"
  find "$TARGET/prod-release" -name 'libazul_layout*' -printf '%s %p\n' > "$OUT/tails/$name.files" 2>&1
  echo "--- $name: exit $code in $(( $(date +%s) - start )) s"
  df -h "$WORK" | tail -1
}

# a variant for the crate azul_layout, and one for the crate azul
layout() { local name="$1" flags="$2"; shift 2; build "$name" azul-layout "azul_layout=$flags" "$@"; }
azul() { local name="$1" flags="$2"; shift 2; build "$name" azul-dll "azul=$flags" "$@"; }

# the cold build, whose wall times include the other crates that compile at the same moment
if [ "$group" != "cold" ]; then
  build cold - ""
fi

case "$group" in
  layout1)
    build base azul-layout ""
    layout cgu4 -Ccodegen-units=4
    layout cgu16 -Ccodegen-units=16
    layout opt2 -Copt-level=2
    layout opts -Copt-level=s
    build time-passes azul-layout "azul_layout=-Ztime-passes;azul=-Ztime-passes"
    ;;
  layout2)
    build base azul-layout ""
    layout debuginfo1 -Cdebuginfo=1
    layout share-generics -Zshare-generics
    layout lto-off -Clto=off
    layout embed-bitcode-off -Cembed-bitcode=no
    layout threads1 -Zthreads=1
    layout jobs1 "" CARGO_BUILD_JOBS=1
    layout cgu16-jobs1 -Ccodegen-units=16 CARGO_BUILD_JOBS=1
    ;;
  azul)
    build base azul-dll ""
    azul time-passes -Ztime-passes
    azul cgu4 -Ccodegen-units=4
    azul cgu16 -Ccodegen-units=16
    azul opt2 -Copt-level=2
    azul opt1 -Copt-level=1
    azul opts -Copt-level=s
    azul debuginfo1 -Cdebuginfo=1
    azul share-generics -Zshare-generics
    azul lto-off -Clto=off
    azul embed-bitcode-off -Cembed-bitcode=no
    azul threads1 -Zthreads=1
    azul jobs1 "" CARGO_BUILD_JOBS=1
    azul cgu16-jobs1 -Ccodegen-units=16 CARGO_BUILD_JOBS=1
    ;;
  cold)
    # every variant is a whole build from nothing, with the other crates compiling at the same time as azul_layout and azul
    shift
    for variant in "$@"; do
      IFS='|' read -r vname vspec venv <<< "$variant"
      CARGO_TARGET_DIR="$TARGET" cargo clean --profile prod-release 2>&1 | tail -1
      # shellcheck disable=SC2086
      build "$vname" - "$vspec" $venv
    done
    ;;
  *) echo "no group $group"; exit 2;;
esac

python3 -I libs/azci/analysis/sweep_table.py "$OUT/records.jsonl" "$OUT/sizes.tsv" "$OUT/passes" "$OUT/table" --machine "$OUT/machine.json" | cut -c1-240
gzip -f "$OUT/records.jsonl"
ls -l "$OUT" "$OUT/table"
du -sh "$OUT"
