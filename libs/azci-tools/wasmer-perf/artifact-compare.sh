#!/usr/bin/env bash
# artifact-compare.sh: how much faster is an LLVM artifact than a Cranelift one on a BIG program, on one runner, with the same engine?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WORKLOADS=cargo STORE_RUN=49031139167 PERF_RUN=49294354965 bash libs/azci-tools/wasmer-perf/artifact-compare.sh' --lineage wperf-acmp --artifacts $'azci-out/wasmer-perf/*'
#   scripts/remote.sh run <branch> ubuntu-24.04 'WORKLOADS=clang STORE_RUN=49031139167 PERF_RUN=49294354965 bash libs/azci-tools/wasmer-perf/artifact-compare.sh' --lineage wperf-acmp2 --artifacts $'azci-out/wasmer-perf/*'
# WORKLOADS (default "cargo clang"):
#   cargo  a cargo build --release of a small crate (SET, default regex) with the store's cargo.wasm and rustc.wasm (npm packages, as real.sh)
#   clang  the clang of the clang/clang package compiling sqlite3.c to a wasm32 object, -O2
# Variants of the engine's cache (each one has a fresh WASMER_DIR; the artifact is the cache file under the name of the module's sha256, as a node uses it):
#   cl     no artifact: the engine compiles with Cranelift on its first run (the way of today), it is the first-run cost of this variant
#   l3     the stored LLVM artifacts of ARTIFACT_RUN (x86-64-v3, opt aggressive) for every module of the workload that has one: rustc and cargo, or clang-16
#   l3r    (cargo only) the stored LLVM artifact for rustc.wasm only, cargo.wasm by Cranelift
#   l1r    (cargo only, V1=1) rustc.wasm compiled here with LLVM at x86-64 (-m sse2) by the engine of PERF_RUN, cargo.wasm by Cranelift: the baseline question of the coordinator
# STORE_RUN: the engine that runs the artifacts and is timed (the engine of the store, Cranelift and Singlepass only, as a node has it).
# PERF_RUN: an engine with the LLVM backend and symbols: it compiles l1r and runs the profile (perf record, groups of perf-classify.py).
# If an artifact is not usable by the engine its cache file is replaced by a Cranelift compile; the check after the rounds says so and the variant is NOT compared.
# ROUNDS (5), JOBS (4), BUDGET_S (5400: no new round starts later), PROFILE (1).
# MEM=1: after the rounds, 1 and MEMN (4) concurrent cargo builds per variant with the Rss and Pss of every wasmer process (is the code of an artifact shared between processes?).
#   The memory run: WORKLOADS=cargo ROUNDS=0 V1=0 PROFILE=0 MEM=1. Every concurrent build has its own copy of the cargo home (HOMEVOL); a build that does not finish prints the end of its log.
# FUNCS="231425 231428 ...": function indexes of rustc.wasm to describe (size, loops, calls, loads) with progs/wasm-func-info.py.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$HERE/common.sh"
wp_setup acmp
wp_tools_branch || exit 1
STORE_RUN="${STORE_RUN:-49031139167}"; PERF_RUN="${PERF_RUN:?PERF_RUN, an engine run that has the LLVM backend}"; ARTIFACT_RUN="${ARTIFACT_RUN:-49018810775}"
WORKLOADS="${WORKLOADS:-cargo clang}"; SET="${SET:-regex}"; ROUNDS="${ROUNDS:-5}"; JOBS="${JOBS:-4}"; BUDGET_S="${BUDGET_S:-5400}"; V1="${V1:-1}"; PROFILE="${PROFILE:-1}"; MEM="${MEM:-0}"; MEMN="${MEMN:-4}"
[ "$(uname -m)" = x86_64 ] || { echo "RESULT | acmp | not run | x86-64 only (the stored artifacts of run $ARTIFACT_RUN are x86-64-v3)"; exit 0; }
wp_engine "$STORE_RUN" "$T/engine-store" || exit 1; W="$WP_ENGINE_FILE"
wp_engine "$PERF_RUN" "$T/engine-perf" || exit 1; WP="$WP_ENGINE_FILE"
mkdir -p "$T/arts"
gh run download "$ARTIFACT_RUN" --repo fschutt/azul -n remote-Linux -D "$T/arts" > "$T/log/dl-arts.log" 2>&1 || { cat "$T/log/dl-arts.log"; echo "RESULT | acmp | blocked | no artifacts of run $ARTIFACT_RUN"; exit 0; }
AJ="$(find "$T/arts" -name artifacts.json | head -n 1)"; ADIR="$(dirname "$AJ")"
unset GH_TOKEN GITHUB_TOKEN
sudo apt-get install -y -qq time >/dev/null 2>&1
echo "RESULT | acmp | engines | timed: run $STORE_RUN $("$W" --version) | compile and profile: run $PERF_RUN $("$WP" --version)"

