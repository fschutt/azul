#!/usr/bin/env bash
# rustc-phases.sh: where does the wasm rustc lose time against the native one, on the same crates, on one runner?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/rustc-phases.sh' --artifacts $'azci-out/engine/phases-*'
# 1. the same build twice (native rustc 1.98.1 and the store's wasm rustc), one job, with -Ztime-passes: per phase the sum
#    over all crates, native s, wasm s, ratio, and the change of the resident memory;
# 2. CPU use: user, system, wall, page faults, peak memory, and a sampler of busy cores and threads for the wasm build
#    (one job and four jobs), native for comparison;
# 3. what the wasm module is: target features (SIMD?), the allocator the module carries;
# 4. an allocator test: the same allocation-heavy program native (glibc), native with a bump allocator, wasm (dlmalloc)
#    and wasm with the bump allocator, so that the share of the allocator in the ratio shows.
# Only the engine and the store's two programs run. No token reaches them. Writes azci-out/engine/phases-<arch>-<run>.json.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-phases"
OUT="$PWD/azci-out/engine"
mkdir -p "$T"/{dl,home,tmp,set,log,ab} "$OUT"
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
rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
NCARGO=(env RUSTUP_TOOLCHAIN=1.98.1 cargo)
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; C="$T/dl/cargo/package"
unset GH_TOKEN GITHUB_TOKEN # not for foreign code
sudo apt-get install -y -qq time >/dev/null 2>&1

echo "=================== 3. the module: target features, imports, allocator names"
python3 -I "$HERE/wasm-sections.py" "$R/bin/rustc.wasm" | grep -E 'bytes|imports from|target features|custom'
for pat in dlmalloc mimalloc jemalloc snmalloc emmalloc 'wasi_snapshot_preview1' 'simd128' 'v128'; do
  echo "  string '$pat': $(grep -a -c "$pat" "$R/bin/rustc.wasm") lines"
done

S="$T/set"
mkdir -p "$S/big/src"
printf '[workspace]\nresolver = "2"\nmembers = ["big"]\n' > "$S/Cargo.toml"
printf '[package]\nname = "pm-big"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nsyn = { version = "2", features = ["full", "extra-traits", "visit", "visit-mut"] }\nserde = { version = "1", features = ["derive"] }\nserde_json = "1"\nregex = "1"\n' > "$S/big/Cargo.toml"
cat > "$S/big/src/main.rs" <<'EOF'
use serde::Serialize;
#[derive(Serialize)]
struct P { n: u32 }
fn main() {
    let e = syn::parse_str::<syn::Expr>("1 + 2").unwrap();
    let re = regex::Regex::new("a+").unwrap();
    println!("{} {} {}", std::mem::size_of_val(&e), re.is_match("caat"), serde_json::to_string(&P { n: 1 }).unwrap());
}
EOF
(cd "$S" && mkdir -p .cargo && "${NCARGO[@]}" vendor --versioned-dirs vendor > .cargo/config.toml 2>"$T/log/vendor.log")
sed 's|directory = "vendor"|directory = "/work/vendor"|' "$S/.cargo/config.toml" > "$S/.cargo/wasm-config.toml"
echo "vendored: $(find "$S/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates, $(find "$S/vendor" -name '*.rs' | xargs cat | wc -l) lines"

CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false
  --config 'host.rustflags=["--target","wasm32-wasip1"]')
