#!/usr/bin/env bash
# wasm-codegen-bench.sh: where does the 3x of the wasm rustc come from: the code generator, the shared memory, or the missing SIMD?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/wasm-codegen-bench.sh'
# One Rust program (hash maps, B-trees, a pointer tree, sorts, strings, memcpy, a hash loop), built for the host and for wasm32-wasip1,
# wasm32-wasip1-threads (imported shared memory, like rustc.wasm) and wasm32-wasip1 with simd128. The program runs natively and on
# Wasmer with the Cranelift backend (the LLVM backend too if WASMER_LLVM points at a wasmer binary built with it). Median of 3 runs.
# Only the engine and the program run. No token reaches them. Nothing is kept.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-codegen"
mkdir -p "$T"/{dl,home,tmp,bench/src,out}
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
export WASMER_DIR="$T/home"
if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
  W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
else
  case "$(uname -m)" in aarch64) WA=aarch64;; *) WA=amd64;; esac
  get "$T/dl/wasmer.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-$WA.tar.gz"
  mkdir -p "$T/wasmer" && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/wasmer"; W="$T/wasmer/bin/wasmer"
fi
"$W" --version
echo "machine: $(uname -m), $(nproc) cpus, $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | xargs)"
rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 -t wasm32-wasip1-threads >/dev/null 2>&1
export RUSTUP_TOOLCHAIN=1.98.1
export RUSTC_BOOTSTRAP=1 # for the -Z flags of the ub variants
unset GH_TOKEN GITHUB_TOKEN
sudo apt-get install -y -qq time >/dev/null 2>&1

cat > "$T/bench/Cargo.toml" <<'EOF'
[package]
name = "cgbench"
version = "0.1.0"
edition = "2021"

[features]
tcache = []

[profile.release]
opt-level = 3
codegen-units = 1
panic = "abort"
EOF
cat > "$T/bench/src/main.rs" <<'EOF'
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

#[cfg(feature = "tcache")]
mod tc {
    // One thread only (this program has one): small blocks come from free lists per size class, without a lock and without an atomic.
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::UnsafeCell;
    struct State { free: [*mut u8; 32], bump: usize, end: usize }
    pub struct Tc(UnsafeCell<State>);
    unsafe impl Sync for Tc {}
    impl Tc { pub const fn new() -> Tc { Tc(UnsafeCell::new(State { free: [std::ptr::null_mut(); 32], bump: 0, end: 0 })) } }
    unsafe impl GlobalAlloc for Tc {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let s = &mut *self.0.get();
            if l.size() <= 512 && l.align() <= 16 {
                let c = (l.size().max(1) + 15) / 16 - 1;
                let p = s.free[c];
                if !p.is_null() { s.free[c] = *(p as *mut *mut u8); return p; }
                let sz = (c + 1) * 16;
                if s.bump + sz > s.end {
                    let chunk = System.alloc(Layout::from_size_align_unchecked(1 << 20, 16));
                    s.bump = chunk as usize; s.end = s.bump + (1 << 20);
                }
                let p = s.bump as *mut u8; s.bump += sz; return p;
            }
            System.alloc(l)
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            let s = &mut *self.0.get();
            if l.size() <= 512 && l.align() <= 16 {
                let c = (l.size().max(1) + 15) / 16 - 1;
                *(p as *mut *mut u8) = s.free[c]; s.free[c] = p;
            } else { System.dealloc(p, l) }
        }
    }
}
#[cfg(feature = "tcache")]
#[global_allocator]
static A: tc::Tc = tc::Tc::new();

fn rng(s: &mut u64) -> u64 { *s ^= *s << 13; *s ^= *s >> 7; *s ^= *s << 17; *s }

struct Node { key: u64, left: Option<Box<Node>>, right: Option<Box<Node>> }
fn insert(n: &mut Option<Box<Node>>, key: u64) {
    let mut cur = n;
    loop {
        match cur {
            None => { *cur = Some(Box::new(Node { key, left: None, right: None })); return; }
            Some(b) => { cur = if key < b.key { &mut b.left } else { &mut b.right }; }
        }
    }
}
fn sum(n: &Option<Box<Node>>) -> u64 { match n { None => 0, Some(b) => b.key.wrapping_add(sum(&b.left)).wrapping_add(sum(&b.right)) } }

fn bench<F: FnOnce() -> u64>(name: &str, f: F) {
    let t = Instant::now();
    let c = f();
    println!("BENCH {} {:.4} {}", name, t.elapsed().as_secs_f64(), c);
}

