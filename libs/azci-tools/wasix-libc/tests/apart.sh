#!/usr/bin/env bash
# apart.sh <wasmer> <sysroots> <new folder>: two runs of the engine at one moment share nothing, and nothing of them has a name on this machine
set -euo pipefail
[ "$(uname)" = Linux ] || { echo "apart.sh: needs Linux" >&2; exit 1; }
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; e="$(realpath "$1")"; roots="$(realpath "$2")"; mkdir "$3"; cd "$3"
WASIXCC_SYSROOT_PREFIX="$roots" WASIXCC_WASM_EXCEPTIONS=no wasixcc -w -O1 -D_GNU_SOURCE -o apart.wasm "$here/apart.c"
before="$(ls -A /dev/shm; ipcs -m)"
"$e" run --volume "$PWD:/work" --cwd /work apart.wasm -- keep > keep.txt 2>&1 & keeper=$!
for _ in $(seq 200); do [ -e ready ] && break; sleep 0.1; done
[ -e ready ] || { echo "RED: the first run did not start"; cat keep.txt; exit 1; }
[ "$before" = "$(ls -A /dev/shm; ipcs -m)" ] || { echo "RED: an object has a name on this machine"; ls -A /dev/shm; ipcs -m; } > names.txt
"$e" run --volume "$PWD:/work" --cwd /work apart.wasm -- look > look.txt 2>&1 || echo "RED: the second run failed" >> look.txt
: > stop; wait "$keeper" || echo "RED: the first run failed" >> keep.txt
touch names.txt; cat keep.txt look.txt names.txt
if grep -q -E ': NO|RED' keep.txt look.txt names.txt; then echo "RED   apart"; exit 1; fi; echo "green apart"
