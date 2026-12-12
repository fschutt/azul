#!/usr/bin/env bash
# wasix-rustc-build.sh: an experimental rustc that runs as a WASIX program (host wasm32-wasmer-wasi-dl), built on a runner.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=48919418008 STAGE=prep bash libs/azci-tools/experiments/wasix-rustc-build.sh'
# Nothing built here goes into the store, a release or any public place. The files stay on the runner.
# The plan: the WASIX toolchain is stage0 (build.local-rebuild), LLVM and the compiler
# crates are built for the wasm host with wasixcc, and our own small patches (libs/azci-tools/patches-wasix-rustc) go on top.
#   STAGE=prep    clone, submodules, config.toml, a dry run of bootstrap, the tools and sysroots that wasixcc has
#   STAGE=llvm    build LLVM for the host (cross, wasixcc)
#   STAGE=rustc   build the compiler crates (needs the LLVM of the stage before: restored from the cache or built again)
#   STAGE=all     all of the above in one job
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
S="${RUNNER_TEMP:-$HOME}/azci-wxrustc"
STAGE="${STAGE:-prep}"
TARGETS="${LLVM_TARGETS:-WebAssembly}"
TAG='v2026-09-18.1+rust-1.97'
mkdir -p "$S"
. "$HERE/wasix-rust.sh"
wx_setup "$S" || { echo "setup failed"; exit 1; }
HOSTT=wasm32-wasmer-wasi-dl
BDIR="$PWD/target/wxrustc-build" # under target/, so that the build cache of the workflow keeps it for the next job of the same chain
mkdir -p "$BDIR"
BUILDT=x86_64-unknown-linux-gnu
TCR="$(rustup which --toolchain wasix rustc 2>/dev/null)"; SR="$(dirname "$(dirname "$TCR")")"
# bootstrap wants a cargo of the version of the source (1.96.x or 1.97.1); the WASIX toolchain has none
rustup toolchain install 1.97.1 --profile minimal --no-self-update >/dev/null 2>&1
TCARGO="$(rustup which --toolchain 1.97.1 cargo 2>/dev/null)"; [ -x "$TCARGO" ] || TCARGO="$SR/bin/cargo"; [ -x "$TCARGO" ] || TCARGO="$(command -v cargo)"
echo "stage0 rustc: $TCR ($("$TCR" --version))"
echo "stage0 cargo: $TCARGO ($("$TCARGO" --version))"
echo "stage0 targets: $(ls "$SR/lib/rustlib" | tr '\n' ' ')"
df -h "$S" | tail -n 1
echo "free memory: $(free -g | awk '/Mem/{print $2" GB"}'), cpus $(nproc)"

