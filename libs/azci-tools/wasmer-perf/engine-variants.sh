#!/usr/bin/env bash
# engine-variants.sh: ONE job on ONE runner. The same cargo build, natively and in WASM, and where the time of the WASM build goes.
#   scripts/remote.sh run ci-wip/wasmer-perf ubuntu-24.04 'bash libs/azci-tools/wasmer-perf/engine-variants.sh' --lineage wperf-ev --artifacts $'azci-out/wasmer-perf/*'
# The engine is built here: Wasmer v7.6.0 (5684dea) with the ten patch files of libs/azci-tools/wasmer-perf/handover in the order of series.txt, and the
# local patch perfidx (the perf map names a function that has no name; nothing else changes). Features cranelift, singlepass, llvm. Symbols kept, frame
# pointers on. It is not the engine of the store (the store engine has no LLVM and is stripped); the numbers say so.
# The program: the regex set (5 crates, 176,168 lines of Rust), cargo build --release for wasm32-wasip1, 4 jobs, a new target folder for every build.
# Variants:
#   native  the toolchain 1.98.1 of the runner
#   cl      cargo.wasm and rustc.wasm of the store, run by this engine with Cranelift (the first run compiles them, the later runs are warm)
#   l3      the same with LLVM artifacts for x86-64-v3 (the stored ones of ARTIFACT_RUN; when the engine does not take them they are compiled here)
# Phases (each one goes on when an earlier one failed):
#   1 setup   2 engine   3 modules and homes   4 timed reps (clean: no tracing, no perf, no strace; interleaved rounds; medians)
#   5 recorded reps (one per variant and tool, each its own repetition; their wall time is never a result)
#   6 four builds at once (ledger row 17: three of four did not start, ENOENT), the logs are kept
#   7 the tests of the merged branch MERGED_SHA
# The job has 120 minutes. The phases 5 and 6 have a cap of their own, and a test command gets what is left of HARD_S.
# Output: lines "RESULT | ev | ..." in the log; azci-out/wasmer-perf/record-<variant>-<run id>/ (the tables of the recorded reps, a few MB, no raw perf data);
# azci-out/wasmer-perf/enoent/ (small logs); the tables are also appended to the job summary.
# ROUNDS (5), JOBS (4), HARD_S (6300: the job has 7200 s, the steps before and after this script take about 10 minutes), REC_CAP_S (2700), EN_CAP_S (1200), STORE_RUN (the store engine, for phase 6), ARTIFACT_RUN, MERGED_SHA, STRIPPED_SHA.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$HERE/common.sh"
REC="$(cd "$HERE/../record" && pwd)"
ROUNDS="${ROUNDS:-5}"; JOBS="${JOBS:-4}"; HARD_S="${HARD_S:-6300}"; REC_CAP_S="${REC_CAP_S:-2700}"; EN_CAP_S="${EN_CAP_S:-1200}"
STORE_RUN="${STORE_RUN:-49031139167}"; ARTIFACT_RUN="${ARTIFACT_RUN:-49018810775}"
MERGED_SHA="${MERGED_SHA:-0bde3329eccf9757d1f9137a4dec23867c074bf9}"
STRIPPED_SHA="${STRIPPED_SHA:-b5ebd5e0664a144b348a95f6fd04e5682360ea43}"
FORK=https://github.com/fschutt/wasmer.git
RID="${GITHUB_RUN_ID:-local}"
FEATURES="cranelift,singlepass,llvm"
V3FLAGS=(-m sse2 -m sse3 -m ssse3 -m sse4.1 -m sse4.2 -m popcnt -m avx -m avx2 -m bmi -m bmi2 -m fma -m lzcnt)
CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false --config 'host.rustflags=["--target","wasm32-wasip1"]')
export NO_COLOR=1
WK_ENGINE=""; WK_HOME=""; WK_TD=""; WK_WORK=""; WK_TMP=""; WK_HOMEVOL=""; WK_LOG=""; WK_PROF=0
W=""; WSTORE=""; ENGINE_NOTE=""; PROJ=""; PROJ0=""; R=""; C=""; REL=""; LEARN=""; PERF=""; L3_OK=0
T_WALL=""; T_USER=""; T_SYS=""; T_RSS=""; T_CODE=0; EN_FIN=0
declare -A DIGEST ARTF TS CPU FIRST MDG
CMD=()
VARS=()

left() { echo $((HARD_S - (SECONDS - START))); }
say() { echo "RESULT | ev | $*"; }
disk() { say "disk | $1 | $(df -h / /mnt 2>/dev/null | awk 'NR>1{printf "%s %s free of %s; ", $6, $4, $2}')"; }
stat_row() { echo "$@" | tr ' ' '\n' | grep . | sort -n | awk '{v[NR] = $1} END{if (NR) printf "median %.2f s of %d (min %.2f, max %.2f)", v[int((NR + 1) / 2)], NR, v[1], v[NR]; else printf "no value"}'; }
medv() { echo "$@" | tr ' ' '\n' | grep . | sort -n | awk '{v[NR] = $1} END{if (NR) printf "%.3f", v[int((NR + 1) / 2)]; else print "0"}'; }
phase() { # <name> <function>: runs a phase, says how long it took, never stops the script
  local name="$1" t0=$SECONDS code; shift
  echo "=================== phase $name (at $((SECONDS - START)) s of the script, $(left) s left of HARD_S)"
  "$@"; code=$?
  say "phase $name | exit $code | $((SECONDS - t0)) s | at $((SECONDS - START)) s of the script"
  return 0
}
summary() { [ -n "${GITHUB_STEP_SUMMARY:-}" ] && printf '%s\n' "$@" >> "$GITHUB_STEP_SUMMARY"; return 0; }

