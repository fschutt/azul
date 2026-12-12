#!/usr/bin/env bash
# icedcoffee-smoke.sh: the Wasmer registry namespace `icedcoffee` holds many GNU and other tools
# built for WASIX (make, patch, gawk, binutils, a clang 23, unzip, zip, tree, timeout, coreutils
# with chmod/du/stat/id, pkgconf, m4, flex, go). Does each run, and does it do its job?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/icedcoffee-smoke.sh'
#   PART=follow runs only the follow-up checks: commands of other packages on the PATH, the C++ link, the object tools.
#   PART=follow2 looks at the C++ link of the cc package more closely.
# Only the packages are fetched, from the registry, and run inside the engine. One RESULT line each.
set -uo pipefail
S="${RUNNER_TEMP:-$HOME}/azci-iced"
mkdir -p "$S/home" "$S/work"
export WASMER_DIR="$S/home"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$S/patched" >/dev/null 2>&1; then
  W="$(find "$S/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
else
  get "$S/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
  mkdir -p "$S/wasmer" && tar -xzf "$S/wasmer.tar.gz" -C "$S/wasmer"; W="$S/wasmer/bin/wasmer"
fi
unset GH_TOKEN GITHUB_TOKEN
"$W" --version
W_DIR="$S/work"
cd "$W_DIR"

RUNX=() # extra options of wasmer run for r and ri, for example --use <package> or --env PATH=...
# r <seconds> <label> <expected text> <package> <command> <args...>: the command of the package, with the work folder as /w
r() {
  local secs="$1" label="$2" expect="$3" pkg="$4" cmd="$5"; shift 5
  local out code
  out="$(timeout "$secs" "$W" run "$pkg" "${RUNX[@]}" --entrypoint "$cmd" --volume "$W_DIR:/w" --cwd /w -- "$@" 2>&1)"
  code=$?
  if [ $code -eq 0 ] && grep -q -- "$expect" <<<"$out"; then
    echo "RESULT | $pkg | $label | ok | $(tail -n 1 <<<"$out" | cut -c1-120)"
  else
    echo "RESULT | $pkg | $label | FAIL (exit $code) | $(tail -n 2 <<<"$out" | tr '\n' ' ' | cut -c1-200)"
  fi
}

printf 'a b c\nd e f\n' > data.txt
printf 'all:\n\t@echo built by make\n' > Makefile
printf 'int add(int a, int b) { return a + b; }\nint main(void) { return add(20, 22) == 42 ? 0 : 1; }\n' > add.c
printf '#include <stdio.h>\nint main(void){puts("hi from cc");return 0;}\n' > hello.c
printf '#include <cstdio>\nint main(){std::printf("hi %%ld\\n",__cplusplus);}\n' > hello-cstdio.cpp
printf '#include <print>\nint main(){std::println("hi {}", 6 * 7);}\n' > hello-print.cpp
printf '#include <iostream>\nint main(){std::cout << "hi from c++ " << __cplusplus << "\\n";}\n' > hello-iostream.cpp
printf 'one\ntwo\n' > a.txt
printf 'one\nthree\n' > b.txt
diff -u a.txt b.txt > ab.patch || true


# ri <seconds> <label> <package> <command> <args...>: runs and tells the exit code, the time and the last lines; no verdict
ri() {
  local secs="$1" label="$2" pkg="$3" cmd="$4"; shift 4
  local out code t0 t1
  t0=$(date +%s)
  out="$(timeout "$secs" "$W" run "$pkg" "${RUNX[@]}" --entrypoint "$cmd" --volume "$W_DIR:/w" --cwd /w -- "$@" 2>&1)"; code=$?
  t1=$(date +%s)
  echo "INFO | $pkg | $label | exit $code in $((t1 - t0)) s | $(tail -n "${TAILN:-2}" <<<"$out" | tr '\n' ' ' | cut -c1-"${CUTN:-240}")"
  LASTOUT="$out"
}

