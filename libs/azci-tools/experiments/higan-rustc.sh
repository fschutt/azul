#!/usr/bin/env bash
# higan-rustc.sh: the rustc.wasm and lld.wasm of the "Rust / WASI Lab" (higan-sakura.com/rust/wasm32) on the patched Wasmer.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/higan-rustc.sh' --artifacts 'azci-out/higan/*.tsv'
# STAGE=link   (default) download, hash, rustc -vV, backends, objects for x86_64 with both code generators, link with lld.wasm, run the ELF
# STAGE=proc   proc macros, build scripts and cargo on top of that
# Only data files and .wasm modules are fetched. They run inside the engine; nothing is installed or run on the host.
set -uo pipefail
STAGE="${STAGE:-link}"
T="${RUNNER_TEMP:-$HOME}/azci-higan"
OUT="$PWD/azci-out/higan"
mkdir -p "$T/dl" "$T/work" "$T/tmp" "$T/home" "$OUT"
B=https://jakku-sakura.com/rust
first() { head -n "${1:-1}" | tr '\n' ' ' | cut -c1-300; }
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
export WASMER_DIR="$T/home"

if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
  W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
else
  get "$T/dl/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
  mkdir -p "$T/wasmer" && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/wasmer"; W="$T/wasmer/bin/wasmer"
fi
"$W" --version
echo "cpu flags (a subset of /proc/cpuinfo): $(grep -m1 '^flags' /proc/cpuinfo | tr ' ' '\n' | grep -E '^(sse4_1|sse4_2|avx|avx2|fma|bmi1|bmi2|avx512[a-z0-9_]*|amx[a-z_]*|avx_vnni|erms|fsrm|vaes|sha_ni|cet|ibt|shstk|user_shstk|movdir64b|waitpkg)$' | sort -u | tr '\n' ' ')"
HAS512="$(grep -m1 '^flags' /proc/cpuinfo | tr ' ' '\n' | grep -qx avx512f && echo avx512 || echo no-avx512)"
echo "AVX-512 on this runner: $HAS512"
unset GH_TOKEN GITHUB_TOKEN # the token is not for foreign code

echo "=================== 1. the files the page loads (sizes and sha256)"
if [ ! -s "$T/dl/files.tsv" ]; then
python3 -I - "$B" "$T/dl" <<'PY'
import hashlib, json, os, sys, urllib.request, concurrent.futures as cf
base, dl = sys.argv[1], sys.argv[2]
def fetch(url):
    for attempt in range(6):
        try:
            return urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "azci-ingest"}), timeout=120)
        except Exception as e:
            err = e
    raise err
sysm = json.load(fetch(f"{base}/sysroot/manifest.json?v=13"))
linkm = json.load(fetch(f"{base}/linker/manifest.json"))
jobs = [("rustc.wasm", f"{base}/rustc.wasm?v=6", "rustc.wasm", None)]
skip64 = os.environ.get("SKIP_WASM64") == "1"
for f in sysm["files"]:
    if skip64 and "wasm64-wasip1" in f["path"]: continue
    if os.environ.get("ONLY_X86") == "1" and "rustlib/" in f["path"] and "x86_64-unknown-linux-gnu" not in f["path"] and "wasm32-wasip1" not in f["path"]: continue
    jobs.append((f"sysroot/{f['path']}", f"{base}/sysroot/{f['path']}", f"sysroot/{f['path']}", f["size"]))
for f in linkm["files"]: jobs.append((f"linker/{f['path']}", f"{base}/linker/{f['path']}", f"linker/{f['path']}", f["size"]))
for extra in ["linker/clang.wasm", "linker/lld-llvm.wasm", "linker/wasm64-wasip1.json", "linker/wasi/crt1-command.o", "linker/wasi/alloc-shim.o", "linker/wasi/libc.a"]:
    jobs.append((extra, f"{base}/{extra}", extra, None))
def one(job):
    name, url, rel, want = job
    dest = os.path.join(dl, rel); os.makedirs(os.path.dirname(dest) or ".", exist_ok=True)
    h = hashlib.sha256(); n = 0
    r = fetch(url)
    with open(dest, "wb") as out:
        while True:
            b = r.read(1 << 20)
            if not b: break
            out.write(b); h.update(b); n += len(b)
    return name, n, h.hexdigest(), want, r.headers.get("content-encoding", "")
rows = []
with cf.ThreadPoolExecutor(4) as ex:
    for name, n, sha, want, enc in ex.map(one, jobs):
        rows.append((name, n, sha, "" if want is None else ("ok" if want == n else f"MANIFEST SAYS {want}"), enc))
rows.sort()
with open(os.path.join(dl, "files.tsv"), "w") as f:
    for r in rows: f.write("\t".join(map(str, r)) + "\n")
print("compiler_size in the manifest:", sysm.get("compiler_size"))
PY
fi
cp "$T/dl/files.tsv" "$OUT/files.tsv"
echo "files: $(wc -l < "$T/dl/files.tsv"), bytes: $(awk -F'\t' '{s+=$2} END{print s}' "$T/dl/files.tsv"), size mismatches: $(awk -F'\t' '$4 ~ /MANIFEST/' "$T/dl/files.tsv" | wc -l), served encoded: $(awk -F'\t' '$5 != ""' "$T/dl/files.tsv" | wc -l)"
echo "sha256 of the sorted list (name, size, sha256): $(cut -f1-3 "$T/dl/files.tsv" | sha256sum | cut -c1-64)"
grep -v '^sysroot/' "$T/dl/files.tsv" | awk -F'\t' '{printf "  %-34s %12d  %s\n", $1, $2, $3}'
echo "largest of the sysroot:"; grep '^sysroot/' "$T/dl/files.tsv" | sort -t$'\t' -k2 -n -r | head -n 6 | awk -F'\t' '{printf "  %-100s %12d  %s\n", $1, $2, $3}'
echo "sysroot targets: $(ls "$T/dl/sysroot/lib/rustlib" | tr '\n' ' ')"

