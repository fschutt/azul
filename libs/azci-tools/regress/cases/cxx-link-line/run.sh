#!/usr/bin/env bash
# The workaround cxx-link-line: icedcoffee/cc has clang, gcc and cc but no clang++, and its C driver links only libc. The link line of C++
# files gets -lc++ -lc++abi at the end, and never -lunwind (its sysroot has no libunwind.a).
set -u
cp "$AZCI_CASE/hello-iostream.cpp" .
clang() { timeout 600 "$AZCI_WASMER" run icedcoffee/cc --volume "$PWD:/w" --cwd /w --entrypoint clang -- "$@" 2>&1; }
out="$(clang -std=c++23 -x c++ hello-iostream.cpp -lc++ -lc++abi -o ok.wasm)"; echo "link with -lc++ -lc++abi: exit $?"
[ -s ok.wasm ] && echo "linked" || echo "$out" | tail -n 5 | cut -c1-200
"$AZCI_WASMER" run ok.wasm 2>&1 | tail -n 1
out="$(clang -std=c++23 -x c++ hello-iostream.cpp -o no-libs.wasm)"; echo "NOTE link without -lc++: exit $? $(echo "$out" | grep -m1 -i 'undefined' | cut -c1-100)"
out="$(clang -std=c++23 -x c++ hello-iostream.cpp -lc++ -lc++abi -lunwind -o unwind.wasm)"; echo "NOTE link with -lunwind: exit $? $(echo "$out" | grep -m1 -i 'unwind' | cut -c1-100)"