fn main() {
    bench("hashmap-big", || {
        let mut s = 88172645463325252u64;
        let mut m: HashMap<u64, u64> = HashMap::new();
        let mut keys = Vec::new();
        for i in 0..1_000_000u64 { let k = rng(&mut s); keys.push(k); m.insert(k, i); }
        let mut c = 0u64;
        for _ in 0..4_000_000 { let k = keys[(rng(&mut s) % keys.len() as u64) as usize]; c = c.wrapping_add(*m.get(&k).unwrap()); }
        c
    });
    bench("hashmap-small", || {
        let mut s = 1234567u64;
        let mut m: HashMap<u64, u64> = HashMap::new();
        for i in 0..1024u64 { m.insert(i * 7919, i); }
        let mut c = 0u64;
        for _ in 0..20_000_000 { if let Some(v) = m.get(&((rng(&mut s) % 1024) * 7919)) { c = c.wrapping_add(*v); } }
        c
    });
    bench("btree", || {
        let mut s = 99u64;
        let mut m: BTreeMap<u64, u64> = BTreeMap::new();
        let mut keys = Vec::new();
        for i in 0..500_000u64 { let k = rng(&mut s); keys.push(k); m.insert(k, i); }
        let mut c = 0u64;
        for _ in 0..2_000_000 { let k = keys[(rng(&mut s) % keys.len() as u64) as usize]; c = c.wrapping_add(*m.get(&k).unwrap()); }
        c
    });
    bench("pointer-tree", || {
        let mut s = 4242u64;
        let mut root: Option<Box<Node>> = None;
        for _ in 0..600_000 { insert(&mut root, rng(&mut s)); }
        sum(&root)
    });
    bench("sort-u64", || {
        let mut s = 7u64;
        let mut v: Vec<u64> = (0..3_000_000).map(|_| rng(&mut s)).collect();
        v.sort_unstable();
        v[v.len() / 2] ^ v[17]
    });
    bench("sort-strings", || {
        let mut s = 31u64;
        let mut v: Vec<String> = (0..300_000).map(|_| format!("item-{:x}-{}", rng(&mut s), rng(&mut s) % 977)).collect();
        v.sort();
        v[0].len() as u64 + v[v.len() - 1].len() as u64
    });
    bench("strings", || {
        let mut out = String::new();
        let mut c = 0u64;
        for i in 0..1_000_000u64 { out.clear(); out.push_str(&format!("{}:{}", i, i * 31)); c = c.wrapping_add(out.len() as u64 + out.parse::<u64>().unwrap_or(1)); }
        c
    });
    bench("hash-loop", || {
        let buf: Vec<u8> = (0..64u32 << 20).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        let mut h = 0xcbf29ce484222325u64;
        for _ in 0..3 { for b in &buf { h = (h ^ *b as u64).wrapping_mul(0x100000001b3); } }
        h
    });
    bench("memcpy", || {
        let a: Vec<u8> = (0..32usize << 20).map(|i| i as u8).collect();
        let mut c = 0u64;
        for i in 0..40 { let b = a.clone(); c = c.wrapping_add(b[i * 1000] as u64 + b.len() as u64); }
        c
    });
    bench("float-loop", || {
        let mut x = 0.0f64; let mut y = 1.0f64;
        for i in 0..60_000_000u64 { x += (y * 1.0000001).sqrt() * 0.5; y = y * 0.9999999 + (i & 7) as f64 * 1e-9; }
        (x + y) as u64
    });
}
EOF