R="$T/dl/rustc.wasm"
SYS="$T/dl/sysroot"
hr() { # the compiler: hr [--volume ...] -- rustc args
  local vols=()
  while [ "$1" != "--" ]; do vols+=("$1"); shift; done; shift
  timeout "${HR_TIMEOUT:-1500}" "$W" run --cranelift --stack-size 33554432 "$R" --volume "$SYS:/sysroot" --volume "$T/work:/work" --volume "$T/tmp:/tmp" \
    "${vols[@]}" --env RUST_BACKTRACE=0 --env TMPDIR=/tmp -- "$@"
}
timed() { local s=$SECONDS; "$@"; local c=$?; echo "[took $((SECONDS - s)) s]"; return $c; }

echo "=================== 3. rustc -vV, targets, backends"
timed hr -- -vV 2>&1 | tail -n 14
n=$(hr -- --print target-list 2>/dev/null | wc -l)
echo "RESULT | higan rustc | --print target-list | $n targets | x86_64-unknown-linux-gnu: $(hr -- --print target-list 2>/dev/null | grep -cx x86_64-unknown-linux-gnu), aarch64-unknown-linux-gnu: $(hr -- --print target-list 2>/dev/null | grep -cx aarch64-unknown-linux-gnu)"
for tr in wasm32-wasip1 wasm64-wasip1 x86_64-unknown-linux-gnu i686-unknown-linux-gnu aarch64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin x86_64-pc-windows-msvc riscv64gc-unknown-linux-gnu armv7-unknown-linux-gnueabihf powerpc64le-unknown-linux-gnu; do
  out="$(hr -- --print target-cpus --target "$tr" 2>&1 | first 2)"
  case "$out" in *"Available CPUs"*) echo "RESULT | higan rustc | LLVM backend for $tr | yes |";; *) echo "RESULT | higan rustc | LLVM backend for $tr | NO | $out";; esac
done
out="$(hr -- -Zunstable-options -Zcodegen-backend=cranelift --print target-cpus --target x86_64-unknown-linux-gnu 2>&1 | first 3)"
echo "RESULT | higan rustc | -Zcodegen-backend=cranelift --print target-cpus x86_64 | info | $out"
hr -- -Zhelp 2>&1 | grep -E 'codegen-backend|print-link-args|threads' | head -n 6

echo "=================== objects for x86_64 and aarch64"
cat > "$T/work/hello.rs" <<'RS'
fn main() {
    println!("hello from the wasm rustc");
}
RS
cat > "$T/work/std_use.rs" <<'RS'
use std::collections::HashMap;
fn main() {
    let mut m = HashMap::new();
    for i in 0..1000u64 { m.insert(i, i * i); }
    let h = std::thread::spawn(|| (0..100u64).sum::<u64>());
    let t: u64 = m.values().sum();
    println!("hashmap {} thread {} args {}", t, h.join().unwrap(), std::env::args().count());
}
RS
printf '#![no_std]\n#![crate_type = "lib"]\n#[no_mangle]\npub extern "C" fn add(a: u32, b: u32) -> u32 { a.wrapping_add(b) }\n' > "$T/work/tiny.rs"
emit() { # <name> <source> <backend flag or ""> [target]
  local name="$1" src="$2" be="$3" tr="${4:-x86_64-unknown-linux-gnu}"
  rm -f "$T/work/$name.o" 2>/dev/null || true
  local s=$SECONDS
  out="$(hr -- /work/$src --sysroot /sysroot --target "$tr" --edition 2024 --crate-type bin --emit=obj -C codegen-units=1 -C opt-level=1 -C debuginfo=0 $be -o "/work/$name.o" 2>&1 | first 4)"
  if [ -s "$T/work/$name.o" ]; then
    echo "RESULT | higan rustc | --emit=obj $src $tr ${be:-llvm} | ok | $(file -b "$T/work/$name.o" | cut -c1-110); $((SECONDS - s)) s, $(stat -c %s "$T/work/$name.o") bytes"
  else
    echo "RESULT | higan rustc | --emit=obj $src $tr ${be:-llvm} | FAIL | $out"
  fi
}
emit hello-llvm hello.rs ""
emit hello-clif hello.rs "-Zcodegen-backend=cranelift"
emit std-llvm std_use.rs ""
emit std-clif std_use.rs "-Zcodegen-backend=cranelift"
for tr in aarch64-unknown-linux-gnu riscv64gc-unknown-linux-gnu; do
  for be in "" "-Zcodegen-backend=cranelift"; do
    out="$(hr -- /work/tiny.rs --sysroot /sysroot --target "$tr" --emit=obj --crate-type lib -C opt-level=1 $be -o "/work/tiny-$tr.o" 2>&1 | first 3)"
    if [ -s "$T/work/tiny-$tr.o" ]; then echo "RESULT | higan rustc | --emit=obj tiny.rs $tr ${be:-llvm} | ok | $(file -b "$T/work/tiny-$tr.o" | cut -c1-100)"; rm -f "$T/work/tiny-$tr.o"
    else echo "RESULT | higan rustc | --emit=obj tiny.rs $tr ${be:-llvm} | FAIL | $out"; fi
  done
done

echo "=================== link with lld.wasm"
LL="$T/dl/linker/lld.wasm"
L="$T/dl/linker"
lldrun() { timeout 900 "$W" run --cranelift "$LL" --volume "$SYS:/sysroot" --volume "$L:/link" --volume "$T/work:/work" -- "$@"; }
lldrun -flavor gnu --version 2>&1 | head -n 3
lldrun -flavor gnu --help 2>&1 | head -n 3
# the exact link line of rustc: --print link-args stops at the linker that cannot start in here
hr -- /work/hello.rs --sysroot /sysroot --target x86_64-unknown-linux-gnu --edition 2024 -C opt-level=1 -C debuginfo=0 -Zcodegen-backend=cranelift --print link-args -o /work/hello-bin >"$T/work/linkline.txt" 2>&1
grep -c . "$T/work/linkline.txt" | sed 's/^/link line printed, lines: /'
grep -E 'rlib|\.o"' "$T/work/linkline.txt" | head -n 3 | cut -c1-400
python3 -I - "$T/work/linkline.txt" "$T/work/rlibs.txt" <<'PY'
import re, sys
text = open(sys.argv[1], errors="replace").read()
libs = []
for m in re.finditer(r'"([^"]*\.rlib)"', text):
    if m.group(1) not in libs: libs.append(m.group(1))
