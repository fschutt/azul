#!/usr/bin/env bash
# engine-spawn.sh: memory and spawn cost of the wasm rustc on one runner.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=48919418008 bash libs/azci-tools/experiments/engine-spawn.sh' --artifacts $'azci-out/engine/spawn-*'
# Part A: N = 1, 2, 4, 8 processes of `wasmer run rustc.wasm`, each compiling a small crate for wasm32-wasip1 for a few seconds.
#   Every 0.25 s the script reads /proc/<pid>/smaps_rollup of each process: Rss, Pss, Pss_Anon, Pss_File, Private_Dirty, Shared_Clean.
#   The question: is the compiled rustc (529 MB artifact) shared between the processes, or private to each?
# Part B: the wasm cargo builds a dependency tree of about 50 crates with the wasm rustc (cargo.wasm starts rustc.wasm for every crate).
#   The RSS of the host process over time, the number of times the artifact file is opened (strace), the time of each crate.
#   The question: does every spawn load the module again (0.17 s, 730 MB), or does the runtime keep it?
# Only the engine and the store tools run. No token reaches them. Output: azci-out/engine/spawn-*.json and .md.
set -uo pipefail
T="${RUNNER_TEMP:-$HOME}/azci-spawn"
OUT="$PWD/azci-out/engine"
mkdir -p "$T"/{dl,home,tmp,log,w,sets} "$OUT"
ARCH="$(uname -m)"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
export WASMER_DIR="$T/home"
echo "runner: $ARCH, $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}')"

if [ -n "${WASMER_BIN:-}" ] && [ -x "$WASMER_BIN" ]; then
  W="$WASMER_BIN"
elif [ "$ARCH" = x86_64 ] && [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
  W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
else
  case "$ARCH" in x86_64) A=amd64;; aarch64) A=aarch64;; *) A="$ARCH";; esac
  mkdir -p "$T/stock"; get "$T/dl/wasmer.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-$A.tar.gz" && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/stock"
  W="$T/stock/bin/wasmer"
fi
"$W" --version
KEEP_TOKEN="${GH_TOKEN:-}"
unset GH_TOKEN GITHUB_TOKEN

rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
NCARGO=(env RUSTUP_TOOLCHAIN=1.98.1 cargo)
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; C="$T/dl/cargo/package"
ls -la "$R/bin/rustc.wasm" "$C/bin/cargo.wasm" | awk '{print "  " $NF " " $5}'
ls "$R/lib/rustlib" 2>/dev/null | tr '\n' ' '; echo

echo "=================== part A: N processes of the wasm rustc, PSS and RSS"
python3 -I - "$T/w/gen.rs" <<'PY'
import sys
# 600 functions with loops and arithmetic: a few seconds of compile time in the wasm rustc
lines = ["#![allow(dead_code)]"]
for i in range(600):
    lines.append(f"pub fn f{i}(mut a: u64, b: u64) -> u64 {{ let mut s = 0u64; for k in 0..(b % 17 + {i % 7}) {{ a = a.wrapping_mul(6364136223846793005).wrapping_add(k ^ {i}); s ^= a >> ({i % 13} + 1); if s % 3 == {i % 3} {{ s = s.rotate_left(5); }} }} s }}")
open(sys.argv[1], "w").write("\n".join(lines) + "\n")
PY
cat > "$T/sample.py" <<'PY'
#!/usr/bin/env python3
"""sample.py <out.json> <interval> <pid file> : reads smaps_rollup and status of the processes whose pids are in the file (one per line), until none is alive."""
import json, os, sys, time
out, interval, pidfile = sys.argv[1], float(sys.argv[2]), sys.argv[3]
keys = ("Rss", "Pss", "Pss_Anon", "Pss_File", "Pss_Shmem", "Shared_Clean", "Shared_Dirty", "Private_Clean", "Private_Dirty", "Anonymous")
def read(pid):
    try:
        d = {}
        for l in open(f"/proc/{pid}/smaps_rollup"):
            p = l.split()
            if p and p[0].rstrip(":") in keys:
                d[p[0].rstrip(":")] = int(p[1])
        for l in open(f"/proc/{pid}/status"):
            if l.startswith(("VmHWM", "Threads")):
                d[l.split(":")[0]] = int(l.split()[1])
        return d
    except Exception:
        return None