# wcmd: the words of one cargo.wasm run, one per line. What differs between the runs is in the WK_* variables.
wcmd() {
  local e
  printf '%s\n' env "WASMER_DIR=$WK_HOME"
  [ -n "$WK_LOG" ] && printf '%s\n' "RUST_LOG=$WK_LOG"
  printf '%s\n' "$WK_ENGINE" run --cranelift --stack-size 33554432
  [ "$WK_PROF" = 1 ] && printf '%s\n' --profiler perfmap
  printf '%s\n' "$C/bin/cargo.wasm" --volume "$R:/rust" --volume "$C:/cargo" --volume "$WK_WORK:/work" --volume "$WK_HOMEVOL:/home" --volume "$WK_TMP:/tmp"
  for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp PATH=/rust/bin:/cargo/bin:/bin \
    CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="$JOBS" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1; do printf '%s\n' --env "$e"; done
  printf '%s\n' -- "${CF[@]}" --config /work/.cargo/wasm-config.toml build --release --offline --locked --manifest-path /work/Cargo.toml --target-dir "/work/$WK_TD"
}
# vcmd <variant> <target dir name>: CMD gets the words of one build. The native build runs in the project folder.
vcmd() {
  local v="$1" td="$2"
  if [ "$v" = native ]; then
    mapfile -t CMD < <(printf '%s\n' env "CARGO_BUILD_JOBS=$JOBS" CARGO_INCREMENTAL=0 RUSTUP_TOOLCHAIN=1.98.1 cargo build --release --target wasm32-wasip1 --offline --locked --target-dir "$td")
    CMD=(bash -c 'cd "$1" && shift && exec "$@"' _ "$PROJ" "${CMD[@]}")
  else
    WK_ENGINE="$W"; WK_HOME="$T/home-$v"; WK_TD="$td"; WK_WORK="$PROJ"; WK_TMP="$T/tmp"; WK_HOMEVOL="$T/home"
    mapfile -t CMD < <(wcmd)
  fi
}
rl_digest() { find "$PROJ/$1" -name '*.rlib' -exec md5sum {} + 2>/dev/null | awk '{print $1}' | sort | md5sum | cut -c1-12; }
# timed <label>: runs CMD under /usr/bin/time; T_WALL T_USER T_SYS T_RSS are set when the build finished
timed() {
  local lbl="$1"
  /usr/bin/time -f "%e %U %S %M" -o "$T/log/t-$lbl" timeout 1500 "${CMD[@]}" > "$T/log/o-$lbl.log" 2>&1
  T_CODE=$?
  if [ "$T_CODE" -eq 0 ] && grep -q Finished "$T/log/o-$lbl.log"; then read -r T_WALL T_USER T_SYS T_RSS < <(tail -n 1 "$T/log/t-$lbl"); return 0; fi
  say "build failed | $lbl | exit $T_CODE | $(grep -a -m1 -E '^error|panicked|could not' "$T/log/o-$lbl.log" | cut -c1-200)"
  tail -n 4 "$T/log/o-$lbl.log" | cut -c1-200
  return 1
}
modfile() { case "$1" in rustc) echo "$R/bin/rustc.wasm";; cargo) echo "$C/bin/cargo.wasm";; *) echo "";; esac; }
cachestem() { find "$LEARN/$REL" -maxdepth 1 -type f -iname "$1.bin" -printf '%f' 2>/dev/null | sed 's/\.bin$//'; }
mkhome() { # <variant> <module names...>: the artifacts under the cache file names in a WASMER_DIR
  local v="$1" n; shift
  mkdir -p "$T/home-$v/$REL"
  for n in "$@"; do cp "${ARTF[$n]}" "$T/home-$v/$REL/${DIGEST[$n]}.bin"; done
  for n in "$@"; do say "home $v | $n installed as ${DIGEST[$n]}.bin | sha256 $(sha256sum "$T/home-$v/$REL/${DIGEST[$n]}.bin" | cut -c1-16)"; done
}
checkhome() { # <variant> <module>: did the engine keep the artifact?
  [ "$(sha256sum "$T/home-$1/$REL/${DIGEST[$2]}.bin" 2> /dev/null | cut -c1-16)" = "$(sha256sum "${ARTF[$2]}" | cut -c1-16)" ] && echo "unchanged (the engine used it)" || echo "REPLACED (the engine did not accept it)"
}
# a run that loads each of the two modules once: a refused artifact is replaced by a Cranelift compile, checkhome sees that
touch_modules() { # <home>
  WASMER_DIR="$1" "$W" run --cranelift --stack-size 33554432 "$R/bin/rustc.wasm" --volume "$R:/rust" --env RUSTC_SYSROOT=/rust -- --version > /dev/null 2>&1
  WASMER_DIR="$1" "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" --volume "$C:/cargo" --env HOME=/tmp -- --version > /dev/null 2>&1
}
perf_trace_ok() { "$PERF" trace -s -o "$T/log/pt-test.txt" -- true > /dev/null 2>&1 && grep -q -E 'syscall|events' "$T/log/pt-test.txt"; }

if [ "${EV_SOURCE_ONLY:-0}" = 1 ]; then return 0 2>/dev/null || exit 0; fi

wp_setup ev

