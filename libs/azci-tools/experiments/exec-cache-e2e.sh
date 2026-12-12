#!/usr/bin/env bash
# exec-cache-e2e.sh: the exec cache on the whole build of section 25.6 of the learnings note: the store `cargo` builds the set of 50 crates with the store
# `rustc` (55 spawns of rustc.wasm and 6 of build scripts), on three real engines, no local change and no trace:
#   stock   Wasmer 7.6.0 release
#   eight   the engine of the run OLD_RUN (the eight patches, default 48986187200)
#   nine    the engine of the run WASMER_RUN (the nine patches: ingest.sh wasmer after the exec cache)
# eight against nine is the exec cache alone; stock against nine is all of our patches. ROUNDS (default 3), in turns; median, with the minimum.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run of ingest.sh wasmer> bash libs/azci-tools/experiments/exec-cache-e2e.sh' --lineage azci-exp
# Nothing is kept or uploaded. The CPU model is printed first.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
KEEP_TOKEN="${GH_TOKEN:-}"
OLD_RUN="${OLD_RUN:-48986187200}"
. "$HERE/store-common.sh"
store_setup e2e
NINE="$W"
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')"
[ -n "${WASMER_RUN:-}" ] || { echo "RESULT | e2e | WASMER_RUN is not set: no engine with nine patches"; exit 0; }
get "$T/dl/stock.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
mkdir -p "$T/stock" && tar -xzf "$T/dl/stock.tar.gz" -C "$T/stock"
STOCK="$T/stock/bin/wasmer"
GH_TOKEN="$KEEP_TOKEN" gh run download "$OLD_RUN" --repo fschutt/azul -n remote-Linux -D "$T/eight" >/dev/null 2>&1
EIGHT="$(find "$T/eight" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$EIGHT"
for e in STOCK EIGHT NINE; do echo "$e: ${!e} | $("${!e}" --version) | sha256 $(sha256sum "${!e}" | cut -c1-16)"; done
[ "$(sha256sum "$NINE" | cut -d' ' -f1)" != "$(sha256sum "$EIGHT" | cut -d' ' -f1)" ] || echo "WARNING: the engines of the runs $WASMER_RUN and $OLD_RUN are the same file"

mkset() { # <name> <dependencies> <main.rs>
  local d="$T/sets/$1"
  mkdir -p "$d/src"
  printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n%s\n' "$1" "$2" > "$d/Cargo.toml"
  printf '%s\n' "$3" > "$d/src/main.rs"
  (cd "$d" && mkdir -p .cargo && GH_TOKEN="$KEEP_TOKEN" "${NCARGO[@]}" vendor --versioned-dirs vendor > .cargo/config.toml 2>/dev/null)
  echo "set $1: $(find "$d/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates, $(find "$d/vendor" -name '*.rs' | xargs cat | wc -l) lines of Rust"
}
mkdir -p "$T/sets"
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
sed 's|directory = "vendor"|directory = "/work/vendor"|' "$SET/.cargo/config.toml" > "$SET/.cargo/wasm-config.toml"
CFG=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false --config 'host.rustflags=["--target","wasm32-wasip1"]')
envs=(); for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp \
  PATH=/rust/bin:/cargo/bin:/bin CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="${JOBS:-4}" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1; do envs+=(--env "$e"); done
mkdir -p "$T/tmp"
sudo apt-get install -y -qq time >/dev/null 2>&1

echo "=================== each engine compiles rustc.wasm and cargo.wasm once (every build below starts with them warm)"
for v in stock eight nine; do
  case $v in stock) X="$STOCK";; eight) X="$EIGHT";; nine) X="$NINE";; esac
  mkdir -p "$T/home-$v"
  t0=$SECONDS
  WASMER_DIR="$T/home-$v" "$X" run --cranelift --stack-size 33554432 --volume "$R:/rust" "$R/bin/rustc.wasm" -- --version 2>&1 | tail -n 1
  WASMER_DIR="$T/home-$v" "$X" run --cranelift --stack-size 33554432 --volume "$C:/cargo" "$C/bin/cargo.wasm" -- --version 2>&1 | tail -n 1
  echo "$v: artifacts after $((SECONDS - t0)) s"
done

build() { # <variant> <round>
  local v="$1" r="$2" X
  case $v in stock) X="$STOCK";; eight) X="$EIGHT";; nine) X="$NINE";; esac
  local tm="$T/log/time-$v-$r.txt" lg="$T/log/cargo-$v-$r.log"
  WASMER_DIR="$T/home-$v" /usr/bin/time -f "wall=%e user=%U sys=%S maxrss_kb=%M" -o "$tm" \
    "$X" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$SET:/work" --volume "$T/home-$v:/home" --volume "$T/tmp:/tmp" \
    "${envs[@]}" -- "${CFG[@]}" --config /work/.cargo/wasm-config.toml build --release --offline --locked --manifest-path /work/Cargo.toml --target-dir "/work/wasm-$v-$r" \
    > "$lg" 2>&1
  python3 -I - "$tm" "$v" "$r" "$(grep -c Compiling "$lg")" "$(grep -c Finished "$lg")" <<'PYX'
import re, sys
t = dict(re.findall(r"(\w+)=([0-9.]+)", open(sys.argv[1]).read()))
print("RESULT | e2e build | %-6s | round %s | %s crates compiled, finished %s | wall %s s, user %s s, system %s s | engine process peak %d MB" % (
    sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5], t.get("wall"), t.get("user"), t.get("sys"), int(t.get("maxrss_kb", 0)) // 1024))
PYX
  grep -E 'error' "$lg" | head -n 3 | cut -c1-200
}
for r in $(seq 1 "${ROUNDS:-3}"); do
  for v in stock eight nine; do build "$v" "$r"; done
done
python3 -I - "$T/log" "${ROUNDS:-3}" <<'PYX'
import re, statistics, sys
d, rounds = sys.argv[1], int(sys.argv[2])
res = {}
for v in ("stock", "eight", "nine"):
    rows = []
    for r in range(1, rounds + 1):
        try:
            t = dict(re.findall(r"(\w+)=([0-9.]+)", open("%s/time-%s-%d.txt" % (d, v, r)).read()))
            rows.append({k: float(t[k]) for k in ("wall", "user", "sys", "maxrss_kb")})
        except (OSError, KeyError):
            pass
    res[v] = rows
    if rows:
        med = lambda k: statistics.median(x[k] for x in rows)
        print("RESULT | e2e median of %d | %-6s | wall %.2f s (min %.2f) | user %.2f s | system %.2f s | cpu %.2f s | peak %d MB" % (
            len(rows), v, med("wall"), min(x["wall"] for x in rows), med("user"), med("sys"), med("user") + med("sys"), med("maxrss_kb") // 1024))
for a, b in (("eight", "nine"), ("stock", "nine")):
    if res[a] and res[b]:
        wa, wb = statistics.median(x["wall"] for x in res[a]), statistics.median(x["wall"] for x in res[b])
        ca = statistics.median(x["user"] + x["sys"] for x in res[a])
        cb = statistics.median(x["user"] + x["sys"] for x in res[b])
        print("RESULT | e2e %s against %s | wall %.2f s against %.2f s = %.1f percent | cpu %.2f s against %.2f s = %.1f percent" % (
            a, b, wa, wb, 100 * (wa - wb) / wa, ca, cb, 100 * (ca - cb) / ca))
PYX
echo "=================== done"