echo "=================== wasixcc: tools and sysroots"
echo "tools: $(ls "$S/wasixcc/bin" | tr '\n' ' ')"
ls -d "$HOME"/.wasixcc/sysroot/* 2>/dev/null | head -n 20
echo "llvm of wasixcc: $(ls "$HOME/.wasixcc/llvm/bin" 2>/dev/null | tr '\n' ' ' | cut -c1-600)"
"$S/wasixcc/bin/wasixcc" --version 2>&1 | head -n 2
echo "--- wasixld (the linker driver of wasixcc), for the final link of rustc"
"$S/wasixcc/bin/wasixld" --version 2>&1 | head -n 3
"$S/wasixcc/bin/wasixld" -flavor wasm --version 2>&1 | head -n 3
"$S/wasixcc/bin/wasixld" --help 2>&1 | head -n 25 | cut -c1-160
EHPIC="$(ls -d "$HOME"/.wasixcc/sysroot/*ehpic* 2>/dev/null | head -n 1)"
echo "ehpic sysroot: ${EHPIC:-NONE}"
sudo apt-get install -y -qq cmake ninja-build >/dev/null 2>&1
echo "cmake: $(cmake --version | head -n 1), ninja: $(ninja --version)"

echo "=================== the source (the WASIX fork at the tag of the toolchain, only what the compiler needs)"
SRC="$S/rust"
if [ ! -d "$SRC/compiler" ]; then
  t0=$SECONDS
  git clone -q --depth 1 --branch "$TAG" https://github.com/wasix-org/rust "$SRC" 2>&1 | tail -n 2
  (cd "$SRC" && git submodule update --init --depth 1 -- src/llvm-project library/backtrace library/stdarch 2>&1 | tail -n 4)
  echo "clone and submodules: $((SECONDS - t0)) s, $(du -sm "$SRC" | cut -f1) MB"
fi
echo "rust version in the tree: $(cat "$SRC/src/version")"
echo "llvm-project: $(cat "$SRC/src/llvm-project/llvm/CMakeLists.txt" 2>/dev/null | grep -m3 -E 'LLVM_VERSION_(MAJOR|MINOR|PATCH) ' | tr '\n' ' ')"

echo "=================== what in the compiler needs a change for a wasm host (grep)"
(cd "$SRC" && echo "libloading users:" && grep -rn "libloading" compiler --include=Cargo.toml --include=*.rs | cut -c1-170 | head -n 14
  echo "crate types:" && grep -n "crate-type" compiler/rustc_driver/Cargo.toml src/rustc/Cargo.toml compiler/rustc_codegen_llvm/Cargo.toml 2>/dev/null
  echo "cfg(unix) or target_os in rustc_driver_impl, rustc_interface, rustc_data_structures:" && grep -rn 'cfg(unix)\|target_os = "wasi"\|target_family = "wasm"' compiler/rustc_driver_impl/src compiler/rustc_interface/src compiler/rustc_data_structures/src | cut -c1-170 | head -n 24)

echo "=================== our patches (own, written against upstream rust)"
grep -n "define RTLD_\|dlopen\|dlsym" "${EHPIC:-/nonexistent}/include/dlfcn.h" 2>/dev/null | head -n 12
python3 -I "$HERE/../patches-wasix-rustc/apply.py" "$SRC" || { echo "patches failed"; exit 1; }
python3 -I "$HERE/../patches-wasix-rustc/crates.py" "$SRC" || { echo "crate patches failed"; exit 1; }
(cd "$SRC" && git status --short | head -n 12)
echo "--- the cfg of the host target (what the gates of the compiler crates see)"
"$TCR" --print cfg --target "$HOSTT" 2>&1 | grep -E 'target_(os|env|family|vendor|arch|pointer_width|has_atomic)|unix|wasm|panic' | tr '\n' ' '; echo
echo "--- compiler/rustc_fs_util/src/lib.rs lines 80 to 105"
sed -n 80,105p "$SRC/compiler/rustc_fs_util/src/lib.rs"

# rustc calls its linker in the style of rust-lld ("-flavor wasm" first); wasixld is wasm-ld with the sysroot, and does not know that flag
cat > "$S/wxld" <<'EOF'
#!/bin/sh
if [ "$1" = "-flavor" ]; then shift; shift; fi
printf '%s\n' "$@" > "LINKARGS.$$"
exec "WXLD_REAL" "$@" "-LWXLIBDIR" WXEXTRA --error-limit=0
EOF
WXLD_REAL="${WXLD_REAL:-$HOME/.wasixcc/llvm/bin/wasm-ld}" # plain wasm-ld: wasixld adds libc.a once more, and the whole-archive libc of rustc then defines everything twice
WXLIBDIR="$(dirname "$(find "$HOME/.wasixcc/sysroot/sysroot-exnref-ehpic" -name libc.a 2>/dev/null | head -n 1)")"
echo "linker: $WXLD_REAL, library folder: $WXLIBDIR"
ls -l "$WXLIBDIR" 2>/dev/null | awk '{print $5, $9}' | head -n 30
# the C++ runtime (operator delete of a size, exceptions) is in libc++abi and libunwind; wasixcc adds them for a C++ link, plain wasm-ld does not
WXEXTRA=""
[ -f "$WXLIBDIR/libc++abi.a" ] && WXEXTRA="$WXEXTRA -lc++abi"
[ -f "$WXLIBDIR/libunwind.a" ] && WXEXTRA="$WXEXTRA -lunwind"
# the sysroot has no dladdr, fork, setjmp or longjmp, and libLLVMSupport references them (round 22: the link of llvm-tblgen stopped on all four);
# a small archive of ours answers them as a system without that function would (made below, after the sysroot is chosen)
WXSTUBS="$S/libwxstubs.a"
WXEXTRA="$WXEXTRA $WXSTUBS"
echo "extra libraries at the end of the link:$WXEXTRA"
python3 -I - "$S/wxld" "$WXLD_REAL" "$WXLIBDIR" "$WXEXTRA" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read().replace("WXLD_REAL", sys.argv[2]).replace("LINKARGS", sys.argv[1] + "-args").replace("WXLIBDIR", sys.argv[3]).replace("WXEXTRA", sys.argv[4])
open(p, "w").write(s)
PY
chmod +x "$S/wxld"
# The cc crate adds -fno-exceptions for every wasm32 file, and wasixcc refuses -fPIC together with it ("PIC without wasm exceptions is not a valid build configuration"),
# because it picks the sysroot from the pair (exceptions, PIC). The sysroot can also be named, and then it asks nothing: every C and C++ file of the compiler is
# compiled position independent (the main module of rustc is linked with -pie) without exceptions, with the headers and libraries of the position independent sysroot.
export WASIXCC_SYSROOT="$HOME/.wasixcc/sysroot/sysroot-exnref-ehpic"
echo "WASIXCC_SYSROOT=$WASIXCC_SYSROOT"
# libc++abi of that sysroot is built with exceptions and needs the unwinder, and wasixcc adds it only to a link with exceptions: the link tests of CMake say so
# (wasixcc splits this variable at colons, not at spaces: round 24 passed "-lunwind /path" as one library name)
export WASIXCC_LINKER_FLAGS="-lunwind:$WXSTUBS"
# without exceptions wasixcc runs wasm-opt --asyncify over every linked program, and that cannot flatten the exception code of libc++abi (UNREACHABLE in Flatten.cpp)
export WASIXCC_RUN_WASM_OPT=no
echo "--- the stubs archive: dladdr (nothing found), fork (ENOSYS), setjmp (returns 0), longjmp (traps)"
cat > "$S/wxstubs.c" <<'EOF'
int *__errno_location(void);
int dladdr(const void *address, void *info) { (void)address; (void)info; return 0; }
int fork(void) { *__errno_location() = 52; return -1; }
int setjmp(void *env) { (void)env; return 0; }
void longjmp(void *env, int value) { (void)env; (void)value; __builtin_trap(); }
EOF
(cd "$S" && "$S/wasixcc/bin/wasixcc" -fPIC -fno-builtin -O1 -c wxstubs.c -o wxstubs.o 2>&1 | tail -n 8 | cut -c1-240
  mv -f libwxstubs.a libwxstubs.a.old 2>/dev/null
  "$S/wasixcc/bin/wasixar" rcs libwxstubs.a wxstubs.o 2>&1 | tail -n 4 | cut -c1-240)
[ -f "$WXSTUBS" ] || { echo "THE STUBS ARCHIVE WAS NOT MADE"; exit 1; }
echo "stubs: $(ls -l "$WXSTUBS" | awk '{print $5}') bytes; symbols: $("$HOME/.wasixcc/llvm/bin/llvm-nm" "$WXSTUBS" 2>/dev/null | awk '{print $NF}' | tr '\n' ' ')"
echo "=================== config.toml"
# LLVM picks the header of the byte order, the file locking and the mount flags by the name of the system (Linux, BSD and a few more); a WASIX target is none of them.
# The values are those of Linux; the WASIX libc lacks the names (fcntl locks, SS_ONSTACK) or calls the member f_flag.
WX_DEFS="${WX_DEFS:--fPIC -DBYTE_ORDER=1234 -DLITTLE_ENDIAN=1234 -DBIG_ENDIAN=4321 -DF_RDLCK=0 -DF_WRLCK=1 -DF_UNLCK=2 -DF_SETLK=6 -DF_SETLKW=7 -DSS_ONSTACK=1 -DMNT_LOCAL=0 -Df_flags=f_flag}"
cat > "$SRC/config.toml" <<EOF
change-id = "ignore"

[build]
build = "$BUILDT"
host = ["$HOSTT"]
target = ["$HOSTT"]
rustc = "$TCR"
cargo = "$TCARGO"
docs = false
extended = false
tools = []
compiler-docs = false
submodules = false
verbose = 1
build-dir = "$BDIR"

[rust]
channel = "stable"
omit-git-hash = true
deny-warnings = false
local-rebuild = true
lld = false
llvm-tools = false
codegen-backends = ["llvm"]
rpath = false
incremental = false
optimize = true
debug = false
debug-assertions = false
debug-assertions-std = false
debug-logging = false
overflow-checks = false
overflow-checks-std = false
codegen-units-std = 1
debuginfo-level = 0

[llvm]
download-ci-llvm = false
targets = "$TARGETS"
experimental-targets = ""
optimize = true
assertions = false
link-shared = false
ninja = true
static-libstdcpp = false

[target.$HOSTT]
cc = "$S/wasixcc/bin/wasixcc"
cxx = "$S/wasixcc/bin/wasix++"
ar = "$S/wasixcc/bin/wasixar"
ranlib = "$S/wasixcc/bin/wasixranlib"
linker = "${WX_LINKER:-$S/wxld}"
wasi-root = "${EHPIC:-/nonexistent}"
cflags = "$WX_DEFS"
cxxflags = "$WX_DEFS"
EOF
cat "$SRC/config.toml"

echo "=================== bootstrap: dry run of the compiler build for the wasm host"
export CARGO_NET_GIT_FETCH_WITH_CLI=true
export RUSTC_BOOTSTRAP=1
export LLVM_USE_LIBCXX=1 # rustc_llvm links -lc++ (the C++ library of the WASIX sysroot), not -lstdc++
# the cc crate leaves -fPIC out for wasm32; the main module is position independent, so every C and C++ file of the compiler must be too
export CFLAGS_wasm32_wasmer_wasi_dl="-fPIC${CFLAGS_wasm32_wasmer_wasi_dl:+ $CFLAGS_wasm32_wasmer_wasi_dl}"
export CXXFLAGS_wasm32_wasmer_wasi_dl="-fPIC${CXXFLAGS_wasm32_wasmer_wasi_dl:+ $CXXFLAGS_wasm32_wasmer_wasi_dl}"
# the keys of config.toml moved between sections in some releases: bootstrap says where a key belongs, and this applies it
fixconfig() { python3 -I - "$SRC/config.toml" "$1" <<'PY'
import re, sys
p, log = sys.argv[1], open(sys.argv[2], errors="replace").read()
m = re.search(r"unknown field `([^`]+)`.*?for key `([^`]+)`", log, re.S)
if not m:
    m2 = re.search(r"unknown field `([^`]+)`", log)
    if not m2:
        sys.exit(1)
    key, sec = m2.group(1), None
else:
    key, sec = m.group(1), m.group(2)
h = re.search(r"try moving `%s` to (?:the )?`([^`]+)`" % re.escape(key), log)
dest = h.group(1) if h else None
dest = dest.replace(" section", "") if dest else None
lines = open(p).read().split("\n")
out, cur, moved = [], None, None
for l in lines:
    t = re.match(r"\[(.+)\]\s*$", l)
    if t:
        cur = t.group(1)
    if re.match(r"%s\s*=" % re.escape(key), l) and (sec is None or cur == sec):
        moved = l
        continue
    out.append(l)
if moved is None:
    sys.exit(1)
if dest:
    i = out.index("[%s]" % dest) + 1 if "[%s]" % dest in out else None
    if i is None:
        out += ["", "[%s]" % dest]; i = len(out)
    out.insert(i, moved)
    print("moved `%s` from [%s] to [%s]" % (key, sec, dest))
else:
    print("dropped `%s` from [%s] (no hint)" % (key, sec))
open(p, "w").write("\n".join(out))
PY
}
for attempt in 1 2 3 4 5 6 7 8; do
  (cd "$SRC" && timeout 900 python3 x.py build --stage 1 compiler/rustc --dry-run > "$S/dryrun.log" 2>&1)
  rc=$?
  if [ $rc -eq 0 ]; then break; fi
  grep -v '^   Compiling' "$S/dryrun.log" | tail -n 12 | cut -c1-1200
  fixconfig "$S/dryrun.log" || break
done
echo "dry run exit $rc after $attempt attempts"
echo "--- config.toml now"; cat "$SRC/config.toml"
echo "--- the plan (the steps of the dry run)"
grep -v '^   Compiling\|^::' "$S/dryrun.log" | tail -n 70 | cut -c1-300
[ "$STAGE" = prep ] && { echo "=================== done (prep)"; exit 0; }

echo "=================== build (STAGE=$STAGE, round ${ROUND:-1}, at most ${BUILD_MINUTES:-100} minutes)"
# The build directory is under target/, which the workflow caches between runs of a chain. Ninja and cargo compare file times:
# the sources are given an old date after the patches, so that what the cache brought back stays newer than they are.
echo "build directory at the start: $(du -sm "$BDIR" 2>/dev/null | cut -f1) MB, $(ls "$BDIR" 2>/dev/null | tr '\n' ' ')"
find "$SRC" -name .git -prune -o -type f -exec touch -h -d '2020-01-01 00:00:00' {} + 2>/dev/null
# PATCH_FRESH=1 in the command of the first round after a change of the patches: the changed files are new again, so cargo builds their crates again
if [ "${PATCH_FRESH:-0}" = 1 ] && [ -f "$SRC/.azci-patched" ]; then
  (cd "$SRC" && xargs -a .azci-patched touch -h 2>/dev/null); echo "patched files given a new time: $(wc -l < "$SRC/.azci-patched")"
fi
# LLVM_REDO=1: the LLVM of the wasm host was built without -fPIC, and the main module of rustc is position independent (-pie): build it again.
# The old folder is moved to a place outside the cache; the two crates of rustc that link LLVM get a new time, so that cargo links the new libraries.
if [ "${LLVM_REDO:-0}" = 1 ] && [ -d "$BDIR/$HOSTT/llvm" ]; then
  mv "$BDIR/$HOSTT/llvm" "$S/trash-llvm-${ROUND:-1}" && echo "cross LLVM moved to $S/trash-llvm-${ROUND:-1}; it is built again with -fPIC"
  touch -h "$SRC/compiler/rustc_llvm/build.rs" 2>/dev/null
fi
nproc_n="$(nproc)"
BLOG="$S/build.log"; : > "$BLOG"
(cd "$SRC" && timeout "${BUILD_MINUTES:-100}m" python3 x.py build --stage 1 compiler/rustc -j"$nproc_n" > "$BLOG" 2>&1; echo "exit $?" > "$S/build.exit") &
BPID=$!
t0=$SECONDS
while kill -0 "$BPID" 2>/dev/null; do
  sleep 240
  echo "[$(( (SECONDS - t0) / 60 )) min] $(tail -n 1 "$BLOG" | cut -c1-170) | build dir $(du -sm "$BDIR" 2>/dev/null | cut -f1) MB"
done
BEXIT="$(cat "$S/build.exit" 2>/dev/null)"
echo "bootstrap: ${BEXIT:-no exit file} after $(( (SECONDS - t0) / 60 )) min"
echo "--- errors"
grep -n -E '^error|CMake Error|FAILED:|error:|fatal error|undefined symbol|ld: error|wasm-ld: error|panicked' "$BLOG" | head -n 40 | cut -c1-300
echo "--- the first CMake error with its text"
grep -n -m1 -B3 -A14 'CMake Error' "$BLOG" | cut -c1-300
echo "--- the first FAILED step of ninja with its text"
grep -n -m1 -A14 'FAILED:' "$BLOG" | cut -c1-400
if [ -n "$BEXIT" ] && [ "$BEXIT" != "exit 0" ] && [ "$BEXIT" != "exit 124" ] && grep -q 'FAILED:' "$BLOG"; then
  # one failed file hides the next ones: the other LLVM libraries are compiled for ten minutes with ninja -k 0 and the errors are counted
  LB="$(find "$BDIR" -name build.ninja -path '*wasm32*' 2>/dev/null | head -n 1)"
  if [ -n "$LB" ]; then
    echo "--- survey of the compile errors in $(dirname "$LB" | sed "s|$BDIR/||") (ninja -k 0, at most 10 minutes)"
    (cd "$(dirname "$LB")" && timeout 600 ninja -k 0 -j"$nproc_n" LLVMSupport LLVMDemangle LLVMTargetParser LLVMBinaryFormat LLVMCore LLVMMC LLVMObject > "$S/survey.log" 2>&1)
    echo "survey: $(grep -c 'FAILED:' "$S/survey.log") failed steps, $(grep -c 'warning:' "$S/survey.log") warnings"
    grep -E 'fatal error:|error:' "$S/survey.log" | sed -E 's/^.*(fatal error|error): //' | sort | uniq -c | sort -rn | head -n 40 | cut -c1-260
    echo "--- the files with a first error (up to 25)"
    grep -E -B1 'fatal error:|error:' "$S/survey.log" | grep -E '^/.*(fatal error|error):' | sed -E 's|^.*/llvm-project/||' | cut -c1-240 | sort -u | head -n 25
    echo "--- survey of every other step and link of the LLVM build (ninja -k 0 on everything, at most 15 minutes)"
    (cd "$(dirname "$LB")" && timeout 900 ninja -k 0 -j"$nproc_n" > "$S/survey-all.log" 2>&1)
    echo "all: $(grep -c 'FAILED:' "$S/survey-all.log") failed steps"
    grep -E '^FAILED:' "$S/survey-all.log" | cut -c1-160 | head -n 20
    grep -E 'undefined symbol|error:' "$S/survey-all.log" | sed -E 's/^.*(undefined symbol|error): /\1: /' | sort | uniq -c | sort -rn | head -n 30 | cut -c1-220
  fi
