#!/usr/bin/env bash
# cargo-wasm.sh: how far does a cargo that is itself WebAssembly get, on the wasm rustc?
# homescoop's wasi-cargo and wasi-rustc under wasmer, one rung after another.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/cargo-wasm.sh'
# Their .wasm runs inside the engine; their driver scripts are not run.
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN
HERE="$(cd "$(dirname "$0")" && pwd)"
T="$PWD/azci-out/cargo"
ENGINE="${ENGINE:-cranelift}"
mkdir -p "$T/wasmer" "$T/rust" "$T/cargo" "$T/home" "$T/tmp" "$T/work" "$T/log"
curl -fsSL --retry 5 --retry-all-errors -o "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer" PATH="$T/wasmer/bin:$PATH"
# WASMER_BIN=<path> runs on another build of the engine (wasmer-spawn-fix.sh).
if [ -n "${WASMER_BIN:-}" ]; then PATH="$(dirname "$WASMER_BIN"):$PATH"; fi
echo "engine: $(command -v wasmer) $(wasmer --version)"
(cd "$T/rust" && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/rust/package"
C="$T/cargo/package"

# wrun <project> <module> args...: the guest sees /rust, /cargo, /work (the project), /home, /tmp.
wrun() {
  local project="$1" module="$2"
  shift 2
  local -a env=()
  local e
  for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home \
    CARGO_HOME=/home/cargo TMPDIR=/tmp PATH=/rust/bin:/cargo/bin:/bin CARGO_BUILD_TARGET=wasm32-wasip1 \
    CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1 ${EXTRA_ENV:-}; do env+=(--env "$e"); done
  timeout "${WRUN_TIMEOUT:-600}" wasmer run "--$ENGINE" --stack-size 33554432 ${EXTRA_FLAGS:-} "$module" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$T/work/$project:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${env[@]}" -- "$@"
}

# rung <name> <expected text> command...
rung() {
  local name="$1" expect="$2" start=$SECONDS log="$T/log/${1// /-}.log" code
  shift 2
  "$@" >"$log" 2>&1
  code=$?
  if [ $code -eq 0 ] && grep -qF -- "$expect" "$log"; then
    echo "RESULT | $name | ok | $((SECONDS - start))s" | tee -a "$T/summary.txt"
  else
    echo "RESULT | $name | FAIL | $((SECONDS - start))s | exit $code: $(grep -m1 -iE '^error|panicked|unsupported|not (found|supported|implemented)|failed' "$log" | cut -c1-200)" | tee -a "$T/summary.txt"
    echo "--- last lines of $name"
    tail -n 25 "$log" | cut -c1-300
    echo "---"
    return 1
  fi
}

# project <name>: an empty package; the caller adds sources.
project() {
  mkdir -p "$T/work/$1/src"
  printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n' "$1" >"$T/work/$1/Cargo.toml"
}
# Two things the wasm cargo needs on every build:
# -Zroot-dir: a child process starts in "/", not in the folder cargo asks for, so rustc cannot
#   find a relative source path. With a root folder that holds no sources, cargo passes full paths.
# host.rustflags: the compiler's own platform (wasm32-wasip1-threads) has no std in the package.
#   Build scripts and proc macros are built for wasm32-wasip1, as the package's driver script does.
CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false
  --config 'host.rustflags=["--target","wasm32-wasip1"]')
build() {
  rung "$1 build" "Finished" wrun "$1" "$C/bin/cargo.wasm" "${CF[@]}" build --release --offline --manifest-path /work/Cargo.toml --target-dir /work/target
  local code=$?
  echo "    built: $(cd "$T/work/$1" && find target -name '*.wasm' -not -path '*/build/*' 2>/dev/null | head -n 4 | tr '\n' ' ')"
  return $code
}
output() { rung "$1 run" "$2" wrun "$1" "$T/work/$1/target/wasm32-wasip1/release/$1.wasm"; }

rung "rustc --version" "rustc 1.98" wrun . "$R/bin/rustc.wasm" --version
rung "cargo --version" "cargo " wrun . "$C/bin/cargo.wasm" --version

project hello
echo 'fn main() { println!("hello from wasm cargo"); }' >"$T/work/hello/src/main.rs"

wrun . "$R/bin/rustc.wasm" -vV
build hello && output hello "hello from wasm cargo"

