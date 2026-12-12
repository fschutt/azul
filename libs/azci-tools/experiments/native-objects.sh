#!/usr/bin/env bash
# native-objects.sh: can the compilers of the store make native objects, not only wasm?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/native-objects.sh'
# 1. rustc 1.98.1 of the store (npm @ai-ecoverse/wasi-rustc): target list, which LLVM backends it
#    holds, and an object file for x86_64 and aarch64 Linux with the rust-std of that target as data.
# 2. The same questions for the one other wasm rustc we know that has more backends (oligamiq).
# 3. clang/clang of the Wasmer registry: its targets, and a native object.
# 4. What of a linker exists as wasm.
# Only data files and .wasm modules of other projects are fetched. Nothing of theirs runs on the host.
set -uo pipefail
T="${RUNNER_TEMP:-$HOME}/azci-native"
mkdir -p "$T/dl" "$T/work" "$T/home"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
export WASMER_DIR="$T/home"

if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
  W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
else
  get "$T/dl/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
  mkdir -p "$T/wasmer" && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/wasmer"; W="$T/wasmer/bin/wasmer"
fi
"$W" --version
unset GH_TOKEN GITHUB_TOKEN # the token is not for foreign code

first() { head -n "${1:-1}" | tr '\n' ' ' | cut -c1-260; }

echo "=================== 1. rustc 1.98.1 of the store"
get "$T/dl/wasi-rustc.tgz" https://registry.npmjs.org/@ai-ecoverse/wasi-rustc/-/wasi-rustc-1.98.1-10.tgz
echo "04e0ef221202f7f9c87fa3651c5128eda3aa3baa850a9b116b2394ed5129ed45490f22f876fa7d08df25ac3daad0e206eecd5fe2407ca7ed6cabb8f34d591a74  $T/dl/wasi-rustc.tgz" | sha512sum -c - || exit 1
mkdir -p "$T/rustc" && tar -xzf "$T/dl/wasi-rustc.tgz" -C "$T/rustc"
PKG="$T/rustc/package"
echo "package bin: $(ls "$PKG/bin" | tr '\n' ' ')"
echo "package rustlib: $(ls "$PKG/lib/rustlib" 2>/dev/null | tr '\n' ' ')"
echo "any lld in the package: $(find "$PKG" -iname '*lld*' | head -n 5 | tr '\n' ' ')"
# wrustc <extra volume args...> -- <rustc args>
wrustc() {
  local vols=()
  while [ "$1" != "--" ]; do vols+=("$1"); shift; done; shift
  timeout 900 "$W" run --stack-size 33554432 "$PKG/bin/rustc.wasm" --volume "$PKG:/rust" "${vols[@]}" \
    --env RUSTC_SYSROOT=/rust --env RUST_MIN_STACK=16777216 --env TMPDIR=/tmp -- "$@"
}
wrustc -- -vV 2>&1 | tail -n 10
n=$(wrustc -- --print target-list 2>/dev/null | wc -l)
echo "RESULT | store rustc | --print target-list | $n targets | x86_64-unknown-linux-gnu listed: $(wrustc -- --print target-list 2>/dev/null | grep -cx x86_64-unknown-linux-gnu), aarch64-unknown-linux-gnu: $(wrustc -- --print target-list 2>/dev/null | grep -cx aarch64-unknown-linux-gnu)"

# which LLVM backends are inside: ask for the CPUs of each target; a missing backend is an error
backends() { # backends <label> <function that runs the compiler with its arguments after -->
  local label="$1" run="$2" tr out
  for tr in wasm32-wasip1 x86_64-unknown-linux-gnu i686-unknown-linux-gnu aarch64-unknown-linux-gnu aarch64-apple-darwin \
            x86_64-apple-darwin x86_64-pc-windows-msvc riscv64gc-unknown-linux-gnu armv7-unknown-linux-gnueabihf \
            powerpc64le-unknown-linux-gnu s390x-unknown-linux-gnu loongarch64-unknown-linux-gnu; do
    out="$($run --print target-cpus --target "$tr" 2>&1 | first 2)"
    case "$out" in
      *"Available CPUs"*) echo "RESULT | $label | backend for $tr | yes |" ;;
      *) echo "RESULT | $label | backend for $tr | NO | $out" ;;
    esac
  done
}
store_rustc() { wrustc -- "$@"; }
backends "store rustc 1.98.1" store_rustc

echo "=================== rust-std of 1.98.1 as data (official manifest, hashes checked)"
get "$T/dl/channel.toml" https://static.rust-lang.org/dist/channel-rust-1.98.1.toml
SYS="$T/sys"; mkdir -p "$SYS/lib/rustlib"
for tr in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
  url="https://static.rust-lang.org/dist/2026-09-03/rust-std-1.98.1-$tr.tar.xz"
  want="$(python3 - "$T/dl/channel.toml" "$tr" <<'PY'