# the modules of the workloads
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; C="$T/dl/cargo/package"
if [ -n "${FUNCS:-}" ] && [ -f "$R/bin/rustc.wasm" ]; then
  echo "RESULT | acmp | functions | what the hot generated functions of rustc.wasm are (index space as perf names them; no name section)"
  python3 -I "$HERE/progs/wasm-func-info.py" "$R/bin/rustc.wasm" $FUNCS | sed 's/^/RESULT | acmp | function | /'
fi
toolurl() { python3 -I -c 'import json,sys; print(next(t["url"] for t in json.load(open(sys.argv[1]))["tools"] if t["name"] == sys.argv[2]))' "$TB/libs/azci-tools/tools.json" "$1"; }
case " $WORKLOADS " in *" clang "*) wp_get "$T/dl/clang.webc" "$(toolurl clang)" || echo "RESULT | acmp | clang.webc | download failed";; esac

echo "=================== the stored artifacts (run $ARTIFACT_RUN)"
python3 -I - "$AJ" <<'PYA'
import json, sys
for a in json.load(open(sys.argv[1]))["artifacts"]:
    if a["name"] in ("rustc", "cargo") or a["name"].startswith("clang:clang-16"):
        print("RESULT | acmp | stored artifact | %s | module sha256 %s | engine %s | compiler %s | settings %s | target %s | cpu %s | patch set %s | file %s" % (
            a["name"], a["module"][:16], a["engine"], a["compiler"], a["settings"], a["target"], a["cpu"], str(a.get("patch_set"))[:40], a["file"]))
PYA
art_file() { python3 -I - "$AJ" "$1" <<'PYA'
import json, sys
for a in json.load(open(sys.argv[1]))["artifacts"]:
    if a["name"] == sys.argv[2]:
        print(a["module"].lower(), a["file"])
        break
PYA
}

