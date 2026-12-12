#!/usr/bin/env bash
# wasmer-numbers.sh: start times of `wasmer run` with and without the features-remembered patch, the cost of the sha256 of a module,
# and the time of readdir-big.c with and without the readdir-cache patch. One runner, one run.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/wasmer-numbers.sh'
# Three Wasmer builds: the stock release 7.6.0, a build of v7.6.0 without our patches ("base"), and the same sources with
# wasmer-bugs/features-remembered.patch and wasmer-bugs/readdir-cache.patch ("patched"). Base and patched are built with the same flags.
# Only the engine and wasixcc run. Nothing is kept. The output is capped before it is written.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
BUGS="$HERE/../wasmer-bugs"
T="${RUNNER_TEMP:-$HOME}/azci-numbers"
mkdir -p "$T"/{dl,bin,w,stock,cache}
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
KEEP_TOKEN="${GH_TOKEN:-}"
unset GH_TOKEN GITHUB_TOKEN

echo "=================== the machine"
echo "$(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}'), $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2}')"
echo "sha extensions: $(grep -o -w -E 'sha_ni|avx2|avx512f' /proc/cpuinfo | sort -u | tr '\n' ' ')"

echo "=================== stock Wasmer 7.6.0 and the two builds from the same sources"
get "$T/stock.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/stock.tar.gz" -C "$T/stock"
cp "$T/stock/bin/wasmer" "$T/bin/wasmer-stock"
git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$T/src" 2>&1 | tail -n 2
(cd "$T/src" && git submodule update --init --depth 1 lib/napi 2>&1 | tail -n 1)
build() { # build <name>: cargo build of the sources as they are now, copied to bin/wasmer-<name>
  local t0=$SECONDS
  (cd "$T/src" && cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer --locked > "$T/build-$1.log" 2>&1)
  echo "build $1: cargo exit $? after $((SECONDS - t0)) s; $(grep -m3 -E '^error' "$T/build-$1.log" | cut -c1-200)"
  cp "$T/src/target/release/wasmer" "$T/bin/wasmer-$1"
}
build base
for p in features-remembered readdir-cache; do
  (cd "$T/src" && GIT_CEILING_DIRECTORIES="$T" git apply "$BUGS/$p.patch") && echo "applied $p" || { echo "DOES NOT APPLY: $p"; exit 1; }
done
build patched
for w in stock base patched; do echo "$w: $("$T/bin/wasmer-$w" --version)"; done

echo "=================== the cost of the sha256 of a module (the hash that names the file of the remembered features)"
python3 "$BUGS/features-big.py" 4000 1700 "$T/w/big20.wasm"
python3 "$BUGS/features-big.py" 4000 8500 "$T/w/big100.wasm"
ls -l "$T/w/big20.wasm" "$T/w/big100.wasm" | awk '{printf "module %s: %.1f MB\n", $NF, $5/1048576}'
python3 -I - "$T/w/big20.wasm" "$T/w/big100.wasm" <<'PY'
import hashlib, sys, time, statistics
for p in sys.argv[1:]:
    data = open(p, "rb").read()
    ts = []
    for _ in range(9):
        t = time.perf_counter(); hashlib.sha256(data).digest(); ts.append((time.perf_counter() - t) * 1000)
    print("RESULT | sha256 | python hashlib (OpenSSL) | %s %.1f MB | median %.1f ms, min %.1f ms" % (p.rsplit("/", 1)[1], len(data) / 1048576, statistics.median(ts), min(ts)))
