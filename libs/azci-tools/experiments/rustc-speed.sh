#!/usr/bin/env bash
# rustc-speed.sh: how much slower is the WASM rustc of the store than a native one?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/rustc-speed.sh'
# The store's rustc 1.98.1 and cargo 0.99.0 (as WebAssembly, on the patched Wasmer) against the official 1.98.1 on the same runner.
# Both build the same vendored crates with `cargo build --release --target wasm32-wasip1 --offline`, the target directory empty.
# Per crate set and job count: wall time, user+system time and the biggest memory of the process, for both, and the ratio.
# The wasm side runs twice: the first time the engine compiles rustc.wasm and cargo.wasm to machine code (cold), the second time it has them cached.
set -uo pipefail
T="${RUNNER_TEMP:-$HOME}/azci-speed"
mkdir -p "$T/dl" "$T/home" "$T/tmp" "$T/sets" "$T/log"
SETS="${SETS:-regex serde}"   # regex serde itoa mid azulcss
PROFILE="${PROFILE:-release}" # release or dev
PFLAG=""; [ "$PROFILE" = release ] && PFLAG="--release"
want() { case " $SETS " in *" $1 "*) return 0;; esac; return 1; }
JOBS="${JOBS:-4 1}"
first() { head -n "${1:-1}" | tr '\n' ' ' | cut -c1-260; }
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
nproc | sed 's/^/runner cores: /'

# the native toolchain: the same version as the store's
rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
NCARGO=(env RUSTUP_TOOLCHAIN=1.98.1 cargo)
RUSTUP_TOOLCHAIN=1.98.1 rustc -vV | head -n 3

# the store's two tools, from the npm packages the store was made of
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; C="$T/dl/cargo/package"
unset GH_TOKEN GITHUB_TOKEN # not for foreign code

# the crate sets, vendored by the native cargo (it downloads once; both builds then run offline)
mkset() { # <name> <dependencies> <main.rs>
  local d="$T/sets/$1"
  mkdir -p "$d/src"
  printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n%s\n' "$1" "$2" > "$d/Cargo.toml"
  printf '%s\n' "$3" > "$d/src/main.rs"
  (cd "$d" && mkdir -p .cargo && "${NCARGO[@]}" vendor --versioned-dirs vendor > .cargo/config.toml 2>/dev/null)
  echo "set $1: $(find "$d/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates, $(du -sm "$d/vendor" | cut -f1) MB of sources, $(find "$d/vendor" -name '*.rs' | xargs cat | wc -l) lines of Rust"
}
want regex && mkset regex 'regex = "1"' 'fn main() { let re = regex::Regex::new(r"^(\d{4})-(\d{2})-(\d{2})$").unwrap(); println!("{}", re.is_match("2026-12-12")); }'
want serde && mkset serde 'serde = { version = "1", features = ["derive"] }
serde_json = "1"' '#[derive(serde::Serialize, serde::Deserialize)] struct P { n: u32, s: String }
fn main() { let p: P = serde_json::from_str("{\"n\":1,\"s\":\"a\"}").unwrap(); println!("{}", serde_json::to_string(&p).unwrap()); }'

# the wasm cargo needs these two things (see cargo-wasm.sh)
CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false
  --config 'host.rustflags=["--target","wasm32-wasip1"]')
