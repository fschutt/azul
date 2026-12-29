#!/usr/bin/env bash
# targets-table.sh: the facts behind the "all targets in WASM" table, per target triple of the workflows.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/targets-table.sh'
# For each triple: the LLVM triple, arch, os, env, the linker flavor and linker that rustc wants (from the target
# specification of the rustc itself), the LLVM backend that the arch needs, and whether the official rust-std for it exists
# (HEAD request on static.rust-lang.org: status and size). Then the contents of the self-contained directory of a musl rust-std.
# Only headers and one tarball of rust-std are fetched. Nothing of it is installed.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../experiments/get.sh"
V="${RUST_VERSION:-1.100.1}"
T="${RUNNER_TEMP:-$HOME}/azci-targets"
mkdir -p "$T"
rustup toolchain install "$V" --profile minimal --no-self-update >/dev/null 2>&1
export RUSTUP_TOOLCHAIN="$V"
rustc -vV | head -n 3
TRIPLES="x86_64-unknown-linux-gnu i686-unknown-linux-gnu aarch64-unknown-linux-gnu armv7-unknown-linux-gnueabihf riscv64gc-unknown-linux-gnu s390x-unknown-linux-gnu
x86_64-unknown-linux-musl aarch64-unknown-linux-musl aarch64-unknown-none wasm32-unknown-unknown wasm32-wasip1
x86_64-linux-android aarch64-linux-android x86_64-pc-windows-msvc i686-pc-windows-msvc
x86_64-apple-darwin aarch64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim"
for t in $TRIPLES; do
  spec="$(RUSTC_BOOTSTRAP=1 rustc -Zunstable-options --print target-spec-json --target "$t" 2>/dev/null)"
  line="$(printf '%s' "$spec" | python3 -I -c '
import json, sys
d = json.load(sys.stdin)
arch = d.get("arch", "")
backend = {"x86_64": "X86", "x86": "X86", "aarch64": "AArch64", "arm": "ARM", "riscv64": "RISCV", "s390x": "SystemZ", "wasm32": "WebAssembly"}.get(arch, "?")
print(" | ".join([d.get("llvm-target", "?"), f"{arch} -> {backend}", d.get("os", "?") + "/" + d.get("env", "") , d.get("linker-flavor", "?"), str(d.get("linker", "(default cc)")), "crt-fallback " + str(d.get("crt-objects-fallback", "-")), "dynamic " + str(d.get("dynamic-linking", False)), "binary-format " + d.get("binary-format", "elf")]))
')"
  url="https://static.rust-lang.org/dist/rust-std-$V-$t.tar.xz"
  head="$(curl -sI -A azci-ingest "$url" | tr -d '\r' | awk 'tolower($1)=="content-length:"{l=$2} /^HTTP/{s=$2} END{print s " " l " bytes"}')"
  echo "RESULT | target $t | $line | rust-std $V: $head"
done
echo "=================== the self-contained directory of the musl rust-std (crt files, libc.a, libunwind.a)"
get "$T/musl.tar.xz" "https://static.rust-lang.org/dist/rust-std-$V-x86_64-unknown-linux-musl.tar.xz"
tar -tJf "$T/musl.tar.xz" 2>/dev/null | grep -E 'self-contained' | head -n 20
echo "size of the tarball: $(stat -c %s "$T/musl.tar.xz") bytes"
echo "=================== rustc: the LLVM backends it was built with (official $V)"
for tr in x86_64 aarch64 arm riscv64 s390x wasm32 powerpc64 loongarch64 mips64 sparc64 hexagon avr msp430 nvptx64 amdgcn bpf m68k; do
  printf '%s: ' "$tr"; rustc --print target-cpus --target "$(rustc --print target-list | grep -m1 "^$tr")" 2>&1 | head -n 1 | cut -c1-80
done
echo "=================== sizes of the official $V compiler libraries (all LLVM targets built in)"
ls -l "$(rustc --print sysroot)/lib/" | awk '{print $5, $NF}' | grep -E 'rustc_driver|LLVM|codegen|\.so' | head -n 8
echo "=================== size of each LLVM backend inside libLLVM of the official $V (defined symbols, sum of nm sizes; a lower bound of what a backend adds to rustc.wasm)"
LL="$(ls "$(rustc --print sysroot)"/lib/libLLVM*.so* 2>/dev/null | head -n 1)"
echo "library: $LL $(stat -c %s "$LL" 2>/dev/null) bytes"
nm -S -C --defined-only -D "$LL" 2>/dev/null | python3 -I -c '
import re, sys, collections
tot = collections.Counter(); allsz = 0
pat = re.compile(r"\b(?:llvm::)?(X86|AArch64|ARM|RISCV|SystemZ|WebAssembly|AMDGPU|PowerPC|LoongArch|Mips|Hexagon|NVPTX|BPF|Sparc|AVR|MSP430|M68k|SPIRV|Lanai|VE|XCore|CSKY|DirectX|Xtensa|ARC)")
for line in sys.stdin:
    parts = line.split(None, 3)
    if len(parts) < 4: continue
    try: size = int(parts[1], 16)
    except ValueError: continue
    allsz += size
    m = pat.search(parts[3])
    tot[m.group(1) if m else "(rest of LLVM)"] += size
print("total of the sized symbols: %d bytes" % allsz)
for k, v in tot.most_common(): print("RESULT | backend size | %s | %d bytes (%.1f MB)" % (k, v, v / 1e6))
'
echo "=================== done"