# ----------------------------------------------------------------------------- 1 setup
ph_setup() {
  [ "$(uname -m)" = x86_64 ] || { say "not run | x86-64 only (the stored artifacts are x86-64-v3)"; return 1; }
  disk start
  sudo apt-get update -qq > /dev/null 2>&1
  sudo apt-get install -y -qq strace time > /dev/null 2>&1
  wp_perf_tools
  sudo mount -o remount,mode=755 /sys/kernel/tracing > /dev/null 2>&1
  say "tools | $(strace -V 2>&1 | head -n 1) | $(/usr/bin/time --version 2>&1 | head -n 1) | tracefs mode $(stat -c %a /sys/kernel/tracing 2>/dev/null || echo none)"
  # the engine of the store (phase 6 repeats the failure on it) and the stored artifacts: the token of the runner is used here and then dropped
  wp_engine "$STORE_RUN" "$T/engine-store" && WSTORE="$WP_ENGINE_FILE"
  mkdir -p "$T/arts"
  gh run download "$ARTIFACT_RUN" --repo fschutt/azul -n remote-Linux -D "$T/arts" > "$T/log/dl-arts.log" 2>&1 || { cat "$T/log/dl-arts.log"; say "stored artifacts | none (run $ARTIFACT_RUN did not download)"; }
  unset GH_TOKEN GITHUB_TOKEN
  # LLVM 23 for the engine, as engine-build.sh installs it
  wp_get "$T/dl/llvm.sh" https://apt.llvm.org/llvm.sh
  sudo bash "$T/dl/llvm.sh" 23 > "$T/log/llvm-sh.log" 2>&1; echo "llvm.sh exit $?"
  sudo apt-get install -y -qq llvm-23-dev libpolly-23-dev libzstd-dev zlib1g-dev libxml2-dev libffi-dev libedit-dev >> "$T/log/llvm-sh.log" 2>&1; echo "apt dev exit $?"
  [ -x /usr/lib/llvm-23/bin/llvm-config ] || { tail -n 5 "$T/log/llvm-sh.log"; say "setup | no llvm-config 23"; return 1; }
  disk "after setup"
  return 0
}

# ----------------------------------------------------------------------------- 2 engine
ph_engine() {
  local ws="$T/wasmer-src" tgt="$T/engine-target" t0 mine want avail
  avail="$(df -BG --output=avail /mnt 2> /dev/null | tail -n 1 | tr -dc 0-9)"
  if [ "${avail:-0}" -ge 12 ] && sudo mkdir -p /mnt/wperf 2> /dev/null && sudo chown "$(id -u):$(id -g)" /mnt/wperf 2> /dev/null; then tgt=/mnt/wperf/engine-target; fi
  say "engine | target folder $tgt"
  git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$ws" 2>&1 | tail -n 2
  (cd "$ws" && git submodule -q update --init --depth 1 lib/napi 2>&1 | tail -n 1; say "source | $(git rev-parse HEAD) | $(git describe --tags 2>/dev/null)")
  python3 -I - "$HERE/handover" "$ws" <<'PYX'
import os, subprocess, sys
series, ws = sys.argv[1:3]
for name in open(os.path.join(series, "series.txt")).read().split():
    found = [os.path.join(series, sub, name + ".patch") for sub in ("first-engine", "wasmer-bugs") if os.path.exists(os.path.join(series, sub, name + ".patch"))]
    if not found:
        print("MISSING", name)
        continue
    r = subprocess.run(["git", "apply", found[0]], cwd=ws, capture_output=True, text=True)
    print("%s %s %s" % ("applied" if r.returncode == 0 else "FAILED", os.path.relpath(found[0], series), r.stderr.strip()[:300]))
PYX
  # the tree of the series must be the tree of the stripped branch (the napi folder is a repository of its own)
  (cd "$ws" && git remote add fork "$FORK" 2> /dev/null; git fetch -q --depth 1 fork "$STRIPPED_SHA" 2>&1 | tail -n 2
   git add -A -- . ':!lib/napi' 2> /dev/null
   mine="$(git write-tree)"; want="$(git rev-parse 'FETCH_HEAD^{tree}')"
   say "series | tree $mine | stripped branch $STRIPPED_SHA tree $want | $([ "$mine" = "$want" ] && echo EQUAL || echo DIFFERENT)"
   [ "$mine" = "$want" ] || git diff --cached --stat "$want" 2> /dev/null | tail -n 12)
  python3 -I "$HERE/local-patches.py" "$ws" perfidx || { say "engine | local patch perfidx did not apply"; return 1; }
  (cd "$ws" && rustup toolchain install --profile minimal --no-self-update 2>&1 | tail -n 1; rustup show active-toolchain 2>&1 | head -n 1)
  t0=$SECONDS
  (cd "$ws" && LLVM_SYS_231_PREFIX=/usr/lib/llvm-23 CARGO_TARGET_DIR="$tgt" CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=line-tables-only RUSTFLAGS="-C force-frame-pointers=yes" \
    timeout 3300 cargo build --release --manifest-path lib/cli/Cargo.toml --features "$FEATURES" --bin wasmer --locked > "$T/log/build.log" 2>&1; echo "cargo exit $?")
  say "engine build | $((SECONDS - t0)) s | features $FEATURES | $(grep -a -m3 -E '^error' -A4 "$T/log/build.log" | cut -c1-200 | tr '\n' ' ')"
  if [ -x "$tgt/release/wasmer" ]; then
    W="$tgt/release/wasmer"; ENGINE_NOTE="engine: the series of ten patches and perfidx, built in this job"
    say "engine | $W | $(stat -c %s "$W") bytes | sha384 $(sha384sum "$W" | cut -c1-24) | $("$W" --version 2>&1 | head -n 1)"
    say "engine | $("$W" compilers 2>&1 | tr '\n' ' ' | cut -c1-150)"
    # logging: no static cap on the level (a feature max_level_* of tracing), not the feature disable-all-logging
    (cd "$ws" && for crate in tracing wasmer-wasix; do
       cargo tree --manifest-path lib/cli/Cargo.toml --features "$FEATURES" --locked --offline -e features -i "$crate" > "$T/log/tree-$crate.txt" 2>&1; echo "$?" > "$T/log/tree-$crate.exit"
     done
     say "logging | cargo tree of tracing: exit $(cat "$T/log/tree-tracing.exit"), $(grep -c max_level "$T/log/tree-tracing.txt") lines name a max_level feature | cargo tree of wasmer-wasix: exit $(cat "$T/log/tree-wasmer-wasix.exit"), $(grep -c disable-all-logging "$T/log/tree-wasmer-wasix.txt") lines name disable-all-logging | features of wasmer-wasix: $(grep -a -o -E 'wasmer-wasix feature .[a-z0-9_-]*.' "$T/log/tree-wasmer-wasix.txt" | sort -u | sed 's/wasmer-wasix feature //' | tr '\n' ' ')")
  else
    tail -n 30 "$T/log/build.log" | cut -c1-220
    if [ -n "$WSTORE" ]; then W="$WSTORE"; ENGINE_NOTE="engine: THE STORE ENGINE of run $STORE_RUN (the series did not build; this is not the engine the job was made for)"; fi
    say "engine | the series did not build | $ENGINE_NOTE"
    return 1
  fi
  disk "after the engine build"
  return 0
}

