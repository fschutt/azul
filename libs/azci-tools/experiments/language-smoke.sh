#!/usr/bin/env bash
# language-smoke.sh: for each language of LANGUAGES.md whose toolchain exists as a WASIX package
# in the Wasmer registry, runs it and prints one RESULT line. Nothing here builds anything long.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/language-smoke.sh'
# WASMER_RUN=<run id> takes our patched Wasmer from that run, else the stock release is used.
set -uo pipefail
S="${RUNNER_TEMP:-$HOME}/azci-lang"
mkdir -p "$S/dl" "$S/home" "$S/work"
export WASMER_DIR="$S/home"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }

if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$S/patched" >/dev/null 2>&1; then
  W="$(find "$S/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"
  chmod +x "$W"
  echo "wasmer: our patched build of run $WASMER_RUN"
else
  get "$S/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
  mkdir -p "$S/wasmer" && tar -xzf "$S/wasmer.tar.gz" -C "$S/wasmer"
  W="$S/wasmer/bin/wasmer"
  echo "wasmer: the stock release"
fi
"$W" --version

# t <seconds> <language> <what> <expected text> <command...>: runs it, prints RESULT | language | what | ok or FAIL | the last line
t() {
  local secs="$1" lang="$2" what="$3" expect="$4"; shift 4
  local out
  out="$(timeout "$secs" "$@" 2>&1)"
  local code=$?
  if [ $code -eq 0 ] && grep -q -- "$expect" <<<"$out"; then
    echo "RESULT | $lang | $what | ok | $(tail -n 1 <<<"$out" | cut -c1-140)"
  else
    echo "RESULT | $lang | $what | FAIL (exit $code) | $(tail -n 2 <<<"$out" | tr '\n' ' ' | cut -c1-200)"
  fi
}
# timeout cannot run shell functions: w and gow are small scripts
mkdir -p "$S/bin"
printf '#!/usr/bin/env bash\nexec "%s" run "$@"\n' "$W" > "$S/bin/w"
chmod +x "$S/bin/w"
w() { "$S/bin/w" "$@"; }
export PATH="$S/bin:$PATH"

echo "=================== python"
t 300 python "python/python runs" "42" w python/python --entrypoint python -- -c 'import sys; print(sys.version); print(6 * 7)'
t 120 python "pip runs" "^pip " w python/python --entrypoint pip -- --version
mkdir -p "$S/work/pip"
t 300 python "pip downloads a pure wheel (needs the network)" "Saved" w python/python --net --volume "$S/work/pip:/w" --entrypoint pip -- download --no-deps --only-binary :all: six -d /w
t 300 python "pip downloads a wheel from the WASIX index" "Saved\|Successfully" w python/python --net --volume "$S/work/pip:/w" --entrypoint pip -- download --no-deps --only-binary :all: --index-url https://wasix-org.github.io/python-index/simple orjson -d /w

echo "=================== php"
t 300 php "php/php runs" "42" w php/php -- -r 'echo PHP_VERSION, " ", PHP_OS, " ", 6 * 7, "\n";'

echo "=================== ruby"
t 300 ruby "katei/ruby runs" "42" w katei/ruby -- -e 'puts RUBY_VERSION; puts 6 * 7'
t 300 ruby "rubygems is there" "[0-9]" w katei/ruby -- -e 'require "rubygems"; puts Gem::VERSION'

echo "=================== lua"
t 120 lua "icedcoffee/lua51 runs" "42" w icedcoffee/lua51 -- -e 'print(_VERSION, 6 * 7)'