project pathdep
mkdir -p "$T/work/pathdep/greet/src"
printf '[package]\nname = "greet"\nversion = "0.1.0"\nedition = "2021"\n' >"$T/work/pathdep/greet/Cargo.toml"
echo 'pub fn greet() -> &'\''static str { "from a path dependency" }' >"$T/work/pathdep/greet/src/lib.rs"
echo 'greet = { path = "greet" }' >>"$T/work/pathdep/Cargo.toml"
sed -i 's/^\[workspace\]$/[workspace]\nmembers = ["greet"]/' "$T/work/pathdep/Cargo.toml"
echo 'fn main() { println!("{}", greet::greet()); }' >"$T/work/pathdep/src/main.rs"
build pathdep && output pathdep "from a path dependency"

project buildrs
echo 'fn main() { println!("cargo:rustc-env=FROM_BUILD=set by build.rs"); }' >"$T/work/buildrs/build.rs"
echo 'fn main() { println!("{}", env!("FROM_BUILD")); }' >"$T/work/buildrs/src/main.rs"
build buildrs && output buildrs "set by build.rs"

project procmacro
mkdir -p "$T/work/procmacro/mac/src"
printf '[package]\nname = "mac"\nversion = "0.1.0"\nedition = "2021"\n\n[lib]\nproc-macro = true\n' >"$T/work/procmacro/mac/Cargo.toml"
cat >"$T/work/procmacro/mac/src/lib.rs" <<'EOF'
use proc_macro::TokenStream;
#[proc_macro]
pub fn answer(_: TokenStream) -> TokenStream {
    "42".parse().unwrap()
}
EOF
echo 'mac = { path = "mac" }' >>"$T/work/procmacro/Cargo.toml"
sed -i 's/^\[workspace\]$/[workspace]\nmembers = ["mac"]/' "$T/work/procmacro/Cargo.toml"
echo 'fn main() { println!("answer {}", mac::answer!()); }' >"$T/work/procmacro/src/main.rs"
build procmacro && output procmacro "answer 42"

# crates.io: the host's cargo downloads (vendor), the wasm cargo builds offline from the folder.
project vendored
printf 'itoa = "1"\nserde = { version = "1", features = ["derive"] }\nserde_json = "1"\n' >>"$T/work/vendored/Cargo.toml"
cat >"$T/work/vendored/src/main.rs" <<'EOF'
#[derive(serde::Serialize)]
struct P {
    n: u32,
}
fn main() {
    println!("{} {}", itoa::Buffer::new().format(7), serde_json::to_string(&P { n: 42 }).unwrap());
}
EOF
(cd "$T/work/vendored" && mkdir -p .cargo && cargo vendor --versioned-dirs vendor 2>/dev/null >.cargo/config.toml)
# the wasm cargo reads .cargo/config.toml from the current folder (/), so pass it by name
sed -i 's|directory = "vendor"|directory = "/work/vendor"|' "$T/work/vendored/.cargo/config.toml"
rung "vendored build" "Finished" wrun vendored "$C/bin/cargo.wasm" "${CF[@]}" --config /work/.cargo/config.toml build --release --offline --manifest-path /work/Cargo.toml --target-dir /work/target &&
  output vendored '7 {"n":42}'

project online
echo 'itoa = "1"' >>"$T/work/online/Cargo.toml"
echo 'fn main() {}' >"$T/work/online/src/main.rs"
python3 "$HERE/https-proxy.py" 8899 2>"$T/log/proxy.log" &
PROXY=$!
EXTRA_FLAGS=--net EXTRA_ENV="https_proxy=http://127.0.0.1:8899 http_proxy=http://127.0.0.1:8899" \
  rung "online fetch through a TLS proxy" "" wrun online "$C/bin/cargo.wasm" fetch --manifest-path /work/Cargo.toml
head -n 5 "$T/log/proxy.log"
kill $PROXY

echo "=================== our own code: azul-srcgate"
mkdir -p "$T/work/srcgate" && cp -R libs/srcgate/. "$T/work/srcgate/"
printf '\n[workspace]\n' >>"$T/work/srcgate/Cargo.toml"
rung "our crate: cargo build" "Finished" wrun srcgate "$C/bin/cargo.wasm" "${CF[@]}" build --release --offline --manifest-path /work/Cargo.toml --target-dir /work/target
rung "our crate: cargo test --lib" "test result: ok" wrun srcgate "$C/bin/cargo.wasm" "${CF[@]}" test --release --offline --lib --manifest-path /work/Cargo.toml --target-dir /work/target &&
  grep -h 'test result' "$T/log/our-crate:-cargo-test---lib.log"

echo "=================== summary"
cat "$T/summary.txt"