# which cache file does the engine look up for each module? Run each once with Cranelift in a scratch home and read the names
LEARN="$T/home-learn"; mkdir -p "$LEARN" "$T/tmp" "$T/home"
WASMER_DIR="$LEARN" "$W" run --cranelift --stack-size 33554432 "$R/bin/rustc.wasm" --volume "$R:/rust" --env RUSTC_SYSROOT=/rust -- --version > "$T/log/learn-rustc.log" 2>&1
WASMER_DIR="$LEARN" "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" --volume "$C:/cargo" --env HOME=/tmp -- --version > "$T/log/learn-cargo.log" 2>&1
[ -s "$T/dl/clang.webc" ] && WASMER_DIR="$LEARN" "$W" run --cranelift "$T/dl/clang.webc" --entrypoint clang -- --version > "$T/log/learn-clang.log" 2>&1
REL="$(dirname "$(cd "$LEARN" && find cache -type f -name '*.bin' | head -n 1)")"
echo "RESULT | acmp | cache folder | $REL | .bin files after the learning runs: $(cd "$LEARN" && find cache -type f -name '*.bin' -printf '%f %s\n' | tr '\n' ';')"
# the file name the engine uses for a digest, as the engine writes it (find is case blind: the engine's case is the one that counts)
cachestem() { find "$LEARN/$REL" -maxdepth 1 -type f -iname "$1.bin" -printf '%f' 2>/dev/null | sed 's/\.bin$//'; }
declare -A DIGEST ARTF
# The key of a stored artifact is "sha384:" and the sha384 of the module's bytes; the engine's cache file is named by the sha256 of the same bytes.
modfile() { case "$1" in rustc) echo "$R/bin/rustc.wasm";; cargo) echo "$C/bin/cargo.wasm";; *) echo "";; esac; }
for n in rustc cargo clang:clang-16; do
  read -r d f < <(art_file "$n")
  ARTF[$n]="$ADIR/${f:-none}"
  DIGEST[$n]=""
  if [ -z "$d" ]; then echo "RESULT | acmp | $n | no stored artifact"; continue; fi
  mf="$(modfile "$n")"
  if [ -z "$mf" ]; then echo "RESULT | acmp | $n | stored artifact key $d: the module is inside the webc, matched by the clang workload"; continue; fi
  have="sha384:$(sha384sum "$mf" | cut -d' ' -f1)"
  if [ "$have" != "$d" ]; then echo "RESULT | acmp | $n | the module here ($have) is NOT the module of the stored artifact ($d): the artifact is not usable"; continue; fi
  st="$(cachestem "$(sha256sum "$mf" | cut -d' ' -f1)")"
  if [ -z "$st" ]; then echo "RESULT | acmp | $n | the key matches ($d) but the engine did not write a cache file with the sha256 of the module: not usable"; continue; fi
  DIGEST[$n]="$st"
  echo "RESULT | acmp | $n | same module as the stored artifact (sha384 key equal), cache file $st.bin | artifact $(stat -c %s "${ARTF[$n]}" 2>/dev/null) bytes | Cranelift cache file $(stat -c %s "$LEARN/$REL/$st.bin") bytes"
done
learned() { [ -n "${DIGEST[$1]:-}" ]; }

# Cranelift compile time of each module here (the engine run's own compile is the first run below)
echo "=================== compile of each module: Cranelift here, LLVM from the stored run"
cc() { # <label> <wasm file>
  /usr/bin/time -f "%e %M %x" -o "$T/log/cc.time" timeout 3000 "$WP" compile "$2" -o "$T/cc.$1.wasmu" --cranelift --target x86_64-unknown-linux-gnu < /dev/null > "$T/log/cc-$1.log" 2>&1
  read -r ct cm cx < <(tail -n 1 "$T/log/cc.time")
  echo "RESULT | acmp | compile | $1 | Cranelift | $ct s | $((cm / 1024)) MB peak | exit $cx | artifact $(stat -c %s "$T/cc.$1.wasmu" 2>/dev/null || echo 0) bytes | $(grep -a -m1 'Compiler' "$T/log/cc-$1.log" | cut -c1-100)"
}
cc rustc "$R/bin/rustc.wasm"; cc cargo "$C/bin/cargo.wasm"
echo "from run $ARTIFACT_RUN (tools agent, same kind of runner, measured): rustc LLVM 506.43 s 1633 MB peak 277,505,824 bytes, Cranelift 40.14 s 3085 MB 554,838,816; cargo LLVM 85.23 s 428 MB 54,220,376, Cranelift 6.75 s 621 MB 102,906,776; clang-16 LLVM 416.09 s 1113 MB 105,416,256, Cranelift 14.82 s 1365 MB 210,138,448"
if [ "$V1" = 1 ] && case " $WORKLOADS " in *" cargo "*) true;; *) false;; esac; then
  t0=$SECONDS
  /usr/bin/time -f "%e %M %x" -o "$T/log/c-v1.time" timeout 3600 "$WP" compile "$R/bin/rustc.wasm" -o "$T/rustc.v1.wasmu" --llvm --target x86_64-unknown-linux-gnu -m sse2 < /dev/null > "$T/log/c-v1.log" 2>&1
  read -r ct cm cx < <(tail -n 1 "$T/log/c-v1.time")
  echo "RESULT | acmp | compile | rustc | LLVM x86-64 v1 (-m sse2) here | $ct s | $((cm / 1024)) MB peak | exit $cx | artifact $(stat -c %s "$T/rustc.v1.wasmu" 2>/dev/null || echo 0) bytes"
