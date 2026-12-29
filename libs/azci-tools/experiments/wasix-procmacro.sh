#!/usr/bin/env bash
# wasix-procmacro.sh: can a proc-macro crate be built for wasm32-wasmer-wasi-dl, and does a WASIX program load it?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/wasix-procmacro.sh'
# The shipped std of the target is built with the built-in specification (only-cdylib = true): rustc then drops the
# proc-macro crate type, and a JSON copy of the specification cannot use that std (the crates are marked as built for
# the built-in target). So the std is built again, from the source of the WASIX fork, for a JSON specification that has
# the same file name, with cargo -Zbuild-std. A second JSON file of the same name has only-cdylib = false; rustc takes the
# crates of the first as its own, because the target is named by the file name. Then:
#   1. a proc-macro crate is built with the second specification and the rebuilt std,
#   2. a C program (dynamic-main) loads it with dlopen and looks up the symbol rustc looks for (__rustc_proc_macro_decls_*__).
# STAGE=src stops after the source, STAGE=std after the std build.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../experiments/get.sh"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
S="${RUNNER_TEMP:-$HOME}/azci-procmacro"
mkdir -p "$S"
. "$HERE/wasix-rust.sh"
wx_setup "$S" || { echo "setup failed"; exit 1; }
PW="$W"
mkdir -p "$S/stock-dl"
get "$S/stock.tar.gz" "$(bash "$(dirname "${BASH_SOURCE[0]}")/../pins.sh" wasmer-url)"
tar -xzf "$S/stock.tar.gz" -C "$S/stock-dl"
SW="$S/stock-dl/bin/wasmer"
TAG='v2026-09-18.1+rust-1.97'
TCR="$(rustup which --toolchain wasix rustc 2>/dev/null)"; SR="$(dirname "$(dirname "$TCR")")"
echo "toolchain: $SR"
echo "rustlib: $(ls "$SR/lib/rustlib" | tr '\n' ' ')"
echo "rust-src in the toolchain: $(ls "$SR/lib/rustlib/src/rust/library" 2>/dev/null | head -n 3 | tr '\n' ' ')"
echo "cargo: $(cargo --version)"

echo "=================== 1. the source of the std (the WASIX fork, tag $TAG, only the library folder)"
SRC="$S/rust"
if [ -f "$SR/lib/rustlib/src/rust/library/Cargo.toml" ]; then
  SRC="$SR/lib/rustlib/src/rust"
  echo "using the rust-src of the toolchain"
else
  git clone -q --depth 1 --filter=blob:none --sparse --branch "$TAG" https://github.com/wasix-org/rust "$SRC" 2>&1 | tail -n 3
  (cd "$SRC" && git sparse-checkout set library 2>&1 | tail -n 2; git submodule update --init --depth 1 -- library/backtrace library/stdarch 2>&1 | tail -n 4)
fi
# the library folder alone: with the root Cargo.toml of the rust repository above it, cargo looks for compiler/rustc and fails
if [ "$SRC" = "$S/rust" ]; then
  mkdir -p "$S/stdsrc" && cp -R "$SRC/library" "$S/stdsrc/library" && SRC="$S/stdsrc"
fi
echo "library: $(ls "$SRC/library" 2>/dev/null | tr '\n' ' ' | cut -c1-400)"
echo "lock file: $(wc -l < "$SRC/library/Cargo.lock" 2>/dev/null) lines; backtrace: $(ls "$SRC/library/backtrace" 2>/dev/null | head -n 3 | tr '\n' ' ')"
[ "${STAGE:-}" = src ] && exit 0

