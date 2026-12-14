#!/usr/bin/env bash
# real.sh: real workloads, native and in WASM on the same runner, and a profile of the slowest.
#   scripts/remote.sh run <branch> <runner> 'STORE_RUN=49031139167 PERF_RUN=49294354965 bash libs/azci-tools/wasmer-perf/real.sh' --lineage wperf-real --artifacts $'azci-out/wasmer-perf/*'
# 1. cargo build --release of the crate set `regex` (and `serde` with SETS="regex serde") for wasm32-wasip1: the native 1.98.1 toolchain against the rustc.wasm and
#    cargo.wasm of the store (npm packages @ai-ecoverse/wasi-rustc and wasi-cargo, as in the tools agent's rustc-speed.sh). Wasm side on the store engine of STORE_RUN:
#    first run (cold: the engine compiles rustc.wasm) and warm runs. Native: ROUNDS runs. Wall, user+system and peak memory of each.
# 2. The same wasm build on the perf engine of PERF_RUN with perf record (call graphs) and perfmap names: groups, top frames, folded stacks.
# 3. A C file (the sqlite amalgamation) compiled to a wasm32 object with the clang of the clang/clang package and with a native clang of the same version, if the sysroot is found.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$HERE/common.sh"
wp_setup real
wp_tools_branch || exit 1
STORE_RUN="${STORE_RUN:-49031139167}"; PERF_RUN="${PERF_RUN:-}"
SETS="${SETS:-regex}"; ROUNDS="${ROUNDS:-3}"; JOBS="${JOBS:-4}"
export WASMER_DIR="$T/home"
wp_engine "$STORE_RUN" "$T/engine-store" || exit 1; W="$WP_ENGINE_FILE"
ENGINE_PERF=""
if [ -n "$PERF_RUN" ]; then wp_engine "$PERF_RUN" "$T/engine-perf" && ENGINE_PERF="$WP_ENGINE_FILE"; fi
unset GH_TOKEN GITHUB_TOKEN
mkdir -p "$T/sets" "$T/tmp" "$OUTD/profile"

rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
NCARGO=(env RUSTUP_TOOLCHAIN=1.98.1 cargo)
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; C="$T/dl/cargo/package"
[ -f "$R/bin/rustc.wasm" ] && [ -f "$C/bin/cargo.wasm" ] || { echo "RESULT | real | FAIL | the npm packages of the store's rustc and cargo did not unpack"; exit 1; }
echo "RESULT | real | rustc.wasm $(stat -c %s "$R/bin/rustc.wasm") bytes, cargo.wasm $(stat -c %s "$C/bin/cargo.wasm") bytes | native $(RUSTUP_TOOLCHAIN=1.98.1 rustc -vV | sed -n 2p)"

# perfmap names a function only when the module has a name section: say it before the profile, so no frame is claimed that cannot be named
python3 -I - "$R/bin/rustc.wasm" "$C/bin/cargo.wasm" <<'PYN'
import sys
def sections(p):
    d = open(p, "rb").read()
    i = 8; out = []
    while i < len(d):
        sid = d[i]; i += 1
        n = 0; sh = 0
        while True:
            b = d[i]; i += 1; n |= (b & 0x7f) << sh; sh += 7
            if not b & 0x80: break
        name = ""
        if sid == 0:
            k = d[i]; name = d[i+1:i+1+k].decode("ascii", "replace")
        out.append((sid, name, n)); i += n
    return out
for p in sys.argv[1:]:
    s = sections(p)
    names = [x for x in s if x[0] == 0 and x[1] == "name"]
    print("RESULT | real | name section | %s | %s | %d custom sections, code section %d bytes" % (p.rsplit("/", 1)[-1], "present, %d bytes" % names[0][2] if names else "absent", sum(1 for x in s if x[0] == 0), sum(x[2] for x in s if x[0] == 10)))
PYN