fi

late() { [ $((SECONDS - START)) -gt "$BUDGET_S" ]; }
# variant homes: fresh folders, the artifacts under the cache file names
mkhome() { # <variant> <module names...>
  local v="$1"; shift
  mkdir -p "$T/home-$v/$REL"
  local n
  for n in "$@"; do
    if [ "$n" = rustc.v1 ]; then cp "$T/rustc.v1.wasmu" "$T/home-$v/$REL/${DIGEST[rustc]}.bin"
    else cp "${ARTF[$n]}" "$T/home-$v/$REL/${DIGEST[$n]}.bin"; fi
  done
  for n in "$@"; do
    local d="${DIGEST[${n%.v1}]}"
    echo "RESULT | acmp | home $v | $n installed as $d.bin | sha256 $(sha256sum "$T/home-$v/$REL/$d.bin" | cut -c1-16)"
  done
}
stat_row() { # <label> <values...>: median min max (the label is not a value; before 2026-12-14 it was counted as one: the median printed was the second smallest of five)
  shift; echo "$@" | tr ' ' '\n' | grep . | sort -n | awk '{v[NR] = $1} END{if (NR) printf "median %.2f s of %d (min %.2f, max %.2f)", v[int((NR + 1) / 2)], NR, v[1], v[NR]; else printf "no value"}'
}
medv() { echo "$@" | tr ' ' '\n' | grep . | sort -n | awk '{v[NR] = $1} END{if (NR) printf "%.3f", v[int((NR + 1) / 2)]; else print "0"}'; }
checkhome() { # <variant> <module name> : was the artifact kept?
  local v="$1" n="$2" d="${DIGEST[${2%.v1}]}" ref
  if [ "$n" = rustc.v1 ]; then ref="$T/rustc.v1.wasmu"; else ref="${ARTF[$n]}"; fi
  [ "$(sha256sum "$T/home-$v/$REL/$d.bin" | cut -c1-16)" = "$(sha256sum "$ref" | cut -c1-16)" ] && echo "unchanged (the engine used it)" || echo "REPLACED (the engine did not accept it; this variant is NOT comparable)"
}