rows, t0 = [], time.time()
while True:
    pids = [int(x) for x in open(pidfile).read().split()] if os.path.exists(pidfile) else []
    snap = {p: read(p) for p in pids}
    snap = {p: v for p, v in snap.items() if v}
    if pids and not snap:
        break
    if snap:
        rows.append({"t": round(time.time() - t0, 2), "procs": snap})
    time.sleep(interval)
json.dump(rows, open(out, "w"))
PY
RC=(--cranelift --stack-size 33554432 --volume "$R:/rust" --volume "$T/w:/w" --env RUSTC_SYSROOT=/rust)
RUSTA=(/rust/bin/rustc.wasm)
compile_args() { echo --crate-type lib --crate-name gen --edition 2021 --target wasm32-wasip1 -C opt-level=1 --emit=obj -C codegen-units=4 /w/gen.rs -o "/w/gen-$1.o"; }
echo "--- warm-up: the engine compiles rustc.wasm once (cache $WASMER_DIR/cache)"
t0=$SECONDS
"$W" run "${RC[@]}" "$R/bin/rustc.wasm" -- $(compile_args warm) 2>&1 | tail -n 3 | cut -c1-200
echo "warm-up: $((SECONDS - t0)) s, object: $(stat -c %s "$T/w/gen-warm.o" 2>/dev/null) bytes"
for N in $([ "${PARTS:-AB}" = B ] && echo '' || echo '1 2 4 8'); do
  : > "$T/pids"
  pids=()
  t0=$SECONDS; s0=$(date +%s.%N)
  for i in $(seq 1 "$N"); do
    "$W" run "${RC[@]}" "$R/bin/rustc.wasm" -- $(compile_args "n$N-$i") >"$T/log/a-$N-$i.log" 2>&1 &
    pids+=($!); echo $! >> "$T/pids"
  done
  python3 "$T/sample.py" "$T/log/pss-$N.json" 0.25 "$T/pids" &
  SP=$!
  for p in "${pids[@]}"; do wait "$p"; done
  s1=$(date +%s.%N)
  wait "$SP"
  ok=0; for i in $(seq 1 "$N"); do [ -s "$T/w/gen-n$N-$i.o" ] && ok=$((ok + 1)); done
  python3 -I - "$T/log/pss-$N.json" "$N" "$ok" "$s0" "$s1" <<'PY'
import json, sys
rows = json.load(open(sys.argv[1])); n, ok = int(sys.argv[2]), int(sys.argv[3])
wall = float(sys.argv[5]) - float(sys.argv[4])
best = max(rows, key=lambda r: sum(v.get("Pss", 0) for v in r["procs"].values())) if rows else None
if not best:
    print(f"RESULT | engine spawn A | N={n} | no samples"); sys.exit()
v = list(best["procs"].values())
mb = lambda k: sum(x.get(k, 0) for x in v) / 1024
print(f"RESULT | engine spawn A | N={n} | {ok} of {n} compiled | wall {wall:.1f} s | at the peak ({len(v)} alive): sum Rss {mb('Rss'):.0f} MB, sum Pss {mb('Pss'):.0f} MB (anon {mb('Pss_Anon'):.0f}, file {mb('Pss_File'):.0f}), shared clean {mb('Shared_Clean'):.0f} MB, private dirty {mb('Private_Dirty'):.0f} MB | per process Pss {mb('Pss') / len(v):.0f} MB, Rss {mb('Rss') / len(v):.0f} MB | HWM max {max(x.get('VmHWM', 0) for x in v) / 1024:.0f} MB")
PY
done