open(sys.argv[2], "w").write("\n".join(libs) + "\n")
print("rlibs on the link line:", len(libs))
PY
RLIBS=()
while read -r p; do [ -n "$p" ] && RLIBS+=("$p"); done < "$T/work/rlibs.txt"
if [ ${#RLIBS[@]} -eq 0 ]; then
  # fall back: the std rlibs of the sysroot that rustc links into every binary
  for n in std panic_unwind unwind addr2line gimli object memchr miniz_oxide adler2 rustc_demangle hashbrown alloc core compiler_builtins libc cfg_if rustc_std_workspace_alloc rustc_std_workspace_core std_detect; do
    for f in "$SYS"/lib/rustlib/x86_64-unknown-linux-gnu/lib/lib${n}-*.rlib; do [ -f "$f" ] && RLIBS+=("/sysroot/lib/rustlib/x86_64-unknown-linux-gnu/lib/$(basename "$f")"); done
  done
  echo "fallback rlib list: ${#RLIBS[@]}"
fi
OBJECTS() { # <base>: the object of the crate and the allocator shim object that rustc leaves next to it
  local base="$1" f
  [ -s "$T/work/$base.o" ] && echo "/work/$base.o"
  for f in "$T/work/$base".*.rcgu.o; do [ -s "$f" ] && echo "/work/$(basename "$f")"; done
}
linkit() { # <name> <base of the objects>: a static glibc link with the bundle of the page
  local name="$1" base="$2" s=$SECONDS objs=()
  while read -r o; do [ -n "$o" ] && objs+=("$o"); done < <(OBJECTS "$base")
  rm -f "$T/work/$name" 2>/dev/null || true
  out="$(lldrun -flavor gnu -m elf_x86_64 -static --eh-frame-hdr -z noexecstack --gc-sections -o "/work/$name" /link/crt1.o /link/crti.o "${objs[@]}" "${RLIBS[@]}" \
      --start-group /link/libc.a /link/libm-2.44.a /link/libgcc.a /link/libgcc_eh.a --end-group /link/crtn.o 2>&1 | first 6)"
  local took=$((SECONDS - s))
  if [ -s "$T/work/$name" ]; then
    chmod +x "$T/work/$name"
    echo "RESULT | higan lld.wasm | link ${objs[*]} | ok | $(file -b "$T/work/$name" | cut -c1-120); $took s, $(stat -c %s "$T/work/$name") bytes"
    local run; run="$(cd "$T/work" && timeout 30 ./"$name" 2>&1 | first 3)"
    echo "RESULT | higan ELF | run $name natively on $(uname -m) | $(case "$run" in *"hello from"*|*hashmap*) echo ok;; *) echo FAIL;; esac) | $run"
  else
    echo "RESULT | higan lld.wasm | link ${objs[*]} | FAIL | $out"
  fi
}
for o in hello-clif std-clif; do linkit "$o.elf" "$o"; done
echo "--- the same link with the native linkers, for the time"
mapped=(); for p in "${RLIBS[@]}"; do mapped+=("${p/#\/sysroot/$SYS}"); done
nobjs=(); while read -r o; do [ -n "$o" ] && nobjs+=("${o/#\/work/$T/work}"); done < <(OBJECTS hello-clif)
for nl in ld ld.lld; do
  command -v "$nl" >/dev/null 2>&1 || { echo "RESULT | native $nl | link hello-clif | not installed on the runner |"; continue; }
  s=$(date +%s.%N)
  "$nl" -m elf_x86_64 -static --eh-frame-hdr -z noexecstack --gc-sections -o "$T/work/hello-native-$nl.elf" "$L/crt1.o" "$L/crti.o" "${nobjs[@]}" "${mapped[@]}" \
    --start-group "$L/libc.a" "$L/libm-2.44.a" "$L/libgcc.a" "$L/libgcc_eh.a" --end-group "$L/crtn.o" 2>&1 | head -n 3
  e=$(date +%s.%N)
  echo "RESULT | native $nl ($($nl --version | head -n 1 | cut -c1-60)) | link hello-clif | $([ -s "$T/work/hello-native-$nl.elf" ] && echo ok || echo FAIL) | $(python3 -c "print(round($e-$s,2))") s; run: $(chmod +x "$T/work/hello-native-$nl.elf" 2>/dev/null; timeout 20 "$T/work/hello-native-$nl.elf" 2>&1 | head -n 1)"
done
echo "=================== why do the linked ELFs dump core?"
sudo apt-get install -y -qq gdb strace >/dev/null 2>&1 || true
D="$T/work/diag"; mkdir -p "$D"
E="$T/work/hello-clif.elf"
readelf -hW "$E" | grep -E 'Type|Machine|Entry' | tr -s ' ' | tr '\n' ';'; echo
readelf -lW "$E" | grep -E 'LOAD|TLS|PHDR|GNU_|INTERP|DYNAMIC' | tr -s ' ' | head -n 12
echo "symbols of the object: $(nm "$T/work/hello-clif.o" | grep -E ' [TtU] (main|_start|__libc_start_main)$' | tr '\n' ' ')"
echo "bundle libc: $(strings -a "$L/libc.a" 2>/dev/null | grep -m2 -E 'GNU C Library|release version' | tr '\n' ' ')"
echo "bundle libc members: $(ar t "$L/libc.a" | wc -l); runner glibc: $(ldd --version | head -n 1); cpu: $(grep -m1 -o -w -E 'avx512f|avx2' /proc/cpuinfo | sort -u | tr '\n' ' ')"
echo "--- instruction sets inside the bundle's glibc (AVX-512, mask registers, AMX, APX; (bad) = the disassembler does not know it)"
for a in libc.a libm-2.44.a libgcc.a libgcc_eh.a; do
  objdump -d --no-show-raw-insn "$L/$a" 2>/dev/null | awk -v A="$a" '
    /^[^ ]+\.o:  *file format/ { m = $1 }
    /^[ ]+[0-9a-f]+:/ {
      if ($0 ~ /%zmm|%k[0-7]|vpxord|vmovdqu(8|16|32|64)|%tmm|%r(1[6-9]|2[0-9]|3[01])/) { z[m]++ }
      if ($0 ~ /\(bad\)/) { b[m]++ }
    }
    END { n = 0; for (k in z) n++; nb = 0; for (k in b) nb++; printf "  %s: %d members with AVX-512/APX/AMX, %d members with (bad)\n", A, n, nb;
          for (k in z) if (k !~ /evex|avx512|skx|knl|512/) printf "    non-multiarch member with AVX-512 code: %s (%d)\n", k, z[k] }' | head -n 14
done
for f in crt1.o crti.o crtn.o; do echo "  $f: $(objdump -d --no-show-raw-insn "$L/$f" 2>/dev/null | grep -cE '%zmm|%k[0-7]|\(bad\)') odd instructions"; done
echo "--- the lld.wasm ELFs and the native-ld ELF, 30 runs each: exit codes (139 = SIGSEGV, 132 = SIGILL, 134 = SIGABRT)"
for e in hello-clif.elf std-clif.elf hello-native-ld.elf; do
  codes=""; for i in $(seq 1 30); do (cd "$T/work" && ./"$e" >/dev/null 2>&1); codes="$codes $?"; done
  echo "RESULT | higan ELF | $e, 30 runs, exit codes | $(echo $codes | tr ' ' '\n' | sort | uniq -c | tr '\n' ' ') | $HAS512"
done
for e in "$D/hello-system.elf" "$D/c-system.elf" "$D/c-bundle.elf"; do
  [ -f "$e" ] || continue
  codes=""; for i in $(seq 1 10); do "$e" >/dev/null 2>&1; codes="$codes $?"; done
  echo "RESULT | control ELF | $(basename "$e"), 10 runs, exit codes | $(echo $codes | tr ' ' '\n' | sort | uniq -c | tr '\n' ' ') | $HAS512"
done
echo "--- the Cranelift objects against a musl of the distribution (plain x86-64, no AVX-512), static"
sudo apt-get install -y -qq musl-dev musl-tools >/dev/null 2>&1 || echo "musl not installed"
MU="$(dirname "$(find /usr/lib /usr/local -name libc.a -path '*musl*' 2>/dev/null | head -n 1)")"
if [ -f "$MU/libc.a" ]; then
  ld -m elf_x86_64 -static --gc-sections -o "$D/hello-musl.elf" "$MU/crt1.o" "$MU/crti.o" "${nobjs[@]}" --start-group "${mapped[@]}" "$MU/libc.a" "$(gcc -print-file-name=libgcc.a)" "$(gcc -print-file-name=libgcc_eh.a)" --end-group "$MU/crtn.o" 2>&1 | grep -o "undefined reference to .*" | sort | uniq -c | sort -rn | head -n 12 | cut -c1-200
  if [ -f "$D/hello-musl.elf" ]; then
    chmod +x "$D/hello-musl.elf"
    echo "RESULT | control ELF | hello-musl.elf (Cranelift objects, std built for gnu, musl libc.a $MU) | $(timeout 20 "$D/hello-musl.elf" 2>&1 | head -n 1) | $HAS512"
  else echo "RESULT | control ELF | hello-musl.elf | link FAILED (the std rlibs are built for gnu) |"; fi
fi
sudo dmesg 2>/dev/null | grep -iE 'segfault|trap|general protection|invalid opcode' | tail -n 6 | cut -c1-250
# the instruction that trapped: the kernel prints its address (ip:), find the function and the bytes
sudo dmesg 2>/dev/null | grep -E 'traps: .*invalid opcode' | tail -n 40 | sed -n 's/.*traps: \([^[]*\)\[.*ip:\([0-9a-f]*\) .*/\1 \2/p' | sort -u | while read -r nm ip; do
  for e in "$T/work/std-clif.elf" "$T/work/hello-clif.elf" "$T/work/hello-native-ld.elf"; do
    case "$(basename "$e")" in "$nm"*) ;; *) continue ;; esac
    [ -f "$e" ] || continue
    a=$((16#$ip))
    sym="$(nm -n "$e" 2>/dev/null | python3 -I -c 'import sys
a = int(sys.argv[1]); best = ""
for line in sys.stdin:
    p = line.split()
    if len(p) >= 3 and p[1] in "tTwW":
        if int(p[0], 16) <= a: best = p[2]
        else: break
print(best)' "$a")"
    echo "trap in $(basename "$e") at 0x$ip, function: $sym"
    objdump -d --start-address=$((a - 10)) --stop-address=$((a + 12)) "$e" 2>/dev/null | tail -n 6 | cut -c1-120
    echo "RESULT | higan ELF | $(basename "$e"): invalid opcode at 0x$ip in $sym | $(objdump -d --start-address=$a --stop-address=$((a + 8)) "$e" 2>/dev/null | tail -n 1 | cut -f3- | cut -c1-80) | $HAS512"
  done
done
echo "--- the same ELFs on emulated CPUs (qemu-user): Haswell has AVX2 but no AVX-512, Skylake-Server has AVX-512"
sudo apt-get install -y -qq qemu-user >/dev/null 2>&1 || echo "qemu-user not installed"
if command -v qemu-x86_64 >/dev/null; then
  for cpu in qemu64 Haswell Skylake-Server max; do
    for e in hello-clif.elf hello-native-ld.elf; do
      out="$(cd "$T/work" && timeout 60 qemu-x86_64 -cpu $cpu ./$e 2>&1 | grep -v "TCG doesn't support" | head -n 2 | tr '\n' ' ' | cut -c1-200)"
      echo "RESULT | higan ELF under qemu-user -cpu $cpu | $e | $(case "$out" in *"hello from"*) echo runs;; *) echo CRASH;; esac) | $out"
    done
  done
  out="$(cd "$D" && timeout 60 qemu-x86_64 -cpu Haswell ./c-system.elf 2>&1 | grep -v "TCG doesn't support" | head -n 2 | tr '\n' ' ' | cut -c1-200) rc=${PIPESTATUS[0]}"
  echo "RESULT | control | a C hello with the system glibc 2.39, qemu-user -cpu Haswell | $out |"
  out="$(cd "$D" && timeout 60 qemu-x86_64 -cpu Haswell ./c-bundle.elf 2>&1 | grep -v "TCG doesn't support" | head -n 2 | tr '\n' ' ' | cut -c1-200)"
  echo "RESULT | control | a C hello with the bundle glibc 2.44, qemu-user -cpu Haswell | $out |"
fi
echo "--- functions of the linked ELFs that hold AVX-512 code (zmm or mask registers), and the same for a C hello of the system glibc 2.39"
for e in "$T/work/hello-clif.elf" "$D/c-bundle.elf" "$D/c-system.elf"; do
  [ -f "$e" ] || continue
  echo "  $(basename "$e"): $(objdump -d --no-show-raw-insn "$e" 2>/dev/null | awk '/^[0-9a-f]+ <.*>:$/{fn=$2} /%zmm|%k[0-7]/{c[fn]++} END{n=0; for (f in c) n++; print n " functions with AVX-512"}')"
  objdump -d --no-show-raw-insn "$e" 2>/dev/null | awk '/^[0-9a-f]+ <.*>:$/{fn=$2} /%zmm|%k[0-7]/{c[fn]++} END{for (f in c) print c[f], f}' | grep -viE 'evex|avx512' | sort -rn | head -n 12 | sed 's/^/    non-IFUNC AVX-512 function: /'
done
echo "--- the instruction that stops the ELF on a CPU without AVX-512 (qemu-user -cpu max: AVX2, no AVX-512)"
if command -v qemu-x86_64 >/dev/null; then
  for e in "$T/work/hello-clif.elf" "$D/c-bundle.elf" "$D/c-system.elf" "$D/hello-system.elf"; do
    [ -f "$e" ] || continue
    (cd "$D" && timeout 60 qemu-x86_64 -cpu max -d int -D "$D/q.log" "$e" >/dev/null 2>&1; true)
    rip="$(grep -m1 -E '^RIP=' "$D/q.log" | sed -E 's/^RIP=([0-9a-f]+).*/\1/')"
    echo "RESULT | qemu-user -cpu max | $(basename "$e") | $(grep -c 'v=06' "$D/q.log") illegal-instruction events | first RIP=$rip: $([ -n "$rip" ] && objdump -d --no-show-raw-insn --start-address=0x$rip --stop-address=$(printf '0x%x' $((0x$rip + 12))) "$e" 2>/dev/null | tail -n 3 | tr '\n' ';' | tr -s ' ' | cut -c1-200); symbol: $([ -n "$rip" ] && nm -n "$e" 2>/dev/null | awk -v a="$((0x$rip))" 'BEGIN{best=""} { v=strtonum("0x"$1); if (v<=a) best=$3; else {print best; exit} }')"
  done
fi
echo "--- link with the modern lld of the bundle (lld-llvm.wasm 23.1.4, -flavor gnu) instead of lld.wasm 8.0.1"
LL2="$T/dl/linker/lld-llvm.wasm"
for base in hello-clif std-clif; do
  objs=(); while read -r o; do [ -n "$o" ] && objs+=("$o"); done < <(OBJECTS "$base")
  rm -f "$T/work/$base-lld23.elf" 2>/dev/null || true
  s=$SECONDS
  out="$(timeout 900 "$W" run --cranelift "$LL2" --volume "$SYS:/sysroot" --volume "$L:/link" --volume "$T/work:/work" -- -flavor gnu -m elf_x86_64 -static --eh-frame-hdr -z noexecstack --gc-sections -o /work/$base-lld23.elf /link/crt1.o /link/crti.o "${objs[@]}" "${RLIBS[@]}" --start-group /link/libc.a /link/libm-2.44.a /link/libgcc.a /link/libgcc_eh.a --end-group /link/crtn.o 2>&1 | head -n 4 | tr '\n' ' ' | cut -c1-300)"
  if [ -s "$T/work/$base-lld23.elf" ]; then chmod +x "$T/work/$base-lld23.elf"; echo "RESULT | higan lld-llvm.wasm 23.1.4 | link $base | ok | $(file -b "$T/work/$base-lld23.elf" | cut -c1-90); $((SECONDS - s)) s; run: $(cd "$T/work" && timeout 20 ./$base-lld23.elf 2>&1 | head -n 1)"
  else echo "RESULT | higan lld-llvm.wasm 23.1.4 | link $base | FAIL | $out"; fi
done
echo "--- gdb with address randomization left on"
(cd "$T/work" && ulimit -c 0; for i in 1 2 3; do gdb -q -batch -ex 'set disable-randomization off' -ex run -ex bt -ex 'info registers rip rsp' -ex 'x/6i $rip' ./hello-clif.elf 2>&1 | grep -v '^\[' | grep -vE 'No (stack|registers)|no registers' | head -n 14 | cut -c1-220; done)
echo "--- gdb on the lld.wasm ELF"
(cd "$T/work" && gdb -q -batch -ex run -ex bt -ex 'info registers rip rsp' -ex 'x/4i $rip' ./hello-clif.elf 2>&1 | grep -v '^\[' | tail -n 16 | cut -c1-200)
echo "--- strace of the lld.wasm ELF"
(cd "$T/work" && strace -f ./hello-clif.elf 2>&1 | tail -n 8 | cut -c1-200)
echo "--- control 1: a C object (native gcc) with the system glibc, static"
printf '#include <stdio.h>\nint main(void){puts("c hello");return 0;}\n' > "$D/c.c"
gcc -fcf-protection=none -fno-stack-protector -fno-pie -c -o "$D/c.o" "$D/c.c"
gcc -static -no-pie -o "$D/c-system.elf" "$D/c.o" 2>&1 | head -n 3
echo "RESULT | control | C object + system glibc static | $("$D/c-system.elf" 2>&1 | head -n 1) |"
echo "--- control 2: the same C object with the bundle crt1.o, libc.a (native ld)"
ld -m elf_x86_64 -static --eh-frame-hdr -o "$D/c-bundle.elf" "$L/crt1.o" "$L/crti.o" "$D/c.o" --start-group "$L/libc.a" "$L/libgcc.a" "$L/libgcc_eh.a" --end-group "$L/crtn.o" 2>&1 | head -n 3
echo "RESULT | control | C object + bundle glibc (native ld) | $("$D/c-bundle.elf" 2>&1 | head -n 1) |"
(cd "$D" && gdb -q -batch -ex run -ex bt -ex 'x/3i $rip' ./c-bundle.elf 2>&1 | grep -v '^\[' | tail -n 8 | cut -c1-200)
echo "--- control 3: the Rust objects of Cranelift with the system glibc and gcc as the linker"
gcc -static -no-pie -Wl,--gc-sections -o "$D/hello-system.elf" "${nobjs[@]}" -Wl,--start-group "${mapped[@]}" -Wl,--end-group -lpthread -ldl -lm 2>&1 | head -n 5 | cut -c1-200
echo "RESULT | control | Cranelift hello object + system glibc static | $("$D/hello-system.elf" 2>&1 | head -n 1) |"
echo "--- control 4: the bundle link with the system start files instead of crt1/crti/crtn of the bundle"
gcc -static -no-pie -nostdlib -o "$D/hello-mix.elf" /usr/lib/x86_64-linux-gnu/crt1.o /usr/lib/x86_64-linux-gnu/crti.o "${nobjs[@]}" -Wl,--start-group "${mapped[@]}" "$L/libc.a" "$L/libm-2.44.a" "$L/libgcc.a" "$L/libgcc_eh.a" -Wl,--end-group /usr/lib/x86_64-linux-gnu/crtn.o 2>&1 | head -n 4 | cut -c1-200
echo "RESULT | control | Cranelift hello object + bundle libs + system crt files | $("$D/hello-mix.elf" 2>&1 | head -n 1) |"
echo "=================== why is the object 'not writeable' when rustc drives the link? what the C library of the rustc says about a file it just made"
PERM="$T/work/perm"; mkdir -p "$PERM"
cat > "$PERM/perm.rs" <<'RS'
fn main() {
    std::fs::write("/work/perm/made-by-the-program.txt", b"x").unwrap();
    for p in ["/work/perm/made-by-the-program.txt", "/work/perm/perm.rs"] {
        let m = std::fs::metadata(p).unwrap();
        println!("{p}: readonly()={} len={} permissions={:?}", m.permissions().readonly(), m.len(), m.permissions());
    }
}
RS
out="$(hr -- /work/perm/perm.rs --sysroot /sysroot --crate-type bin --crate-name perm --edition 2024 --emit=obj -C codegen-units=1 -C opt-level=1 -C debuginfo=0 -o /work/perm/perm.o 2>&1 | head -n 5 | cut -c1-300)"
if [ -s "$PERM/perm.o" ]; then
  WRL=(); for f in "$SYS"/lib/rustlib/wasm32-wasip1/lib/*.rlib; do WRL+=("/sysroot/lib/rustlib/wasm32-wasip1/lib/$(basename "$f")"); done
  timeout 600 "$W" run --cranelift "$T/dl/linker/lld-llvm.wasm" --volume "$SYS:/sysroot" --volume "$T/dl/linker/wasi:/wasi" --volume "$T/work:/work" -- -flavor wasm --export=_start -z stack-size=1048576 --stack-first -L/wasi /wasi/crt1-command.o /work/perm/perm.o "${WRL[@]}" /wasi/alloc-shim.o /wasi/libc.a -o /work/perm/perm.wasm 2>&1 | head -n 4 | cut -c1-300
  echo "RESULT | higan libc | readonly() of a file the program made, under the patched Wasmer | $(timeout 60 "$W" run "$PERM/perm.wasm" --volume "$T/work:/work" 2>&1 | head -n 4 | tr '\n' ' ' | cut -c1-500)"
  # the same program from the official rustc 1.98.1 and its std for wasm32-wasip1 (wasi-libc of the Rust project)
  rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
  if RUSTUP_TOOLCHAIN=1.98.1 rustc --target wasm32-wasip1 -O -o "$PERM/perm-official.wasm" "$PERM/perm.rs" 2>/dev/null; then
    echo "RESULT | official rustc 1.98.1 std | readonly() of a file the program made, same Wasmer | $(timeout 60 "$W" run "$PERM/perm-official.wasm" --volume "$T/work:/work" 2>&1 | head -n 4 | tr '\n' ' ' | cut -c1-500)"
  else echo "RESULT | official rustc 1.98.1 std | perm.rs | FAIL |"; fi
  echo "RESULT | higan libc | the same under the stock Wasmer 7.6.0 | $(if [ -x "$T/wasmer/bin/wasmer" ]; then timeout 60 "$T/wasmer/bin/wasmer" run "$PERM/perm.wasm" --volume "$T/work:/work" 2>&1 | head -n 4 | tr '\n' ' ' | cut -c1-500; else echo not-downloaded; fi)"
else
  echo "RESULT | higan libc | perm.rs | FAIL | $out"
fi
echo "=================== the drivers (flavors) of the two lld modules: ELF (gnu), COFF (link), Mach-O (darwin), wasm"
for m in lld.wasm lld-llvm.wasm; do
  for fl in gnu link darwin wasm; do
    out="$(timeout 300 "$W" run --cranelift "$T/dl/linker/$m" -- -flavor $fl --version 2>&1 | head -n 2 | tr '\n' ' ' | cut -c1-160)"
    echo "RESULT | higan $m | -flavor $fl --version | info | $out"
  done
  echo "  $m: strings with 'Mach-O': $(grep -a -c 'Mach-O' "$T/dl/linker/$m"), 'COFF': $(grep -a -c 'COFF' "$T/dl/linker/$m"), '.pdb': $(grep -a -c '\.pdb' "$T/dl/linker/$m"), 'x86_64-apple': $(grep -a -c 'x86_64-apple' "$T/dl/linker/$m")"
done
if [ "$STAGE" = elf ]; then echo "=================== done (stage elf)"; exit 0; fi
echo "=================== the link line that rustc printed"
head -n 60 "$T/work/linkline.txt" | cut -c1-500
echo "=================== undefined symbols of the manual link of hello-clif.o"
lldrun -flavor gnu -m elf_x86_64 -static -o /work/probe.elf /link/crt1.o /link/crti.o /work/hello-clif.o "${RLIBS[@]}" --start-group /link/libc.a /link/libm-2.44.a /link/libgcc.a /link/libgcc_eh.a --end-group /link/crtn.o >"$T/work/probe.txt" 2>&1
grep -o 'undefined symbol: [^ ]*' "$T/work/probe.txt" | sort -u | head -n 20
ls -la "$T/work" | grep -E '\.o$' | awk '{print "  object: " $NF " " $5}'

echo "=================== rustc drives lld.wasm (the allocator shim and the exact link line come from rustc)"
X="$T/linkx"; mkdir -p "$X"; cp "$L"/*.a "$L"/*.o "$X/"; cp "$L/libm-2.44.a" "$X/libm.a"; cp "$LL" "$X/lld.wasm"
(cd "$X" && for n in gcc_s util rt pthread dl; do ar rc lib$n.a; done; ls | tr '\n' ' '; echo)
rdrive() { # <name> <source> [more rustc args]: a binary for x86_64 linked by rustc through lld.wasm
  local name="$1" src="$2"; shift 2
  rm -f "$T/work/$name" 2>/dev/null || true
  local s=$SECONDS out
  out="$(hr --volume "$X:/link" -- /work/$src --sysroot /sysroot --target x86_64-unknown-linux-gnu --edition 2024 -C opt-level=1 -C debuginfo=0 -C codegen-units=1 \
    -Zunstable-options -Zcodegen-backend=cranelift -C linker=/link/lld.wasm -C linker-flavor=ld -C link-self-contained=no \
    -Zpre-link-arg=-flavor -Zpre-link-arg=gnu -Zpre-link-arg=-static -Zpre-link-arg=/link/crt1.o -Zpre-link-arg=/link/crti.o \
    -C link-arg=-L/link -C link-arg=/link/crtn.o "$@" -o /work/$name 2>&1 | head -n 4 | cut -c1-300)"
  local took=$((SECONDS - s))
  if [ -s "$T/work/$name" ]; then
    chmod +x "$T/work/$name"
    echo "RESULT | higan rustc + lld.wasm | rustc links $src | ok | $(file -b "$T/work/$name" | cut -c1-110); $took s, $(stat -c %s "$T/work/$name") bytes"
    local run; run="$(cd "$T/work" && timeout 30 ./"$name" 2>&1 | head -n 3 | tr '\n' ' ')"
    echo "RESULT | higan ELF | run $name natively on $(uname -m) | $(case "$run" in *"hello from"*|*hashmap*) echo ok;; *) echo FAIL;; esac) | $run"
  else
    echo "RESULT | higan rustc + lld.wasm | rustc links $src | FAIL | $out"
  fi
}
mkdir -p "$T/work/rl1" "$T/work/rl2" "$T/work/rl3"
rdrive rl1/hello hello.rs
rdrive rl2/hello hello.rs --out-dir /work/rl2x
rdrive rl3/hello hello.rs -C save-temps
ls -la "$T/work/rl1" "$T/work/rl2" "$T/work/rl3" 2>/dev/null | awk '{print "  " $NF " " $5}' | head -n 14

echo "=================== 4. proc macros and build scripts"
PM="$T/work/pm"; mkdir -p "$PM"
cat > "$PM/mymacro.rs" <<'RS'
extern crate proc_macro;
use proc_macro::TokenStream;
#[proc_macro]
pub fn answer(_input: TokenStream) -> TokenStream {
    "42u32".parse().unwrap()
}
#[proc_macro_derive(Hello)]
pub fn derive_hello(input: TokenStream) -> TokenStream {
    let s = input.to_string();
    let name = s.split_whitespace().skip_while(|w| *w != "struct").nth(1).unwrap_or("X").trim_end_matches(';').to_string();
    format!("impl {name} {{ pub fn hello() -> &'static str {{ \"hello {name}\" }} }}").parse().unwrap()
}
RS
cat > "$PM/user.rs" <<'RS'
#[derive(mymacro::Hello)]
struct Foo;
fn main() {
    println!("{} {}", mymacro::answer!(), Foo::hello());
}
RS
out="$(hr -- /work/pm/mymacro.rs --sysroot /sysroot --crate-type proc-macro --crate-name mymacro --edition 2024 --emit=metadata -o /work/pm/libmymacro.rmeta 2>&1 | head -n 6 | cut -c1-300)"
echo "RESULT | higan rustc | proc-macro crate, --emit=metadata (host wasm32-wasip1) | $([ -s "$PM/libmymacro.rmeta" ] && echo ok || echo FAIL) | $out"
out="$(hr -- /work/pm/mymacro.rs --sysroot /sysroot --crate-type proc-macro --crate-name mymacro --edition 2024 --emit=obj -o /work/pm/mymacro.o 2>&1 | head -n 6 | cut -c1-300)"
echo "RESULT | higan rustc | proc-macro crate, --emit=obj | $([ -s "$PM/mymacro.o" ] && echo ok || echo FAIL) | $out"
out="$(hr -- /work/pm/user.rs --sysroot /sysroot --edition 2024 --extern mymacro=/work/pm/libmymacro.rmeta --emit=metadata -o /work/pm/user.rmeta 2>&1 | head -n 8 | cut -c1-300)"
echo "RESULT | higan rustc | use of a proc macro (expansion), --extern the rmeta | $([ -s "$PM/user.rmeta" ] && echo ok || echo FAIL) | $out"
# the same macro as a plain function-like use is the only way a proc macro runs: rustc loads it as a dynamic library

BS="$T/work/bs"; mkdir -p "$BS"
cat > "$BS/build.rs" <<'RS'
fn main() {
    println!("build script ran: {}", std::env::args().count());
}
RS
out="$(hr -- /work/bs/build.rs --sysroot /sysroot --crate-type bin --crate-name build_script_build --edition 2024 --emit=obj -C codegen-units=1 -C opt-level=1 -C debuginfo=0 -o /work/bs/build.o 2>&1 | head -n 6 | cut -c1-300)"
echo "RESULT | higan rustc | build script object for the host wasm32-wasip1 | $([ -s "$BS/build.o" ] && echo ok || echo FAIL) | $out"
if [ -s "$BS/build.o" ]; then
  WRL=(); for f in "$SYS"/lib/rustlib/wasm32-wasip1/lib/*.rlib; do WRL+=("/sysroot/lib/rustlib/wasm32-wasip1/lib/$(basename "$f")"); done
  out="$(timeout 600 "$W" run --cranelift "$T/dl/linker/lld-llvm.wasm" --volume "$SYS:/sysroot" --volume "$T/dl/linker/wasi:/wasi" --volume "$T/work:/work" -- -flavor wasm --export=_start -z stack-size=1048576 --stack-first -L/wasi /wasi/crt1-command.o /work/bs/build.o "${WRL[@]}" /wasi/alloc-shim.o /wasi/libc.a -o /work/bs/build.wasm 2>&1 | head -n 6 | cut -c1-300)"
  echo "RESULT | higan lld-llvm.wasm | link the build script (wasm-ld, the page's command) | $([ -s "$BS/build.wasm" ] && echo ok || echo FAIL) | $out"
  [ -s "$BS/build.wasm" ] && echo "RESULT | higan | run the build script under the patched Wasmer | $(timeout 60 "$W" run "$BS/build.wasm" 2>&1 | head -n 2 | tr '\n' ' ')"
fi
echo "=================== 5. cargo 0.99.0 of the store drives this rustc"
(cd "$T/dl" && mkdir -p cargo && cd cargo && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
CG="$T/dl/cargo/package"
CGW="$T/work/cg"; mkdir -p "$CGW/src"
printf '[package]\nname = "cg"\nversion = "0.1.0"\nedition = "2024"\n\n[workspace]\n' > "$CGW/Cargo.toml"
printf 'fn main() { println!("hello from cargo and the wasm rustc"); }\n' > "$CGW/src/main.rs"
cgrun() { # cargo arguments after --
  timeout 1200 "$W" run --cranelift --stack-size 33554432 "$CG/bin/cargo.wasm" --volume "$T/dl:/higan" --volume "$SYS:/sysroot" --volume "$L:/link" --volume "$X:/linkx" \
    --volume "$CGW:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    --env HOME=/home --env CARGO_HOME=/home/cargo --env TMPDIR=/tmp --env RUSTC=/higan/rustc.wasm --env CARGO_INCREMENTAL=0 --env RUST_BACKTRACE=0 --env RUSTC_BOOTSTRAP=1 -- "$@"
}
CGF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false
  --config 'build.rustflags=["--sysroot","/sysroot"]' --config 'host.rustflags=["--sysroot","/sysroot"]')
out="$(cgrun --version 2>&1 | head -n 2 | tr '\n' ' ')"
echo "RESULT | cargo of the store | --version | info | $out"
out="$(cgrun "${CGF[@]}" check --target x86_64-unknown-linux-gnu --manifest-path /work/Cargo.toml --target-dir /work/target 2>&1 | tail -n 8 | cut -c1-300)"
echo "RESULT | cargo of the store + higan rustc | cargo check --target x86_64-unknown-linux-gnu | $(echo "$out" | grep -q Finished && echo ok || echo FAIL) | $(echo "$out" | tr '\n' ' ' | cut -c1-600)"
out="$(cgrun "${CGF[@]}" check --target wasm32-wasip1 --manifest-path /work/Cargo.toml --target-dir /work/target-w 2>&1 | tail -n 6 | cut -c1-300)"
echo "RESULT | cargo of the store + higan rustc | cargo check --target wasm32-wasip1 | $(echo "$out" | grep -q Finished && echo ok || echo FAIL) | $(echo "$out" | tr '\n' ' ' | cut -c1-600)"
# a build for x86_64 with the settings that worked for rustc alone (cranelift, lld.wasm as the linker, the bundle of the page)
LINKFLAGS='"-Zunstable-options","-Zcodegen-backend=cranelift","-C","linker=/linkx/lld.wasm","-C","linker-flavor=ld","-C","link-self-contained=no","-Zpre-link-arg=-flavor","-Zpre-link-arg=gnu","-Zpre-link-arg=-static","-Zpre-link-arg=/linkx/crt1.o","-Zpre-link-arg=/linkx/crti.o","-C","link-arg=-L/linkx","-C","link-arg=/linkx/crtn.o"'
out="$(cgrun "${CGF[@]}" --config "target.x86_64-unknown-linux-gnu.rustflags=[\"--sysroot\",\"/sysroot\",$LINKFLAGS]" build --target x86_64-unknown-linux-gnu --manifest-path /work/Cargo.toml --target-dir /work/target-b 2>&1 | tail -n 8 | cut -c1-300)"
bin="$CGW/target-b/x86_64-unknown-linux-gnu/debug/cg"
echo "RESULT | cargo of the store + higan rustc + lld.wasm | cargo build --target x86_64-unknown-linux-gnu | $([ -s "$bin" ] && echo ok || echo FAIL) | $(echo "$out" | tr '\n' ' ' | cut -c1-600)"
[ -s "$bin" ] && { chmod +x "$bin"; echo "RESULT | higan ELF from cargo | run natively | $(timeout 20 "$bin" 2>&1 | head -n 1) |"; }
echo "=================== done (stage $STAGE)"
