#!/usr/bin/env bash
# A Rust cdylib for wasm32-wasmer-wasi-dl (the target of the WASIX toolchain with a std for side modules) is loaded by a C main with dlopen.
# The same cdylib for wasm32-wasmer-wasi cannot be linked as a side module.
. "$AZCI_CASE/../../lib/wasix.sh"
mkdir -p "$AZCI_WORK/rs/src"
cat > "$AZCI_WORK/rs/Cargo.toml" <<'T'
[package]
name = "side_rs"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib"]

[workspace]
T
cat > "$AZCI_WORK/rs/src/lib.rs" <<'RS'
#[no_mangle]
pub extern "C" fn side_add(a: i32, b: i32) -> i32 { a + b }
#[no_mangle]
pub extern "C" fn side_name() -> *const u8 { b"rust side module\0".as_ptr() }
#[no_mangle]
pub extern "C" fn side_hello() {
    let v: Vec<u32> = (1..=5).collect();
    println!("hello from a rust side module, vec sum {}", v.iter().sum::<u32>());
}
RS
(cd "$AZCI_WORK/rs" && RUSTC_BOOTSTRAP=1 RUSTC="$WX_RUSTC" CC_wasm32_wasmer_wasi_dl="$WX_CC" AR_wasm32_wasmer_wasi_dl="$WX_AR" WASI_SYSROOT="$WX_SYSROOT" \
  CARGO_TARGET_WASM32_WASMER_WASI_DL_RUSTFLAGS='--cfg target_env="p1" -Aexplicit_builtin_cfgs_in_flags' \
  cargo build --release --target wasm32-wasmer-wasi-dl >"$AZCI_WORK/rs.log" 2>&1)
code=$?
echo "cdylib for wasm32-wasmer-wasi-dl: exit $code"
[ $code -eq 0 ] || { tail -n 15 "$AZCI_WORK/rs.log" | cut -c1-200; exit 1; }
f="$(find "$AZCI_WORK/rs/target" -path '*wasm32-wasmer-wasi-dl/release/*' -maxdepth 4 \( -name 'libside_rs.so' -o -name 'side_rs.wasm' -o -name 'libside_rs.wasm' \) | head -n 1)"
cp "$f" "$AZCI_WORK/libside_rs.so"
wasixcc -sMODULE_KIND=dynamic-main "$AZCI_CASE/main.c" -o "$AZCI_WORK/main.wasm" || exit 1
"$AZCI_WASMER" run "$AZCI_WORK/main.wasm" --volume "$AZCI_WORK:/app" -- /app/libside_rs.so