import sys, tomllib
d = tomllib.load(open(sys.argv[1], "rb"))
print(d["pkg"]["rust-std"]["target"][sys.argv[2]]["xz_hash"])
PY
)"
  get "$T/dl/std-$tr.tar.xz" "$url"
  echo "$want  $T/dl/std-$tr.tar.xz" | sha256sum -c - || continue
  mkdir -p "$T/dl/std-$tr" && tar -xJf "$T/dl/std-$tr.tar.xz" -C "$T/dl/std-$tr"
  cp -r "$T/dl/std-$tr"/rust-std-*/rust-std-"$tr"/lib/rustlib/"$tr" "$SYS/lib/rustlib/"
  echo "std for $tr: $(ls "$SYS/lib/rustlib/$tr/lib" | wc -l) files, sha256 $want"
done

printf '#![no_std]\n#![crate_type = "lib"]\n#[no_mangle]\npub extern "C" fn add(a: u32, b: u32) -> u32 { a.wrapping_add(b) }\n' > "$T/work/tiny.rs"
for tr in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu wasm32-wasip1; do
  rm -f "$T/work/tiny-$tr.o" 2>/dev/null || true
  sysargs=(--sysroot /sys); [ "$tr" = wasm32-wasip1 ] && sysargs=()
  out="$(wrustc --volume "$SYS:/sys" --volume "$T/work:/work" -- --target "$tr" "${sysargs[@]}" --emit=obj --crate-type lib -O -o "/work/tiny-$tr.o" /work/tiny.rs 2>&1 | first 3)"
  if [ -s "$T/work/tiny-$tr.o" ]; then
    echo "RESULT | store rustc | --emit=obj $tr | ok | $(file -b "$T/work/tiny-$tr.o" | cut -c1-120)"
  else
    echo "RESULT | store rustc | --emit=obj $tr | FAIL | $out"
  fi
done
out="$(wrustc --volume "$SYS:/sys" --volume "$T/work:/work" -- --target x86_64-unknown-linux-gnu --sysroot /sys --emit=llvm-bc,llvm-ir --crate-type lib -O --out-dir /work /work/tiny.rs 2>&1 | first 3)"
echo "RESULT | store rustc | --emit=llvm-ir,llvm-bc x86_64-unknown-linux-gnu | $(ls "$T/work" | grep -c 'tiny\.\(ll\|bc\)') files | $out"

echo "=================== 2. the wasm rustc of oligamiq/rust_wasm (rustc 1.83.0-dev, not in the store)"
base=https://github.com/oligamiq/rust_wasm/releases/download/v0.2.1-release
get "$T/dl/oli-rustc.tar.gz" "$base/rustc_opt.wasm.tar.gz"
echo "07f4f72c1a2a52f58fc527b906b62c9d921e295795280e635fb581c9c63c904b  $T/dl/oli-rustc.tar.gz" | sha256sum -c - || exit 1
mkdir -p "$T/oli" && tar -xzf "$T/dl/oli-rustc.tar.gz" -C "$T/oli"
OLI="$T/oli/rustc_opt.wasm"
OSYS="$T/osys"
for tr in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
  mkdir -p "$OSYS/lib/rustlib/$tr/lib"
  if get "$T/dl/oli-std-$tr.tar.gz" "$base/$tr.tar.gz"; then
    tar -xzf "$T/dl/oli-std-$tr.tar.gz" -C "$OSYS/lib/rustlib/$tr/lib"
    echo "oligamiq std for $tr: sha256 $(sha256sum "$T/dl/oli-std-$tr.tar.gz" | cut -c1-64), $(ls "$OSYS/lib/rustlib/$tr/lib" | wc -l) files"
  else
    echo "oligamiq has no std asset for $tr"
  fi
done
orustc() { # no --stack-size flag is needed with RUST_MIN_STACK; LLVM engine as darwin-hello.sh when asked
  timeout 1500 "$W" run ${ENGINE:-} "$OLI" --volume "$OSYS:/osys" --volume "$T/work:/work" \
    --env RUST_MIN_STACK=16777216 --env TMPDIR=/tmp -- --sysroot /osys "$@"
}
orustc -vV 2>&1 | tail -n 8
backends "oligamiq rustc 1.83.0-dev" orustc
for tr in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
  rm -f "$T/work/oli-$tr.o" 2>/dev/null || true
  out="$(orustc --target "$tr" --emit=obj --crate-type lib -O -o "/work/oli-$tr.o" /work/tiny.rs 2>&1 | first 3)"
  if [ -s "$T/work/oli-$tr.o" ]; then
    echo "RESULT | oligamiq rustc | --emit=obj $tr | ok | $(file -b "$T/work/oli-$tr.o" | cut -c1-120)"
  else
    echo "RESULT | oligamiq rustc | --emit=obj $tr | FAIL | $out"
  fi
done