wasm_build() { # <set> <jobs> <target dir name> <time file>
  local set="$1" jobs="$2" td="$3" tf="$4" e env=()
  for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp \
    PATH=/rust/bin:/cargo/bin:/bin CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="$jobs" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1; do env+=(--env "$e"); done
  sed 's|directory = "vendor"|directory = "/work/vendor"|' "$T/sets/$set/.cargo/config.toml" > "$T/sets/$set/.cargo/wasm-config.toml"
  /usr/bin/time -f "%e %U %S %M" -o "$tf" timeout 3000 "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$T/sets/$set:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${env[@]}" -- "${CF[@]}" --config /work/.cargo/wasm-config.toml build $PFLAG --offline --locked --manifest-path /work/Cargo.toml --target-dir "/work/$td" \
    >"$T/log/wasm-$set-$jobs-$td.log" 2>&1
  return $?
}
native_build() { # <set> <jobs> <target dir name> <time file>
  local set="$1" jobs="$2" td="$3" tf="$4"
  (cd "$T/sets/$set" && CARGO_BUILD_JOBS="$jobs" CARGO_INCREMENTAL=0 /usr/bin/time -f "%e %U %S %M" -o "$tf" timeout 3000 "${NCARGO[@]}" build $PFLAG --target wasm32-wasip1 --offline --locked --target-dir "$td" \
    >"$T/log/native-$set-$jobs-$td.log" 2>&1)
  return $?
}
report() { # <label> <time file> <exit code> <log>
  local line; line="$(tail -n 1 "$2" 2>/dev/null)"
  if [ "$3" -eq 0 ] && grep -q Finished "$4"; then echo "RESULT | speed | $1 | $line | wall user system maxrss_kB"
  else echo "RESULT | speed | $1 | FAIL exit $3 | $(grep -m1 -iE '^error|panicked|unsupported' "$4" | cut -c1-200)"; fi
}

# the three sizes of suite engine: a tiny crate, a mid set with a proc macro and syn, a large crate of ours
want itoa && mkset itoa 'itoa = "1"' 'fn main() { let mut b = itoa::Buffer::new(); println!("{}", b.format(12345u64)); }'
want mid && mkset mid 'serde = { version = "1", features = ["derive"] }
syn = { version = "2", features = ["full", "extra-traits", "visit"] }' '#[derive(serde::Serialize)] struct P { n: u32 }
fn main() { let e = syn::parse_str::<syn::Expr>("1 + 2").unwrap(); println!("{}", std::mem::size_of_val(&e) + std::mem::size_of::<P>()); }'
want azulcss && mkset azulcss 'azul-css = "*"' 'use azul_css as _;
fn main() { println!("azul-css linked"); }'

for set in $SETS; do
  [ -d "$T/sets/$set/vendor" ] || { echo "RESULT | speed | $set | no vendored sources (the native cargo could not resolve them)"; continue; }
  for jobs in $JOBS; do
    echo "=================== $set, jobs=$jobs"
    native_build "$set" "$jobs" native-1 "$T/log/t-n1"; rc=$?; report "$set jobs=$jobs native, first (empty target dir)" "$T/log/t-n1" $rc "$T/log/native-$set-$jobs-native-1.log"
    native_build "$set" "$jobs" native-2 "$T/log/t-n2"; rc=$?; report "$set jobs=$jobs native, second (empty target dir)" "$T/log/t-n2" $rc "$T/log/native-$set-$jobs-native-2.log"
    wasm_build "$set" "$jobs" wasm-1 "$T/log/t-w1"; rc=$?; report "$set jobs=$jobs WASM, first (engine cache empty only for the first set and job count)" "$T/log/t-w1" $rc "$T/log/wasm-$set-$jobs-wasm-1.log"
    wasm_build "$set" "$jobs" wasm-2 "$T/log/t-w2"; rc=$?; report "$set jobs=$jobs WASM, second (engine cache warm)" "$T/log/t-w2" $rc "$T/log/wasm-$set-$jobs-wasm-2.log"
    [ $rc -ne 0 ] && { echo "--- wasm log tail"; tail -n 12 "$T/log/wasm-$set-$jobs-wasm-2.log" | cut -c1-240; }
    python3 -I - "$T/log/t-n2" "$T/log/t-w2" "$set" "$jobs" <<'PY'
import sys
def read(p):
    try:
        w, u, s, m = open(p).read().split()[-4:]
        return float(w), float(u) + float(s), float(m) / 1024
    except Exception:
        return None
n, w = read(sys.argv[1]), read(sys.argv[2])
if n and w:
    print(f"RESULT | speed ratio | {sys.argv[3]} jobs={sys.argv[4]} | wall {w[0] / n[0]:.1f}x, cpu (user+sys) {w[1] / n[1]:.1f}x, memory {w[2] / n[2]:.1f}x | native {n[0]:.1f} s wall, {n[1]:.1f} s cpu, {n[2]:.0f} MB; wasm {w[0]:.1f} s wall, {w[1]:.1f} s cpu, {w[2]:.0f} MB")
PY
  done
done