echo "=================== 2. the two specifications (the same file name, so the same target for rustc)"
A="$S/spec-a"; B="$S/spec-b"; mkdir -p "$A" "$B"
RUSTC_BOOTSTRAP=1 "$TCR" -Zunstable-options --print target-spec-json --target wasm32-wasmer-wasi-dl > "$S/spec-original.json" 2>/dev/null
python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
d["crt-static-respected"] = True  # a JSON target is validated: crt-static-allows-dylibs needs it
d["dll-prefix"] = "lib"; d["dll-suffix"] = ".so"
d["only-cdylib"] = True
json.dump(d, open(sys.argv[2], "w"), indent=1)
d["only-cdylib"] = False
json.dump(d, open(sys.argv[3], "w"), indent=1)
print("vendor:", d.get("vendor"), "| os:", d.get("os"), "| env:", d.get("env"), "| relocation-model:", d.get("relocation-model"), "| panic:", d.get("panic-strategy"))
' "$S/spec-original.json" "$A/wasm32-wasmer-wasi-dl.json" "$B/wasm32-wasmer-wasi-dl.json"
diff "$A/wasm32-wasmer-wasi-dl.json" "$B/wasm32-wasmer-wasi-dl.json"
# rustc names a JSON target "<file name>-<hash of the contents>" (seen in run 48934879086: wasm32-wasmer-wasi-dl-9975668700288286200),
# so the std and the macro crate must be built for the very same file: the one with only-cdylib = false
A="$B"
# std has crate-type dylib + rlib; a shared libstd is not wanted (and may not link), so the copy of the library folder builds the rlib only
sed -i.bak 's/^crate-type = \["dylib", "rlib"\]/crate-type = ["rlib"]/' "$SRC/library/std/Cargo.toml" && mv "$SRC/library/std/Cargo.toml.bak" "$S/std-Cargo.toml.bak"
echo "std crate-type now: $(grep -n '^crate-type' "$SRC/library/std/Cargo.toml")"

echo "=================== 3. std for the JSON specification (cargo -Zbuild-std)"
P="$S/probe"; mkdir -p "$P/src"
cat > "$P/Cargo.toml" <<'T'
[package]
name = "stdprobe"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["rlib"]

[workspace]
T
cat > "$P/src/lib.rs" <<'RS'
pub fn probe() -> usize {
    let v: Vec<u32> = (1..=5).collect();
    println!("probe {}", v.len());
    v.len()
}
RS
export WASI_SYSROOT="$SYSROOT"
TGT="$S/tgt"
ALL="$S/alldeps"
collect() { # cargo puts every crate under release/build/<name>/<hash>/out: gather the libraries in one folder for rustc -L
  mkdir -p "$ALL"
  find "$TGT/wasm32-wasmer-wasi-dl/release" \( -name 'lib*.rlib' -o -name 'lib*.rmeta' \) -not -name 'libstdprobe*' -not -name 'libsddeps*' -exec cp -f {} "$ALL/" \; 2>/dev/null
}
STDOK=""
for flags in "" "--cfg target_env=\"p1\" -Aexplicit_builtin_cfgs_in_flags"; do
  rm -rf "$TGT"
  echo "--- build-std with RUSTFLAGS=[$flags]"
  (cd "$P" && CARGO_TARGET_DIR="$TGT" RUSTC_BOOTSTRAP=1 RUSTC="$TCR" __CARGO_TESTS_ONLY_SRC_ROOT="$SRC/library" \
     CC_wasm32_wasmer_wasi_dl="$WX_CC" AR_wasm32_wasmer_wasi_dl="$WX_AR" RUSTFLAGS="$flags" \
     timeout 2400 cargo build --release -Zjson-target-spec -Zbuild-std=std,panic_abort,proc_macro -Zbuild-std-features= --target "$A/wasm32-wasmer-wasi-dl.json" 2>&1 | tail -n 30 | cut -c1-300)
  collect; DEPS="$ALL"
  echo "target folder: $(ls "$TGT" | tr '\n' ' '); libstd files: $(find "$TGT" -name 'libstd*' | head -n 6 | tr '\n' ' ')"
  echo "deps folder: $(ls "$DEPS" 2>/dev/null | head -n 40 | tr '\n' ' ')"
  if ls "$DEPS"/libproc_macro-*.rlib >/dev/null 2>&1 && ls "$DEPS"/libstd-*.rlib >/dev/null 2>&1; then
    STDOK="$flags"; echo "RESULT | std rebuilt for the JSON specification | ok [RUSTFLAGS=$flags] | $(ls "$DEPS" | grep -c '\.rlib$') rlibs: $(ls "$DEPS" | grep '\.rlib$' | sed 's/-[0-9a-f]*\.rlib//' | tr '\n' ' ')"
    break
  fi
  echo "RESULT | std rebuilt for the JSON specification | FAIL [RUSTFLAGS=$flags] |"
