#!/usr/bin/env bash
# spawn-path.sh: what one spawn of `rustc` costs inside the wasm `cargo`, and what a module cache for the whole process saves.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/spawn-path.sh'
# A Wasmer v7.6.0 with our patches and local measuring changes (wasmer-local-patches.py, spawn) builds a set of 50 crates with the store `cargo` and `rustc`
# (the set of engine-spawn.sh part B). The engine writes a line for each step of each spawn (spawn-trace.py reads them).
# Variants (switches of the build, each on its own and together):
#   trace         the build of Wasmer 7.6.0 as it is, only the timing lines
#   execcache     AZCI_EXEC_CACHE=1: a spawn of a file seen before (same path, size, mtime) asks the module cache with the remembered hash, with no read
#   singleflight  AZCI_SINGLE_FLIGHT=1: one load from the cache folder at a time, the others look in memory again afterwards
#   both          the two together
# ROUNDS (default 2) per variant, in turns. VARIANTS="trace execcache" limits them. Nothing is kept or uploaded.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
KEEP_TOKEN="${GH_TOKEN:-}"
. "$HERE/store-common.sh"
store_setup spawnpath
echo "=================== Wasmer v7.6.0, our patches, timing lines and switches"
. "$HERE/wasmer-local-build.sh"
WS="$T/wasmer-src"
wasmer_local_build "$WS" spawn
[ -n "$WX" ] || { echo "RESULT | spawn path | no wasmer binary"; exit 0; }
"$WX" --version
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
mkdir -p "$T/home" "$T/tmp"
sudo apt-get install -y -qq time >/dev/null 2>&1
export WASMER_DIR="$T/home"

echo "=================== the artifacts of rustc.wasm and cargo.wasm (compiled once; every variant starts with them warm)"
t0=$SECONDS
"$WX" run --cranelift --stack-size 33554432 --volume "$R:/rust" "$R/bin/rustc.wasm" -- --version 2>&1 | tail -n 1
"$WX" run --cranelift --stack-size 33554432 --volume "$C:/cargo" "$C/bin/cargo.wasm" -- --version 2>&1 | tail -n 1
echo "artifacts ready after $((SECONDS - t0)) s: $(ls -la "$WASMER_DIR"/cache/compiled/*/*.bin 2>/dev/null | awk '{print $5/1048576 " MB"}' | tr '\n' ' ')"

run_build() { # <variant> <round> <switches ...>
  local variant="$1" round="$2"; shift 2
  local tr="$T/log/trace-$variant-$round.txt" tm="$T/log/time-$variant-$round.txt"
  : > "$tr"
  env AZCI_SPAWN_TRACE="$tr" "$@" /usr/bin/time -f "wall=%e user=%U sys=%S maxrss_kb=%M" -o "$tm" \
    "$WX" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$SET:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${envs[@]}" -- "${CFG[@]}" --config /work/.cargo/wasm-config.toml build --release --offline --locked --manifest-path /work/Cargo.toml --target-dir "/work/wasm-$variant-$round" \
    > "$T/log/cargo-$variant-$round.log" 2>&1
  local compiled finished
  compiled="$(grep -c Compiling "$T/log/cargo-$variant-$round.log")"; finished="$(grep -c Finished "$T/log/cargo-$variant-$round.log")"
  python3 -I - "$tm" "$variant" "$round" "$compiled" "$finished" <<'PYX'
import re, sys
t = dict(re.findall(r"(\w+)=([0-9.]+)", open(sys.argv[1]).read()))
print("RESULT | spawn path | %-12s | round %s | %s crates compiled, finished %s | wall %s s, user %s s, system %s s | engine process peak %d MB" % (
    sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5], t.get("wall"), t.get("user"), t.get("sys"), int(t.get("maxrss_kb", 0)) // 1024))
PYX
  grep -E 'error' "$T/log/cargo-$variant-$round.log" | head -n 3 | cut -c1-200
  python3 -I "$HERE/spawn-trace.py" "$tr" "$variant r$round" | grep -E "spawns|rustc: (find|hash|load|spawn\(\) total|instantiate|to main|fork|prepare|exec|bootstrap)|file reads|read:|sizes of the files|read rate|sha256 rate|loadexe|cache|folder loads" | cut -c1-230
}

declare -A SW=( [trace]="" [execcache]="AZCI_EXEC_CACHE=1" [singleflight]="AZCI_SINGLE_FLIGHT=1" [both]="AZCI_EXEC_CACHE=1 AZCI_SINGLE_FLIGHT=1" )
for round in $(seq 1 "${ROUNDS:-2}"); do
  for v in ${VARIANTS:-trace execcache singleflight both}; do
    echo "=================== variant $v, round $round"
    run_build "$v" "$round" ${SW[$v]}
  done
done
echo "=================== done"
