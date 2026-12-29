#!/usr/bin/env bash
# synced.sh <wasmer> <sysroots> <sqlite3.webc> <new folder>: which files of a guest the host is asked to put on its disk, and how often. Needs strace.
# synced.c first, where the list must be the one of the native program but for the files of O_SYNC and O_DSYNC, then SQLite with a journal and with WAL, five transactions each.
set -euo pipefail
[ "$(uname)" = Linux ] || { echo "synced.sh: needs Linux" >&2; exit 1; }
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; e="$(realpath "$1")"; roots="$(realpath "$2")"; sqlite="$(realpath "$3")"; mkdir "$4"; cd "$4"; top="$PWD"
WASIXCC_SYSROOT_PREFIX="$roots" WASIXCC_WASM_EXCEPTIONS=no wasixcc -w -O1 -D_GNU_SOURCE -o synced.wasm "$here/synced.c"; cc -w -O1 -D_GNU_SOURCE -o synced "$here/synced.c"
# calls <trace>: "fsync folder/moved x1" per call and file of the folder
calls() { grep -hoE '^([0-9]+ +)?(fsync|fdatasync|sync_file_range|msync)\([0-9]+<[^>]*>' "$1" | sed -E "s/^[0-9]+ +//; s,\([0-9]+<$top/[a-z]+/?, ,; s/>$//" | grep -v 'pipe:' | sort | uniq -c | awk '{ print "  " $2, ($3 == "" ? "(the folder)" : $3), "x" $1 }'; }
look() { strace -f -y -qq -o "$1.trace" -e trace=fsync,fdatasync,sync_file_range,msync "${@:2}"; }
mkdir native guest journal wal
(cd native && look ../native ../synced > ../native.txt); (cd guest && look ../guest "$e" run --volume "$PWD:/work" --cwd /work ../synced.wasm > ../guest.txt)
# O_SYNC and O_DSYNC of the native program are flags of its open: the kernel syncs inside of write. The engine asks after each write.
echo "native:"; calls native.trace; echo "guest:"; calls guest.trace
for mode in journal wal; do
  # the SQLite of the store keeps the index of a WAL in memory of its own, so one program holds the database
  first="pragma journal_mode=delete"; [ "$mode" = wal ] && first="pragma locking_mode=exclusive; pragma journal_mode=wal"
  { echo "$first; pragma synchronous=full; create table t(i integer);"; for i in 1 2 3 4 5; do echo "insert into t values($i);"; done; } > $mode.sql
  (cd $mode && look ../$mode "$e" run --volume "$PWD:/work" --cwd /work "$sqlite" -- t.db < ../$mode.sql > ../$mode.txt); echo "sqlite $mode:"; calls $mode.trace
done
bad=0; diff <(calls native.trace | grep -v " o_d\?sync") <(calls guest.trace | grep -v " o_d\?sync") || { echo "the guest asks for other files than the native program"; bad=1; }
grep -qx wal wal.txt || { echo "SQLite did not take the WAL"; bad=1; }; cmp native.txt guest.txt || bad=1
for line in 'fsync fsync' 'fdatasync fdatasync' 'fsync o_sync' 'fdatasync o_dsync' 'fdatasync o_dsync_setfl' 'fsync folder'; do grep -q "^  $line x" <<< "$(calls guest.trace)" || { echo "missing: $line"; bad=1; }; done
grep -q nothing <<< "$(calls guest.trace)" && { echo "a file nobody asked for was synced"; bad=1; }
for mode in journal wal; do [ "$(grep -cE 'f(data)?sync' $mode.trace)" -ge 5 ] || { echo "sqlite $mode: fewer than one sync for a transaction"; bad=1; }; done
if [ $bad = 1 ]; then echo "RED   synced"; exit 1; fi; echo "green synced"
