#!/bin/bash
# LAUNCH: under slot
# e3-accept.sh: the clang and lld modules built from our fork (e3-out/compiler, tag azlin-wasm-llvm-x86-64-make-3) under the store engine, in five steps that each name what fails:
#   A  clang --version (cold, warm) and the registered target list
#   B  a freestanding hello.c (stdint.h and stddef.h from the resource headers) to an x86-64 object, twice: the two objects must be equal
#   C  link with lld.wasm (-flavor gnu), twice, output run natively
#   D  link with OUR wild.wasm, twice, output run natively
#   E  a bigger file (a 300-line sort and checksum program, 100 functions) at -O2, compile time named: -march=x86-64-v3 (compiled and linked; run natively only when /proc/cpuinfo has avx2) and -march=x86-64 (run natively on any CPU)
# Note on big.c: its _start carries __attribute__((force_align_arg_pointer)). The kernel enters a static program with a 16-byte aligned stack, while compiled code assumes the stack is
# 8 bytes off 16 after a call; without the attribute, -O2 code in _start stores to the stack with movaps and the program dies with SIGSEGV (seen 18 Dec 2026, rsp 0x7fffffffe938).
# The last line is VERDICT ok|red <cause>. The body runs under a time limit of its own, so the ticket always ends with a VERDICT line. Nothing is deleted; the work folder is new each run.
B=$HOME/tools-elf
W=$B/wasmer
CC=$B/e3-out/compiler
WILD=$B/e2/wild.wasm
vd() { echo "VERDICT $1"; exit "${2:-1}"; }
if [ -z "${E3A_INNER:-}" ]; then
  E3A_INNER=1 timeout -k 20 9m bash "$0"; rc=$?
  if [ "$rc" -eq 124 ] || [ "$rc" -eq 137 ]; then echo "== end $(date +%T)"; vd "red time limit (9 min) of the acceptance body" 7; fi
  exit "$rc"
fi
note() { printf '== %s (%s)\n' "$*" "$(date +%H:%M:%S)"; }
echo "script $0 sha256 $(sha256sum "$0" | cut -c1-16) at $(date +%T), host $(hostname)"
note "PRECHECK"
for f in "$W" "$CC/clang" "$CC/lld" "$WILD"; do [ -r "$f" ] || vd "red precheck: $f missing" 3; done
[ -x "$W" ] || vd "red precheck: $W not executable" 3
[ -d "$CC/resource-include" ] || vd "red precheck: no resource-include in $CC" 3
echo "wasmer: $($W --version) sha384 $(sha384sum "$W" | cut -c1-16)"
echo "clang: $(stat -c %s "$CC/clang") bytes sha256 $(sha256sum "$CC/clang" | cut -c1-64)"
echo "lld: $(stat -c %s "$CC/lld") bytes sha256 $(sha256sum "$CC/lld" | cut -c1-64)"
echo "wild.wasm: $(stat -c %s "$WILD") bytes sha256 $(sha256sum "$WILD" | cut -c1-16)"
free=$(df -BG --output=avail "$HOME" | tail -1 | tr -dc 0-9); echo "free disk ${free} GiB"
[ "$free" -ge 6 ] || vd "red precheck: free disk $free GiB < 6" 3
P=$B/e3-accept/prj-$(date +%H%M%S)
mkdir -p "$P/res" "$P/mod" || vd "red precheck: cannot make $P" 3
cp "$CC/clang" "$P/mod/clang.wasm"; cp "$CC/lld" "$P/mod/lld.wasm"
cp -r "$CC/resource-include" "$P/res/include"
cat > "$P/hello.c" <<'CS'
#include <stdint.h>
#include <stddef.h>
static long sys_write(int fd, const void *b, size_t n) {
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "0"(1L), "D"((long)fd), "S"(b), "d"(n) : "rcx", "r11", "memory");
    return r;
}
static void sys_exit(int c) {
    __asm__ volatile("syscall" : : "a"(60L), "D"((long)c) : "rcx", "r11", "memory");
    for (;;) { }
}
void _start(void) {
    static const char m[] = "clang-wasm hello\n";
    uint64_t sum = 0;
    for (uint32_t i = 0; i < 1000; i++) sum += (uint64_t)i * i;
    sys_write(1, m, sizeof m - 1);
    sys_exit(sum == 332833500u ? 0 : 3);
}
CS
python3 -I - "$P/big.c" <<'PY'
import sys
out = ['#include <stdint.h>', '#include <stddef.h>']
out.append('static long sys_write(int fd, const void *b, size_t n) { long r; __asm__ volatile("syscall" : "=a"(r) : "0"(1L), "D"((long)fd), "S"(b), "d"(n) : "rcx", "r11", "memory"); return r; }')
out.append('static void sys_exit(int c) { __asm__ volatile("syscall" : : "a"(60L), "D"((long)c) : "rcx", "r11", "memory"); for (;;) { } }')
for k in range(100):
    out.append('static uint32_t f%d(uint32_t x) { for (int i = 0; i < 7; i++) x = x * %d + (x >> %d) + %d; return x; }' % (k, 3 + 2 * k, 1 + k % 13, k * 7 + 1))
    out.append('static void s%d(uint32_t *a, size_t n) { for (size_t i = 1; i < n; i++) { uint32_t v = a[i]; size_t j = i; while (j > 0 && a[j - 1] > v) { a[j] = a[j - 1]; j--; } a[j] = v; } a[0] += f%d(n); }' % (k, k))