mkset() { # <name> <dependencies> <main.rs>
  local d="$T/sets/$1"
  mkdir -p "$d/src"
  printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n%s\n' "$1" "$2" > "$d/Cargo.toml"
  printf '%s\n' "$3" > "$d/src/main.rs"
  (cd "$d" && mkdir -p .cargo && "${NCARGO[@]}" vendor --versioned-dirs vendor > .cargo/config.toml 2>/dev/null)
  echo "RESULT | real | set $1 | $(find "$d/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates | $(find "$d/vendor" -name '*.rs' | xargs cat | wc -l) lines of Rust"
}
case " $SETS " in *" regex "*) mkset regex 'regex = "1"' 'fn main() { let re = regex::Regex::new(r"^(\d{4})-(\d{2})-(\d{2})$").unwrap(); println!("{}", re.is_match("2026-12-12")); }';; esac
case " $SETS " in *" serde "*) mkset serde 'serde = { version = "1", features = ["derive"] }
serde_json = "1"' '#[derive(serde::Serialize, serde::Deserialize)] struct P { n: u32, s: String }
fn main() { let p: P = serde_json::from_str("{\"n\":1,\"s\":\"a\"}").unwrap(); println!("{}", serde_json::to_string(&p).unwrap()); }';; esac

CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false --config 'host.rustflags=["--target","wasm32-wasip1"]')
wasm_cmd() { # <engine> <set> <jobs> <target dir name>: prints the command words, one per line
  local eng="$1" set="$2" jobs="$3" td="$4" e
  printf '%s\n' "$eng" run --cranelift --stack-size 33554432
  [ "$eng" = "$ENGINE_PERF" ] && printf '%s\n' --profiler perfmap
  printf '%s\n' "$C/bin/cargo.wasm" --volume "$R:/rust" --volume "$C:/cargo" --volume "$T/sets/$set:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp"
  for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp PATH=/rust/bin:/cargo/bin:/bin \
    CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="$jobs" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1; do printf '%s\n' --env "$e"; done
  printf '%s\n' -- "${CF[@]}" --config /work/.cargo/wasm-config.toml build --release --offline --locked --manifest-path /work/Cargo.toml --target-dir "/work/$td"
}
timed() { # <time file> <label> <command...>
  local tf="$1" label="$2"; shift 2
  /usr/bin/time -f "%e %U %S %M" -o "$tf" timeout 3000 "$@" > "$T/log/$label.log" 2>&1
  local code=$?
  if [ $code -eq 0 ] && grep -q Finished "$T/log/$label.log"; then
    echo "RESULT | real | $label | $(tail -n 1 "$tf") | wall user system maxrss_kB"
  else
    echo "RESULT | real | $label | FAIL exit $code | $(grep -m1 -iE '^error|panicked|unsupported' "$T/log/$label.log" | cut -c1-200)"
  fi
}

for set in $SETS; do
  [ -d "$T/sets/$set" ] || continue
  sed 's|directory = "vendor"|directory = "/work/vendor"|' "$T/sets/$set/.cargo/config.toml" > "$T/sets/$set/.cargo/wasm-config.toml"
  for i in $(seq 1 "$ROUNDS"); do
    (cd "$T/sets/$set" && timed "$T/t-native-$set-$i" "$set native jobs $JOBS round $i" env CARGO_BUILD_JOBS="$JOBS" CARGO_INCREMENTAL=0 RUSTUP_TOOLCHAIN=1.98.1 cargo build --release --target wasm32-wasip1 --offline --locked --target-dir "native-$i")
  done
  for i in $(seq 1 "$ROUNDS"); do
    mapfile -t cmd < <(wasm_cmd "$W" "$set" "$JOBS" "wasm-$i")
    label="$set WASM store engine jobs $JOBS round $i$([ "$i" = 1 ] && echo ' (cold: the engine compiles rustc.wasm and cargo.wasm)')"
    timed "$T/t-wasm-$set-$i" "$label" "${cmd[@]}"
  done
  if [ -n "$ENGINE_PERF" ] && [ -n "${PERF_PROFILE:-1}" ]; then
    wp_perf_tools
    if [ -n "${PERF:-}" ]; then
      mapfile -t cmd < <(wasm_cmd "$ENGINE_PERF" "$set" "$JOBS" "wasm-perf")
      data="$T/perf-real-$set.data"
      "$PERF" record -F "${PERF_HZ:-499}" --call-graph fp -o "$data" -- "${cmd[@]}" > "$T/log/perf-real-$set.out" 2>&1
      echo "RESULT | profile | real-$set | perf exit $? | $("$PERF" report -i "$data" --stdio -g none --sort dso 2>/dev/null | grep -E '^# Samples' | head -n1)"
      "$PERF" report -i "$data" --stdio -g none --no-children --sort dso,sym -F overhead,dso,sym 2>/dev/null | grep -v -E '^#|^$' > "$OUTD/profile/real-$set.report.txt"
      echo "--- profile real-$set: groups"
      python3 -I "$HERE/perf-classify.py" "$OUTD/profile/real-$set.report.txt" 8 | cut -c1-170
      "$PERF" script -i "$data" -F comm,tid,ip,sym,dso 2>/dev/null > "$T/perf-real-$set.script"
      echo "--- profile real-$set: top frames and folded stacks"
      python3 -I "$HERE/perf-fold.py" "$T/perf-real-$set.script" "$OUTD/profile/real-$set.folded.txt" 30 | cut -c1-230
    fi
  fi