echo "=================== c and c++ (clang/clang, LLVM 16)"
cd "$S/work"
printf '#include <stdio.h>\nint main(void){puts("hi from c");return 0;}\n' > hello.c
printf '#include <cstdio>\nint main(){std::printf("hi %%ld\\n",__cplusplus);}\n' > hello-cstdio.cpp
printf '#include <iostream>\nint main(){std::cout<<"hi from c++ "<<__cplusplus<<"\\n";}\n' > hello-iostream.cpp
printf '#include <print>\nint main(){std::println("hi {}",6*7);}\n' > hello-print.cpp
t 300 c "clang version" "clang version 16" w clang/clang -- --version
t 300 c "targets" "wasm32" w clang/clang -- -print-targets
t 300 c "hello.c to wasm" "" w clang/clang --volume "$S/work:/w" -- /w/hello.c -o /w/hello.wasm
t 120 c "run the result" "hi from c" w "$S/work/hello.wasm"
t 300 c++ "cstdio program, -std=c++2b" "" w clang/clang --volume "$S/work:/w" -- --target=wasm32-wasi -std=c++2b -x c++ /w/hello-cstdio.cpp -o /w/hello-cstdio.wasm
t 120 c++ "run the result" "hi 2021" w "$S/work/hello-cstdio.wasm"
t 1500 c++ "iostream program, -std=c++2b" "" w clang/clang --volume "$S/work:/w" -- --target=wasm32-wasi -std=c++2b -x c++ /w/hello-iostream.cpp -o /w/hello-iostream.wasm
t 300 c++ "std::println (C++23)" "hi 42" bash -c "'$W' run clang/clang --volume '$S/work:/w' -- --target=wasm32-wasi -std=c++2b -x c++ /w/hello-print.cpp -o /w/hello-print.wasm && '$W' run '$S/work/hello-print.wasm'"
t 300 c "a native target (expected to fail)" "No available targets" w clang/clang --volume "$S/work:/w" -- --target=x86_64-unknown-linux-gnu -c /w/hello.c -o /w/hello-x86.o

echo "=================== zig (fschuett/zig 1.0.0 is Zig 0.10.0 as wasm)"
t 300 zig "zig version" "0.10.0" w fschuett/zig -- version
get "$S/dl/zig-0.10.0.tar.xz" https://ziglang.org/download/0.10.0/zig-0.10.0.tar.xz
mkdir -p "$S/zig" && tar -xJf "$S/dl/zig-0.10.0.tar.xz" -C "$S/zig" zig-0.10.0/lib
mkdir -p "$S/work/zig"
printf 'const std = @import("std");\npub fn main() void {\n    std.debug.print("hi from zig\\n", .{});\n}\n' > "$S/work/zig/hello.zig"
t 600 zig "build-exe for wasm32-wasi with --zig-lib-dir" "" w fschuett/zig --volume "$S/zig/zig-0.10.0/lib:/zlib" --volume "$S/work/zig:/w" --cwd /w -- build-exe hello.zig -target wasm32-wasi --zig-lib-dir /zlib --cache-dir cache --global-cache-dir gcache -femit-bin=hello-wasi.wasm

echo "=================== go (golang/go 1.25.5-wasix-1, the Go toolchain compiled to wasip1)"
mkdir -p "$S/work/go"
printf 'package main\n\nimport "fmt"\n\nfunc main() { fmt.Println("hi from go") }\n' > "$S/work/go/hello.go"
printf 'module hello\n\ngo 1.25\n' > "$S/work/go/go.mod"
printf '#!/usr/bin/env bash\nexec "%s" run golang/go@1.25.5-wasix-1 --volume "%s:/w" --cwd /w --env PWD=/w --env GOCACHE=/w/cache --env GOFLAGS=-buildvcs=false "$@"\n' "$W" "$S/work/go" > "$S/bin/gow"
chmod +x "$S/bin/gow"
t 300 go "go version" "go1.25.5" gow -- version
t 900 go "go build for wasip1/wasm" "" gow -- build -o /w/hello.wasm .
t 120 go "run the result" "hi from go" w "$S/work/go/hello.wasm"
t 900 go "go build for linux/amd64 (a native program)" "" gow --env GOOS=linux --env GOARCH=amd64 -- build -o /w/hello-linux-amd64 .
t 900 go "go build for darwin/arm64" "" gow --env GOOS=darwin --env GOARCH=arm64 -- build -o /w/hello-darwin-arm64 .
t 900 go "go build for windows/amd64" "" gow --env GOOS=windows --env GOARCH=amd64 -- build -o /w/hello-windows-amd64.exe .
ls -l "$S/work/go" | grep hello
for f in hello-linux-amd64 hello-darwin-arm64 hello-windows-amd64.exe; do [ -e "$S/work/go/$f" ] && echo "RESULT | go | file of $f | ok | $(file "$S/work/go/$f" | cut -d: -f2 | cut -c1-120)"; done
if [ "$(uname -m)" = x86_64 ]; then
  t 60 go "the linux/amd64 program runs on this machine" "hi from go" "$S/work/go/hello-linux-amd64"
fi