# PART=follow: the guest has no coreutils on its PATH (make, timeout and which failed for that reason), and the C++ link and the object tools
follow() {
  printf 'int add(int a, int b) { return a + b; }\n' > add.c
  echo "=================== follow-up 1: commands of other packages on the PATH of the guest"
  "$W" run --help 2>&1 | grep -n -i -E -A1 -e '--use|--env' | head -n 14 | cut -c1-200
  TAILN=6 ri 120 "PATH and /bin of the guest" icedcoffee/coreutils env
  TAILN=12 CUTN=600 ri 120 "ls /bin" icedcoffee/coreutils ls /bin /usr/bin
  for use in icedcoffee/coreutils wasmer/coreutils; do
    RUNX=(--use "$use")
    echo "--- --use $use"
    ri 300 "make" icedcoffee/make make
    ri 300 "timeout 1 sleep 5 (exit 124 after 1 s is right)" icedcoffee/timeout timeout 1 sleep 5
    ri 300 "which ls" icedcoffee/which which ls
    RUNX=(--use "$use" --env PATH=/bin:/usr/bin:/usr/local/bin)
    ri 300 "make, PATH set" icedcoffee/make make
    ri 300 "timeout 1 sleep 5, PATH set" icedcoffee/timeout timeout 1 sleep 5
    ri 300 "which ls, PATH set" icedcoffee/which which ls
  done
  RUNX=(--env PATH=/bin:/usr/bin:/usr/local/bin)
  ri 300 "make, PATH set, no --use" icedcoffee/make make
  RUNX=()
  echo "=================== follow-up 2: the C++ link of the cc package"
  TAILN=40 CUTN=300 ri 900 "clang -v, iostream, c++20 (the linker line and its error)" icedcoffee/cc clang -v -std=c++20 -x c++ hello-iostream.cpp -o v1.wasm
  grep -a -E 'wasm-ld|lc\+\+|unwind|error|crt|sysroot' <<<"$LASTOUT" | head -n 20 | cut -c1-400
  ri 900 "iostream with -lc++ -lc++abi -lunwind after the source" icedcoffee/cc clang -std=c++20 -x c++ hello-iostream.cpp -lc++ -lc++abi -lunwind -o v2.wasm
  ri 900 "iostream with -stdlib=libc++" icedcoffee/cc clang -std=c++20 -stdlib=libc++ -x c++ hello-iostream.cpp -o v3.wasm
  ri 900 "iostream with clang++" icedcoffee/cc clang++ -std=c++20 hello-iostream.cpp -o v4.wasm
  ri 900 "iostream, compile only (-c)" icedcoffee/cc clang -std=c++20 -x c++ -c hello-iostream.cpp -o v5.o
  ri 900 "wasm-ld --version" icedcoffee/cc wasm-ld --version
  for f in v2 v3 v4; do [ -s "$f.wasm" ] && { out="$(timeout 120 "$W" run "$f.wasm" 2>&1)"; echo "INFO | icedcoffee/cc | run $f.wasm | $(tail -n 1 <<<"$out" | cut -c1-120)"; }; done
  echo "=================== follow-up 3: object tools for wasm files"
  ri 300 "clang -c add.c" icedcoffee/cc clang -c add.c -o add.o
  curl -fsS --retry 3 -A azci-ingest -H 'content-type: application/json' --data '{"query":"{ getPackageVersion(name: \"icedcoffee/cc\") { version commands { command } } }"}' https://registry.wasmer.io/graphql 2>&1 | head -c 1500; echo
  for pkg in icedcoffee/cc icedcoffee/binutils; do
    for t in llvm-nm llvm-objdump llvm-readobj llvm-ar llvm-strip llvm-objcopy llvm-size wasm-objdump wasm-opt wasm-dis; do
      ri 120 "$t --version" $pkg $t --version
    done
  done
  ri 120 "llvm-nm add.o" icedcoffee/cc llvm-nm add.o
  ri 120 "llvm-objdump -h add.o" icedcoffee/cc llvm-objdump -h add.o
}
if [ "${PART:-}" = follow ]; then follow; exit 0; fi

