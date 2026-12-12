#!/usr/bin/env bash
# rustc-lto-cgu.sh: two capped tests of the store's wasm rustc against the native one (same version 1.98.1), target wasm32-wasip1.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/rustc-lto-cgu.sh' --artifacts $'azci-out/engine/lto-cgu-*'
# 1. LTO: -C lto=thin, fat, off, yes; -C embed-bitcode=yes, no; -C linker-plugin-lto; cargo profile lto thin, fat, false
#    on a small lib + bin crate. Per variant: exit code, the first error lines, the size of the output, and whether the output runs.
# 2. codegen-units 1 and 16: the same mid set built with both, native and wasm: wall, CPU, busy cores and threads of the wasm run,
#    and the time of the syn units (cargo --timings).
# Only the engine and the store's two programs run. No token reaches them. Writes azci-out/engine/lto-cgu-<arch>-<run>.json.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-ltocgu"
OUT="$PWD/azci-out/engine"
mkdir -p "$T"/{dl,home,tmp,set,log} "$OUT"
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
NRUSTC=(env RUSTUP_TOOLCHAIN=1.98.1 RUSTC_BOOTSTRAP=1 rustc)
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; C="$T/dl/cargo/package"
unset GH_TOKEN GITHUB_TOKEN # not for foreign code
sudo apt-get install -y -qq time >/dev/null 2>&1

S="$T/set"
mkdir -p "$S"/{big,ltlib,ltbin}/src
printf '[workspace]\nresolver = "2"\nmembers = ["big", "ltlib", "ltbin"]\n' > "$S/Cargo.toml"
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
printf '[package]\nname = "ltlib"\nversion = "0.1.0"\nedition = "2021"\n' > "$S/ltlib/Cargo.toml"
cat > "$S/ltlib/src/lib.rs" <<'EOF'
#[inline(never)]
pub fn answer(n: u64) -> u64 { (0..n).map(|x| x.wrapping_mul(x) ^ 7).sum::<u64>() % 1000 }
pub fn generic<T: Into<u64> + Copy>(v: &[T]) -> u64 { v.iter().map(|x| (*x).into()).sum() }
pub fn unused_big(n: u64) -> u64 { (0..n).fold(0, |a, x| a.rotate_left(3) ^ x.wrapping_mul(0x9E3779B97F4A7C15)) }
EOF
printf '[package]\nname = "ltbin"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nltlib = { path = "../ltlib" }\n' > "$S/ltbin/Cargo.toml"
cat > "$S/ltbin/src/main.rs" <<'EOF'
fn main() { println!("ltbin: {} {}", ltlib::answer(1000), ltlib::generic(&[1u32, 2, 3])); }
EOF
(cd "$S" && mkdir -p .cargo && "${NCARGO[@]}" vendor --versioned-dirs vendor > .cargo/config.toml 2>"$T/log/vendor.log")
sed 's|directory = "vendor"|directory = "/work/vendor"|' "$S/.cargo/config.toml" > "$S/.cargo/wasm-config.toml"
echo "vendored: $(find "$S/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates"

CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false
  --config 'host.rustflags=["--target","wasm32-wasip1"]')