echo "=================== 3. clang of the Wasmer registry"
cd "$T/work"
printf '#include <stdio.h>\nint main(void){puts("hi");return 0;}\n' > hello.c
printf 'int add(int a, int b) { return a + b; }\n' > add.c
# <package> <entrypoint or -> : the two clang packages we know, and icedcoffee/cc (clang 23, found in the registry search)
for spec in "clang/clang -" "taybenlor/runno-clang runno-clang" "icedcoffee/cc clang"; do
  set -- $spec; pkg="$1"; ent=(); [ "$2" != "-" ] && ent=(--entrypoint "$2")
  echo "--- $pkg"
  out="$(timeout 900 "$W" run "$pkg" "${ent[@]}" -- --version 2>&1 | first 2)"
  echo "RESULT | $pkg | version | $(case "$out" in *clang*) echo ok;; *) echo FAIL;; esac) | $out"
  out="$(timeout 600 "$W" run "$pkg" "${ent[@]}" -- -print-targets 2>&1 | tr '\n' ' ' | cut -c1-400)"
  echo "RESULT | $pkg | -print-targets | info | $out"
  for tr in x86_64-linux-gnu aarch64-linux-gnu wasm32-wasi; do
    rm -f "$T/work/add-$tr.o" 2>/dev/null || true
    out="$(timeout 600 "$W" run "$pkg" "${ent[@]}" --volume "$T/work:/w" -- -target "$tr" -c -O1 /w/add.c -o "/w/add-$tr.o" 2>&1 | grep -E "error|unable" | first 2)"
    if [ -s "$T/work/add-$tr.o" ]; then
      echo "RESULT | $pkg | -target $tr -c | ok | $(file -b "$T/work/add-$tr.o" | cut -c1-100)"
      cp "$T/work/add-$tr.o" "$T/work/keep-$(basename "$pkg")-$tr.o"
    else
      echo "RESULT | $pkg | -target $tr -c | FAIL | $out"
    fi
  done
done
echo "--- a link with the clang 23 package: native program, then lld by name"
for tr in x86_64-linux-gnu wasm32-wasi; do
  rm -f "$T/work/hello-$tr" 2>/dev/null || true
  out="$(timeout 600 "$W" run icedcoffee/cc --entrypoint clang --volume "$T/work:/w" -- -target "$tr" -O1 /w/hello.c -o "/w/hello-$tr" 2>&1 | first 4)"
  if [ -s "$T/work/hello-$tr" ]; then echo "RESULT | icedcoffee/cc | compile and link, target $tr | ok | $(file -b "$T/work/hello-$tr" | cut -c1-100)"
  else echo "RESULT | icedcoffee/cc | compile and link, target $tr | FAIL | $out"; fi
done
out="$(timeout 600 "$W" run icedcoffee/cc --entrypoint clang --volume "$T/work:/w" -- -target x86_64-linux-gnu -fuse-ld=lld -nostdlib -static /w/keep-cc-x86_64-linux-gnu.o -o /w/linked-x86 2>&1 | first 4)"
echo "RESULT | icedcoffee/cc | -fuse-ld=lld, x86_64 ELF | $([ -s "$T/work/linked-x86" ] && echo ok || echo FAIL) | $out"
echo "--- binutils for WASIX on the objects above"
for o in "$T"/work/keep-*x86_64*.o "$T"/work/keep-*aarch64*.o; do
  [ -e "$o" ] || continue
  out="$(timeout 300 "$W" run icedcoffee/binutils --entrypoint readelf --volume "$T/work:/w" -- -h "/w/$(basename "$o")" 2>&1 | grep -E 'Machine|Class|Type' | tr '\n' ' ' | cut -c1-200)"
  echo "RESULT | icedcoffee/binutils | readelf -h $(basename "$o") | info | $out"
done
out="$(timeout 300 "$W" run icedcoffee/binutils --entrypoint objdump -- -i 2>&1 | head -n 400 | grep -cE '^elf64-x86-64|^elf64-littleaarch64')"
echo "RESULT | icedcoffee/binutils | objdump -i lists elf64-x86-64 and elf64-littleaarch64 | info | $out lines; ld and as are not among its commands"

echo "=================== 4. a linker as wasm"
python3 - <<'PY'
import json, urllib.request
q = 'query($q:String!){search(query:$q, packages:{count:20}){edges{node{... on PackageVersion{package{packageName namespace} version}}}}}'
seen = set()
for term in ("lld", "wasm-ld", "ld.lld", "binutils", "ld", "gcc", "tcc", "llvm", "mold", "zig"):
    r = urllib.request.Request("https://registry.wasmer.io/graphql", json.dumps({"query": q, "variables": {"q": term}}).encode(),
                               {"Content-Type": "application/json", "User-Agent": "azci-ingest"})
    try:
        d = json.load(urllib.request.urlopen(r, timeout=30))
        for e in (d.get("data") or {}).get("search", {}).get("edges", []):
            n = e["node"]; p = n["package"]
            seen.add(f'{p["namespace"]}/{p["packageName"]} {n["version"]}')
    except Exception as ex:
        print("search", term, "failed:", ex)
import re
want = [n for n in sorted(seen) if re.match(r"(lld|wasm-ld|ld|ld\.lld|gcc|tcc|llvm|mold|zig|binutils|clang|cc)\b", n.split("/")[1])]
print("RESULT | registry | packages named like a linker or compiler |", len(want), "|", "; ".join(want)[:900])
PY