done
[ -n "$STDOK" ] || ls "$ALL"/libstd-*.rlib >/dev/null 2>&1 || { echo "no std, stop"; exit 0; }
[ "${STAGE:-}" = std ] && exit 0

echo "=================== 4. a sysroot of the rebuilt std, and a proc-macro crate for the second specification"
SYS="$S/sys"; mkdir -p "$SYS/lib/rustlib/wasm32-wasmer-wasi-dl/lib"
cp "$ALL"/lib*.rlib "$SYS/lib/rustlib/wasm32-wasmer-wasi-dl/lib/"
rm -f "$SYS"/lib/rustlib/wasm32-wasmer-wasi-dl/lib/libstdprobe-*.rlib
[ -d "$SR/lib/rustlib/wasm32-wasmer-wasi-dl/lib/self-contained" ] && cp -r "$SR/lib/rustlib/wasm32-wasmer-wasi-dl/lib/self-contained" "$SYS/lib/rustlib/wasm32-wasmer-wasi-dl/lib/"
ln -sfn "$SR/lib/rustlib/x86_64-unknown-linux-gnu" "$SYS/lib/rustlib/x86_64-unknown-linux-gnu"
echo "sysroot: $(ls "$SYS/lib/rustlib/wasm32-wasmer-wasi-dl/lib" | head -n 40 | tr '\n' ' ' | cut -c1-900)"
PMC="$S/pmc"; mkdir -p "$PMC/src" "$PMC/out"
cat > "$PMC/src/lib.rs" <<'RS'
extern crate proc_macro;
use proc_macro::TokenStream;
#[proc_macro]
pub fn answer(_input: TokenStream) -> TokenStream {
    "42u32".parse().unwrap()
}
RS
rc() { # <spec dir> <extra flags> ...: the proc-macro crate with the given specification
  local spec="$1"; shift
  (cd "$PMC" && RUSTC_BOOTSTRAP=1 "$TCR" -Zunstable-options --sysroot "$SYS" --target "$spec/wasm32-wasmer-wasi-dl.json" \
    --crate-type proc-macro --crate-name mymacro --edition 2021 -C opt-level=2 -L "native=$SYSLIB" "$@" src/lib.rs --out-dir out 2>&1 | tail -n 12 | tr '\n' ' ' | cut -c1-1500)
}
for sp in b; do
  d="$B"
  for fl in "" "-C link-arg=-shared" "-C link-arg=--unresolved-symbols=import-dynamic"; do
    rm -f "$PMC"/out/*
    out="$(rc "$d" $fl)"
    f="$(find "$PMC/out" -maxdepth 1 -type f 2>/dev/null | head -n 1)"
    if [ -n "$f" ]; then
      echo "RESULT | proc-macro crate, specification $sp (only-cdylib $( [ "$sp" = a ] && echo true || echo false)) | built with [$fl] | $(basename "$f") $(stat -c %s "$f") bytes"
      cp "$f" "$S/libmymacro-$sp.so"; break
    else
      echo "RESULT | proc-macro crate, specification $sp | FAIL with [$fl] | $out"
    fi
  done
done

echo "=================== 5. a WASIX program loads the proc-macro library"
cat > "$S/load.c" <<'C'
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
int main(int argc, char **argv) {
  void *h = dlopen(argv[1], RTLD_NOW | RTLD_GLOBAL);
  if (!h) { printf("dlopen failed: %s\n", dlerror()); return 2; }
  void *p = dlsym(h, argv[2]);
  printf("dlopen ok: symbol %s %s\n", argv[2], p ? "found" : "missing");
  return p ? 0 : 3;
}
C
(cd "$S" && "$WX_CC" -sMODULE_KIND=dynamic-main load.c -o load.wasm 2>&1 | head -n 4)
for sp in b; do
  f="$S/libmymacro-$sp.so"
  [ -s "$f" ] || continue
  sym="$(python3 -I -c 'import re, sys; b = open(sys.argv[1], "rb").read(); m = sorted(set(x.decode() for x in re.findall(rb"__rustc_proc_macro_decls_[0-9a-f]+__", b))); print(m[0] if m else "")' "$f")"
  echo "specification $sp: symbol rustc looks for: ${sym:-NONE}; dylink.0: $(python3 -I -c 'import sys; print("yes" if b"dylink.0" in open(sys.argv[1], "rb").read() else "no")' "$f")"
  [ -n "$sym" ] || continue
  for eng in "patched:$PW" "stock:$SW"; do
    res="$(cd "$S" && timeout 120 "${eng#*:}" run "$S/load.wasm" --volume "$S:/app" -- "/app/libmymacro-$sp.so" "$sym" 2>&1 | head -n 6 | tr '\n' ' ' | cut -c1-400)"
    echo "RESULT | ${eng%%:*} wasmer 7.6 | dlopen + dlsym of the proc-macro library (specification $sp) | $(case "$res" in *"symbol "*"found"*) echo YES;; *) echo NO;; esac) | $res"
  done
done
echo "=================== 6. rung 2: serde_derive with syn, quote and proc-macro2 as a side module"
loadtest() { # <label> <library>: dlopen + dlsym of the proc-macro registrar on both engines
  local f="$2" sym
  sym="$(python3 -I -c 'import re, sys; b = open(sys.argv[1], "rb").read(); m = sorted(set(x.decode() for x in re.findall(rb"__rustc_proc_macro_decls_[0-9a-f]+__", b))); print(m[0] if m else "")' "$f")"
  echo "$1: registrar symbol: ${sym:-NONE}"
  [ -n "$sym" ] || return
  cp "$f" "$S/$(basename "$f")"
  for eng in "patched:$PW" "stock:$SW"; do
    res="$(cd "$S" && timeout 120 "${eng#*:}" run "$S/load.wasm" --volume "$S:/app" -- "/app/$(basename "$f")" "$sym" 2>&1 | head -n 6 | tr '\n' ' ' | cut -c1-300)"
    echo "RESULT | ${eng%%:*} wasmer 7.6 | $1: dlopen + dlsym | $(case "$res" in *"symbol "*"found"*) echo YES;; *) echo NO;; esac) | $res"
  done
}
# the source of serde_derive from crates.io (not built here as a host crate)
P3="$S/probe3"; mkdir -p "$P3/src"
printf '[package]\nname = "sdfetch"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nserde_derive = "1"\n\n[workspace]\n' > "$P3/Cargo.toml"
echo '' > "$P3/src/lib.rs"
(cd "$P3" && cargo fetch 2>&1 | tail -n 2)
SDSRC="$(ls -d "$HOME"/.cargo/registry/src/*/serde_derive-1.* 2>/dev/null | sort -V | tail -n 1)"
echo "serde_derive source: $SDSRC ($(wc -l < "$SDSRC/src/lib.rs") lines in lib.rs, $(find "$SDSRC/src" -name '*.rs' | xargs cat | wc -l) lines in all)"
grep -n -A6 -i '^\[dependencies' "$SDSRC/Cargo.toml" | head -n 40
# the library crates (proc-macro2, quote, syn) for the target, in the same target directory as the std (the std is not built again);
# the versions and features are the ones serde_derive asks for
P2="$S/probe2"; mkdir -p "$P2/src"
python3 -I - "$SDSRC/Cargo.toml" "$P2/Cargo.toml" <<'PY'
import sys, tomllib
d = tomllib.load(open(sys.argv[1], "rb")).get("dependencies", {})
out = ['[package]', 'name = "sddeps"', 'version = "0.1.0"', 'edition = "2021"', '', '[lib]', 'crate-type = ["rlib"]', '', '[dependencies]']
for n in ("proc-macro2", "quote", "syn"):
    v = d.get(n, "*")
    if isinstance(v, str):
        v = {"version": v}
    parts = ['version = "%s"' % v.get("version", "*")]
    if "default-features" in v:
        parts.append("default-features = %s" % str(v["default-features"]).lower())
    if v.get("features"):
        parts.append("features = [%s]" % ", ".join('"%s"' % f for f in v["features"]))
    out.append('%s = { %s }' % (n, ", ".join(parts)))
