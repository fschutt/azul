#!/usr/bin/env bash
# rustc-baseline.sh: does a CPU baseline pay for rustc.wasm? rustc.wasm of the store compiled with LLVM at x86-64 (v1) and at x86-64-v3, and with plain Cranelift (the production
# way today), the same cargo build with each, rounds interleaved so that drift hits all three alike.
#   scripts/remote.sh run <branch> ubuntu-24.04 'STORE_RUN=49031139167 PERF_RUN=49294354965 bash libs/azci-tools/wasmer-perf/rustc-baseline.sh' --lineage wperf-rcbase --artifacts $'azci-out/wasmer-perf/*'
# STORE_RUN: the engine that runs the artifacts (as a node does). PERF_RUN: an engine with the LLVM backend, used only to compile (`wasmer compile --llvm -m ...`).
# SET (default regex), ROUNDS (default 5), JOBS (default 4), BUDGET_S (default 5400: no new round starts later).
# The artifact goes where the engine looks for rustc.wasm: the cache file of the Cranelift compile, under its name. After the rounds the file must be unchanged: if the engine had
# refused the artifact it would have replaced it by a Cranelift compile, and the numbers would be those of Cranelift.
# x86-64 only: the baselines are the ones of tools.json's baseline-bench.sh (v1 = sse2; v3 = sse2 sse3 ssse3 sse4.1 sse4.2 popcnt avx avx2 bmi bmi2 fma lzcnt).
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$HERE/common.sh"
wp_setup rcbase
wp_tools_branch || exit 1
STORE_RUN="${STORE_RUN:-49031139167}"; PERF_RUN="${PERF_RUN:?PERF_RUN, an engine run that has the LLVM backend}"
SET="${SET:-regex}"; ROUNDS="${ROUNDS:-5}"; JOBS="${JOBS:-4}"; BUDGET_S="${BUDGET_S:-5400}"
[ "$(uname -m)" = x86_64 ] || { echo "RESULT | rcbase | not run | x86-64 only"; exit 0; }
wp_engine "$STORE_RUN" "$T/engine-store" || exit 1; W="$WP_ENGINE_FILE"
wp_engine "$PERF_RUN" "$T/engine-perf" || exit 1; WL="$WP_ENGINE_FILE"
unset GH_TOKEN GITHUB_TOKEN
sudo apt-get install -y -qq time >/dev/null 2>&1
rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; C="$T/dl/cargo/package"
[ -f "$R/bin/rustc.wasm" ] && [ -f "$C/bin/cargo.wasm" ] || { echo "RESULT | rcbase | FAIL | the npm packages did not unpack"; exit 1; }
echo "RESULT | rcbase | rustc.wasm $(stat -c %s "$R/bin/rustc.wasm") bytes sha256 $(sha256sum "$R/bin/rustc.wasm" | cut -c1-16) | cargo.wasm $(stat -c %s "$C/bin/cargo.wasm") bytes"

echo "=================== the cache file the engine looks up for rustc.wasm"
LEARN="$T/home-learn"; mkdir -p "$LEARN"
WASMER_DIR="$LEARN" "$W" run --cranelift --stack-size 33554432 "$R/bin/rustc.wasm" --volume "$R:/rust" --env RUSTC_SYSROOT=/rust -- --version > "$T/log/learn.log" 2>&1
BIN="$(find "$LEARN/cache" -type f -name '*.bin' -printf '%s %p\n' 2>/dev/null | sort -rn | head -n 1 | cut -d' ' -f2-)"
[ -n "$BIN" ] || { echo "RESULT | rcbase | FAIL | no cache file after a run: $(tail -n 2 "$T/log/learn.log" | cut -c1-200)"; exit 1; }
REL="${BIN#$LEARN/}"
echo "RESULT | rcbase | cache file | $REL | $(stat -c %s "$BIN") bytes (the Cranelift compile) | $(tail -n 1 "$T/log/learn.log" | cut -c1-80)"
STEM="$(basename "$BIN" .bin | tr A-F a-f)"
[ "$(sha256sum "$R/bin/rustc.wasm" | cut -d' ' -f1)" = "$STEM" ] && echo "RESULT | rcbase | the cache file name is the sha256 of rustc.wasm" || echo "RESULT | rcbase | the cache file name is NOT the sha256 of rustc.wasm ($STEM)"

