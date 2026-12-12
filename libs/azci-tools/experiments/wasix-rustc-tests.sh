#!/usr/bin/env bash
# wasix-rustc-tests.sh: the rungs 3 and 4 of the proc-macro ladder with the rustc that wasix-rustc-build.sh made.
# Called at the end of wasix-rustc-build.sh (the rustc exists only on that runner), with S, RW (the rustc wasm file), W (wasmer) and SR (the stage0 toolchain) set.
#   rung 3  the rustc runs on Wasmer and prints its version
#   rung 4  that rustc compiles a crate that uses a proc-macro (a function-like macro and serde_derive) for wasm32-wasmer-wasi; the macros are
#           libraries made by the native toolchain for a JSON copy of the host target (wasix-procmacro.sh), loaded into the compiler by dlopen
# Nothing here goes to the store or any public place.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
: "${S:?}" "${RW:?}" "${W:?}" "${SR:?}"
RT="$S/rt"; mkdir -p "$RT/w/src" "$RT/w/out" "$RT/w/deps"
TCARGO="$SR/bin/cargo"; [ -x "$TCARGO" ] || TCARGO="$(command -v cargo)"
TCR="$SR/bin/rustc"

echo "=================== rung 3: the rustc on Wasmer"
rcw() { timeout "${RCW_TIMEOUT:-900}" "$W" run --stack-size 67108864 --volume "$RT/sys:/sys" --volume "$RT/w:/w" "$RW" -- "$@" 2>&1; }
mkdir -p "$RT/sys/lib/rustlib"
for t in wasm32-wasmer-wasi wasm32-wasmer-wasi-dl; do
  [ -d "$RT/sys/lib/rustlib/$t" ] || cp -r "$SR/lib/rustlib/$t" "$RT/sys/lib/rustlib/$t"
done
echo "sysroot: $(ls "$RT/sys/lib/rustlib" | tr '\n' ' ')"
t0=$SECONDS
out="$(rcw --version --verbose | head -n 12)"
echo "$out" | cut -c1-200
case "$out" in
  *rustc*) echo "RESULT | rung 3 | the WASIX-built rustc prints its version on Wasmer | YES in $((SECONDS - t0)) s | $(echo "$out" | head -n 1)";;
  *) echo "RESULT | rung 3 | the WASIX-built rustc prints its version on Wasmer | NO | $(echo "$out" | head -n 3 | tr '\n' ' ' | cut -c1-300)"; exit 0;;
esac
echo "stock rustc of the toolchain: $("$TCR" --version --verbose | tr '\n' ' ' | cut -c1-300)"
echo "--- a plain crate, no macro: --emit=obj,metadata for wasm32-wasmer-wasi"
cat > "$RT/w/src/plain.rs" <<'RS'
pub fn add(a: u32, b: u32) -> u32 { a + b }
RS
t0=$SECONDS
out="$(rcw --sysroot /sys --target wasm32-wasmer-wasi --crate-type lib --crate-name plain --edition 2021 -C opt-level=2 --emit=obj,metadata /w/src/plain.rs --out-dir /w/out | tail -n 8 | cut -c1-300)"
echo "$out"
echo "RESULT | rung 3 | the new rustc compiles a plain crate to an object | $([ -s "$RT/w/out/plain.o" ] && echo "YES, $(stat -c %s "$RT/w/out/plain.o") bytes in $((SECONDS - t0)) s" || echo NO) |"

echo "=================== rung 4: a crate with proc-macros"
# 1. the macros and the std for the JSON copy of the host target: wasix-procmacro.sh (its files are in $RUNNER_TEMP/azci-procmacro)
PM="${RUNNER_TEMP:-$HOME}/azci-procmacro"
if [ ! -f "$PM/sd-out/libserde_derive.so" ]; then
  echo "--- making the macro libraries (wasix-procmacro.sh)"
  (WASMER_RUN="${WASMER_RUN:-}" bash "$HERE/wasix-procmacro.sh" 2>&1 | grep -E '^RESULT|^===' | cut -c1-260)