done

echo "=================== clang: a C file to a wasm32 object"
fetch_clang() {
  local u; u="$(python3 -I -c 'import json,sys; print(next(t["url"] for t in json.load(open(sys.argv[1]))["tools"] if t["name"] == "clang"))' "$TB/libs/azci-tools/tools.json")"
  [ -s "$T/dl/clang.webc" ] || wp_get "$T/dl/clang.webc" "$u"
}
if fetch_clang; then
  mkdir -p "$T/clang-pkg" "$T/csrc"
  "$W" package unpack "$T/dl/clang.webc" -o "$T/clang-pkg" --format webc --overwrite > "$T/log/unpack-clang.log" 2>&1 || "$W" package unpack "$T/dl/clang.webc" --out-dir "$T/clang-pkg" >> "$T/log/unpack-clang.log" 2>&1
  SYSROOT_H="$(find "$T/clang-pkg" -name stdio.h -path '*wasm32-wasi*' 2>/dev/null | head -n 1)"
  [ -n "$SYSROOT_H" ] || SYSROOT_H="$(find "$T/clang-pkg" -name stdio.h 2>/dev/null | head -n 1)"
  echo "RESULT | real | clang package | stdio.h at ${SYSROOT_H:-not found} | $(find "$T/clang-pkg" -type f | wc -l) files"
  wp_get "$T/csrc/sqlite.zip" https://www.sqlite.org/2024/sqlite-amalgamation-3460100.zip && python3 -I -m zipfile -e "$T/csrc/sqlite.zip" "$T/csrc"
  SQL="$(find "$T/csrc" -name sqlite3.c | head -n 1)"
  if [ -n "$SQL" ] && [ -n "$SYSROOT_H" ]; then
    SR="$(dirname "$(dirname "$SYSROOT_H")")"
    sudo apt-get install -y -qq clang-16 >/dev/null 2>&1 || sudo apt-get install -y -qq clang >/dev/null 2>&1
    NCL="$(command -v clang-16 || command -v clang)"
    echo "RESULT | real | native clang | $("$NCL" --version | head -n 1)"
    FL=(-O2 -c --target=wasm32-wasi "--sysroot=$SR" -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_THREADSAFE=0 -DSQLITE_OMIT_WAL)
    for i in 1 2 3; do
      /usr/bin/time -f "%e %U %S %M" -o "$T/t-nclang-$i" timeout 900 "$NCL" "${FL[@]}" "$SQL" -o "$T/csrc/native.o" > "$T/log/nclang-$i.log" 2>&1
      echo "RESULT | real | sqlite3.c native clang -O2 round $i | $(tail -n 1 "$T/t-nclang-$i") | wall user system maxrss_kB | $(head -c 160 "$T/log/nclang-$i.log" | tr '\n' ' ')"
    done
    WFL=(-O2 -c --target=wasm32-wasi -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_THREADSAFE=0 -DSQLITE_OMIT_WAL)
    for i in 1 2 3; do
      /usr/bin/time -f "%e %U %S %M" -o "$T/t-wclang-$i" timeout 1800 "$W" run --cranelift "$T/dl/clang.webc" --volume "$T/csrc:/c" --cwd /c -- "${WFL[@]}" "/c/$(basename "$(dirname "$SQL")")/sqlite3.c" -o /c/wasm.o > "$T/log/wclang-$i.log" 2>&1
      echo "RESULT | real | sqlite3.c WASM clang -O2 round $i$([ "$i" = 1 ] && echo ' (cold)') | $(tail -n 1 "$T/t-wclang-$i") | wall user system maxrss_kB | $(head -c 200 "$T/log/wclang-$i.log" | tr '\n' ' ')"
    done
  else
    echo "RESULT | real | clang compile | skipped | sqlite ${SQL:-missing}, sysroot ${SYSROOT_H:-missing}"
  fi
fi
echo "RESULT | real | total $((SECONDS - START)) s"
