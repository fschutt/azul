#!/usr/bin/env bash
# clang/prove.sh ENGINE CLANG.webc BASE TREE WORK [CASE...]: does the clang of the store write Linux programs, and does a failure stay a failure?
# The compiler runs in the engine, what it writes runs here, on the machine itself (x86-64 Linux). BASE holds the shell of a job (coreutils.webc and
# bash.webc or azci-bash.webc), TREE the unpacked -dev packages of Ubuntu 24.04 (usr/include, usr/lib), WORK a folder that is not there yet.
# make.webc, cmake.webc and ninja.webc in BASE and zlib.tar.gz in TREE/.. add the cases of whole projects. Exit 0: every case is as wanted; 1: one is not; 2: usage.
set -uo pipefail
[ "$(uname -sm)" = "Linux x86_64" ] && [ $# -ge 5 ] || { sed -n '2,5p' "$0" >&2; exit 2; }
ENGINE=$(realpath "$1") PKG=$(realpath "$2") BASE=$(realpath "$3") TREE=$(realpath "$4") W=$5; shift 5; ONLY=" $* "
mkdir "$W" || exit 2; W=$(realpath "$W"); REG=$W/registry; good=0 bad=0
mkdir -p "$REG/wasmer/bash" "$REG/wasmer/coreutils"
SHELL_OF=$BASE/azci-bash.webc; [ -e "$SHELL_OF" ] || SHELL_OF=$BASE/bash.webc
cp "$SHELL_OF" "$REG/wasmer/bash/1.0.26.webc" && cp "$BASE/coreutils.webc" "$REG/wasmer/coreutils/1.0.27.webc" || exit 2
# the engine trusts NAME.webc.sha256 beside a package for good: here the name holds the digest
OWN=$W/clang-$(sha256sum "$PKG" | cut -c1-16).webc; cp "$PKG" "$OWN"
MORE=(); for t in wasix-coreutils wasix-dash make cmake ninja sed grep; do [ -e "$BASE/$t.webc" ] && MORE+=(--use "$BASE/$t.webc"); done
# the engine follows no link that leads out of a volume: the loader in /lib64 is a file here
mkdir "$W/lib64"; cp -L "$TREE/usr/lib64/ld-linux-x86-64.so.2" "$W/lib64/" || exit 2
SYS=(--volume-ro "$TREE/usr/include:/usr/include" --volume-ro "$TREE/usr/lib:/usr/lib" --volume-ro "$TREE/usr/lib:/lib" --volume-ro "$W/lib64:/lib64")

guest() { # CASE SCRIPT: the script in the engine, in the folder of the case
  "$ENGINE" run --cranelift --stack-size 33554432 wasmer/bash --include-webc "$REG" --offline --use "$OWN" "${MORE[@]}" "${SYS[@]}" --volume "$W/$1:/work" --cwd /work \
    --env PATH=/usr/local/bin:/usr/bin:/bin --env HOME=/tmp --env PWD=/work -- -c "$2" > "$W/$1.out" 2> "$W/$1.err" < /dev/null
}
ok() { good=$((good + 1)); echo "ok   $1"; }
no() { bad=$((bad + 1)); echo "BAD  $1: $2"; tail -n 6 "$W/$1.err" | cut -c1-300 | sed 's/^/     | /'; }
wanted() { [ "$ONLY" = "  " ] || [[ "$ONLY" == *" $1 "* ]]; }
into() { mkdir -p "$W/$1"; cp -R "$SRC/." "$W/$1/"; }
case_run() { # CASE COMPILE-SCRIPT NATIVE-COMMAND WANTED-OUTPUT: compile in the engine, run here
  wanted "$1" || return 0; into "$1"; guest "$1" "$2"; local c=$? got
  [ $c = 0 ] || { no "$1" "the engine ended with $c"; return; }
  got=$(cd "$W/$1" && timeout 60 bash -c "$3" 2>&1); c=$?
  if [ "$got" = "$4" ] && [ $c = 0 ]; then ok "$1"; else no "$1" "here it ends with $c and says [${got:0:300}], wanted [$4]"; fi
}
case_say() { # CASE SCRIPT WANTED-OUTPUT: what the script says in the engine
  wanted "$1" || return 0; into "$1"; guest "$1" "$2"; local c=$?
  if [ $c = 0 ] && [ "$(cat "$W/$1.out")" = "$3" ]; then ok "$1"; else no "$1" "it ended with $c and said [$(head -c 400 "$W/$1.out")], wanted [$3]"; fi
}
case_red() { # CASE COMMAND PART: the command itself has to end with 1 to 123, say PART, and leave no file x
  wanted "$1" || return 0; into "$1"; guest "$1" "$2; c=\$?; [ -e x ] && echo 'it left x behind' >&2; exit \$c"; local c=$?
  if [ $c -gt 0 ] && [ $c -lt 124 ] && grep -q -- "$3" "$W/$1.err" && ! grep -q 'it left x behind' "$W/$1.err"; then ok "$1 ($c)"; else no "$1" "it ended with $c, wanted 1 to 123, '$3' and no x"; fi
}

SRC=$W/src; mkdir "$SRC"
cat > "$SRC/hello.c" <<'C'
#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
static void *half(void *p) { *(double *)p /= 2; return 0; }
int main(int argc, char **argv) {
  double x = sqrt(16.0 * argc); pthread_t t; struct stat s;
  if (pthread_create(&t, 0, half, &x) || pthread_join(t, 0)) return 9;
  long big = 3000000000L; int gone = stat("/no/such/file", &s) == -1 && errno == ENOENT;
  printf("hello %s %.3f %ld %d %s\n", argc > 1 ? argv[1] : "-", x, big, (int)sizeof(void *), gone ? strerror(ENOENT) : "?");
  return 0;
}
C
cat > "$SRC/plain.c" <<'C'
#include <stdio.h>
int main(void) { puts("plain"); return 0; }
C
cat > "$SRC/f.c" <<'C'
int f(int x) { return x * 3; }
C
cat > "$SRC/m.c" <<'C'
#include <stdio.h>
#include "f.h"
int main(void) { printf("%d\n", f(14)); return 0; }
C
echo 'int f(int x);' > "$SRC/f.h"
cat > "$SRC/big.cpp" <<'C'
#include <algorithm>
#include <filesystem>
#include <format>
#include <iostream>
#include <map>
#include <ranges>
#include <regex>
#include <sstream>
#include <stdexcept>
#include <thread>
#include <vector>
struct Loud { ~Loud() { std::cout << "gone "; } };
static int deep(int n) { Loud l; if (n == 0) throw std::out_of_range("deep"); return deep(n - 1); }
int main() {
  try { deep(2); } catch (const std::exception &e) { std::cout << e.what() << '\n'; }
  std::map<std::string, int> m; std::istringstream in("b a b"); for (std::string w; in >> w;) ++m[w];
  for (auto &[k, v] : m) std::cout << std::format("{}={} ", k, v);
  int sum = 0; std::thread t([&] { for (int i : std::views::iota(1, 5) | std::views::filter([](int i) { return i % 2 == 0; })) sum += i; }); t.join();
  std::cout << sum << ' ' << std::regex_replace("x1y22", std::regex("[0-9]+"), "#") << ' ' << std::filesystem::path("/a/b.c").extension().string() << '\n';
  try { std::vector<int>().at(3); } catch (...) { std::cout << "caught\n"; }
}
C
cat > "$SRC/sum.S" <<'C'
	.globl sum
	.type sum,@function
sum:	leal (%rdi,%rsi), %eax
	ret
	.section .note.GNU-stack,"",@progbits
C
printf '%s\n' '#include <stdio.h>' 'int sum(int, int);' 'int main(void) { int r; __asm__("movl $5, %0" : "=r"(r)); printf("%d\n", sum(r, 6)); return 0; }' > "$SRC/asm.c"
printf 'int main( {\n' > "$SRC/syntax.c"
printf 'int f(); int main(){return f();}\n' > "$SRC/undefined.c"
printf '#include <nothere.h>\nint main(){return 0;}\n' > "$SRC/header.c"
printf 'int main(void) { int unused; return 0; }\n' > "$SRC/warn.c"
printf '#include <vector>\nint main() { std::vector<int> v; v.nope(); }\n' > "$SRC/member.cpp"
printf '#pragma clang __debug crash\nint main(void) { return 0; }\n' > "$SRC/crash.c"
printf 'void _start(void) { __builtin_trap(); }\nint add(int a, int b) { return a + b; }\n' > "$SRC/bare.c"
printf 'int mainCRTStartup(void) { return 7; }\n' > "$SRC/pe.c"
printf 'all: many\nOBJ := $(patsubst %%,o%%.o,$(shell seq 1 24))\no%%.o: ; echo "int v$*(void) { return $*; }" > o$*.c; $(CC) $(CFLAGS) -c o$*.c -o $@\nmany: $(OBJ) many.c ; $(CC) -o $@ $^\n' > "$SRC/many.mk"
printf '#include <stdio.h>\nint v1(void); int v24(void);\nint main(void) { printf("%%d\\n", v1() + v24()); return 0; }\n' > "$SRC/many.c"
printf 'cmake_minimum_required(VERSION 3.20)\nproject(p C CXX)\nfind_package(Threads REQUIRED)\nset(CMAKE_BUILD_RPATH_USE_ORIGIN ON)\nadd_library(f SHARED f.c)\nadd_executable(m m.c)\ntarget_link_libraries(m f)\nadd_executable(big big.cpp)\nset_target_properties(big PROPERTIES CXX_STANDARD 20)\ntarget_link_libraries(big Threads::Threads)\n' > "$SRC/CMakeLists.txt"

HELLO="hello a 2.828 3000000000 8 No such file or directory"
BIG="gone gone gone deep
a=1 b=2 6 x#y# .c
caught"
# programs for this machine
case_run cc-dynamic 'cc hello.c -o x -lm' './x a; readelf -l x | grep -o "ld-linux[^]]*"; readelf -d x | grep -c NEEDED' "$HELLO
ld-linux-x86-64.so.2
2"
case_run cc-plain 'cc plain.c && ls -l a.out | cut -c1-10' './a.out' plain
case_run gcc-O2-pthread 'gcc -O2 -Wall -Wextra -pthread hello.c -lm -o x' './x a' "$HELLO"
case_run cc-static 'cc -static hello.c -lm -o x' './x a; readelf -l x | grep -c INTERP || true' "$HELLO
0"
case_run cc-static-pie 'cc -static-pie hello.c -lm -o x' './x a' "$HELLO"
case_run cxx-dynamic 'g++ -std=c++20 big.cpp -o x' './x' "$BIG"
case_run cxx-O2-static 'c++ -std=c++20 -O2 -static big.cpp -o x' './x' "$BIG"
case_run cxx-gc 'clang++ -std=c++20 -Os -ffunction-sections -fdata-sections -Wl,--gc-sections -Wl,-O2 -s big.cpp -o x' './x' "$BIG"
case_run shared 'cc -fPIC -shared -Wl,-soname,libf.so.1 f.c -o libf.so.1 && ln -s libf.so.1 libf.so; [ -e libf.so ] || cp libf.so.1 libf.so; cc m.c -L. -lf "-Wl,-rpath,\$ORIGIN" -o x' './x; readelf -d x | grep -o "libf.so.1"' "42
libf.so.1"
case_run archive 'cc -c f.c m.c && ar rcs libf.a f.o && ranlib libf.a && ar t libf.a && cc m.o -L. -lf -o x' './x; ar t libf.a; nm libf.a | grep -c " T f"' "42
f.o
1"
case_run lto 'cc -O2 -flto f.c m.c -o x && clang++ -O2 -flto=thin -std=c++20 big.cpp -o y' './x; ./y' "42
$BIG"
case_run asm 'cc asm.c sum.S -o x' './x' 11
case_run steps 'cc -E m.c -o m.i && cc -S m.i -o m.s && cc -c m.s -o m.o && cc -MMD -MF f.d -c f.c -o f.o && cat f.d && cc m.o f.o -o x' './x; cat f.d' "42
f.o: f.c"
case_run stdin 'printf "int puts(const char *); int main(void) { return puts(\"in\") < 0; }" | cc -x c - -o x' './x' in
case_run response 'echo "f.c m.c -o x -O1" > args; cc @args' './x' 42
case_run debug 'cc -g -O0 m.c f.c -o x && objcopy --only-keep-debug x x.debug && strip -o y x && strip -g -o z x && ls -l x y | cut -c1-10' \
  './x; ./y; ./z; readelf -S x | grep -c "debug_info"; readelf -S y | grep -cE "debug_info|symtab" || true; gdb --version > /dev/null 2>&1; addr2line -e x -f "0x$(nm x | sed -n "s/ T f$//p")" | sed "s,.*/,,"' "42
42
42
1
0
f
f.c:1"
case_run ld-alone 'cc -c m.c f.c && ld -r m.o f.o -o both.o && ld -o x -pie -dynamic-linker /lib64/ld-linux-x86-64.so.2 /usr/lib/x86_64-linux-gnu/Scrt1.o /usr/lib/x86_64-linux-gnu/crti.o both.o -L/usr/lib/x86_64-linux-gnu -lc /usr/lib/x86_64-linux-gnu/crtn.o' './x' 42
case_run big-data 'printf "char a[300000000]; int main(void) { a[299999999] = 1; return a[299999999] - 1; }" > z.c && cc z.c -o x' './x' ""
# the binary tools
case_say tools 'cc -g -c m.c && g++ -std=c++20 -c big.cpp && nm m.o | grep main; size m.o > /dev/null && strings -n 5 big.o | grep -c x1y22 ; objdump -d m.o | grep -c "call"; readelf -h m.o | grep Machine; echo _ZNSt6thread4joinEv | c++filt; objcopy -O binary -j .text m.o t.bin && [ -s t.bin ] && echo bin' \
  "0000000000000000 T main
1
2
  Machine:                           Advanced Micro Devices X86-64
std::thread::join()
bin"
case_say names 'for n in cc gcc c++ g++ clang clang++ cpp x86_64-linux-gnu-gcc x86_64-linux-gnu-g++; do $n -v 2>&1 | grep -o "Target: .*"; done | sort | uniq -c | sed "s/^ *//"; for n in ld ld.lld x86_64-linux-gnu-ld aarch64-linux-gnu-ld x86_64-w64-mingw32-ld; do $n --version | cut -c1-10; done | sort | uniq -c | sed "s/^ *//"; aarch64-linux-gnu-gcc -v 2>&1 | grep Target; x86_64-w64-mingw32-g++ -v 2>&1 | grep Target; cc -dumpmachine; cc -print-resource-dir' \
  "7 Target: x86_64-pc-linux-gnu
2 Target: x86_64-unknown-linux-gnu
5 LLD 23.1.8
Target: aarch64-unknown-linux-gnu
Target: x86_64-w64-windows-gnu
x86_64-pc-linux-gnu
/clang/lib/clang/23"
# programs for other systems
case_say arm 'aarch64-linux-gnu-gcc -nostdlib -static bare.c -o x && aarch64-linux-gnu-readelf -h x | grep -E "Type|Machine"; aarch64-linux-gnu-objdump -d x | grep -c ret' "  Type:                              EXEC (Executable file)
  Machine:                           AArch64
2"
# the processors of the other releases of Ubuntu: a program without a C library is linked, its processor is read back, and it has its function
case_say riscv-power-z 'for t in riscv64 powerpc64le s390x; do $t-linux-gnu-gcc -O1 -nostdlib -static bare.c -o x-$t && $t-linux-gnu-readelf -h x-$t | grep -E "Type|Machine" | sed "s/  */ /g"; $t-linux-gnu-nm x-$t | grep -c " T add"; $t-linux-gnu-objdump -d x-$t | grep -cE "\s(ret|blr|br\s+%r14)$"; done' \
  " Type: EXEC (Executable file)
 Machine: RISC-V
1
1
 Type: EXEC (Executable file)
 Machine: PowerPC64
1
1
 Type: EXEC (Executable file)
 Machine: IBM S/390
1
1"
case_say windows 'x86_64-w64-mingw32-gcc -nostdlib -Wl,-e,mainCRTStartup pe.c -o x.exe && head -c 2 x.exe && echo && x86_64-w64-mingw32-objdump -f x.exe | grep -o "file format.*"' "MZ
file format coff-x86-64"
# the sysroot follows from the target: a compile for WebAssembly sees nothing of Ubuntu
case_say wasm 'clang --target=wasm32-wasi -nostdlib -Wl,--no-entry -Wl,--export=add bare.c -o x.wasm && head -c 4 x.wasm | od -An -c; clang --target=wasm32-wasi -v -x c -E - < /dev/null 2>&1 | grep -cE "^ /(usr|lib)"; clang++ --target=wasm32-wasi -### big.cpp 2>&1 | grep -oE "\"(-L)?/(usr|lib|lib64)/[^\"]*" | grep -vcE "wasm32|/usr/bin/"; clang --target=wasm32-wasi -c hello.c 2>&1 | grep -o "fatal error.*"' '  \0   a   s   m
0
0
fatal error: '"'errno.h'"' file not found'
# a failure stays a failure
case_red red-syntax 'cc syntax.c -o x' 'expected'
case_red red-undefined 'cc undefined.c -o x' 'undefined symbol: f'
case_red red-header 'cc header.c -o x' "'nothere.h' file not found"
case_red red-werror 'cc -Wall -Werror warn.c -o x' 'unused variable'
case_red red-library 'cc plain.c -lnothere -o x' 'unable to find library -lnothere'
case_red red-file 'cc nothere.c -o x' 'no such file or directory'
case_red red-object 'cc nothere.o -o x' 'no such file or directory'
case_red red-option 'cc --no-such-option plain.c -o x' 'unknown argument'
case_red red-linker 'cc -fuse-ld=nothere plain.c -o x' 'invalid linker name'
case_red red-folder 'cc plain.c -o nofolder/x' 'nofolder/x'
case_red red-crash 'cc crash.c -o x' 'command failed'
case_red red-crash-in-one 'cc -c crash.c -o x' ''
case_red red-cxx 'g++ member.cpp -o x' "no member named 'nope'"
case_red red-assembler 'echo "nonsense %eax" > a.s; cc -c a.s -o x' 'invalid instruction'
case_red red-ld 'ld nothere.o -o x' 'cannot open nothere.o'
case_red red-ar 'ar rcs x nothere.o' 'nothere.o'
case_red red-nm 'nm hello.c' 'not recognized'
case_red red-strip 'strip nothere' 'nothere'
case_red red-objcopy 'objcopy hello.c x' 'not recognized'
case_red red-readelf 'readelf -h hello.c' 'not recognized'
case_red red-objdump 'objdump -d nothere' 'nothere'
case_red red-two 'cc -c plain.c syntax.c' 'expected'
case_red red-pipe 'set -o pipefail; cc -E header.c | cat > y' "'nothere.h' file not found"
# whole projects
if [ -e "$BASE/make.webc" ]; then
  case_run make 'make -j4 -f many.mk CC=cc CFLAGS=-O2 && make -f many.mk CC=cc' './many' 25
  case_red red-make 'echo "int broken(" > o7.c; make -j4 -f many.mk o7.o CC="cc -include syntax.c"' 'syntax.c:1'
fi
if [ -e "$BASE/cmake.webc" ] && [ -e "$BASE/ninja.webc" ]; then
  case_run cmake 'cmake -G Ninja -S . -B b -DCMAKE_BUILD_TYPE=Release -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=x86_64 && cmake --build b' './b/m; ./b/big' "42
$BIG"
fi
if [ -e "$TREE/../zlib.tar.gz" ] && [ -e "$BASE/make.webc" ] && wanted zlib; then
  mkdir -p "$W/zlib"; tar -xzf "$TREE/../zlib.tar.gz" -C "$W/zlib" --strip-components 1
  guest zlib 'CC=cc ./configure && make -j4 all && ls -l libz.a example minigzip'; c=$?
  # the whole output is read before it is compared: `minigzip -d | grep -q` ends minigzip with SIGPIPE as soon as grep has its line, and pipefail makes that a failure
  if [ $c = 0 ] && (cd "$W/zlib" && ./example > ../zlib.run 2>&1 && back=$(echo azlin | ./minigzip | ./minigzip -d) && [ "$back" = azlin ] && LD_LIBRARY_PATH=. ./examplesh >> ../zlib.run 2>&1); then ok zlib; else no zlib "the engine ended with $c: $(tail -n 3 "$W/zlib.out" "$W/zlib.run" 2>&1 | tr '\n' ' ' | cut -c1-300)"; fi
fi
echo "clang/prove.sh: $good as wanted, $bad not"
[ "$bad" = 0 ] && [ "$good" -gt 0 ]