# ----------------------------------------------------------------- cargo
if case " $WORKLOADS " in *" cargo "*) true;; *) false;; esac; then
  echo "=================== workload cargo: cargo build --release of $SET with the store's rustc.wasm and cargo.wasm"
  case "$SET" in
    regex) DEPS='regex = "1"'; MAIN='fn main() { let re = regex::Regex::new(r"^(\d{4})-(\d{2})-(\d{2})$").unwrap(); println!("{}", re.is_match("2026-12-12")); }';;
    *) echo "RESULT | acmp | FAIL | unknown SET $SET"; exit 1;;
  esac
  rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
  d="$T/sets/$SET"; mkdir -p "$d/src"
  printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n%s\n' "$SET" "$DEPS" > "$d/Cargo.toml"
  printf '%s\n' "$MAIN" > "$d/src/main.rs"
  (cd "$d" && mkdir -p .cargo && RUSTUP_TOOLCHAIN=1.98.1 cargo vendor --versioned-dirs vendor > .cargo/config.toml 2>/dev/null)
  sed 's|directory = "vendor"|directory = "/work/vendor"|' "$d/.cargo/config.toml" > "$d/.cargo/wasm-config.toml"
  echo "RESULT | acmp | project $SET | $(find "$d/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates | $(find "$d/vendor" -name '*.rs' | xargs cat | wc -l) lines of Rust"
  CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false --config 'host.rustflags=["--target","wasm32-wasip1"]')
  cargo_cmd() { # <engine> <home> <target dir name>
    local eng="$1" home="$2" td="$3" e
    printf '%s\n' env "WASMER_DIR=$home" "$eng" run --cranelift --stack-size 33554432
    printf '%s\n' "$C/bin/cargo.wasm" --volume "$R:/rust" --volume "$C:/cargo" --volume "$d:/work" --volume "${HOMEVOL:-$T/home}:/home" --volume "$T/tmp:/tmp"
    for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp PATH=/rust/bin:/cargo/bin:/bin \
      CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="$JOBS" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1; do printf '%s\n' --env "$e"; done
    printf '%s\n' -- "${CF[@]}" --config /work/.cargo/wasm-config.toml build --release --offline --locked --manifest-path /work/Cargo.toml --target-dir "/work/$td"
  }
  rl_digest() { find "$d/$1" -name '*.rlib' -exec md5sum {} + 2>/dev/null | awk '{print $1}' | sort | md5sum | cut -c1-12; }
  VARS=(cl); mkhome cl
  if learned rustc && learned cargo; then VARS+=(l3); mkhome l3 rustc cargo; fi
  if learned rustc; then VARS+=(l3r); mkhome l3r rustc; fi
  if learned rustc && [ -s "$T/rustc.v1.wasmu" ]; then VARS+=(l1r); mkhome l1r rustc.v1; fi
  VARS_CARGO=("${VARS[@]}")
  declare -A TS FIRST MD
  echo "--- first run of each variant (fresh WASMER_DIR: cl compiles rustc.wasm and cargo.wasm, l3 loads two artifacts, l3r and l1r compile cargo.wasm)"
  for v in "${VARS[@]}"; do
    mapfile -t cmd < <(cargo_cmd "$W" "$T/home-$v" "td-$v-first")
    /usr/bin/time -f "%e %U %S %M" -o "$T/t-$v-first" timeout 3000 "${cmd[@]}" > "$T/log/first-$v.log" 2>&1; code=$?
    if [ $code -eq 0 ] && grep -q Finished "$T/log/first-$v.log"; then read -r w u s m < "$T/t-$v-first"; FIRST[$v]="$w"; MD[$v]="$(rl_digest "td-$v-first")"
      echo "RESULT | acmp | cargo | first run | $v | wall $w s user $u system $s maxrss $m kB | rlib digest ${MD[$v]}"
    else echo "RESULT | acmp | cargo | first run | $v | FAIL exit $code | $(grep -a -m1 -E '^error|panicked|incompatible' "$T/log/first-$v.log" | cut -c1-200)"; tail -n 5 "$T/log/first-$v.log" | cut -c1-200; fi
  done
  echo "--- $ROUNDS rounds, the variants interleaved"
  for i in $(seq 1 "$ROUNDS"); do
    late && { echo "RESULT | acmp | cargo | budget | no round $i or later (BUDGET_S $BUDGET_S)"; break; }
    for v in "${VARS[@]}"; do
      mapfile -t cmd < <(cargo_cmd "$W" "$T/home-$v" "td-$v-$i")
      /usr/bin/time -f "%e %U %S %M" -o "$T/t-$v-$i" timeout 3000 "${cmd[@]}" > "$T/log/r-$v-$i.log" 2>&1; code=$?
      if [ $code -eq 0 ] && grep -q Finished "$T/log/r-$v-$i.log"; then
        read -r w u s m < "$T/t-$v-$i"; TS[$v]="${TS[$v]:-} $w"
        echo "RESULT | acmp | cargo | round $i | $v | wall $w s user $u system $s maxrss $m kB | rlib digest $(rl_digest "td-$v-$i")"
      else echo "RESULT | acmp | cargo | round $i | $v | FAIL exit $code | $(grep -a -m1 -E '^error|panicked' "$T/log/r-$v-$i.log" | cut -c1-200)"; fi
    done
  done
  echo "--- cargo: result"
  for v in "${VARS[@]}"; do
    case "$v" in cl) chk="n/a (no artifact)";; l3) chk="rustc: $(checkhome l3 rustc); cargo: $(checkhome l3 cargo)";; l3r) chk="rustc: $(checkhome l3r rustc)";; l1r) chk="rustc: $(checkhome l1r rustc.v1)";; esac
    echo "RESULT | acmp | cargo | $v | first run ${FIRST[$v]:-n/a} s | warm $(stat_row x ${TS[$v]:-}) | artifact after the rounds: $chk"
  done
  b="$(medv ${TS[cl]:-})"
  for v in l3 l3r l1r; do
    m="$(medv ${TS[$v]:-})"; awk -v b="$b" -v m="$m" -v v="$v" 'BEGIN{ if (b + 0 > 0 && m + 0 > 0) printf "RESULT | acmp | cargo | ratio | Cranelift / %s = %.3f (warm medians %.2f s and %.2f s)\n", v, b / m, b, m }'
  done
  awk -v a="$(medv ${TS[l1r]:-})" -v b="$(medv ${TS[l3r]:-})" 'BEGIN{ if (a + 0 > 0 && b + 0 > 0) printf "RESULT | acmp | cargo | ratio | rustc.wasm v1 / v3 = %.3f (l1r %.2f s, l3r %.2f s)\n", a / b, a, b }'
  echo "RESULT | acmp | cargo | rlib digests (equal means the same bytes of every rlib): $(for v in "${VARS[@]}"; do printf '%s %s; ' "$v" "${MD[$v]:-n/a}"; done)"
  if [ "$MEM" = 1 ]; then
    echo "--- memory: 1 and $MEMN builds at once per variant (every build has its own target dir; the homes have run once above); progs/memsample.py reads /proc/<pid>/smaps_rollup every 0.5 s"
    for v in "${VARS[@]}"; do
      for n in 1 "$MEMN"; do
        pids=()
        t0=$SECONDS
        for k in $(seq 1 "$n"); do
          cp -a "$T/home" "$T/home-mem-$k" 2>/dev/null
          mapfile -t cmd < <(HOMEVOL="$T/home-mem-$k" cargo_cmd "$W" "$T/home-$v" "td-$v-mem$n-$k")
          "${cmd[@]}" > "$T/log/mem-$v-$n-$k.log" 2>&1 &
          pids+=($!)
        done
        python3 -I "$HERE/progs/memsample.py" "cargo $v, $n at once" 0.5 "${pids[@]}"
        wait
        fin=0; for k in $(seq 1 "$n"); do if grep -q Finished "$T/log/mem-$v-$n-$k.log"; then fin=$((fin + 1)); else echo "RESULT | acmp | mem | build $k of $n did not finish | $(tail -c 400 "$T/log/mem-$v-$n-$k.log" | tr '\n' ' ')"; fi; done
        echo "RESULT | acmp | mem | cargo $v | $n at once | $fin of $n finished | all done after $((SECONDS - t0)) s"
      done
    done
  fi