echo "=================== LLVM compiles of rustc.wasm"
V2="-m sse2 -m sse3 -m ssse3 -m sse4.1 -m sse4.2 -m popcnt"
declare -A FL=([v1]="-m sse2" [v3]="$V2 -m avx -m avx2 -m bmi -m bmi2 -m fma -m lzcnt")
for v in v1 v3; do
  t0=$SECONDS
  /usr/bin/time -f "%e %M %x" -o "$T/log/c-$v.time" timeout 3600 "$WL" compile "$R/bin/rustc.wasm" -o "$T/rustc.$v.wasmu" --llvm --target x86_64-unknown-linux-gnu ${FL[$v]} < /dev/null > "$T/log/c-$v.log" 2>&1
  read -r ct cm cx < <(tail -n 1 "$T/log/c-$v.time"); cm=$((cm / 1024))
  echo "RESULT | rcbase | compile $v | $ct s | $cm MB peak | exit $cx | artifact $(stat -c %s "$T/rustc.$v.wasmu" 2>/dev/null || echo 0) bytes | flags ${FL[$v]}"
  [ "$cx" = 0 ] || { tail -n 3 "$T/log/c-$v.log" | cut -c1-200; }
done
for v in v1 v3 cl; do
  mkdir -p "$T/home-$v"; cp -a "$LEARN/." "$T/home-$v/"
  [ "$v" = cl ] || { [ -s "$T/rustc.$v.wasmu" ] && cp "$T/rustc.$v.wasmu" "$T/home-$v/$REL"; }
  echo "RESULT | rcbase | home $v | $(sha256sum "$T/home-$v/$REL" | cut -c1-16) | $(stat -c %s "$T/home-$v/$REL") bytes"
done

echo "=================== the project"
mkdir -p "$T/sets" "$T/tmp"
case "$SET" in
  regex) DEPS='regex = "1"'; MAIN='fn main() { let re = regex::Regex::new(r"^(\d{4})-(\d{2})-(\d{2})$").unwrap(); println!("{}", re.is_match("2026-12-12")); }';;
  *) echo "RESULT | rcbase | FAIL | unknown SET $SET"; exit 1;;
esac
d="$T/sets/$SET"; mkdir -p "$d/src"
printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n%s\n' "$SET" "$DEPS" > "$d/Cargo.toml"
printf '%s\n' "$MAIN" > "$d/src/main.rs"
(cd "$d" && mkdir -p .cargo && RUSTUP_TOOLCHAIN=1.98.1 cargo vendor --versioned-dirs vendor > .cargo/config.toml 2>/dev/null)
sed 's|directory = "vendor"|directory = "/work/vendor"|' "$d/.cargo/config.toml" > "$d/.cargo/wasm-config.toml"
echo "RESULT | rcbase | project $SET | $(find "$d/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates | $(find "$d/vendor" -name '*.rs' | xargs cat | wc -l) lines of Rust"
CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false --config 'host.rustflags=["--target","wasm32-wasip1"]')
wasm_cmd() { # <home> <target dir name>
  local home="$1" td="$2" e
  printf '%s\n' env "WASMER_DIR=$home" "$W" run --cranelift --stack-size 33554432
  printf '%s\n' "$C/bin/cargo.wasm" --volume "$R:/rust" --volume "$C:/cargo" --volume "$d:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp"
  for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp PATH=/rust/bin:/cargo/bin:/bin \
    CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="$JOBS" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1; do printf '%s\n' --env "$e"; done
  printf '%s\n' -- "${CF[@]}" --config /work/.cargo/wasm-config.toml build --release --offline --locked --manifest-path /work/Cargo.toml --target-dir "/work/$td"
}
mkdir -p "$T/home"
echo "=================== warm-up (compiles cargo.wasm in each home, fills the page cache), then $ROUNDS rounds, v1 v3 cl interleaved"
declare -A TS
for v in v1 v3 cl; do
  mapfile -t cmd < <(wasm_cmd "$T/home-$v" "wasm-$v-warm")
  /usr/bin/time -f "%e %U %S %M" -o "$T/t-warm-$v" timeout 3000 "${cmd[@]}" > "$T/log/warm-$v.log" 2>&1; code=$?
  echo "RESULT | rcbase | warm-up $v | exit $code | $(tail -n 1 "$T/t-warm-$v") wall user system maxrss_kB | $(grep -a -m1 -E '^error|panicked|incompatible' "$T/log/warm-$v.log" | cut -c1-200)"
  grep -q Finished "$T/log/warm-$v.log" || tail -n 6 "$T/log/warm-$v.log" | cut -c1-200
