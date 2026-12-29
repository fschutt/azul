#!/usr/bin/env bash
# stdio-probe.sh: what does a guest see when stdin, stdout and stderr are not a terminal? Stock Wasmer 7.6.0 (the release binary) against the engine of the store.
#   scripts/remote.sh run <branch> ubuntu-24.04 'STORE_RUN=49031139167 bash libs/azci-tools/wasmer-perf/stdio-probe.sh' --lineage wperf-stdio --artifacts $'azci-out/wasmer-perf/*'
# The probe is one WAT module (below): it asks fd_fdstat_get for fd 0, 1 and 2 and writes the three filetypes as digits, WASI numbers:
#   0 unknown, 1 block device, 2 character device (what isatty() takes as a terminal), 3 directory, 4 regular file, 5 socket dgram, 6 socket stream, 7 symlink.
# The same module is run with stdout as a file, as a pipe and on a pty (script), with stdin from a file, /dev/null and a pipe. A second check uses the guest's own libc:
# tar from the coreutils webc is not used here; the matrix (tools-matrix.sh) has the tar and jq rows.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../experiments/get.sh"
. "$HERE/common.sh"
wp_setup stdio
STORE_RUN="${STORE_RUN:-49031139167}"
wp_engine "$STORE_RUN" "$T/engine-store" || exit 1; WS="$WP_ENGINE_FILE"
unset GH_TOKEN GITHUB_TOKEN
mkdir -p "$T/stock"
get "$T/stock/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz || { echo "RESULT | stdio | blocked | no release binary"; exit 0; }
tar -xzf "$T/stock/wasmer.tar.gz" -C "$T/stock"
W0="$T/stock/bin/wasmer"; [ -x "$W0" ] || W0="$(find "$T/stock" -type f -name wasmer | head -n 1)"
echo "RESULT | stdio | engines | stock: $("$W0" --version 2>&1 | head -n 1), sha384 $(sha384sum "$W0" | cut -c1-24) | store: $("$WS" --version 2>&1 | head -n 1) (run $STORE_RUN)"
cat > "$T/probe.wat" <<'WAT'
(module
  (import "wasi_snapshot_preview1" "fd_fdstat_get" (func $stat (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write" (func $write (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (func (export "_start") (local $fd i32)
    (loop $l
      (drop (call $stat (local.get $fd) (i32.const 64)))
      (i32.store8 (i32.add (i32.const 16) (local.get $fd)) (i32.add (i32.const 48) (i32.load8_u (i32.const 64))))
      (br_if $l (i32.lt_u (local.tee $fd (i32.add (local.get $fd) (i32.const 1))) (i32.const 3))))
    (i32.store8 (i32.const 19) (i32.const 10))
    (i32.store (i32.const 0) (i32.const 16))
    (i32.store (i32.const 4) (i32.const 4))
    (drop (call $write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))))
WAT
echo "RESULT | stdio | probe | $(wc -l < "$T/probe.wat") lines of WAT, prints the filetypes of fd 0 1 2 (2 = character device = a terminal for isatty)"
sudo apt-get install -y -qq bsdextrautils util-linux >/dev/null 2>&1
echo "hello" > "$T/in.txt"
run() { # <label> <engine> <mode>
  local label="$1" eng="$2" mode="$3" out
  case "$mode" in
    stdout-file)  "$eng" run --cranelift "$T/probe.wat" < /dev/null > "$T/o.txt" 2>/dev/null; out="$(cat "$T/o.txt")";;
    stdout-pipe)  out="$("$eng" run --cranelift "$T/probe.wat" < /dev/null 2>/dev/null | cat)";;
    stdin-file)   out="$("$eng" run --cranelift "$T/probe.wat" < "$T/in.txt" 2>/dev/null | cat)";;
    stdin-null)   out="$("$eng" run --cranelift "$T/probe.wat" < /dev/null 2>/dev/null | cat)";;
    stdin-pipe)   out="$(echo x | "$eng" run --cranelift "$T/probe.wat" 2>/dev/null | cat)";;
    pty)          out="$(script -qec "$eng run --cranelift $T/probe.wat" /dev/null 2>/dev/null | tr -d '\r')";;
    stdout-null-stderr-file) "$eng" run --cranelift "$T/probe.wat" < /dev/null > "$T/o.txt" 2> "$T/e.txt"; out="$(cat "$T/o.txt")";;
  esac
  echo "RESULT | stdio | $label | $mode | fd 0 1 2 = $(echo "$out" | head -n 1 | sed 's/./& /g')"
}
for mode in stdout-file stdout-pipe stdin-file stdin-null stdin-pipe pty; do
  run stock "$W0" "$mode"; run store "$WS" "$mode"
done
echo "RESULT | stdio | legend | digits are WASI filetypes: 0 unknown, 1 block device, 2 character device (isatty is true), 3 directory, 4 regular file, 5 socket dgram, 6 socket stream, 7 symlink"
echo "RESULT | stdio | done | $((SECONDS - START)) s"
