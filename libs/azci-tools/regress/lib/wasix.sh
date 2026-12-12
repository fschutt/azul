# Source this in a case that builds Rust for the WASIX target with plain cargo (needs.tools = ["wasixcc", "wasix-toolchain"]).
# wx_plain <folder> "<rustflags>" <cargo arguments>...: cargo build --release --target wasm32-wasmer-wasi in <folder>, with the rustc of the WASIX toolchain.
# WX_BOOTSTRAP=1 sets RUSTC_BOOTSTRAP=1. CARGO_HOME is below the work folder, so that a case can change a crate of the registry in place.
. "$AZCI_TOOL_WASIX_TOOLCHAIN"
export CARGO_HOME="$AZCI_WORK/cargo-home"
mkdir -p "$CARGO_HOME"
wx_plain() {
  local src="$1" flags="$2"
  shift 2
  (cd "$src" && ${WX_BOOTSTRAP:+env RUSTC_BOOTSTRAP=1} env RUSTC="$WX_RUSTC" CC_wasm32_wasmer_wasi="$WX_CC" AR_wasm32_wasmer_wasi="$WX_AR" \
    WASI_SYSROOT="$WX_SYSROOT" CARGO_TARGET_WASM32_WASMER_WASI_RUSTFLAGS="$flags -L $WX_SYSLIB -L $WX_STUBS" \
    cargo build --release --target wasm32-wasmer-wasi "$@")
}
# wx_project <folder> <package name> "<dependencies lines>" "<main.rs>"
wx_project() {
  mkdir -p "$1/src"
  printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n%s\n' "$2" "$3" >"$1/Cargo.toml"
  printf '%s\n' "$4" >"$1/src/main.rs"
}
wx_run() { # wx_run <folder> <package name>
  "$AZCI_WASMER" run "$1/target/wasm32-wasmer-wasi/release/$2.wasm" 2>&1 | tail -n 3
}
