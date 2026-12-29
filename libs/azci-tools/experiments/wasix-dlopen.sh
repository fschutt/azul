#!/usr/bin/env bash
# wasix-dlopen.sh: does Wasmer 7.6 (our patched build, and the stock release) load a wasm side module with dlopen and dlsym?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/wasix-dlopen.sh'
# Part A: a C side module and a C main, built with wasixcc 0.4.7 (the module kinds are tried one after the other).
# Part B: a Rust cdylib for wasm32-wasmer-wasi (the WASIX toolchain), loaded by the same C main.
# Part C: the loader of the Higan fork (what stops proc macros), printed for reading.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../experiments/get.sh"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
S="${RUNNER_TEMP:-$HOME}/azci-dlopen"
mkdir -p "$S"
. "$HERE/wasix-rust.sh"
wx_setup "$S" || { echo "setup failed"; exit 1; }
PW="$W"
mkdir -p "$S/stock-dl"
get "$S/stock.tar.gz" "$(bash "$(dirname "${BASH_SOURCE[0]}")/../pins.sh" wasmer-url)"
tar -xzf "$S/stock.tar.gz" -C "$S/stock-dl"
SW="$S/stock-dl/bin/wasmer"
echo "patched: $("$PW" --version); stock: $("$SW" --version)"
echo "--- wasmer run flags about dynamic linking"
"$PW" run --help 2>&1 | grep -iE 'dl|dynamic|shared|link|experimental|feature' | head -n 12
echo "--- wasixcc help"
"$WX_CC" --help 2>&1 | head -n 40 | cut -c1-200
"$WX_ENV" --help 2>&1 | head -n 20 | cut -c1-200

D="$S/c"; mkdir -p "$D"
cat > "$D/side.c" <<'C'
#include <stdio.h>
int side_value = 41;
int side_add(int a, int b) { return a + b + side_value - 41; }
const char *side_name(void) { return "side module"; }
void side_hello(void) { puts("hello from the side module, through the libc of the main module"); }
C
cat > "$D/main.c" <<'C'
#include <dlfcn.h>
#include <stdio.h>
int main(int argc, char **argv) {
  const char *p = argc > 1 ? argv[1] : "/app/libside.so";
  void *h = dlopen(p, RTLD_NOW | RTLD_GLOBAL);
  if (!h) { printf("dlopen failed: %s\n", dlerror()); return 2; }
  int (*add)(int, int) = (int (*)(int, int))dlsym(h, "side_add");
  if (!add) { printf("dlsym failed: %s\n", dlerror()); return 3; }
  const char *(*name)(void) = (const char *(*)(void))dlsym(h, "side_name");
  void (*hello)(void) = (void (*)(void))dlsym(h, "side_hello");
  printf("dlopen ok: side_add(40,2)=%d name=%s\n", add(40, 2), name ? name() : "(none)");
  if (hello) hello();
  return dlclose(h) == 0 ? 0 : 4;
}
C

hasdylink() { python3 -I - "$1" <<'PY'
import sys
b = open(sys.argv[1], "rb").read()
print("dylink.0 section" if b"dylink.0" in b else "no dylink.0 section", len(b), "bytes")
PY
}

echo "=================== A. C side module and C main, wasixcc"
SIDE_OK=""
for sf in "-shared -fPIC" "-sMODULE_KIND=shared -fPIC" "-shared"; do
  rm -f "$D/libside.so"
  out="$(cd "$D" && "$WX_CC" $sf side.c -o libside.so 2>&1 | head -n 4 | tr '\n' ' ' | cut -c1-300)"
  if [ -s "$D/libside.so" ]; then
    echo "RESULT | wasixcc | side module with [$sf] | ok | $(hasdylink "$D/libside.so")"
    SIDE_OK="$sf"; break
  else
    echo "RESULT | wasixcc | side module with [$sf] | FAIL | $out"
  fi