fi
echo "--- the arguments of the last link of rustc (the wrapper wrote them), what stands out"
LA="$(ls -t "$S"/wxld-args.* 2>/dev/null | head -n 1)"
if [ -n "$LA" ]; then
  echo "file: $LA, $(wc -l < "$LA") arguments"
  echo "--- the first 26 arguments"; head -n 26 "$LA" | tr '\n' ' ' | cut -c1-1500; echo
  echo "--- the last 60 arguments"; tail -n 60 "$LA" | tr '\n' ' ' | cut -c1-3500; echo
  echo "--- the native libraries and search paths"; grep -n -A1 -E '^-(l|L)$' "$LA" | grep -v -E '^--$|-(l|L)$' | cut -c1-200 | head -n 40
fi
echo "--- the errors of wasm-ld, all of them counted (the wrapper sets --error-limit=0)"
grep -a 'wasm-ld: error' "$BLOG" | sed -E 's/^.*(relocation R_WASM_[A-Z_]+ cannot be used).*/\1/; s/^.*error: (undefined symbol|duplicate symbol).*/\1/' | cut -c1-120 | sort | uniq -c | sort -rn | head -n 10
echo "the objects with the most errors:"
grep -a 'wasm-ld: error' "$BLOG" | grep -a -o -E '[A-Za-z0-9_+.-]+\.(rlib|a)\([^)]*\)' | sort | uniq -c | sort -rn | head -n 25
echo "undefined symbols (the first 40 different ones):"
grep -a 'wasm-ld: error' "$BLOG" | grep -a -o -E 'undefined symbol: .*' | sort | uniq -c | sort -rn | head -n 40 | cut -c1-200
echo "duplicate symbols (the first 20 different ones):"
grep -a -o -E 'duplicate symbol: .*' "$BLOG" | sort | uniq -c | sort -rn | head -n 20 | cut -c1-200
echo "--- the end of the log"
tail -n 40 "$BLOG" | cut -c1-300
echo "build directory at the end: $(du -sm "$BDIR" 2>/dev/null | cut -f1) MB"
case "$BEXIT" in
  "exit 0") echo "RESULT | WASIX rustc | build | COMPLETE | round ${ROUND:-1}";;
  "exit 124") echo "RESULT | WASIX rustc | build | TIMEOUT after ${BUILD_MINUTES:-100} min, run the next round (same command, ROUND+1) | round ${ROUND:-1}";;
  *) echo "RESULT | WASIX rustc | build | FAILED ${BEXIT:-} | round ${ROUND:-1}";;