fi

# ----------------------------------------------------------------- clang
if case " $WORKLOADS " in *" clang "*) true;; *) false;; esac && [ -s "$T/dl/clang.webc" ] && ! late; then
  echo "=================== workload clang: sqlite3.c to a wasm32 object, -O2, the clang of the clang/clang package"
  mkdir -p "$T/csrc"
  wp_get "$T/csrc/sqlite.zip" https://www.sqlite.org/2024/sqlite-amalgamation-3460100.zip && python3 -I -m zipfile -e "$T/csrc/sqlite.zip" "$T/csrc"
  SQL="$(find "$T/csrc" -name sqlite3.c | head -n 1)"
  [ -n "$SQL" ] || { echo "RESULT | acmp | clang | FAIL | no sqlite3.c"; SQL=""; }
  if [ -n "$SQL" ]; then
    CD="$(dirname "$SQL")"
    WFL=(-O2 -c --target=wasm32-wasi -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_THREADSAFE=0 -DSQLITE_OMIT_WAL)
    clang_cmd() { # <engine> <home> <out name>
      printf '%s\n' env "WASMER_DIR=$2" "$1" run --cranelift "$T/dl/clang.webc" --entrypoint clang --volume "$CD:/c" --cwd /c -- "${WFL[@]}" /c/sqlite3.c -o "/c/$3"
    }
    VARS=(cl); mkhome cl
    if learned clang:clang-16; then VARS+=(l3); mkhome l3c clang:clang-16; fi
    VARS_CLANG=("${VARS[@]}")
    declare -A CTS CFIRST CMD5
    hm() { [ "$1" = l3 ] && echo "$T/home-l3c" || echo "$T/home-$1"; }
    echo "--- first run of each variant"
    for v in "${VARS[@]}"; do
      mapfile -t cmd < <(clang_cmd "$W" "$(hm "$v")" "o-$v-first.o")
      /usr/bin/time -f "%e %U %S %M" -o "$T/t-c-$v-first" timeout 3000 "${cmd[@]}" > "$T/log/cfirst-$v.log" 2>&1; code=$?
      if [ $code -eq 0 ] && [ -s "$CD/o-$v-first.o" ]; then read -r w u s m < "$T/t-c-$v-first"; CFIRST[$v]="$w"; CMD5[$v]="$(md5sum "$CD/o-$v-first.o" | cut -c1-12)"
        echo "RESULT | acmp | clang | first run | $v | wall $w s user $u system $s maxrss $m kB | object $(stat -c %s "$CD/o-$v-first.o") bytes md5 ${CMD5[$v]}"
      else echo "RESULT | acmp | clang | first run | $v | FAIL exit $code | $(head -c 200 "$T/log/cfirst-$v.log" | tr '\n' ' ')"; fi
    done
    echo "--- $ROUNDS rounds, interleaved"
    for i in $(seq 1 "$ROUNDS"); do
      late && { echo "RESULT | acmp | clang | budget | no round $i or later"; break; }
      for v in "${VARS[@]}"; do
        mapfile -t cmd < <(clang_cmd "$W" "$(hm "$v")" "o-$v-$i.o")
        /usr/bin/time -f "%e %U %S %M" -o "$T/t-c-$v-$i" timeout 3000 "${cmd[@]}" > "$T/log/cr-$v-$i.log" 2>&1; code=$?
        if [ $code -eq 0 ] && [ -s "$CD/o-$v-$i.o" ]; then read -r w u s m < "$T/t-c-$v-$i"; CTS[$v]="${CTS[$v]:-} $w"
          echo "RESULT | acmp | clang | round $i | $v | wall $w s user $u system $s maxrss $m kB | md5 $(md5sum "$CD/o-$v-$i.o" | cut -c1-12)"
        else echo "RESULT | acmp | clang | round $i | $v | FAIL exit $code | $(head -c 200 "$T/log/cr-$v-$i.log" | tr '\n' ' ')"; fi
      done
    done
    echo "--- clang: result"
    for v in "${VARS[@]}"; do
      if [ "$v" = l3 ]; then chk="$(checkhome l3c clang:clang-16)"; else chk="n/a (no artifact)"; fi
      echo "RESULT | acmp | clang | $v | first run ${CFIRST[$v]:-n/a} s | warm $(stat_row x ${CTS[$v]:-}) | artifact after the rounds: $chk | object md5 ${CMD5[$v]:-n/a}"
    done
    awk -v a="$(medv ${CTS[cl]:-})" -v b="$(medv ${CTS[l3]:-})" 'BEGIN{ if (a + 0 > 0 && b + 0 > 0) printf "RESULT | acmp | clang | ratio | Cranelift / LLVM = %.3f (warm medians %.2f s and %.2f s)\n", a / b, a, b }'
  fi