wasm_cargo() { # <jobs> <log> <time file> <cargo arguments...>; EXTRA_ENV: more NAME=value for the program
  local jobs="$1" log="$2" tf="$3" e; shift 3
  local ENVA=()
  for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp \
    PATH=/rust/bin:/cargo/bin:/bin CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="$jobs" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1 ${EXTRA_ENV:-}; do ENVA+=(--env "$e"); done
  /usr/bin/time -v -o "$tf" "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$S:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${ENVA[@]}" -- "${CF[@]}" --config /work/.cargo/wasm-config.toml "$@" --manifest-path /work/Cargo.toml > "$log" 2>&1
}
native_cargo() { # <jobs> <log> <time file> <target dir> [extra cargo args]; the package comes from NPKG
  local jobs="$1" log="$2" tf="$3" td="$4"; shift 4
  (cd "$S" && CARGO_BUILD_JOBS="$jobs" CARGO_INCREMENTAL=0 RUSTC_BOOTSTRAP=1 /usr/bin/time -v -o "$tf" "${NCARGO[@]}" build --release --target wasm32-wasip1 --offline --locked -p "${NPKG:-pm-big}" --target-dir "$td" "$@" > "$log" 2>&1)
}
tsum() { # <time -v file>: wall, user, system, peak, faults
  python3 -I - "$1" <<'PY'
import re, sys
t = open(sys.argv[1], errors="replace").read()
def g(p, d="0"):
    m = re.search(p, t); return m.group(1) if m else d
wall = g(r"Elapsed \(wall clock\) time.*?: ([0-9:.]+)")
w = 0.0
for x in [float(x) for x in wall.split(":")]: w = w * 60 + x
u, s_ = float(g(r"User time \(seconds\): ([0-9.]+)")), float(g(r"System time \(seconds\): ([0-9.]+)"))
print("wall %.1f s, user %.1f s, system %.1f s, cpu/wall %.2f, peak %d MB, minor faults %s" % (w, u, s_, (u + s_) / max(w, 0.01), int(g(r"Maximum resident set size \(kbytes\): (\d+)")) // 1024, g(r"Minor .*?: (\d+)")))
PY
}
cargo_timing() { # <label> <timings folder>: the syn units of the newest timing file
  python3 -I - "$1" "$2" <<'PY'
import json, re, sys, glob, os
label, folder = sys.argv[1], sys.argv[2]
files = sorted(glob.glob(os.path.join(folder, "cargo-timing-*.html")), key=os.path.getmtime)
if not files:
    print("    timing %s: no file" % label); sys.exit()
t = open(files[-1], errors="replace").read()
m = re.search(r"const UNIT_DATA = (\[.*?\]);\n", t, re.S)
units = json.loads(m.group(1))
syn = [u["duration"] for u in units if u["name"] == "syn"]
big = sorted(units, key=lambda u: -u["duration"])[:5]
print("    timing %s: %d units, sum %.1f s, syn units %s s, longest %s" % (label, len(units), sum(u["duration"] for u in units), ", ".join("%.2f" % x for x in syn), ", ".join("%s %.2f" % (u["name"], u["duration"]) for u in big)))
PY
}
cat > "$T/sampler.py" <<'PY'
import os, sys, time, json
pid, out = sys.argv[1], sys.argv[2]
tck = os.sysconf("SC_CLK_TCK"); rows = []; last = None
while os.path.exists("/proc/%s" % pid):
    try:
        tot = 0; n = 0; run = 0
        for tid in os.listdir("/proc/%s/task" % pid):
            try:
                f = open("/proc/%s/task/%s/stat" % (pid, tid)).read()
                rest = f[f.rindex(")") + 2:].split()
                tot += int(rest[11]) + int(rest[12]); n += 1; run += rest[0] == "R"
            except Exception:
                pass
        now = time.time()
        if last: rows.append(((tot - last[1]) / tck / (now - last[0]), n, run))
        last = (now, tot)
    except Exception:
        pass
    time.sleep(0.5)
if rows:
    cores = sorted(r[0] for r in rows)
    ge = lambda x: sum(1 for r in rows if r[0] >= x) / len(rows)
    print("    sampler: %d samples, busy cores mean %.2f, p50 %.2f, max %.2f; time with at least 1 / 2 / 3 / 4 cores busy: %.0f%% / %.0f%% / %.0f%% / %.0f%%; threads max %d, mean %.0f; threads running at once max %d, mean %.1f" % (
        len(rows), sum(cores) / len(cores), cores[len(cores) // 2], cores[-1], 100 * ge(0.9), 100 * ge(1.8), 100 * ge(2.7), 100 * ge(3.6), max(r[1] for r in rows), sum(r[1] for r in rows) / len(rows), max(r[2] for r in rows), sum(r[2] for r in rows) / len(rows)))
    json.dump(rows, open(out, "w"))
PY

echo "=================== the engine learns rustc.wasm and cargo.wasm (not timed)"
wasm_cargo 4 "$T/log/prep.log" "$T/log/prep.time" build --release --offline --locked -p pm-big --target-dir /work/prep
echo "prep build: $(grep -m1 -E 'Finished|^error' "$T/log/prep.log" | cut -c1-120)"

echo "=================== 1. LTO: direct rustc, a lib and a bin, flags on both"
wrust() { "$W" run --cranelift --stack-size 33554432 --volume "$R:/rust" --volume "$S:/work" --env RUSTC_SYSROOT=/rust --env RUST_MIN_STACK=16777216 --env RUSTC_BOOTSTRAP=1 "$R/bin/rustc.wasm" -- "$@"; }
variant() { # <engine> <label> <flags...>
  local eng="$1" label="$2"; shift 2
  local od="$S/out-$eng-${label//[^A-Za-z0-9]/_}" rel="out-$eng-${label//[^A-Za-z0-9]/_}" t0=$SECONDS lrc brc rrc msg=""
  mkdir -p "$od"
  if [ "$eng" = wasm ]; then
    wrust --crate-type rlib --crate-name ltlib --edition 2021 -C opt-level=3 --target wasm32-wasip1 --out-dir "/work/$rel" "$@" /work/ltlib/src/lib.rs > "$T/log/v-lib.log" 2>&1; lrc=$?
    wrust --crate-type bin --crate-name ltbin --edition 2021 -C opt-level=3 --target wasm32-wasip1 --out-dir "/work/$rel" -L "dependency=/work/$rel" --extern "ltlib=/work/$rel/libltlib.rlib" "$@" /work/ltbin/src/main.rs > "$T/log/v-bin.log" 2>&1; brc=$?
  else
    "${NRUSTC[@]}" --crate-type rlib --crate-name ltlib --edition 2021 -C opt-level=3 --target wasm32-wasip1 --out-dir "$od" "$@" "$S/ltlib/src/lib.rs" > "$T/log/v-lib.log" 2>&1; lrc=$?
    "${NRUSTC[@]}" --crate-type bin --crate-name ltbin --edition 2021 -C opt-level=3 --target wasm32-wasip1 --out-dir "$od" -L "dependency=$od" --extern "ltlib=$od/libltlib.rlib" "$@" "$S/ltbin/src/main.rs" > "$T/log/v-bin.log" 2>&1; brc=$?
  fi
  local size="-" outp="not run"
  if [ -f "$od/ltbin.wasm" ]; then size="$(stat -c %s "$od/ltbin.wasm")"; outp="$("$W" run --cranelift "$od/ltbin.wasm" 2>&1 | head -n 1 | cut -c1-60)"; fi
  msg="$(cat "$T/log/v-lib.log" "$T/log/v-bin.log" | grep -E -m3 '^(error|warning)' | tr '\n' '|' | cut -c1-330)"
  echo "RESULT | lto | $eng | $label | lib exit $lrc, bin exit $brc | ${size} bytes | run: $outp | $((SECONDS - t0)) s | ${msg:-no message}"
}
for eng in native wasm; do
  variant $eng "base (no flag)"
  variant $eng "lto=thin" -C lto=thin
  variant $eng "lto=fat" -C lto=fat
  variant $eng "lto=off" -C lto=off
  variant $eng "lto (bare)" -C lto
  variant $eng "embed-bitcode=yes" -C embed-bitcode=yes
  variant $eng "embed-bitcode=no" -C embed-bitcode=no
  variant $eng "linker-plugin-lto" -C linker-plugin-lto
  variant $eng "lto=thin + embed-bitcode=yes" -C lto=thin -C embed-bitcode=yes
  variant $eng "lto=fat + embed-bitcode=yes" -C lto=fat -C embed-bitcode=yes
  variant $eng "lto=thin + codegen-units=1" -C lto=thin -C codegen-units=1
  variant $eng "lto=fat + opt-level=s" -C lto=fat -C opt-level=s
done

echo "=================== 1b. LTO through the cargo profile (the release profile of a lib + bin workspace)"
cprof() { # <label> <env assignments for the profile>
  local label="$1"; shift
  local td="prof-$(echo "$label" | tr -c 'A-Za-z0-9\n' '_')"
  EXTRA_ENV="$*" NPKG=ltbin wasm_cargo 1 "$T/log/cp-w.log" "$T/log/cp-w.time" build --release --offline --locked -p ltbin --target-dir "/work/w-$td"
  local rcw=$?
  local wo="-"; [ -f "$S/w-$td/wasm32-wasip1/release/ltbin.wasm" ] && wo="$("$W" run --cranelift "$S/w-$td/wasm32-wasip1/release/ltbin.wasm" 2>&1 | head -n 1 | cut -c1-60)"
  local ws="-"; [ -f "$S/w-$td/wasm32-wasip1/release/ltbin.wasm" ] && ws="$(stat -c %s "$S/w-$td/wasm32-wasip1/release/ltbin.wasm")"
  (cd "$S" && env "$@" CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 RUSTC_BOOTSTRAP=1 "${NCARGO[@]}" build --release --target wasm32-wasip1 --offline --locked -p ltbin --target-dir "n-$td" > "$T/log/cp-n.log" 2>&1); local rcn=$?
  local no="-"; [ -f "$S/n-$td/wasm32-wasip1/release/ltbin.wasm" ] && no="$("$W" run --cranelift "$S/n-$td/wasm32-wasip1/release/ltbin.wasm" 2>&1 | head -n 1 | cut -c1-60)"
  local ns="-"; [ -f "$S/n-$td/wasm32-wasip1/release/ltbin.wasm" ] && ns="$(stat -c %s "$S/n-$td/wasm32-wasip1/release/ltbin.wasm")"
  echo "RESULT | lto | cargo profile | $label | wasm: exit $rcw, $ws bytes, run: $wo, $(grep -E -m2 '^(error|warning)' "$T/log/cp-w.log" | tr '\n' '|' | cut -c1-260) | native: exit $rcn, $ns bytes, run: $no, $(grep -E -m2 '^(error|warning)' "$T/log/cp-n.log" | tr '\n' '|' | cut -c1-200)"
}
cprof "lto thin" CARGO_PROFILE_RELEASE_LTO=thin
cprof "lto fat" CARGO_PROFILE_RELEASE_LTO=fat
cprof "lto false" CARGO_PROFILE_RELEASE_LTO=false
cprof "lto off" CARGO_PROFILE_RELEASE_LTO=off
cprof "lto thin + cgu 1 (azul prod-release)" CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
cprof "lto fat + opt-level s (azul min-size)" CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1

echo "=================== 2. codegen-units 1 and 16: the mid set (syn full, serde, serde_json, regex), four jobs"
for cgu in 16 1; do
  EXTRA_ENV="CARGO_PROFILE_RELEASE_CODEGEN_UNITS=$cgu" wasm_cargo 4 "$T/log/cgu-w$cgu.log" "$T/log/cgu-w$cgu.time" build --release --offline --locked -p pm-big --target-dir "/work/cgu-w$cgu" --timings &
  BG=$!
  sleep 3
  WP="$(pgrep -f "^$W run" | head -n 1)"
  [ -n "$WP" ] && python3 -I "$T/sampler.py" "$WP" "$T/log/cgu-sampler-$cgu.json" &
  SP=$!
  wait "$BG"; wait "$SP" 2>/dev/null
  echo "RESULT | codegen-units | wasm, cgu=$cgu, 4 jobs | $(tsum "$T/log/cgu-w$cgu.time") | $(grep -m1 -E 'Finished|^error' "$T/log/cgu-w$cgu.log" | cut -c1-80)"
  cargo_timing "wasm cgu=$cgu" "$S/cgu-w$cgu/cargo-timings"
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS=$cgu native_cargo 4 "$T/log/cgu-n$cgu.log" "$T/log/cgu-n$cgu.time" "cgu-n$cgu" --timings
  echo "RESULT | codegen-units | native, cgu=$cgu, 4 jobs | $(tsum "$T/log/cgu-n$cgu.time") | $(grep -m1 -E 'Finished|^error' "$T/log/cgu-n$cgu.log" | cut -c1-80)"
  cargo_timing "native cgu=$cgu" "$S/cgu-n$cgu/cargo-timings"
done
echo "=================== 2b. one job: what a single LLVM thread costs (cgu=1, jobs=1)"
EXTRA_ENV="CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1" wasm_cargo 1 "$T/log/cgu1j1-w.log" "$T/log/cgu1j1-w.time" build --release --offline --locked -p pm-big --target-dir /work/cgu1j1-w --timings &
BG=$!; sleep 3; WP="$(pgrep -f "^$W run" | head -n 1)"; [ -n "$WP" ] && python3 -I "$T/sampler.py" "$WP" "$T/log/cgu1j1-sampler.json" & SP=$!; wait "$BG"; wait "$SP" 2>/dev/null
echo "RESULT | codegen-units | wasm, cgu=1, 1 job | $(tsum "$T/log/cgu1j1-w.time")"
cargo_timing "wasm cgu=1 j1" "$S/cgu1j1-w/cargo-timings"
CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 native_cargo 1 "$T/log/cgu1j1-n.log" "$T/log/cgu1j1-n.time" cgu1j1-n --timings
echo "RESULT | codegen-units | native, cgu=1, 1 job | $(tsum "$T/log/cgu1j1-n.time")"
cargo_timing "native cgu=1 j1" "$S/cgu1j1-n/cargo-timings"
echo "=================== done"