done
i=0
for mf in "" "-sMODULE_KIND=dynamic-main" "-sMODULE_KIND=dynamic-main -fPIC" "-pie" "-sMODULE_KIND=dynamic-main -ldl"; do
  i=$((i + 1)); m="$D/main$i.wasm"; rm -f "$m"
  out="$(cd "$D" && "$WX_CC" $mf main.c -o "$m" 2>&1 | head -n 4 | tr '\n' ' ' | cut -c1-300)"
  if [ ! -s "$m" ]; then echo "RESULT | wasixcc | main with [$mf] | FAIL | $out"; continue; fi
  echo "RESULT | wasixcc | main with [$mf] | ok | $(hasdylink "$m")"
  for eng in "patched:$PW" "stock:$SW"; do
    res="$(cd "$D" && timeout 120 "${eng#*:}" run "$m" --volume "$D:/app" -- /app/libside.so 2>&1 | head -n 6 | tr '\n' ' ' | cut -c1-400)"
    echo "RESULT | ${eng%%:*} wasmer 7.6 | main with [$mf], dlopen of the C side module | $(case "$res" in *"dlopen ok"*) echo YES;; *) echo NO;; esac) | $res"
  done
done

echo "=================== B. Rust cdylib for wasm32-wasmer-wasi"
R="$S/rs"; mkdir -p "$R/src"
cat > "$R/Cargo.toml" <<'T'
[package]
name = "side_rs"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib"]

[workspace]
T
cat > "$R/src/lib.rs" <<'RS'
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
export WASI_SYSROOT="$SYSROOT"
for rf in "" "-C link-arg=-shared -C relocation-model=pic" "-C link-arg=-shared -C link-arg=--experimental-pic -C relocation-model=pic -C target-feature=+mutable-globals"; do
  out="$(WX_RUSTFLAGS="$rf" wx_plain "$R" 2>&1 | tail -n 5 | tr '\n' ' ' | cut -c1-500)"
  f="$(find "$R/target" -name 'side_rs.wasm' -path '*release*' 2>/dev/null | head -n 1)"
  if [ -n "$f" ]; then
    cp "$f" "$D/libside_rs.so"
    echo "RESULT | rust cdylib wasm32-wasmer-wasi | rustflags [$rf] | built | $(hasdylink "$D/libside_rs.so")"
    for eng in "patched:$PW" "stock:$SW"; do
      for m in "$D/main1.wasm" "$D/main2.wasm"; do
        [ -s "$m" ] || continue
        res="$(cd "$D" && timeout 120 "${eng#*:}" run "$m" --volume "$D:/app" -- /app/libside_rs.so 2>&1 | head -n 6 | tr '\n' ' ' | cut -c1-400)"
        echo "RESULT | ${eng%%:*} wasmer 7.6 | $(basename "$m") dlopen of the rust cdylib [$rf] | $(case "$res" in *"dlopen ok"*) echo YES;; *) echo NO;; esac) | $res"
      done
    done
    mv "$f" "$f.tried-$(date +%s)" 2>/dev/null || true
  else
    echo "RESULT | rust cdylib wasm32-wasmer-wasi | rustflags [$rf] | FAIL | $out"
  fi
done

echo "=================== B3. the wasm32-wasmer-wasi-dl target of the WASIX toolchain (a std for side modules?)"
TCR="$(rustup which --toolchain wasix rustc 2>/dev/null)"; SR="$(dirname "$(dirname "$TCR")")"
echo "toolchain: $SR; rustlib: $(ls "$SR/lib/rustlib" 2>/dev/null | tr '\n' ' ')"
echo "wasm32-wasmer-wasi-dl/lib: $(ls "$SR/lib/rustlib/wasm32-wasmer-wasi-dl/lib" 2>/dev/null | head -n 12 | tr '\n' ' ')"
echo "target list entries: $(RUSTC_BOOTSTRAP=1 "$TCR" --print target-list 2>/dev/null | grep -i wasmer | tr '\n' ' ')"
RUSTC_BOOTSTRAP=1 "$TCR" -Zunstable-options --print target-spec-json --target wasm32-wasmer-wasi-dl 2>&1 | head -n 60 | tr -s ' ' | tr '\n' ' ' | cut -c1-1800; echo
echo "libc of wasixcc: $SYSROOT: $(ls "$SYSROOT/.." 2>/dev/null | head -n 12 | tr '\n' ' ')"
wx_dl() { # <src> [cargo args]: a build for the -dl target
  local src="$1"; shift
  (cd "$src" && RUSTC_BOOTSTRAP=1 RUSTC="$TCR" CC_wasm32_wasmer_wasi_dl="$WX_CC" AR_wasm32_wasmer_wasi_dl="$WX_AR" WASI_SYSROOT="$SYSROOT" \
    CARGO_TARGET_WASM32_WASMER_WASI_DL_RUSTFLAGS="--cfg target_env=\"p1\" -Aexplicit_builtin_cfgs_in_flags ${WX_DLFLAGS:-}" \
    cargo build --release --target wasm32-wasmer-wasi-dl "$@")
}
for fl in "" "-C link-arg=-shared"; do
  mv "$R/target" "$R/target-$(date +%s)" 2>/dev/null || true
  out="$(WX_DLFLAGS="$fl" wx_dl "$R" 2>&1 | tail -n 6 | tr '\n' ' ' | cut -c1-700)"
  echo "  release folder: $(find "$R/target" -path '*wasm32-wasmer-wasi-dl/release/*' -maxdepth 4 -type f -not -name '*.d' 2>/dev/null | head -n 8 | tr '\n' ' ')"
  f="$(find "$R/target" -path '*wasm32-wasmer-wasi-dl/release/*' -maxdepth 4 \( -name 'libside_rs.so' -o -name 'side_rs.so' -o -name 'side_rs.wasm' -o -name 'libside_rs.wasm' \) 2>/dev/null | head -n 1)"
  if [ -n "$f" ]; then
    cp "$f" "$D/libside_rs_dl.so"
    echo "RESULT | rust cdylib for wasm32-wasmer-wasi-dl [$fl] | built | $(hasdylink "$D/libside_rs_dl.so")"
    for eng in "patched:$PW" "stock:$SW"; do
      res="$(cd "$D" && timeout 120 "${eng#*:}" run "$D/main2.wasm" --volume "$D:/app" -- /app/libside_rs_dl.so 2>&1 | head -n 6 | tr '\n' ' ' | cut -c1-500)"
      echo "RESULT | ${eng%%:*} wasmer 7.6 | C main dlopens the rust cdylib of the -dl target [$fl] | $(case "$res" in *"dlopen ok"*) echo YES;; *) echo NO;; esac) | $res"
    done
    break
  else
    echo "RESULT | rust cdylib for wasm32-wasmer-wasi-dl [$fl] | FAIL | $out"
  fi
done
# a Rust main that loads it: the loader a rustc would use
M="$S/rsmain"; mkdir -p "$M/src"
cat > "$M/Cargo.toml" <<'T'
[package]
name = "rsmain"
version = "0.1.0"
edition = "2021"

[workspace]
T
cat > "$M/src/main.rs" <<'RS'
use std::ffi::{c_char, c_int, c_void, CStr, CString};
extern "C" {
    fn dlopen(file: *const c_char, flag: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}
fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/app/libside_rs_dl.so".into());
    unsafe {
        let p = CString::new(path).unwrap();
        let h = dlopen(p.as_ptr(), 2);
        if h.is_null() {
            println!("dlopen failed: {:?}", CStr::from_ptr(dlerror()));
            return;
        }
        if let Ok(sym) = std::env::var("SYM") {
            let c = CString::new(sym.clone()).unwrap();
            let p = dlsym(h, c.as_ptr());
            println!("dlopen ok: {} {}", if p.is_null() { "symbol missing" } else { "symbol found" }, sym);
            return;
        }
        let add = dlsym(h, c"side_add".as_ptr());
        if add.is_null() { println!("dlsym failed: {:?}", CStr::from_ptr(dlerror())); return; }
        let add: extern "C" fn(i32, i32) -> i32 = std::mem::transmute(add);
        println!("dlopen ok: rust main: side_add(40,2)={}", add(40, 2));
        let hello: extern "C" fn() = std::mem::transmute(dlsym(h, c"side_hello".as_ptr()));
        hello();
    }
}
RS
for fl in "-C link-arg=-pie" "" "-C relocation-model=pic -C link-arg=-pie"; do
  mv "$M/target" "$M/target-$(date +%s)" 2>/dev/null || true
  out="$(WX_DLFLAGS="$fl" wx_dl "$M" 2>&1 | tail -n 6 | tr '\n' ' ' | cut -c1-700)"
  f="$(find "$M/target" -name 'rsmain.wasm' -path '*release*' 2>/dev/null | head -n 1)"
  if [ -n "$f" ]; then
    cp "$f" "$D/rsmain.wasm"
    echo "RESULT | rust main for wasm32-wasmer-wasi-dl [$fl] | built | $(hasdylink "$D/rsmain.wasm")"
    for lib in libside.so libside_rs_dl.so; do
      [ -s "$D/$lib" ] || continue
      for eng in "patched:$PW" "stock:$SW"; do
        res="$(cd "$D" && timeout 120 "${eng#*:}" run "$D/rsmain.wasm" --volume "$D:/app" -- /app/$lib 2>&1 | head -n 6 | tr '\n' ' ' | cut -c1-500)"
        echo "RESULT | ${eng%%:*} wasmer 7.6 | rust main dlopens $lib [$fl] | $(case "$res" in *"dlopen ok"*) echo YES;; *) echo NO;; esac) | $res"
      done
    done
    break
  else
    echo "RESULT | rust main for wasm32-wasmer-wasi-dl [$fl] | FAIL | $out"
  fi
done

echo "=================== B4. a proc-macro crate for the -dl target: does it build, does it carry the symbol rustc looks for, does a Rust main load it"
echo "proc_macro crate in the -dl std: $(ls "$SR/lib/rustlib/wasm32-wasmer-wasi-dl/lib" 2>/dev/null | grep -c proc_macro) files"
PMC="$S/pmc"; mkdir -p "$PMC/src"
cat > "$PMC/Cargo.toml" <<'T'
[package]
name = "mymacro"
version = "0.1.0"
edition = "2021"

[lib]
proc-macro = true

[workspace]
T
cat > "$PMC/src/lib.rs" <<'RS'
extern crate proc_macro;
use proc_macro::TokenStream;
#[proc_macro]
pub fn answer(_input: TokenStream) -> TokenStream {
    "42u32".parse().unwrap()
}
RS
# rustc directly: cargo would build a proc-macro crate for the host (x86-64), not for the target
mkdir -p "$PMC/out"
# the target specification of the -dl target, with the one switch that drops proc-macro crates turned off
RUSTC_BOOTSTRAP=1 "$TCR" -Zunstable-options --print target-spec-json --target wasm32-wasmer-wasi-dl > "$PMC/spec-original.json" 2>/dev/null
python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
print("only-cdylib in the original:", d.get("only-cdylib"), "| dynamic-linking:", d.get("dynamic-linking"), "| crt-static-allows-dylibs:", d.get("crt-static-allows-dylibs"), "| dll-suffix:", d.get("dll-suffix"), "| relocation-model:", d.get("relocation-model"))
d["only-cdylib"] = False
d["crt-static-respected"] = True  # a JSON target is validated: crt-static-allows-dylibs needs it (the built-in one is not validated)
json.dump(d, open(sys.argv[2], "w"), indent=1)
' "$PMC/spec-original.json" "$PMC/wasm32-wasmer-wasi-dl.json"
out="$(cd "$PMC" && RUSTC_BOOTSTRAP=1 "$TCR" -Zunstable-options --crate-type proc-macro --crate-name mymacro --edition 2021 --target "$PMC/wasm32-wasmer-wasi-dl.json" -C opt-level=2 \
  --cfg 'target_env="p1"' -Aexplicit_builtin_cfgs_in_flags src/lib.rs --out-dir out 2>&1 | tail -n 14 | tr '\n' ' ' | cut -c1-1200)"
f="$(find "$PMC/out" -maxdepth 1 -type f 2>/dev/null | head -n 1)"
echo "  proc-macro output: $(ls "$PMC/out" | tr '\n' ' ')"
if [ -n "$f" ]; then
  cp "$f" "$D/libmymacro.so"
  sym="$(python3 -I -c 'import re, sys; b = open(sys.argv[1], "rb").read(); m = sorted(set(x.decode() for x in re.findall(rb"__rustc_proc_macro_decls_[0-9a-f]+__", b))); print(m[0] if m else "")' "$D/libmymacro.so")"
  echo "RESULT | proc-macro crate for wasm32-wasmer-wasi-dl | built | $(hasdylink "$D/libmymacro.so"); symbol rustc looks for: ${sym:-NONE}"
  if [ -s "$D/rsmain.wasm" ] && [ -n "$sym" ]; then
    for eng in "patched:$PW" "stock:$SW"; do
      res="$(cd "$D" && timeout 120 "${eng#*:}" run "$D/rsmain.wasm" --env SYM="$sym" --volume "$D:/app" -- /app/libmymacro.so 2>&1 | head -n 6 | tr '\n' ' ' | cut -c1-400)"
      echo "RESULT | ${eng%%:*} wasmer 7.6 | Rust main dlopens the proc-macro library, dlsym of the decls symbol | $(case "$res" in *"symbol found"*) echo YES;; *) echo NO;; esac) | $res"
    done
  fi
else
  echo "RESULT | proc-macro crate for wasm32-wasmer-wasi-dl | FAIL | $out"
fi

echo "=================== C. what stops proc macros in the Higan fork (rustc_metadata/host_dylib.rs)"
curl -fsSL -A azci-ingest https://raw.githubusercontent.com/HiganSakura/rust/wasm32-wasip1-rustc/compiler/rustc_metadata/src/host_dylib.rs | head -n 120
echo "=================== done"