fi

# ----------------------------------------------------------------- profile: time in generated code and time in the host
if [ "$PROFILE" = 1 ] && ! late; then
  echo "=================== profile on the engine of PERF_RUN ($("$WP" --version)): the share of generated code and of the host"
  wp_perf_tools
  if [ -n "${PERF:-}" ]; then
    mkdir -p "$OUTD/profile"
    # <label> <command generator> <home name> <home dir>: one warm-up run (the engine may compile what it does not accept), then perf record of a second run in a fresh output name
    prof() {
      local label="$1" gen="$2" hname="$3" home="$4"
      mapfile -t c1 < <("$gen" "$WP" "$home" "$label-warm")
      "${c1[@]}" > "$T/log/pwarm-$label.log" 2>&1
      mapfile -t c2 < <("$gen" "$WP" "$home" "$label-rec")
      "$PERF" record -F 499 --call-graph fp -o "$T/perf-$label.data" -- "${c2[@]}" > "$T/log/prof-$label.log" 2>&1
      echo "RESULT | acmp | profile | $label | perf exit $? | $("$PERF" report -i "$T/perf-$label.data" --stdio -g none --sort dso 2>/dev/null | grep -E '^# Samples' | head -n 1)"
      "$PERF" report -i "$T/perf-$label.data" --stdio -g none --no-children --sort dso,sym -F overhead,dso,sym 2>/dev/null | grep -v -E '^#|^$' > "$OUTD/profile/$label.report.txt"
      echo "--- profile $label: groups (generated code = the compiled WASM code, everything else is the host)"
      python3 -I "$HERE/perf-classify.py" "$OUTD/profile/$label.report.txt" 5 | cut -c1-170
    }
    pcargo() { # <engine> <home> <target dir name>
      cargo_cmd "$1" "$2" "$3" | sed 's/^--cranelift$/--cranelift\n--profiler\nperfmap/'
    }
    pclang() { clang_cmd "$1" "$2" "$3.o" | sed 's/^--cranelift$/--cranelift\n--profiler\nperfmap/'; }
    case " $WORKLOADS " in *" cargo "*)
      for v in "${VARS_CARGO[@]:-}"; do
        [ -n "$v" ] || continue
        cp -a "$T/home-$v" "$T/home-$v-perf"
        echo "--- cargo, $v"
        prof "cargo-$v" pcargo "$v" "$T/home-$v-perf"
        case "$v" in l3) echo "RESULT | acmp | profile | cargo-$v | artifacts in the perf engine's home after its runs: rustc $(checkhome l3-perf rustc), cargo $(checkhome l3-perf cargo)";; l3r|l1r) echo "RESULT | acmp | profile | cargo-$v | rustc.wasm artifact in the perf engine's home after its runs: $(checkhome "$v-perf" "$([ "$v" = l1r ] && echo rustc.v1 || echo rustc)")";; esac
      done;;
    esac
    case " $WORKLOADS " in *" clang "*) if [ -n "${SQL:-}" ]; then
      for v in "${VARS_CLANG[@]:-}"; do
        [ -n "$v" ] || continue
        cp -a "$(hm "$v")" "$T/home-c-$v-perf"
        echo "--- clang, $v"
        prof "clang-$v" pclang "$v" "$T/home-c-$v-perf"
        [ "$v" = l3 ] && echo "RESULT | acmp | profile | clang-l3 | artifact in the perf engine's home after its runs: $(checkhome c-l3-perf clang:clang-16)"
      done
    fi;; esac
  fi
fi
echo "RESULT | acmp | done | $((SECONDS - START)) s"