esac
if [ "$BEXIT" = "exit 0" ]; then
  RW="$(find "$BDIR" -path '*stage1/bin/rustc*' -type f | head -n 1)"
  echo "rustc of the build: ${RW:-NONE} $(ls -l "${RW:-/nonexistent}" 2>/dev/null | awk '{print $5}') bytes"
  ls -la "$(dirname "${RW:-/nonexistent}")" "$(dirname "$(dirname "${RW:-/nonexistent}")")/lib" 2>/dev/null | head -n 30
  if [ -n "$RW" ]; then
    mkdir -p "$S/rt"; cp "$RW" "$S/rt/rustc.wasm"
    echo "--- no assertions and no ub checks in the new rustc.wasm (the old one had 8501 'unsafe precondition(s) violated' and 532 precondition_check functions)"
    python3 -I "$HERE/assert-check.py" "$S/rt/rustc.wasm" "$S/rt/rustc.wasm" /dev/null /dev/null 2>&1 | cut -c1-200
    grep -c -a -e '-Zub-checks' "$SRC/config.toml" || true
    echo "--- the new rustc on Wasmer: --version --verbose"
    timeout 300 "$W" run "$S/rt/rustc.wasm" -- --version --verbose 2>&1 | head -n 12 | cut -c1-200
    S="$S" RW="$S/rt/rustc.wasm" SR="$SR" W="$W" WASMER_RUN="${WASMER_RUN:-}" bash "$HERE/wasix-rustc-tests.sh"
  fi
fi
echo "=================== done"