echo "=================== part B: the wasm cargo builds about 50 crates with the wasm rustc"
mkset() { # <name> <dependencies> <main.rs>
  local d="$T/sets/$1"
  mkdir -p "$d/src"
  printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n%s\n' "$1" "$2" > "$d/Cargo.toml"
  printf '%s\n' "$3" > "$d/src/main.rs"
  (cd "$d" && mkdir -p .cargo && GH_TOKEN="$KEEP_TOKEN" "${NCARGO[@]}" vendor --versioned-dirs vendor > .cargo/config.toml 2>/dev/null)
  echo "set $1: $(find "$d/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates, $(find "$d/vendor" -name '*.rs' | xargs cat | wc -l) lines of Rust"
}
mkset fifty 'regex = "1"
indexmap = "2"
itertools = "0.13"
base64 = "0.22"
hex = "0.4"
sha2 = "0.10"
md-5 = "0.10"
sha1 = "0.10"
blake2 = "0.10"
flate2 = { version = "1", default-features = false, features = ["rust_backend"] }
semver = "1"
bitflags = "2"
smallvec = "1"
once_cell = "1"
crc32fast = "1"
unicode-segmentation = "1"
unicode-width = "0.1"
fnv = "1"
byteorder = "1"
tinyvec = "1"
arrayvec = "0.7"
rayon = "1"' 'fn main() { let re = regex::Regex::new("a+").unwrap(); println!("{}", re.is_match("caat")); }'
SET="$T/sets/fifty"
CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false --config 'host.rustflags=["--target","wasm32-wasip1"]')
sed 's|directory = "vendor"|directory = "/work/vendor"|' "$SET/.cargo/config.toml" > "$SET/.cargo/wasm-config.toml"
envs=(); for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp \
  PATH=/rust/bin:/cargo/bin:/bin CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="${JOBS:-4}" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1; do envs+=(--env "$e"); done