# PART=follow2: what the C++ link of the cc package sees (which libraries exist, the full linker output with the explicit libraries)
follow2() {
  printf '#include <iostream>\nint main(){std::cout << "hi from c++ " << __cplusplus << "\\n";}\n' > hello-iostream.cpp
  for f in libc.a libc++.a libc++abi.a libunwind.a libclang_rt.builtins.a crt1-command.o; do
    ri 120 "print-file-name $f" icedcoffee/cc clang -print-file-name=$f
  done
  TAILN=12 CUTN=900 ri 120 "print-search-dirs" icedcoffee/cc clang -print-search-dirs
  TAILN=60 CUTN=300 ri 900 "iostream with -lc++ -lc++abi -lunwind, linker trace" icedcoffee/cc clang -std=c++20 -x c++ hello-iostream.cpp -lc++ -lc++abi -lunwind -Wl,-t -o w1.wasm
  grep -a -v 'undefined symbol: std::__2' <<<"$LASTOUT" | head -n 40 | cut -c1-300
  grep -a -c 'undefined symbol' <<<"$LASTOUT"
  grep -a 'undefined symbol' <<<"$LASTOUT" | grep -a -v 'std::__2' | head -n 10 | cut -c1-300
  TAILN=30 CUTN=300 ri 900 "iostream with -nostdlib++ and the libraries in the other order" icedcoffee/cc clang -std=c++20 -x c++ hello-iostream.cpp -lc++abi -lc++ -lunwind -o w2.wasm
  TAILN=30 CUTN=300 ri 900 "iostream with -fno-exceptions -fno-rtti and the libraries" icedcoffee/cc clang -std=c++20 -fno-exceptions -fno-rtti -x c++ hello-iostream.cpp -lc++ -lc++abi -o w3.wasm
  for f in w1 w2 w3; do [ -s "$f.wasm" ] && { out="$(timeout 120 "$W" run "$f.wasm" 2>&1)"; echo "INFO | icedcoffee/cc | run $f.wasm | $(tail -n 1 <<<"$out" | cut -c1-120)"; }; done
}
if [ "${PART:-}" = follow2 ]; then follow2; exit 0; fi

# PART=follow3: the smallest set of flags that links C++ with the cc package (libc++.a and libc++abi.a exist in its sysroot, libunwind.a does not)
follow3() {
  local n=0
  for flags in "-lc++ -lc++abi" "-fno-exceptions -lc++ -lc++abi" "-fno-exceptions -fno-rtti -lc++ -lc++abi"; do
    n=$((n + 1))
    TAILN=3 CUTN=300 ri 900 "iostream c++23, $flags" icedcoffee/cc clang -std=c++23 -x c++ hello-iostream.cpp $flags -o x$n.wasm
    [ -s "x$n.wasm" ] && { out="$(timeout 120 "$W" run "x$n.wasm" 2>&1)"; echo "INFO | icedcoffee/cc | run x$n.wasm | $(tail -n 1 <<<"$out" | cut -c1-120)"; }
  done
  TAILN=3 CUTN=300 ri 900 "print c++23, -fno-exceptions -fno-rtti -lc++ -lc++abi" icedcoffee/cc clang -std=c++23 -x c++ hello-print.cpp -fno-exceptions -fno-rtti -lc++ -lc++abi -o p1.wasm
  [ -s p1.wasm ] && { out="$(timeout 120 "$W" run p1.wasm 2>&1)"; echo "INFO | icedcoffee/cc | run p1.wasm | $(tail -n 1 <<<"$out" | cut -c1-120)"; }
}
if [ "${PART:-}" = follow3 ]; then follow3; exit 0; fi

echo "=================== build tools"
r 300 "make runs a Makefile" "built by make" icedcoffee/make make
r 300 "patch applies a diff" "patching file" icedcoffee/patch patch a.txt ab.patch
r 120 "a.txt is now b.txt" "three" icedcoffee/coreutils cat a.txt
r 300 "gawk" "b 1" icedcoffee/gawk gawk '{ print $2, NR }' data.txt
r 300 "gawk is also awk" "d" icedcoffee/gawk awk -F: -v n=2 'BEGIN { printf "ok %d\n", 6 * 7 } { print }' data.txt
r 300 "pkgconf" "2." icedcoffee/pkgconf pkgconf --version
r 300 "m4" "m4" icedcoffee/m4 m4 --version
r 300 "flex" "flex" icedcoffee/flex flex --version

echo "=================== files and archives"
r 300 "unzip -v" "UnZip" icedcoffee/unzip unzip -v
r 300 "zip makes an archive" "" icedcoffee/zip zip -q -r /w/data.zip data.txt
r 300 "unzip -l reads it" "data.txt" icedcoffee/unzip unzip -l /w/data.zip
r 300 "tree" "data.txt" icedcoffee/tree tree .
r 300 "timeout stops a sleep" "" icedcoffee/timeout timeout 1 sleep 5
r 300 "file" "ASCII text" icedcoffee/file file data.txt
r 300 "which" "" icedcoffee/which which ls