PY
mkdir -p "$T/shabench/src"
cat > "$T/shabench/Cargo.toml" <<'EOF'
[package]
name = "shabench"
version = "0.1.0"
edition = "2021"
[dependencies]
sha2 = "=0.10.9"
EOF
cat > "$T/shabench/src/main.rs" <<'EOF'
use sha2::Digest;
fn main() {
    for p in std::env::args().skip(1) {
        let data = std::fs::read(&p).unwrap();
        let mut ts = Vec::new();
        for _ in 0..9 {
            let t = std::time::Instant::now();
            let h: [u8; 32] = sha2::Sha256::digest(&data).into();
            std::hint::black_box(h);
            ts.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!("RESULT | sha256 | rust sha2 0.10.9, Sha256::digest as ModuleHash::new does | {} {:.1} MB | median {:.1} ms, min {:.1} ms", p.rsplit('/').next().unwrap(), data.len() as f64 / 1048576.0, ts[4], ts[0]);
    }
}
EOF
(cd "$T/shabench" && cargo build --release > "$T/shabench-build.log" 2>&1; echo "shabench build exit $?"; ./target/release/shabench "$T/w/big20.wasm" "$T/w/big100.wasm")

echo "=================== the start of wasmer run, five times each (empty cache dir: first start; the same dir: second start)"
cat > "$T/tm.py" <<'PY'
import os, subprocess, sys, time
t = time.perf_counter()
r = subprocess.run(sys.argv[1:], capture_output=True, text=True, timeout=1500)
ms = (time.perf_counter() - t) * 1000
lines = r.stdout.strip().splitlines()
print("%.0f %d %s" % (ms, r.returncode, lines[-1] if lines else "no-output"))
PY
export WASMER_DIR="$T/home"; mkdir -p "$WASMER_DIR"
start() { # start <binary> <cache dir> <compiler flag> <wasm>: "<ms> <exit> <last line>"
  WASMER_CACHE_DIR="$2" python3 -I "$T/tm.py" "$1" run "$3" "$4" --invoke go
}
: > "$T/features.tsv"
for size in 20 100; do
  for comp in singlepass cranelift; do
    for w in stock base patched; do
      [ "$w" = stock ] && [ "$comp" = cranelift ] && continue
      for i in 1 2 3 4 5; do
        cd="$T/cache/$w-$size-$comp-$i"; mkdir -p "$cd"
        a="$(start "$T/bin/wasmer-$w" "$cd" --$comp "$T/w/big$size.wasm")"
        nf="$(find "$cd" -type f -path '*features*' 2>/dev/null | wc -l | tr -d ' ')"
        nc="$(find "$cd" -type f -size +100k 2>/dev/null | wc -l | tr -d ' ')"
        b="$(start "$T/bin/wasmer-$w" "$cd" --$comp "$T/w/big$size.wasm")"
        echo "RESULT | start | ${size} MB module | $comp | $w | run $i | first ${a%% *} ms (exit $(cut -d' ' -f2 <<<"$a"), $(cut -d' ' -f3- <<<"$a")) | second ${b%% *} ms (exit $(cut -d' ' -f2 <<<"$b")) | cache dir: $nf features file(s), $nc compiled file(s)"
        printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$size" "$comp" "$w" "$i" "${a%% *}" "${b%% *}" >> "$T/features.tsv"
      done
    done
  done
done
echo "--- median and minimum of the five runs, in ms"
python3 -I - "$T/features.tsv" <<'PY'
import statistics, sys, collections
g = collections.defaultdict(lambda: ([], []))
for line in open(sys.argv[1]):
    size, comp, w, i, a, b = line.split("\t")
    g[(size, comp, w)][0].append(float(a)); g[(size, comp, w)][1].append(float(b))
for (size, comp, w), (a, b) in sorted(g.items()):
    print("RESULT | start summary | %s MB | %s | %s | first start median %.0f min %.0f | second start median %.0f min %.0f" % (size, comp, w, statistics.median(a), min(a), statistics.median(b), min(b)))
PY

echo "=================== readdir-big.c (a directory of n files listed once), seconds"
export GITHUB_TOKEN="$KEEP_TOKEN"
get "$T/wasixcc.tar.gz" https://github.com/wasix-org/wasixcc/releases/download/v0.4.7/wasixcc-x86_64-unknown-linux-gnu.tar.gz
echo "d39db81b6b76d9567e0f61955f390b8586d932ab683816989e23305f27099c2f  $T/wasixcc.tar.gz" | sha256sum -c - || exit 1
tar -xzf "$T/wasixcc.tar.gz" -C "$T/dl"
"$(find "$T/dl" -type f -name wasixccenv | head -n 1)" install-executables "$T/bin" >/dev/null
"$T/bin/wasixccenv" download-all > "$T/setup.log" 2>&1 || { tail -n 5 "$T/setup.log"; exit 1; }
unset GITHUB_TOKEN
for n in 3000 20000; do
  sed "s/#define FILES 20000/#define FILES $n/" "$BUGS/readdir-big.c" > "$T/w/readdir-big-$n.c"
  "$T/bin/wasixcc" "$T/w/readdir-big-$n.c" -o "$T/w/readdir-big-$n.wasm" || exit 1
done
for n in 3000 20000; do
  for w in stock base patched; do
    runs=3
    [ "$n" = 20000 ] && [ "$w" = stock ] && runs=1
    [ "$n" = 20000 ] && [ "$w" = base ] && continue # the same sources as the stock release; its first run could take as long as the stock one
    for i in $(seq 1 $runs); do
      d="$T/w/dir-$w-$n-$i"; mkdir -p "$d"
      t0=$(date +%s.%N)
      out="$(WASMER_CACHE_DIR="$T/cache/readdir-$w" timeout 1500 "$T/bin/wasmer-$w" run "$T/w/readdir-big-$n.wasm" --volume "$d:/app" 2>&1)"; code=$?
      t1=$(date +%s.%N)
      echo "RESULT | readdir | $n files | $w | run $i | wall $(python3 -c "print('%.1f' % ($t1 - $t0))") s, exit $code | $(tail -n 1 <<<"$out" | cut -c1-120)"
    done
  done
done
echo "=================== done"