# the same build with the engine cache warm: the first build above compiled rustc.wasm and cargo.wasm already (part A did rustc)
cat > "$T/watch.py" <<'PY'
#!/usr/bin/env python3
"""watch.py <wasmer pid> <out.json>: VmRSS and VmHWM of the process (and the sum of its threads' count) every second."""
import json, os, sys, time
pid, out = sys.argv[1], sys.argv[2]
rows, t0 = [], time.time()
while os.path.exists(f"/proc/{pid}"):
    try:
        d = {}
        for l in open(f"/proc/{pid}/status"):
            if l.startswith(("VmRSS", "VmHWM", "Threads")):
                d[l.split(":")[0]] = int(l.split()[1])
        sm = {}
        for l in open(f"/proc/{pid}/smaps_rollup"):
            p = l.split()
            if p and p[0] in ("Pss:", "Pss_Anon:", "Pss_File:"):
                sm[p[0].rstrip(":")] = int(p[1])
        d.update(sm); d["t"] = round(time.time() - t0, 1)
        if int(d["t"]) % 8 == 0 and (not rows or rows[-1].get("maps") is None or d["t"] - rows[-1].get("tm", -99) >= 7):
            # the resident memory by kind of mapping: perms, file or anonymous, size class of the mapping
            agg = {}
            cur = None
            for l in open(f"/proc/{pid}/smaps"):
                p = l.split()
                if "-" in p[0] and len(p) >= 5 and ":" not in p[0]:
                    a, b = (int(x, 16) for x in p[0].split("-"))
                    sz = (b - a) >> 20
                    kind = (os.path.basename(p[5]) if len(p) > 5 else "anon")[:40]
                    if len(p) <= 5:
                        kind = "anon <1MB" if sz < 1 else ("anon 1-64MB" if sz < 64 else ("anon 64-512MB" if sz < 512 else "anon >=512MB"))
                    cur = (p[1], kind)
                    agg.setdefault(cur, [0, 0])[1] += 1
                elif p and p[0] == "Rss:" and cur:
                    agg[cur][0] += int(p[1])
            d["maps"] = [[k[0], k[1], v[0] // 1024, v[1]] for k, v in sorted(agg.items(), key=lambda kv: -kv[1][0])[:8]]
            # what the threads of the process wait in: name, kernel wait channel, system call number
            thr = {}
            try:
                for tid in os.listdir(f"/proc/{pid}/task"):
                    try:
                        nm = open(f"/proc/{pid}/task/{tid}/comm").read().strip()
                        wc = open(f"/proc/{pid}/task/{tid}/wchan").read().strip() or "-"
                        sc = open(f"/proc/{pid}/task/{tid}/stat").read().rsplit(")", 1)[1].split()[0]
                    except Exception:
                        continue
                    thr[(nm, wc, sc)] = thr.get((nm, wc, sc), 0) + 1
            except Exception:
                pass
            d["thr"] = [[k[0], k[1], k[2], v] for k, v in sorted(thr.items(), key=lambda kv: -kv[1])[:8]]
            d["tm"] = d["t"]
        rows.append(d)
    except Exception:
        pass
    time.sleep(1)
json.dump(rows, open(out, "w"))
PY
for round in ${ROUNDS:-1 2}; do
  : > "$T/log/cargo-$round.log"
  s0=$(date +%s.%N)
  STRACE=""
  if command -v strace >/dev/null || sudo apt-get install -y -qq strace >/dev/null 2>&1; then STRACE="strace -f -ttt -e trace=openat -o $T/log/strace-$round.txt"; fi
  [ "$round" = 1 ] && STRACE=""   # round 1 without strace (timing); round 2 with it (counts of file opens)
  $STRACE "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$SET:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${envs[@]}" -- "${CF[@]}" --config /work/.cargo/wasm-config.toml build --release --offline --locked --manifest-path /work/Cargo.toml --target-dir "/work/wasm-$round" \
    2>&1 | python3 -I -c '
import sys, time
t0 = time.time()
for line in sys.stdin:
    sys.stdout.write("%7.1f %s" % (time.time() - t0, line))
    sys.stdout.flush()' > "$T/log/cargo-$round.log" &
  PP=$!
  sleep 3
  WP="$(pgrep -f "run --cranelift --stack-size 33554432 $C/bin/cargo.wasm" | tail -n 1)"
  [ -n "$WP" ] && python3 "$T/watch.py" "$WP" "$T/log/rss-$round.json" &
  WT=$!
  if [ -n "${GDB_AT:-}" ] && [ -n "$WP" ]; then
    sleep "$GDB_AT"
    sudo apt-get install -y -qq gdb >/dev/null 2>&1
    sudo timeout 120 gdb -p "$WP" -batch -ex 'set pagination off' -ex 'thread apply all bt 16' > "$T/log/gdb-$round.txt" 2>&1
    python3 -I - "$T/log/gdb-$round.txt" <<'PY'
import collections, re, sys
threads, cur = [], None
for l in open(sys.argv[1], errors="replace"):
    if l.startswith("Thread "):
        cur = []; threads.append(cur)
    elif cur is not None:
        m = re.match(r"#\d+\s+(?:0x[0-9a-f]+ in )?([^( ]+)", l)
        if m: cur.append(re.sub(r"::h[0-9a-f]{16}$", "", m.group(1)))
sig = collections.Counter(" < ".join(t[:7]) for t in threads if t)
print("RESULT | engine spawn B | gdb | %d threads, %d kinds of stack" % (len(threads), len(sig)))
for k, v in sig.most_common(6):
    print("  %3d x %s" % (v, k[:900]))
PY
    cp "$T/log/gdb-$round.txt" "$OUT/spawn-gdb-$round.txt" 2>/dev/null
  fi
  wait "$PP"; s1=$(date +%s.%N)
  wait "$WT" 2>/dev/null
  n="$(grep -c 'Compiling' "$T/log/cargo-$round.log")"
  fin="$(grep -c 'Finished' "$T/log/cargo-$round.log")"
  echo "RESULT | engine spawn B | round $round $([ "$round" = 1 ] && echo 'no strace' || echo 'strace of openat') | $n crates compiled, finished $fin | wall $(python3 -c "print(round($s1 - $s0, 1))") s"
  grep -E 'Compiling|Finished|error' "$T/log/cargo-$round.log" | tail -n 4 | cut -c1-200
  grep -B2 -A14 'failed to run custom build' "$T/log/cargo-$round.log" | head -n 24 | cut -c1-220
  python3 -I - "$T/log/rss-$round.json" "$round" <<'PY'
import json, sys
try:
    rows = json.load(open(sys.argv[1]))
except Exception:
    print("no rss samples"); sys.exit()
if rows:
    peak = max(rows, key=lambda r: r.get("VmRSS", 0))
    print(f"RESULT | engine spawn B | round {sys.argv[2]} | host RSS over time: start {rows[0].get('VmRSS', 0) / 1024:.0f} MB, peak {peak.get('VmRSS', 0) / 1024:.0f} MB at {peak['t']} s, end {rows[-1].get('VmRSS', 0) / 1024:.0f} MB, VmHWM {max(r.get('VmHWM', 0) for r in rows) / 1024:.0f} MB, threads max {max(r.get('Threads', 0) for r in rows)}, Pss end {rows[-1].get('Pss', 0) / 1024:.0f} MB")
    for r in [x for x in rows if x.get("maps")][::max(1, len([x for x in rows if x.get("maps")]) // 3)][-4:]:
        print(f"  at {r['t']:.0f} s, RSS {r.get('VmRSS', 0) / 1024:.0f} MB, by mapping (perms kind MB count): " + "; ".join(f"{m[0]} {m[1]} {m[2]} MB x{m[3]}" for m in r["maps"][:6]))
    for r in [x for x in rows if x.get("thr")][::max(1, len([x for x in rows if x.get("thr")]) // 3)][-4:]:
        print(f"  at {r['t']:.0f} s, {r.get('Threads', 0)} threads (name, wchan, state: count): " + "; ".join(f"{m[0]} {m[1]} {m[2]}: {m[3]}" for m in r["thr"][:8]))
    step = max(1, len(rows) // 12)
    print("  RSS MB over time (s:MB): " + " ".join(f"{r['t']:.0f}:{r.get('VmRSS', 0) / 1024:.0f}" for r in rows[::step]))
PY
  if [ -f "$T/log/strace-$round.txt" ]; then
    python3 -I - "$T/log/strace-$round.txt" "$WASMER_DIR" <<'PY'
import re, sys, collections
c = collections.Counter()
for l in open(sys.argv[1], errors="replace"):
    m = re.search(r'openat\([^"]*"([^"]+)"', l)
    if not m or "ENOENT" in l:
        continue
    p = m.group(1)
    if p.endswith("rustc.wasm"):
        c["rustc.wasm opened"] += 1
    elif p.endswith("cargo.wasm"):
        c["cargo.wasm opened"] += 1
    elif "/cache/compiled/" in p:
        c["compiled artifact opened"] += 1
print("RESULT | engine spawn B | strace | " + ", ".join(f"{k}: {v}" for k, v in sorted(c.items())))
PY
  fi
done
echo "--- time of each crate, round 1 (seconds since the start of cargo)"
grep -E 'Compiling' "$T/log/cargo-1.log" | awk '{print $1, $3, $4}' | head -n 70 | tr '\n' ';' | cut -c1-1800; echo
cp "$T"/log/pss-*.json "$T"/log/rss-*.json "$OUT/" 2>/dev/null
python3 -I - "$OUT" "${GITHUB_RUN_ID:-local}" "$ARCH" <<'PY'
import glob, json, sys
out, rid, arch = sys.argv[1:4]
res = {"run": rid, "arch": arch, "A": {}, "B": {}}
for f in sorted(glob.glob(out + "/pss-*.json")):
    res["A"][f.split("pss-")[1][:-5]] = json.load(open(f))
for f in sorted(glob.glob(out + "/rss-*.json")):
    res["B"][f.split("rss-")[1][:-5]] = json.load(open(f))
json.dump(res, open(f"{out}/spawn-{arch}-{rid}.json", "w"))
PY
ls -la "$OUT" | awk '{print "  " $NF " " $5}'
echo "=================== done"