out += ['', '[workspace]', '']
open(sys.argv[2], "w").write("\n".join(out))
PY
cat "$P2/Cargo.toml"
echo 'pub use quote; pub use syn; pub use proc_macro2;' > "$P2/src/lib.rs"
SDOK=0
for flags in "" "--cfg target_env=\"p1\" -Aexplicit_builtin_cfgs_in_flags"; do
  t0=$SECONDS
  (cd "$P2" && CARGO_TARGET_DIR="$TGT" __CARGO_TESTS_ONLY_SRC_ROOT="$SRC/library" RUSTC_BOOTSTRAP=1 RUSTC="$TCR" CC_wasm32_wasmer_wasi_dl="$WX_CC" AR_wasm32_wasmer_wasi_dl="$WX_AR" RUSTFLAGS="${STDOK:-$flags}" \
     timeout 1800 cargo build --release -Zjson-target-spec -Zbuild-std=std,panic_abort,proc_macro -Zbuild-std-features= --target "$A/wasm32-wasmer-wasi-dl.json" 2>&1 | tail -n 14 | cut -c1-300)
  collect; DEPS="$ALL"
  if ls "$DEPS"/libsyn-*.rlib >/dev/null 2>&1; then
    echo "RESULT | rung 2 | proc-macro2, quote, syn built for wasm32-wasmer-wasi-dl | ok in $((SECONDS - t0)) s | rlibs: $(ls -l "$DEPS"/libsyn-*.rlib "$DEPS"/libquote-*.rlib "$DEPS"/libproc_macro2-*.rlib | awk '{print $5}' | tr '\n' ' ')bytes"
    SDOK=1; break
  fi
  echo "RESULT | rung 2 | proc-macro2, quote, syn for the target | FAIL [RUSTFLAGS=${STDOK:-$flags}] |"
  [ -n "$STDOK" ] && break