echo "=================== builds"
cd "$T/bench"
build() { # name target rustflags [features]
  local name="$1" target="$2" flags="$3" feat="${4:-}"
  if [ "$target" = host ]; then
    RUSTFLAGS="$flags" cargo build --release ${feat:+--features $feat} --target-dir "target-$name" 2>&1 | grep -E '^error' | head -n 4
    cp "target-$name/release/cgbench" "$T/out/$name"
  else
    RUSTFLAGS="$flags" cargo build --release ${feat:+--features $feat} --target "$target" --target-dir "target-$name" 2>&1 | grep -E '^error|warning: unused' | head -n 3
    cp "target-$name/$target/release/cgbench.wasm" "$T/out/$name.wasm" 2>/dev/null
  fi
  ls -l "$T/out/" | grep -E " $name(\.wasm)?\$" | awk '{print "  " $NF " " $5 " bytes"}'
}
build native host ""
build wasm wasm32-wasip1 ""
build wasm-threads wasm32-wasip1-threads "-C link-arg=--max-memory=2147483648"
build wasm-simd wasm32-wasip1 "-C target-feature=+simd128"
build native-ub host "-Zub-checks=yes"
build wasm-ub wasm32-wasip1 "-Zub-checks=yes"
build wasm-threads-ub wasm32-wasip1-threads "-C link-arg=--max-memory=2147483648 -Zub-checks=yes"
build native-dbg host "-Cdebug-assertions=yes -Coverflow-checks=yes"
build wasm-threads-dbg wasm32-wasip1-threads "-C link-arg=--max-memory=2147483648 -Cdebug-assertions=yes -Coverflow-checks=yes"
build native-tc host "" tcache
build wasm-tc wasm32-wasip1 "" tcache
build wasm-threads-tc wasm32-wasip1-threads "-C link-arg=--max-memory=2147483648" tcache
for f in "$T"/out/*.wasm; do echo "--- $(basename "$f")"; python3 -I "$HERE/wasm-sections.py" "$f" | grep -E 'memory import|imports from|target features' | head -n 5; done

echo "=================== runs (3 each; the first wasm run also compiles the module, it is not counted)"
runit() { # label cmd...
  local label="$1"; shift
  "$@" > /dev/null 2>&1 || true  # warm: the engine compiles the module once
  for i in 1 2 3; do
    ( /usr/bin/time -f "TIME %e %U %M" "$@" 2>&1 ) | sed "s/^/$label /" >> "$T/runs.txt"
  done
}
: > "$T/runs.txt"
runit native "$T/out/native"
runit cranelift "$W" run --cranelift "$T/out/wasm.wasm"
runit cranelift-threads "$W" run --cranelift "$T/out/wasm-threads.wasm"
runit cranelift-simd "$W" run --cranelift "$T/out/wasm-simd.wasm"
runit native-ub "$T/out/native-ub"
runit cranelift-ub "$W" run --cranelift "$T/out/wasm-ub.wasm"
runit cranelift-threads-ub "$W" run --cranelift "$T/out/wasm-threads-ub.wasm"
runit native-dbg "$T/out/native-dbg"
runit cranelift-threads-dbg "$W" run --cranelift "$T/out/wasm-threads-dbg.wasm"
runit native-tc "$T/out/native-tc"
runit cranelift-tc "$W" run --cranelift "$T/out/wasm-tc.wasm"
runit cranelift-threads-tc "$W" run --cranelift "$T/out/wasm-threads-tc.wasm"
if [ -n "${WASMER_LLVM:-}" ] && [ -x "$WASMER_LLVM" ]; then
  runit llvm "$WASMER_LLVM" run --llvm "$T/out/wasm.wasm"
  runit llvm-threads "$WASMER_LLVM" run --llvm "$T/out/wasm-threads.wasm"
  runit llvm-simd "$WASMER_LLVM" run --llvm "$T/out/wasm-simd.wasm"
fi
python3 -I - "$T/runs.txt" <<'PYX'
import sys, statistics
rows = {}
order = []
tot = {}
for line in open(sys.argv[1], errors="replace"):
    p = line.split()
    if len(p) >= 4 and p[1] == "BENCH":
        lab, name, secs = p[0], p[2], float(p[3])
        rows.setdefault(name, {}).setdefault(lab, []).append(secs)
        if name not in order: order.append(name)
    elif len(p) >= 5 and p[1] == "TIME":
        tot.setdefault(p[0], []).append((float(p[2]), float(p[3]), int(p[4]) // 1024))
labs = []
for l in ["native", "native-ub", "native-dbg", "native-tc", "cranelift", "cranelift-ub", "cranelift-tc", "cranelift-threads", "cranelift-threads-ub", "cranelift-threads-dbg", "cranelift-threads-tc", "cranelift-simd", "llvm", "llvm-threads", "llvm-simd"]:
    if any(l in r for r in rows.values()): labs.append(l)
print("RESULT | codegen | benchmark | " + " | ".join(labs) + " | seconds, median of 3; ratio to native in brackets")
for n in order:
    base = statistics.median(rows[n].get("native", [0]))
    cells = []
    for l in labs:
        v = rows[n].get(l)
        if not v: cells.append("-"); continue
        m = statistics.median(v)
        cells.append("%.3f (%.2fx)" % (m, m / base if base else 0))
    print("RESULT | codegen | %-14s | %s" % (n, " | ".join(cells)))
sums = {l: sum(statistics.median(rows[n].get(l, [0])) for n in order) for l in labs}
print("RESULT | codegen | %-14s | %s" % ("sum", " | ".join("%.3f (%.2fx)" % (sums[l], sums[l] / sums["native"]) for l in labs)))
for l in labs:
    if l in tot:
        w = sorted(x[0] for x in tot[l])[len(tot[l]) // 2]; mb = max(x[2] for x in tot[l])
        print("RESULT | codegen | process %-18s | wall median %.2f s, peak %d MB" % (l, w, mb))
PYX
echo "=================== done"