echo "=================== coreutils 1.0.30 (the commands the store's coreutils lacks)"
for c in "chmod 644 data.txt" "stat -c %s data.txt" "du -s /w" "id -u" "whoami" "install -m 644 data.txt /w/data2.txt" "chown 0 data.txt" "df /w"; do
  set -- $c
  r 120 "$c" "" icedcoffee/coreutils "$@"
done

echo "=================== binutils (no ld, no as)"
r 300 "nm --version" "GNU nm" icedcoffee/binutils nm --version
r 300 "ar --version" "GNU ar" icedcoffee/binutils ar --version
r 300 "strip --version" "GNU strip" icedcoffee/binutils strip --version
r 300 "readelf --version" "GNU readelf" icedcoffee/binutils readelf --version
r 300 "objdump --version" "GNU objdump" icedcoffee/binutils objdump --version

echo "=================== cc (clang 23 as wasm)"
r 600 "clang --version" "clang version" icedcoffee/cc clang --version
r 600 "cc: hello.c to wasm" "" icedcoffee/cc cc hello.c -o hello.wasm
out="$(timeout 120 "$W" run hello.wasm 2>&1)"; echo "RESULT | icedcoffee/cc | run the result | $(grep -q 'hi from cc' <<<"$out" && echo ok || echo FAIL) | $out"
r 600 "a C++ file with cstdio" "" icedcoffee/cc clang -std=c++23 -x c++ hello-cstdio.cpp -o hello-cstdio.wasm
for std in c++20 c++23; do
  r 900 "<iostream> with -std=$std" "" icedcoffee/cc clang -std=$std -x c++ hello-iostream.cpp -o hello-iostream-$std.wasm
done
r 900 "<print> with -std=c++23" "" icedcoffee/cc clang -std=c++23 -x c++ hello-print.cpp -o hello-print.wasm
for f in hello-iostream-c++23 hello-print; do
  [ -s "$f.wasm" ] && { out="$(timeout 120 "$W" run "$f.wasm" 2>&1)"; echo "RESULT | icedcoffee/cc | run $f | info | $out"; }
done
timeout 300 "$W" run icedcoffee/cc --entrypoint clang --volume "$W_DIR:/w" --cwd /w -- -c add.c -o add.o >/dev/null 2>&1
r 300 "nm of the wasm object" "add" icedcoffee/binutils nm add.o
r 300 "readelf of the wasm object (an ELF tool on a wasm file)" "" icedcoffee/binutils readelf -h add.o

echo "=================== go, jq, sqlite, openssl"
mkdir -p go; printf 'package main\n\nimport "fmt"\n\nfunc main() { fmt.Println("hi from icedcoffee go") }\n' > go/hello.go; printf 'module hello\n\ngo 1.25\n' > go/go.mod
out="$(timeout 900 "$W" run icedcoffee/go --volume "$W_DIR/go:/g" --cwd /g --env PWD=/g --env GOCACHE=/g/cache --env GOFLAGS=-buildvcs=false -- build -o /g/hello.wasm . 2>&1 | tail -n 3)"
echo "RESULT | icedcoffee/go | go build wasip1 | $([ -s go/hello.wasm ] && echo ok || echo FAIL) | $out"
out="$(timeout 900 "$W" run icedcoffee/go --volume "$W_DIR/go:/g" --cwd /g --env PWD=/g --env GOCACHE=/g/cache --env GOFLAGS=-buildvcs=false --env GOOS=linux --env GOARCH=amd64 -- build -o /g/hello-linux-amd64 . 2>&1 | tail -n 3)"
echo "RESULT | icedcoffee/go | go build linux/amd64 | $([ -s go/hello-linux-amd64 ] && echo ok || echo FAIL) | $out"
r 120 "jq 1.8.3" "jq-1.8" icedcoffee/jq jq --version
r 120 "sqlite3" "3.54" icedcoffee/sqlite sqlite3 --version
r 120 "openssl" "OpenSSL" icedcoffee/openssl openssl version