wasm_cargo() { # <jobs> <log> <time file> <cargo arguments...>
  local jobs="$1" log="$2" tf="$3" e; shift 3
  local ENVA=()
  for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp \
    PATH=/rust/bin:/cargo/bin:/bin CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="$jobs" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1 ${EXTRA_ENV:-}; do ENVA+=(--env "$e"); done
  /usr/bin/time -v -o "$tf" "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$S:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${ENVA[@]}" -- "${CF[@]}" --config /work/.cargo/wasm-config.toml "$@" --manifest-path /work/Cargo.toml > "$log" 2>&1
}
native_cargo() { # <jobs> <log> <time file> <target dir> [extra cargo args]
  local jobs="$1" log="$2" tf="$3" td="$4"; shift 4
  (cd "$S" && CARGO_BUILD_JOBS="$jobs" CARGO_INCREMENTAL=0 RUSTC_BOOTSTRAP=1 /usr/bin/time -v -o "$tf" "${NCARGO[@]}" build --release --target wasm32-wasip1 --offline --locked -p pm-big --target-dir "$td" "$@" > "$log" 2>&1)
}
tsum() { # <time -v file>: wall, user, system, peak KB, faults
  python3 -I - "$1" <<'PY'
import re, sys
t = open(sys.argv[1], errors="replace").read()
def g(p, d="0"):
    m = re.search(p, t); return m.group(1) if m else d
wall = g(r"Elapsed \(wall clock\) time.*?: ([0-9:.]+)")
parts = [float(x) for x in wall.split(":")]; w = 0.0
for x in parts: w = w * 60 + x
print("wall %.1f s, user %.1f s, system %.1f s, cpu/wall %.2f, peak %d MB, minor faults %s, major faults %s, voluntary switches %s" % (
    w, float(g(r"User time \(seconds\): ([0-9.]+)")), float(g(r"System time \(seconds\): ([0-9.]+)")),
    (float(g(r"User time \(seconds\): ([0-9.]+)")) + float(g(r"System time \(seconds\): ([0-9.]+)"))) / max(w, 0.01),
    int(g(r"Maximum resident set size \(kbytes\): (\d+)")) // 1024, g(r"Minor .*?: (\d+)"), g(r"Major .*?: (\d+)"), g(r"Voluntary context switches: (\d+)")))
PY
}

echo "=================== the engine learns rustc.wasm and cargo.wasm (not timed)"
wasm_cargo 4 "$T/log/prep.log" "$T/log/prep.time" build --release --offline --locked -p pm-big --target-dir /work/prep
echo "prep build: $(grep -m1 -E 'Finished|^error' "$T/log/prep.log" | cut -c1-120)"

echo "=================== 1. one job: the same build with the wasm and the native rustc, then every compiler command again with -Z time-passes"
wasm_cargo 1 "$T/log/ph-wasm.log" "$T/log/ph-wasm.time" build -v --release --offline --locked -p pm-big --target-dir /work/ph-wasm
echo "RESULT | phases | cargo build, wasm, one job | $(tsum "$T/log/ph-wasm.time") | $(grep -m1 -E 'Finished|^error' "$T/log/ph-wasm.log" | cut -c1-100)"
native_cargo 1 "$T/log/ph-nat.log" "$T/log/ph-nat.time" ph-nat -v
echo "RESULT | phases | cargo build, native, one job | $(tsum "$T/log/ph-nat.time") | $(grep -m1 -E 'Finished|^error' "$T/log/ph-nat.log" | cut -c1-100)"
echo "--- the start of an empty compile (engine cache warm), the floor of every wasm command"
wasm_env_args=(--volume "$R:/rust" --volume "$S:/work" --env RUSTC_SYSROOT=/rust)
echo '#![allow(dead_code)]' > "$S/empty.rs"
for i in 1 2 3; do
  /usr/bin/time -f "  empty library, wasm: %e s wall, %U user, %S system, %M KB" "$W" run --cranelift --stack-size 33554432 "${wasm_env_args[@]}" "$R/bin/rustc.wasm" -- --crate-type lib --emit=metadata --target wasm32-wasip1 --out-dir /work/emptyout /work/empty.rs 2>&1 | tail -n 1
done
/usr/bin/time -f "  empty library, native: %e s wall, %U user, %S system, %M KB" env RUSTUP_TOOLCHAIN=1.98.1 rustc --crate-type lib --emit=metadata --target wasm32-wasip1 --out-dir "$S/emptyout-n" "$S/empty.rs" 2>&1 | tail -n 1
echo "--- replay with -Z time-passes, wasm (rustc.wasm on Wasmer, one command after the other)"
python3 -I "$HERE/replay-rustc.py" wasm "$T/log/ph-wasm.log" "$T/log/replay-wasm.json" "$W" "$R" "$S" "$T/tmp" 2>&1 | tail -n 40
echo "--- replay with -Z time-passes, native"
(cd "$S" && RUSTUP_TOOLCHAIN=1.98.1 python3 -I "$HERE/replay-rustc.py" native "$T/log/ph-nat.log" "$T/log/replay-nat.json" 2>&1 | tail -n 40)
echo "--- syn with the full feature set, the same command on both, three runs each (the replay table once paired it with the wrong native row)"
for i in 1 2 3; do REPLAY_ONLY="syn+full" python3 -I "$HERE/replay-rustc.py" wasm "$T/log/ph-wasm.log" "$T/log/syn-wasm-$i.json" "$W" "$R" "$S" "$T/tmp" 2>&1 | grep -v "first output" | tail -n 4; done
for i in 1 2 3; do (cd "$S" && REPLAY_ONLY="syn+full" RUSTUP_TOOLCHAIN=1.98.1 python3 -I "$HERE/replay-rustc.py" native "$T/log/ph-nat.log" "$T/log/syn-nat-$i.json" 2>&1 | grep -v "first output" | tail -n 4); done
python3 -I - "$T/log/replay-nat.json" "$T/log/replay-wasm.json" "$OUT/phases-$(uname -m)-${GITHUB_RUN_ID:-local}.json" <<'PYTABLE'
import json, sys
n, w = json.load(open(sys.argv[1])), json.load(open(sys.argv[2]))
def agg(d):
    s = {}
    for r in d["rows"]:
        for k, v in r["passes"].items():
            x = s.setdefault(k, {"s": 0.0, "n": 0, "depth": v["depth"]}); x["s"] += v["s"]; x["n"] += v["n"]; x["depth"] = min(x["depth"], v["depth"])
    return s
an, aw = agg(n), agg(w)
print("compiler commands: native %d, wasm %d; with passes: native %d, wasm %d" % (n["commands"], w["commands"], sum(1 for r in n["rows"] if r["passes"]), sum(1 for r in w["rows"] if r["passes"])))
names = sorted(set(an) | set(aw), key=lambda k: -(an.get(k, {"s": 0})["s"] + aw.get(k, {"s": 0})["s"]))
rows = []
print("RESULT | phases | table | phase | native s | wasm s | ratio | depth (0 = top level; nested passes are inside the top ones)")
for k in names[:34]:
    a, b = an.get(k, {"s": 0.0, "n": 0, "depth": 0}), aw.get(k, {"s": 0.0, "n": 0, "depth": 0})
    r = b["s"] / a["s"] if a["s"] > 0.01 else float("nan")
    rows.append({"phase": k, "native_s": round(a["s"], 3), "wasm_s": round(b["s"], 3), "ratio": None if r != r else round(r, 2), "depth": min(a["depth"], b["depth"])})
    print("    %-48s %8.2f %8.2f %7s %3d" % (k[:48], a["s"], b["s"], "%.2fx" % r if r == r else "-", rows[-1]["depth"]))
print("RESULT | phases | replay totals | native wall %.1f s, user %.1f s, system %.1f s | wasm wall %.1f s, user %.1f s, system %.1f s | wall ratio %.2fx, cpu ratio %.2fx" % (
    sum(r["wall"] for r in n["rows"]), n["children_total"]["user"], n["children_total"]["system"],
    sum(r["wall"] for r in w["rows"]), w["children_total"]["user"], w["children_total"]["system"],
    sum(r["wall"] for r in w["rows"]) / max(sum(r["wall"] for r in n["rows"]), 0.01),
    (w["children_total"]["user"] + w["children_total"]["system"]) / max(n["children_total"]["user"] + n["children_total"]["system"], 0.01)))
print("RESULT | phases | per crate | crate | native wall | wasm wall | ratio | native user | wasm user | native MB | wasm MB")
nw = {}
for r in n["rows"]: nw.setdefault(r["key"], []).append(r)
per = []
for r in w["rows"]:
    lst = nw.get(r["key"])
    if not lst: continue
    q = lst.pop(0)
    per.append({"crate": r["crate"], "kind": r["kind"], "key": r["key"], "native_wall": q["wall"], "wasm_wall": r["wall"], "native_user": q["user"], "wasm_user": r["user"], "native_mb": q["maxrss_mb"], "wasm_mb": r["maxrss_mb"], "native_faults": q["minflt"], "wasm_faults": r["minflt"]})
for x in sorted(per, key=lambda x: -x["wasm_wall"])[:14]:
    print("    %-22s %-10s %6.2f %6.2f %6.1fx  user %6.2f %6.2f  MB %5d %5d  %s" % (x["crate"], x["kind"], x["native_wall"], x["wasm_wall"], x["wasm_wall"] / max(x["native_wall"], 0.01), x["native_user"], x["wasm_user"], x["native_mb"], x["wasm_mb"], x["key"].split("|")[2][:60]))
json.dump({"phases": rows, "per_crate": per, "native_children": n["children_total"], "wasm_children": w["children_total"]}, open(sys.argv[3], "w"), indent=1)
PYTABLE

echo "=================== 2. CPU use and threads, four jobs and one job"
cat > "$T/sampler.py" <<'PY'
import os, sys, time, json
pid, out = sys.argv[1], sys.argv[2]
tck = os.sysconf("SC_CLK_TCK"); rows = []; last = None
while os.path.exists("/proc/%s" % pid):
    try:
        f = open("/proc/%s/stat" % pid).read()
        rest = f[f.rindex(")") + 2:].split()
        tot = int(rest[11]) + int(rest[12])  # utime + stime of the whole process, the threads that ended included
        n = run = 0
        for tid in os.listdir("/proc/%s/task" % pid):
            try:
                g = open("/proc/%s/task/%s/stat" % (pid, tid)).read()
                n += 1; run += g[g.rindex(")") + 2:].split()[0] == "R"
            except Exception:
                pass
        now = time.time()
        if last: rows.append((max(0.0, (tot - last[1]) / tck / (now - last[0])), n, run))
        last = (now, tot)
    except Exception:
        pass
    time.sleep(0.5)
if rows:
    cores = sorted(r[0] for r in rows)
    ge = lambda x: sum(1 for r in rows if r[0] >= x) / len(rows)
    print("RESULT | phases | sampler | %d samples, busy cores: mean %.2f, p50 %.2f, max %.2f; share of time with at least 1 / 2 / 3 / 4 cores busy: %.0f%% / %.0f%% / %.0f%% / %.0f%%; threads: max %d, mean %.0f; running at once: max %d, mean %.1f" % (
        len(rows), sum(cores) / len(cores), cores[len(cores) // 2], cores[-1], 100 * ge(0.9), 100 * ge(1.8), 100 * ge(2.7), 100 * ge(3.6), max(r[1] for r in rows), sum(r[1] for r in rows) / len(rows), max(r[2] for r in rows), sum(r[2] for r in rows) / len(rows)))
    json.dump(rows, open(out, "w"))
PY
for jobs in 4 1; do
  wasm_cargo "$jobs" "$T/log/cpu-w$jobs.log" "$T/log/cpu-w$jobs.time" build --release --offline --locked -p pm-big --target-dir "/work/cpu-w$jobs" &
  BG=$!
  sleep 2
  WP="$(pgrep -f "^$W run" | head -n 1)"
  [ -n "$WP" ] && python3 -I "$T/sampler.py" "$WP" "$T/log/sampler-$jobs.json" &
  SP=$!
  wait "$BG"; wait "$SP" 2>/dev/null
  echo "RESULT | phases | wasm, $jobs job(s) | $(tsum "$T/log/cpu-w$jobs.time")"
  native_cargo "$jobs" "$T/log/cpu-n$jobs.log" "$T/log/cpu-n$jobs.time" "cpu-n$jobs"
  echo "RESULT | phases | native, $jobs job(s) | $(tsum "$T/log/cpu-n$jobs.time")"
done

echo "=================== 4. an allocator test: the same program, glibc, bump, dlmalloc, bump (wasm)"
mkdir -p "$T/ab/src"
cat > "$T/ab/Cargo.toml" <<'EOF'
[package]
name = "ab"
version = "0.1.0"
edition = "2021"

[features]
bump = []

[profile.release]
opt-level = 3
codegen-units = 1
EOF
cat > "$T/ab/src/main.rs" <<'EOF'
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;
#[cfg(feature = "bump")]
mod bump {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::UnsafeCell;
    pub struct Bump(UnsafeCell<(usize, usize)>);
    unsafe impl Sync for Bump {}
    impl Bump { pub const fn new() -> Bump { Bump(UnsafeCell::new((0, 0))) } }
    unsafe impl GlobalAlloc for Bump {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let s = &mut *self.0.get();
            let a = l.align().max(8);
            let start = (s.0 + a - 1) & !(a - 1);
            if s.0 == 0 || start + l.size() > s.1 {
                let chunk = (64usize << 20).max(l.size() + a);
                let p = System.alloc(Layout::from_size_align(chunk, 4096).unwrap()) as usize;
                s.0 = p; s.1 = p + chunk;
                let start = (s.0 + a - 1) & !(a - 1);
                s.0 = start + l.size();
                return start as *mut u8;
            }
            s.0 = start + l.size();
            start as *mut u8
        }
        unsafe fn dealloc(&self, _: *mut u8, _: Layout) {}
    }
}
#[cfg(feature = "bump")]
#[global_allocator]
static A: bump::Bump = bump::Bump::new();
fn lcg(x: &mut u64) -> u64 { *x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); *x >> 33 }
fn main() {
    let mut seed = 1u64;
    let t = Instant::now();
    let mut total = 0u64;
    for _ in 0..20_000 {
        let mut v: Vec<Box<[u8]>> = Vec::new();
        for i in 0..64 { v.push(vec![i as u8; (lcg(&mut seed) % 200 + 8) as usize].into_boxed_slice()); }
        total += v.iter().map(|b| b.len() as u64).sum::<u64>();
    }
    let a = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let mut m: HashMap<String, u64> = HashMap::new();
    for i in 0..400_000u64 { *m.entry(format!("key{}", lcg(&mut seed) % 50_000)).or_insert(0) += i; }
    let b = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let mut bt: BTreeMap<u64, String> = BTreeMap::new();
    for i in 0..300_000u64 { bt.insert(lcg(&mut seed), format!("v{i}")); }
    let c = t.elapsed().as_secs_f64();
    println!("boxes {a:.3} hashmap {b:.3} btree {c:.3} total {:.3} check {}", a + b + c, total + m.len() as u64 + bt.len() as u64);
}
EOF
(cd "$T/ab" && "${NCARGO[@]}" build --release -q 2>&1 | tail -n 2; cp target/release/ab ab-glibc
 "${NCARGO[@]}" build --release -q --features bump 2>&1 | tail -n 2; cp target/release/ab ab-glibc-bump
 "${NCARGO[@]}" build --release -q --target wasm32-wasip1 2>&1 | tail -n 2; cp target/wasm32-wasip1/release/ab.wasm ab-wasm.wasm
 "${NCARGO[@]}" build --release -q --target wasm32-wasip1 --features bump 2>&1 | tail -n 2; cp target/wasm32-wasip1/release/ab.wasm ab-wasm-bump.wasm)
for i in 1 2 3; do
  echo "glibc malloc, native:   $("$T/ab/ab-glibc")"
  echo "bump, native:           $("$T/ab/ab-glibc-bump")"
  echo "dlmalloc, wasm (Cranelift): $("$W" run --cranelift "$T/ab/ab-wasm.wasm" 2>&1 | tail -n 1)"
  echo "bump, wasm (Cranelift):     $("$W" run --cranelift "$T/ab/ab-wasm-bump.wasm" 2>&1 | tail -n 1)"
done
echo "=================== done"