body = ['    uint32_t a[64]; uint32_t acc = 0;', '    for (int i = 0; i < 64; i++) a[i] = (uint32_t)(i * 2654435761u);']
for k in range(100):
    body.append('    s%d(a, 64); acc += a[%d %% 64];' % (k, k))
out.append('__attribute__((force_align_arg_pointer)) void _start(void) { static const char m[] = "big ok\\n";')
out.extend(body)
out.append('    sys_write(1, m, sizeof m - 1); sys_exit(acc == 0 ? 3 : 0); }')
open(sys.argv[1], "w").write("\n".join(out) + "\n")
PY
echo "hello.c $(wc -l < "$P/hello.c") lines, big.c $(wc -l < "$P/big.c") lines"
t() { local s; s=$(date +%s.%N); "$@"; local rc=$?; echo "   wall $(echo "$(date +%s.%N) - $s" | bc) s, exit $rc"; return $rc; }
CRUN="$W run --volume $P:/prj --volume $P/res:/res --env PWD=/prj"
CCF="--target=x86_64-unknown-linux-gnu -resource-dir /res -ffreestanding -nostdlibinc -fno-stack-protector -fno-pic -fno-pie -fno-asynchronous-unwind-tables"
# shellcheck disable=SC2086
{
note "A1 cold start: clang --version"
t $CRUN $P/mod/clang.wasm -- --version 2>&1 | tail -6
note "A2 warm start: clang --version"
t $CRUN $P/mod/clang.wasm -- --version 2>&1 | tail -6
note "A3 registered targets: llc is not in the driver, so clang -print-targets"
t $CRUN $P/mod/clang.wasm -- -print-targets 2>&1 | tail -6
} 2>&1
note "B hello.c to an object, twice"
for run in 1 2; do
  rm -f "$P/hello$run.o"
  # shellcheck disable=SC2086
  t $CRUN $P/mod/clang.wasm -- $CCF -O1 -c /prj/hello.c -o /prj/hello$run.o > "$P/b$run.log" 2>&1
  tail -8 "$P/b$run.log" | cut -c1-300
  [ -s "$P/hello$run.o" ] || vd "red B: no object in run $run (the compile of hello.c fails, see $P/b$run.log)" 4