done
done_rounds=0
for i in $(seq 1 "$ROUNDS"); do
  [ $((SECONDS - START)) -gt "$BUDGET_S" ] && { echo "RESULT | rcbase | budget | no round $i or later (BUDGET_S $BUDGET_S)"; break; }
  for v in v1 v3 cl; do
    mapfile -t cmd < <(wasm_cmd "$T/home-$v" "wasm-$v-$i")
    /usr/bin/time -f "%e %U %S %M" -o "$T/t-$v-$i" timeout 3000 "${cmd[@]}" > "$T/log/r-$v-$i.log" 2>&1; code=$?
    if [ $code -eq 0 ] && grep -q Finished "$T/log/r-$v-$i.log"; then
      read -r w u s m < "$T/t-$v-$i"; TS[$v]="${TS[$v]:-} $w"
      echo "RESULT | rcbase | round $i | $v | wall $w s user $u system $s maxrss $m kB"
    else
      echo "RESULT | rcbase | round $i | $v | FAIL exit $code | $(grep -a -m1 -E '^error|panicked' "$T/log/r-$v-$i.log" | cut -c1-200)"
    fi
  done
  done_rounds=$i
done
echo "=================== result"
med() { echo "$@" | tr ' ' '\n' | grep . | sort -n | awk '{v[NR] = $1} END{if (NR) printf "%.2f", v[int((NR + 1) / 2)]; else print "-"}'; }
mn() { echo "$@" | tr ' ' '\n' | grep . | sort -n | head -n 1; }
mx() { echo "$@" | tr ' ' '\n' | grep . | sort -n | tail -n 1; }
for v in v1 v3 cl; do
  echo "RESULT | rcbase | $v | median $(med ${TS[$v]:-}) s of $(echo ${TS[$v]:-} | wc -w) | min $(mn ${TS[$v]:-}) max $(mx ${TS[$v]:-}) | file after the rounds: $([ "$(sha256sum "$T/home-$v/$REL" | cut -c1-16)" = "$(sha256sum "$([ "$v" = cl ] && echo "$BIN" || echo "$T/rustc.$v.wasmu")" | cut -c1-16)" ] && echo unchanged || echo CHANGED)"
done
a="$(med ${TS[v1]:-})"; b="$(med ${TS[v3]:-})"; c="$(med ${TS[cl]:-})"
awk -v a="$a" -v b="$b" -v c="$c" 'BEGIN{ if (a + 0 > 0 && b + 0 > 0) printf "RESULT | rcbase | ratio | v1 / v3 = %.3f (v1 %.2f s, v3 %.2f s)\n", a / b, a, b; if (c + 0 > 0 && b + 0 > 0) printf "RESULT | rcbase | ratio | cranelift / v3 = %.3f (cranelift %.2f s)\n", c / b, c }'
echo "RESULT | rcbase | done | $((SECONDS - START)) s | $done_rounds rounds"