done
if [ "$SDOK" = 1 ]; then
  SDOUT="$S/sd-out"; mkdir -p "$SDOUT"; rm -f "$SDOUT"/*
  ext=""; for c in proc_macro2 quote syn; do ext="$ext --extern $c=$(ls "$DEPS"/lib$c-*.rlib | head -n 1)"; done
  for fl in "" "-C link-arg=-shared"; do
    t0=$SECONDS
    SDV="$(basename "$SDSRC")"; SDV="${SDV#serde_derive-}"
    out="$(cd "$SDOUT" && CARGO_PKG_NAME=serde_derive CARGO_CRATE_NAME=serde_derive CARGO_PKG_VERSION="$SDV" CARGO_PKG_VERSION_MAJOR="${SDV%%.*}" CARGO_PKG_VERSION_MINOR="$(echo "$SDV" | cut -d. -f2)" CARGO_PKG_VERSION_PATCH="$(echo "$SDV" | cut -d. -f3 | cut -d- -f1)" CARGO_PKG_VERSION_PRE="" CARGO_PKG_AUTHORS="" CARGO_PKG_DESCRIPTION="" CARGO_PKG_HOMEPAGE="" CARGO_PKG_REPOSITORY="" CARGO_MANIFEST_DIR="$SDSRC" RUSTC_BOOTSTRAP=1 "$TCR" -Zunstable-options --sysroot "$SYS" --target "$B/wasm32-wasmer-wasi-dl.json" --crate-type proc-macro --crate-name serde_derive \
      --edition 2021 -C opt-level=2 --cap-lints allow -L "native=$SYSLIB" -L "dependency=$DEPS" $ext $fl "$SDSRC/src/lib.rs" --out-dir "$SDOUT" 2>&1 | tail -n 14 | tr '\n' ' ' | cut -c1-1500)"
    f="$(find "$SDOUT" -maxdepth 1 -type f | head -n 1)"
    if [ -n "$f" ]; then
      echo "RESULT | rung 2 | serde_derive as a proc-macro side module | built in $((SECONDS - t0)) s [$fl] | $(basename "$f") $(stat -c %s "$f") bytes"
      loadtest "serde_derive" "$f"; break
    fi
    echo "RESULT | rung 2 | serde_derive as a proc-macro side module | FAIL [$fl] | $out"
  done
fi
echo "=================== done"