# ----------------------------------------------------------------------------- 3 modules and homes
# The engine does not take the stored artifacts, or there are none: compile them here with LLVM for x86-64-v3 (about 10 minutes).
l3_compile() {
  local n mf
  say "l3 | compiling rustc.wasm and cargo.wasm here with LLVM (x86-64-v3, opt aggressive, the default of the engine)"
  for n in rustc cargo; do
    mf="$(modfile "$n")"
    /usr/bin/time -f "%e %M %x" -o "$T/log/c3-$n.time" timeout 2400 "$W" compile "$mf" -o "$T/l3c.$n.wasmu" --llvm --target x86_64-unknown-linux-gnu "${V3FLAGS[@]}" < /dev/null > "$T/log/c3-$n.log" 2>&1
    say "l3 compile | $n | $(tail -n 1 "$T/log/c3-$n.time") (wall s, peak kB, exit) | $(stat -c %s "$T/l3c.$n.wasmu" 2> /dev/null || echo 0) bytes"
    ARTF[$n]="$T/l3c.$n.wasmu"
  done
  mkhome l3 rustc cargo
  touch_modules "$T/home-l3"
}
ph_modules() {
  [ -x "$W" ] || { say "modules | no engine"; return 1; }
  rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 > /dev/null 2>&1
  (cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts > /dev/null 2>&1 && tar -xzf ./*.tgz)
  (cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts > /dev/null 2>&1 && tar -xzf ./*.tgz)
  R="$T/dl/rust/package"; C="$T/dl/cargo/package"
  [ -f "$R/bin/rustc.wasm" ] && [ -f "$C/bin/cargo.wasm" ] || { say "modules | the npm packages of rustc and cargo did not unpack"; return 1; }
  say "modules | rustc.wasm $(stat -c %s "$R/bin/rustc.wasm") bytes | cargo.wasm $(stat -c %s "$C/bin/cargo.wasm") bytes | native $(RUSTUP_TOOLCHAIN=1.98.1 rustc -vV | sed -n 2p)"
  # the project: the regex set, vendored
  PROJ="$T/sets/regex"; PROJ0="$T/sets/regex-clean"
  mkdir -p "$PROJ/src" "$T/tmp" "$T/home"
  printf '[package]\nname = "regex"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\nregex = "1"\n' > "$PROJ/Cargo.toml"
  printf '%s\n' 'fn main() { let re = regex::Regex::new(r"^(\d{4})-(\d{2})-(\d{2})$").unwrap(); println!("{}", re.is_match("2026-12-12")); }' > "$PROJ/src/main.rs"
  (cd "$PROJ" && mkdir -p .cargo && RUSTUP_TOOLCHAIN=1.98.1 cargo vendor --versioned-dirs vendor > .cargo/config.toml 2> "$T/log/vendor.log")
  sed 's|directory = "vendor"|directory = "/work/vendor"|' "$PROJ/.cargo/config.toml" > "$PROJ/.cargo/wasm-config.toml"
  cp -a "$PROJ" "$PROJ0"
  say "project regex | $(find "$PROJ/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates | $(find "$PROJ/vendor" -name '*.rs' | xargs cat | wc -l) lines of Rust | $(ls "$PROJ/vendor" | tr '\n' ' ')"
  say "project regex | wasm32-wasip1 installed for 1.98.1: $(RUSTUP_TOOLCHAIN=1.98.1 rustup target list --installed 2> /dev/null | tr '\n' ' ')"
  # which cache file does the engine use for each module? Run each once with Cranelift in a scratch home
  LEARN="$T/home-learn"; mkdir -p "$LEARN"
  touch_modules "$LEARN"
  REL="$(dirname "$(cd "$LEARN" && find cache -type f -name '*.bin' | head -n 1)")"
  say "modules | cache folder $REL | .bin files after the learning runs: $(cd "$LEARN" && find cache -type f -name '*.bin' -printf '%f %s; ')"
  # the stored LLVM artifacts: the key is "sha384:" and the sha384 of the module, the cache file is named by the sha256 of the same bytes
  local aj adir n d f mf have st
  aj="$(find "$T/arts" -name artifacts.json 2> /dev/null | head -n 1)"; adir="$(dirname "${aj:-/nonexistent}")"
  for n in rustc cargo; do
    DIGEST[$n]=""; ARTF[$n]=""
    mf="$(modfile "$n")"
    st="$(cachestem "$(sha256sum "$mf" | cut -d' ' -f1)")"
    [ -n "$st" ] || { say "modules | $n | the engine wrote no cache file named by the sha256 of the module"; continue; }
    DIGEST[$n]="$st"
    [ -n "$aj" ] || continue
    d=""; f=""
    read -r d f < <(python3 -I - "$aj" "$n" <<'PYA'
import json, sys
for a in json.load(open(sys.argv[1]))["artifacts"]:
    if a["name"] == sys.argv[2]:
        print(a["module"].lower(), a["file"])
        break
PYA
)
    have="sha384:$(sha384sum "$mf" | cut -d' ' -f1)"
    if [ -n "$d" ] && [ "$have" = "$d" ]; then
      ARTF[$n]="$adir/$f"
      say "modules | $n | stored artifact $f, same module (sha384 key equal) | $(stat -c %s "${ARTF[$n]}") bytes | cache file $st.bin"
    else say "modules | $n | the module here ($have) is NOT the module of the stored artifact (${d:-none})"; fi
  done
  mkdir -p "$T/home-cl/$REL"
  L3_OK=0
  if [ -n "${DIGEST[rustc]}" ] && [ -n "${DIGEST[cargo]}" ]; then
    if [ -n "${ARTF[rustc]}" ] && [ -n "${ARTF[cargo]}" ]; then
      mkhome l3 rustc cargo
      touch_modules "$T/home-l3"
      say "home l3 | the stored artifacts after one run: rustc $(checkhome l3 rustc); cargo $(checkhome l3 cargo)"
      [ "$(checkhome l3 rustc)" = "unchanged (the engine used it)" ] && [ "$(checkhome l3 cargo)" = "unchanged (the engine used it)" ] && L3_OK=1
    fi
    if [ "$L3_OK" != 1 ]; then
      l3_compile
      [ "$(checkhome l3 rustc)" = "unchanged (the engine used it)" ] && [ "$(checkhome l3 cargo)" = "unchanged (the engine used it)" ] && L3_OK=1
      say "home l3 | the compiled artifacts after one run: rustc $(checkhome l3 rustc); cargo $(checkhome l3 cargo)"
    fi
  fi
  say "modules | variant l3 usable: $L3_OK"
  disk "after the modules"
  return 0
}

# ----------------------------------------------------------------------------- 4 timed reps
ph_timed() {
  local v i
  [ -x "$W" ] && [ -n "$PROJ" ] || { say "timed | no engine or project"; return 1; }
  VARS=(native cl)
  [ "$L3_OK" = 1 ] && VARS+=(l3)
  say "timed | $ENGINE_NOTE | variants ${VARS[*]} | $ROUNDS rounds | jobs $JOBS | $(nproc) cpus"
  echo "--- the first run of each variant (cl compiles rustc.wasm and cargo.wasm now; l3 loads two artifacts; native is an ordinary build)"
  for v in "${VARS[@]}"; do
    vcmd "$v" "td-$v-first"
    if timed "$v-first"; then FIRST[$v]="$T_WALL"; MDG[$v]="$(rl_digest "td-$v-first")"; say "timed | first run | $v | wall $T_WALL s | user $T_USER s | system $T_SYS s | maxrss $T_RSS kB | rlib digest ${MDG[$v]}"; fi
  done
  echo "--- $ROUNDS rounds, the variants interleaved (clean: no tracing, no perf, no strace)"
  for i in $(seq 1 "$ROUNDS"); do
    for v in "${VARS[@]}"; do
      vcmd "$v" "td-$v-$i"
      if timed "$v-$i"; then
        TS[$v]="${TS[$v]:-} $T_WALL"; CPU[$v]="${CPU[$v]:-} $(awk -v u="$T_USER" -v s="$T_SYS" 'BEGIN{printf "%.2f", u + s}')"
        say "timed | round $i | $v | wall $T_WALL s | user $T_USER s | system $T_SYS s | maxrss $T_RSS kB | rlib digest $(rl_digest "td-$v-$i")"
      fi
    done
  done
  echo "--- result"
  for v in "${VARS[@]}"; do say "timed | $v | first run ${FIRST[$v]:-n/a} s | warm $(stat_row ${TS[$v]:-}) | cpu (user+system) $(stat_row ${CPU[$v]:-}) | measured (run $RID)"; done
  say "timed | rlib digests (equal: the same bytes in every rlib): $(for v in "${VARS[@]}"; do printf '%s %s; ' "$v" "${MDG[$v]:-n/a}"; done)"
  [ "$L3_OK" = 1 ] && say "timed | the artifacts of l3 after the rounds: rustc $(checkhome l3 rustc); cargo $(checkhome l3 cargo)"
  local nat cl l3 ncpu clcpu l3cpu
  nat="$(medv ${TS[native]:-})"; cl="$(medv ${TS[cl]:-})"; l3="$(medv ${TS[l3]:-})"
  ncpu="$(medv ${CPU[native]:-})"; clcpu="$(medv ${CPU[cl]:-})"; l3cpu="$(medv ${CPU[l3]:-})"
  awk -v n="$nat" -v c="$cl" -v l="$l3" -v nc="$ncpu" -v cc="$clcpu" -v lc="$l3cpu" -v rid="$RID" 'BEGIN{
    if (n + 0 > 0 && c + 0 > 0) printf "RESULT | ev | ratio | WASM Cranelift warm / native = %.2f wall (%.2f s and %.2f s), %.2f cpu | measured (run %s)\n", c / n, c, n, cc / nc, rid
    if (n + 0 > 0 && l + 0 > 0) printf "RESULT | ev | ratio | WASM LLVM v3 warm / native = %.2f wall (%.2f s and %.2f s), %.2f cpu | measured (run %s)\n", l / n, l, n, lc / nc, rid
    if (c + 0 > 0 && l + 0 > 0) printf "RESULT | ev | ratio | WASM Cranelift / LLVM v3 (both warm) = %.3f wall | measured (run %s)\n", c / l, rid }'
  summary "### Timed reps, clean (run $RID)" "" "$ENGINE_NOTE. The regex set, cargo build --release for wasm32-wasip1, $JOBS jobs, a new target folder each time, $ROUNDS rounds interleaved." "" \
    "| variant | first run s | warm median s | min | max | cpu median s |" "|---|---:|---:|---:|---:|---:|"
  for v in "${VARS[@]}"; do
    summary "| $v | ${FIRST[$v]:-n/a} | $(medv ${TS[$v]:-}) | $(echo ${TS[$v]:-} | tr ' ' '\n' | grep . | sort -n | head -n 1) | $(echo ${TS[$v]:-} | tr ' ' '\n' | grep . | sort -n | tail -n 1) | $(medv ${CPU[$v]:-}) |"
  done
  summary ""
  return 0
}

# ----------------------------------------------------------------------------- 5 recorded reps
rec_stat() { # <variant> <out dir>: perf stat and /usr/bin/time -v around one build
  local v="$1" out="$2" code
  vcmd "$v" "td-$v-rec-stat"
  /usr/bin/time -v -o "$out/time-stat.txt" timeout 600 "$PERF" stat -e task-clock,context-switches,cpu-migrations,page-faults,cycles,instructions -o "$out/perf-stat.txt" -- "${CMD[@]}" > "$T/log/rec-stat-$v.log" 2>&1
  code=$?
  say "record | stat | $v | exit $code | $(grep -a -E 'task-clock|cycles|instructions' "$out/perf-stat.txt" | tr -s ' ' | tr '\n' ';' | cut -c1-220) | peak rss $(grep -a 'Maximum resident' "$out/time-stat.txt" | awk '{print $NF}') kB (recorded rep)"
}
rec_perf() { # <variant> <out dir>: perf record of one build (the perf map names the generated code), then the layers and the hottest symbols
  local v="$1" out="$2" nat="" code data
  data="$T/perf-$v.data"
  if [ "$v" = native ]; then nat="--native"; else WK_PROF=1; fi
  vcmd "$v" "td-$v-rec-perf"; WK_PROF=0
  /usr/bin/time -v -o "$out/time-perf.txt" timeout 600 "$PERF" record -F 999 -g -o "$data" -- "${CMD[@]}" > "$T/log/rec-perf-$v.log" 2>&1
  code=$?
  say "record | perf record | $v | exit $code | data $(stat -c %s "$data" 2> /dev/null || echo 0) bytes | $(tail -n 2 "$T/log/rec-perf-$v.log" | tr '\n' ' ' | cut -c1-160)"
  "$PERF" report -i "$data" --stdio --no-children -g none --sort dso,sym -F overhead,dso,sym 2> /dev/null | grep -v -E '^#|^$' > "$T/perf-$v.report.txt"
  python3 -I "$REC/perf-layers.py" "$T/perf-$v.report.txt" --label "$v" --top 30 --time "$out/time-stat.txt" --stat "$out/perf-stat.txt" --out "$out" $nat
  if [ "$v" != native ]; then echo "--- finer groups of the same report (perf-classify.py)"; python3 -I "$HERE/perf-classify.py" "$T/perf-$v.report.txt" 5 | cut -c1-170; fi
  gzip -c "$T/perf-$v.report.txt" > "$out/perf-report-$v.txt.gz"
}
rec_trace() { # <variant> <out dir>: the guest system calls, from the trace log of the engine (stderr), summed up by the aggregator
  local v="$1" out="$2" code t0=$SECONDS
  WK_LOG='warn,wasmer_wasix=trace'; vcmd "$v" "td-$v-rec-trace"; WK_LOG=""
  /usr/bin/time -v -o "$out/time-trace.txt" timeout 1500 "${CMD[@]}" 2>&1 > "$T/log/rec-trace-$v.stdout" | python3 -I "$REC/trace-aggregate.py" --out "$out" --label "$v"
  code="${PIPESTATUS[0]}"
  say "record | trace | $v | exit $code | $((SECONDS - t0)) s (recorded rep: not a result)"
  python3 -I - "$out/trace-summary.json" <<'PYT'
import json, sys
try:
    d = json.load(open(sys.argv[1]))
except Exception as e:
    print("RESULT | ev | record | trace | no summary:", e)
    raise SystemExit
print("RESULT | ev | record | trace | lines %d, span closes %d, other %d" % (d["lines"], d["parsed"], d["other"]))
for name, r in list(d["syscalls"].items())[:8]:
    print("RESULT | ev | record | trace | %s | count %d | busy %.1f ms | mean %.1f us | max %.1f ms" % (name, r["count"], r["busy_ns"] / 1e6, r["mean_busy_ns"] / 1e3, r["max_busy_ns"] / 1e6))
PYT
}
rec_sys() { # <variant> <out dir>: the system calls of the host process: perf trace -s, else strace -f -c -w
  local v="$1" out="$2" code
  vcmd "$v" "td-$v-rec-sys"
  if perf_trace_ok; then
    timeout 600 "$PERF" trace -s -o "$T/sys-$v.txt" -- "${CMD[@]}" > "$T/log/rec-sys-$v.log" 2>&1; code=$?
    if python3 -I "$REC/host-syscalls.py" "$T/sys-$v.txt" --kind perf-trace --label "$v" --out "$out"; then say "record | host syscalls | $v | perf trace -s worked | exit $code"; return 0; fi
  fi
  say "record | host syscalls | $v | perf trace -s did not work here, using strace -f -c -w"
  vcmd "$v" "td-$v-rec-sys2"
  timeout 600 strace -f -c -w -o "$T/sys-$v.txt" "${CMD[@]}" > "$T/log/rec-sys2-$v.log" 2>&1; code=$?
  python3 -I "$REC/host-syscalls.py" "$T/sys-$v.txt" --kind strace --label "$v" --out "$out"
  say "record | host syscalls | $v | strace -f -c -w | exit $code"
}
ph_record() {
  local v out t0=$SECONDS
  [ -x "$W" ] && [ -n "$PERF" ] && [ -n "$PROJ" ] || { say "record | no engine, no perf or no project"; return 1; }
  # does the engine log the close of a system call? A short run (cargo.wasm --version) with the same filter, through the aggregator
  echo "--- preflight: a run of cargo.wasm --version with RUST_LOG=warn,wasmer_wasix=trace through trace-aggregate.py"
  timeout 120 env "WASMER_DIR=$T/home-cl" "RUST_LOG=warn,wasmer_wasix=trace" "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" --volume "$C:/cargo" --env HOME=/tmp -- --version 2>&1 > /dev/null \
    | python3 -I "$REC/trace-aggregate.py" --out "$T/pf-out" --label preflight --raw-mb 0 | sed -n '1,16p'
  for v in l3 cl native; do
    [ "$v" = l3 ] && [ "$L3_OK" != 1 ] && continue
    if [ $((SECONDS - t0)) -gt "$REC_CAP_S" ] || [ "$(left)" -lt 1800 ]; then say "record | $v | not run: the cap of the phase ($REC_CAP_S s) or the time left ($(left) s)"; continue; fi
    out="$OUTD/record-$v-$RID"; mkdir -p "$out"
    echo "=================== recorded reps of $v (each tool its own repetition; their wall time is NOT a result)"
    rec_stat "$v" "$out"
    rec_perf "$v" "$out"
    [ "$v" = native ] || rec_trace "$v" "$out"
    rec_sys "$v" "$out"
    say "record | $v | files: $(ls "$out" | tr '\n' ' ') | $(du -sk "$out" | cut -f1) kB"
  done
  say "record | all folders | $(du -sk "$OUTD"/record-* 2> /dev/null | awk '{s += $1} END{print s " kB"}') (the limit is 200 MB; no raw perf data is kept)"
}

# ----------------------------------------------------------------------------- 6 four builds at once
warm_home() { # <engine> <home> <label>: one build, so that the cache of this engine has the artifacts
  WK_ENGINE="$1"; WK_HOME="$2"; WK_TD="td-warm-$3"; WK_WORK="$PROJ"; WK_TMP="$T/tmp"; WK_HOMEVOL="$T/home"; WK_LOG=""; WK_PROF=0
  mapfile -t CMD < <(wcmd)
  timeout 900 "${CMD[@]}" > "$T/log/warm-$3.log" 2>&1
  say "enoent | warm | $3 | exit $? | finished: $(grep -a -c Finished "$T/log/warm-$3.log")"
}
# enoent_trial <label> <engine> <warm home> <n> <isolated: w own WASMER_DIR, t own /tmp, p own project folder, - nothing> <seconds between starts> [strace]
enoent_trial() {
  local label="$1" eng="$2" home="$3" n="$4" iso="$5" gap="$6" tr="${7:-}" k pids=() h tv wk hv fin=0 failed="" t0=$SECONDS
  for k in $(seq 1 "$n"); do
    h="$home"; tv="$T/tmp"; wk="$PROJ"; hv="$T/home-en-$label-$k"
    cp -a "$T/home" "$hv"
    case "$iso" in *w*) h="$T/wd-$label-$k"; cp -a "$home" "$h";; esac
    case "$iso" in *t*) tv="$T/tmp-$label-$k"; mkdir -p "$tv";; esac
    case "$iso" in *p*) wk="$T/proj-$label-$k"; cp -a "$PROJ0" "$wk";; esac
    WK_ENGINE="$eng"; WK_HOME="$h"; WK_TD="td-en-$label-$k"; WK_WORK="$wk"; WK_TMP="$tv"; WK_HOMEVOL="$hv"; WK_LOG="warn,wasmer_wasix=debug"; WK_PROF=0
    mapfile -t CMD < <(wcmd); WK_LOG=""
    if [ "$tr" = strace ]; then
      ( timeout 900 strace -f --seccomp-bpf -e 'trace=%file,mmap,munmap' -o "$T/log/en-$label-$k.strace" "${CMD[@]}" > "$T/log/en-$label-$k.log" 2>&1; echo $? > "$T/log/en-$label-$k.exit" ) &
    else
      ( timeout 600 "${CMD[@]}" > "$T/log/en-$label-$k.log" 2>&1; echo $? > "$T/log/en-$label-$k.exit" ) &
    fi
    pids+=($!)
    [ "$gap" -gt 0 ] && sleep "$gap"
  done
  wait "${pids[@]}"
  for k in $(seq 1 "$n"); do
    if grep -a -q Finished "$T/log/en-$label-$k.log" 2> /dev/null; then fin=$((fin + 1)); head -c 20000 "$T/log/en-$label-$k.log" > "$OUTD/enoent/$label-p$k-passed-head.log"; else failed="$failed $k"; fi
  done
  say "enoent | $label | $([ "$eng" = "$WSTORE" ] && echo "the store engine of run $STORE_RUN" || echo "the engine of this job") | $n at once, isolated '$iso', $gap s between starts${tr:+, $tr} | $fin of $n finished | $((SECONDS - t0)) s | measured (run $RID)"
  EN_FIN="$fin"
  for k in $failed; do
    say "enoent | $label | build $k failed | exit $(cat "$T/log/en-$label-$k.exit" 2> /dev/null) | $(grep -a -m1 -E 'could not execute|^error|panicked' "$T/log/en-$label-$k.log" | cut -c1-200)"
    head -c 1000000 "$T/log/en-$label-$k.log" > "$OUTD/enoent/$label-p$k-failed.log"
  done
  k="${failed# }"; k="${k%% *}"
  if [ -n "$k" ]; then
    echo "--- $label, build $k: lines of its log that name rustc.wasm, ENOENT or a spawn (first 30), then the last 8 lines"
    grep -a -n -i -E 'rustc\.wasm|noent|no such file|not found|spawn|exec' "$T/log/en-$label-$k.log" | head -n 30 | cut -c1-280
    tail -n 8 "$T/log/en-$label-$k.log" | cut -c1-280
    if [ "$tr" = strace ] && [ -s "$T/log/en-$label-$k.strace" ]; then
      echo "--- $label, build $k: the ENOENT lines of the strace that name a wasm file or the cargo and rust folders (first 30)"
      grep -a -E 'ENOENT' "$T/log/en-$label-$k.strace" | grep -a -E 'rustc|cargo|/rust|/work|wasm' | head -n 30 | cut -c1-260
      echo "--- the failed mmap and munmap calls (first 10)"
      grep -a -E 'mmap|munmap' "$T/log/en-$label-$k.strace" | grep -a -E '= -1 ' | head -n 10 | cut -c1-200
    fi
  fi
}
ph_enoent() {
  [ -x "$W" ] && [ -n "$PROJ" ] || { say "enoent | no engine"; return 1; }
  mkdir -p "$OUTD/enoent"
  local t0=$SECONDS eng_fail="" home_fail="" k fin=0
  say "enoent | the machine | open files limit $(ulimit -n) | processes limit $(ulimit -u) | max_map_count $(sysctl -n vm.max_map_count 2> /dev/null) | $(free -m | awk '/Mem/{print $2 " MB, " $7 " MB available"}') | $(nproc) cpus"
  if [ -x "$WSTORE" ]; then
    warm_home "$WSTORE" "$T/home-cl-store" store
    enoent_trial store-4 "$WSTORE" "$T/home-cl-store" 4 - 0
    [ "$EN_FIN" -lt 4 ] && { eng_fail="$WSTORE"; home_fail="$T/home-cl-store"; }
  fi
  enoent_trial new-4 "$W" "$T/home-cl" 4 - 0
  [ "$EN_FIN" -lt 4 ] && { eng_fail="$W"; home_fail="$T/home-cl"; }
  if [ -z "$eng_fail" ]; then say "enoent | not reproduced: four builds at once finished on the store engine and on this engine (ledger row 17 needs another look)"; return 0; fi
  say "enoent | reproduced | one shared resource is changed at a time"
  enoent_trial own-wasmer-dir "$eng_fail" "$home_fail" 4 w 0
  enoent_trial own-tmp "$eng_fail" "$home_fail" 4 t 0
  enoent_trial own-project "$eng_fail" "$home_fail" 4 p 0
  enoent_trial staggered-3s "$eng_fail" "$home_fail" 4 - 3
  for k in 1 2 3 4; do enoent_trial "seq-$k" "$eng_fail" "$home_fail" 1 - 0; fin=$((fin + EN_FIN)); done
  say "enoent | one after the other | $fin of 4 finished"
  if [ $((SECONDS - t0)) -lt "$EN_CAP_S" ] && [ "$(left)" -gt 2400 ]; then enoent_trial strace-4 "$eng_fail" "$home_fail" 4 - 0 strace; fi
  say "enoent | logs kept in the artifact: $(ls "$OUTD/enoent" | wc -l) files, $(du -sk "$OUTD/enoent" | cut -f1) kB"
}

# ----------------------------------------------------------------------------- 7 the tests of the merged branch
ph_tests() {
  local src="$T/merged" lbl cmd code t0 n=0 bad=0 item cap
  git clone -q --depth 2 --no-checkout "$FORK" "$src" 2>&1 | tail -n 2
  git -C "$src" fetch -q --depth 2 origin "$MERGED_SHA" 2>&1 | tail -n 2
  git -C "$src" checkout -q "$MERGED_SHA" 2>&1 | tail -n 2
  git -C "$src" submodule -q update --init --depth 1 lib/napi wasmer-test-files tests/wast/spec 2>&1 | tail -n 2
  say "tests | merged branch | head $(git -C "$src" rev-parse HEAD) | $([ "$(git -C "$src" rev-parse HEAD)" = "$MERGED_SHA" ] && echo same || echo DIFFERENT) | parent $(git -C "$src" rev-parse --short=10 'HEAD^' 2> /dev/null)"
  (cd "$src" && rustup toolchain install --profile minimal --no-self-update > /dev/null 2>&1; rustup component add rustfmt > /dev/null 2>&1; rustup show active-toolchain 2>&1 | head -n 1; cargo fmt --all -- --check > "$T/log/fmt.log" 2>&1; echo "RESULT | ev | tests | fmt | exit $?")
  export LLVM_SYS_231_PREFIX=/usr/lib/llvm-23
  local list=(
    "virtual-fs lib|-p virtual-fs --lib --locked"
    "wasmer-wasix path_link and exit_atomics|-p wasmer-wasix --locked --test path_link --test exit_atomics"
    "wasmer-wasix lib|-p wasmer-wasix --lib --locked"
    "wasmer-compiler-cranelift lib and aarch64_calls|-p wasmer-compiler-cranelift --locked --lib --test aarch64_calls"
    "wasmer-compiler lib|-p wasmer-compiler --lib --locked"
    "wasmer-cli backend|-p wasmer-cli --lib --locked backend"
  )
  for item in "${list[@]}"; do
    lbl="${item%%|*}"; cmd="${item#*|}"
    cap=$(( $(left) - 120 )); [ "$cap" -gt 2400 ] && cap=2400
    if [ "$cap" -lt 300 ]; then say "tests | $lbl | not run: $(left) s left of HARD_S"; continue; fi
    t0=$SECONDS; n=$((n + 1))
    (cd "$src" && timeout "$cap" cargo test $cmd > "$T/log/test-$n.log" 2>&1); code=$?
    say "tests | $lbl | exit $code | $((SECONDS - t0)) s | $(grep -a -E '^test result' "$T/log/test-$n.log" | tr '\n' ' ' | cut -c1-300)"
    grep -a -E '^test .* FAILED$|panicked at' "$T/log/test-$n.log" | head -n 12 | cut -c1-200
    [ "$code" -eq 0 ] || { bad=$((bad + 1)); grep -a -m6 -E '^error' -A6 "$T/log/test-$n.log" | cut -c1-200 | head -n 24; tail -n 6 "$T/log/test-$n.log" | cut -c1-200; }
  done
  say "tests | merged branch | $bad of $n test commands failed | $(grep -a -h -E '^test .* \.\.\. ok$' "$T"/log/test-*.log 2> /dev/null | wc -l) tests passed in all | not run on arm64, macOS or Windows"
}

# ----------------------------------------------------------------------------- run
phase setup ph_setup
phase engine ph_engine
phase modules ph_modules
phase timed ph_timed
phase record ph_record
phase enoent ph_enoent
phase tests ph_tests
disk end
say "done | $((SECONDS - START)) s | $ENGINE_NOTE | run $RID"