done
echo "hello1.o $(stat -c %s "$P/hello1.o") bytes sha256 $(sha256sum "$P/hello1.o" | cut -c1-64): $(file -b "$P/hello1.o" | cut -c1-70)"
[ "$(sha256sum < "$P/hello1.o")" = "$(sha256sum < "$P/hello2.o")" ] || vd "red B: the two objects differ" 4
note "C link with lld.wasm, twice"
for run in 1 2; do
  rm -f "$P/hello-lld$run"
  # shellcheck disable=SC2086
  t $CRUN $P/mod/lld.wasm -- -flavor gnu -m elf_x86_64 -static -nostdlib -e _start /prj/hello1.o -o /prj/hello-lld$run > "$P/c$run.log" 2>&1
  tail -6 "$P/c$run.log" | cut -c1-300
  [ -s "$P/hello-lld$run" ] || vd "red C: lld produced no executable in run $run (see $P/c$run.log)" 5
done
chmod +x "$P/hello-lld1"
echo "hello-lld1 $(stat -c %s "$P/hello-lld1") bytes sha256 $(sha256sum "$P/hello-lld1" | cut -c1-64)"
[ "$(sha256sum < "$P/hello-lld1")" = "$(sha256sum < "$P/hello-lld2")" ] || vd "red C: the two links differ" 5
"$P/hello-lld1"; rc=$?; echo "   native run exit $rc"
[ "$rc" -eq 0 ] || vd "red C: the program linked by lld exits $rc" 5
note "D link with OUR wild.wasm, twice"
for run in 1 2; do
  rm -f "$P/hello-wild$run"
  t "$W" run --volume "$P:/prj" "$WILD" -- -m elf_x86_64 -static -nostdlib -e _start /prj/hello1.o -o /prj/hello-wild$run > "$P/d$run.log" 2>&1
  tail -6 "$P/d$run.log" | cut -c1-300
  [ -s "$P/hello-wild$run" ] || vd "red D: wild produced no executable in run $run (see $P/d$run.log)" 6
done
chmod +x "$P/hello-wild1"
echo "hello-wild1 $(stat -c %s "$P/hello-wild1") bytes sha256 $(sha256sum "$P/hello-wild1" | cut -c1-64)"
[ "$(sha256sum < "$P/hello-wild1")" = "$(sha256sum < "$P/hello-wild2")" ] || vd "red D: the two wild links differ" 6
"$P/hello-wild1"; rc=$?; echo "   native run exit $rc"
[ "$rc" -eq 0 ] || vd "red D: the program linked by wild exits $rc" 6
for var in v3 base; do
  if [ "$var" = v3 ]; then cpu=x86-64-v3; else cpu=x86-64; fi
  note "E-$var big.c, -O2 -march=$cpu, then the link with lld.wasm"
  # shellcheck disable=SC2086
  t $CRUN $P/mod/clang.wasm -- $CCF -O2 -march=$cpu -c /prj/big.c -o /prj/big-$var.o > "$P/e-$var.log" 2>&1
  tail -8 "$P/e-$var.log" | cut -c1-300
  [ -s "$P/big-$var.o" ] || vd "red E-$var: no object for big.c (see $P/e-$var.log)" 7
  echo "big-$var.o $(stat -c %s "$P/big-$var.o") bytes sha256 $(sha256sum "$P/big-$var.o" | cut -c1-64)"
  t $CRUN $P/mod/lld.wasm -- -flavor gnu -m elf_x86_64 -static -nostdlib -e _start /prj/big-$var.o -o /prj/big-$var-lld > "$P/e2-$var.log" 2>&1
  [ -s "$P/big-$var-lld" ] || vd "red E-$var: no link output for big-$var.o (see $P/e2-$var.log)" 7
  chmod +x "$P/big-$var-lld"
  if [ "$var" = v3 ] && ! grep -qw avx2 /proc/cpuinfo; then
    echo "E: compiled and linked, not run: this CPU has no avx2"
    continue
  fi
  "$P/big-$var-lld"; rc=$?; echo "   native run exit $rc"
  [ "$rc" -eq 0 ] || vd "red E-$var: big-$var-lld exits $rc (see $P)" 7
done
echo "folder $P"
vd "ok clang.wasm and lld.wasm from the fork compile and link x86-64 programs under the engine; objects and links equal in two runs; wild links the clang object" 0