fi
SDSO="$PM/sd-out/libserde_derive.so"; MYSO="$PM/libmymacro-b.so"
ls -la "$SDSO" "$MYSO" 2>&1 | awk '{print "  " $NF " " $5}'
# 2. serde, built for the target by the native toolchain (only its rlibs are read by the new rustc)
SP="$RT/serde-probe"; mkdir -p "$SP/src"
cat > "$SP/Cargo.toml" <<'T'
[package]
name = "serdeprobe"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["rlib"]

[dependencies]
serde = { version = "1", default-features = false, features = ["std"] }

[workspace]
T
echo 'pub use serde;' > "$SP/src/lib.rs"
(cd "$SP" && RUSTC_BOOTSTRAP=1 RUSTC="$TCR" CARGO_TARGET_DIR="$RT/serde-target" "$TCARGO" build --release --target wasm32-wasmer-wasi 2>&1 | tail -n 3 | cut -c1-200)
find "$RT/serde-target/wasm32-wasmer-wasi/release/deps" -name '*.rlib' -exec cp {} "$RT/w/deps/" \;
echo "deps for the target: $(ls "$RT/w/deps" | tr '\n' ' ' | cut -c1-300)"
cp "$SDSO" "$RT/w/deps/libserde_derive.so" 2>/dev/null; cp "$MYSO" "$RT/w/deps/libmymacro.so" 2>/dev/null
SERDE="$(ls "$RT/w/deps"/libserde-*.rlib 2>/dev/null | head -n 1)"
cat > "$RT/w/src/derive.rs" <<'RS'
use serde_derive::Serialize;

#[derive(Serialize)]
pub struct Point {
    pub x: u32,
    pub y: u32,
}

pub const ANSWER: u32 = mymacro::answer!();

pub fn show(p: &Point) -> u32 {
    p.x + p.y + ANSWER
}
RS
t0=$SECONDS
out="$(rcw --sysroot /sys --target wasm32-wasmer-wasi --crate-type lib --crate-name derive --edition 2021 -C opt-level=2 --emit=obj,metadata \
  --extern "serde=/w/deps/$(basename "${SERDE:-x}")" --extern serde_derive=/w/deps/libserde_derive.so --extern mymacro=/w/deps/libmymacro.so \
  -L dependency=/w/deps /w/src/derive.rs --out-dir /w/out | tail -n 25 | cut -c1-300)"
echo "$out"
if [ -s "$RT/w/out/derive.o" ]; then
  echo "RESULT | rung 4 | the new rustc on Wasmer compiles a crate with a function-like proc-macro | YES, derive.o $(stat -c %s "$RT/w/out/derive.o") bytes in $((SECONDS - t0)) s |"
else
  echo "RESULT | rung 4 | the new rustc on Wasmer compiles a crate with proc-macros | NO | $(echo "$out" | tail -n 6 | tr '\n' ' ' | cut -c1-500)"
fi
# the derive itself, alone (serde_derive and serde): the macro that rung 2 built
cat > "$RT/w/src/derive2.rs" <<'RS'
use serde_derive::Serialize;
#[derive(Serialize)]
pub struct Q { pub a: u8, pub b: String }
RS
t0=$SECONDS
out="$(rcw --sysroot /sys --target wasm32-wasmer-wasi --crate-type lib --crate-name derive2 --edition 2021 -C opt-level=2 --emit=obj,metadata \
  --extern "serde=/w/deps/$(basename "${SERDE:-x}")" --extern serde_derive=/w/deps/libserde_derive.so -L dependency=/w/deps /w/src/derive2.rs --out-dir /w/out | tail -n 25 | cut -c1-300)"
echo "$out" | head -n 12
echo "RESULT | rung 4 | #[derive(Serialize)] with serde_derive $(stat -c %s "$SDSO" 2>/dev/null) bytes, compiled by the WASIX-built rustc on Wasmer | $([ -s "$RT/w/out/derive2.o" ] && echo "YES, derive2.o $(stat -c %s "$RT/w/out/derive2.o") bytes in $((SECONDS - t0)) s" || echo "NO") |"
echo "=================== tests done"
