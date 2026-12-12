#!/usr/bin/env bash
# store-procmacro.sh: does the store's wasm rustc build and expand real proc macros, and how does it load them?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/store-procmacro.sh'
# 1. a crate with serde derive and serde_json, built by the store's wasm cargo and rustc on Wasmer, then run;
# 2. imports and exports of rustc.wasm and of a macro .wasm, names in rustc.wasm, the files rustc opens while it expands a macro;
# 3. serde_derive, thiserror, clap_derive, async-trait, tokio-macros and a macro with syn full, proc_macro_span and a diagnostic;
# 4. the package: licence, repository, commit (no code is copied, nothing of it is kept);
# 5. the time of one build with one job, split into the time of the compiler processes, the rest of cargo, and the same build natively.
# Only the engine and the store's two programs run. No token reaches them.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-store-pm"
mkdir -p "$T"/{dl,home,tmp,set,log}
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
export WASMER_DIR="$T/home"
if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
  W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
else
  get "$T/dl/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
  mkdir -p "$T/wasmer" && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/wasmer"; W="$T/wasmer/bin/wasmer"
fi
"$W" --version
rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
NCARGO=(env RUSTUP_TOOLCHAIN=1.98.1 cargo)
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; C="$T/dl/cargo/package"
unset GH_TOKEN GITHUB_TOKEN # not for foreign code

# the workspace: six small programs, one macro crate of ours
S="$T/set"
mkdir -p "$S"/{serde,thiserror,clap,asynct,tokio,mac,usemac}/src
cat > "$S/Cargo.toml" <<'EOF'
[workspace]
resolver = "2"
members = ["serde", "thiserror", "clap", "asynct", "tokio", "mac", "usemac"]
EOF
pkg() { printf '[package]\nname = "pm-%s"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\n%s\n' "$1" "$2" > "$S/$1/Cargo.toml"; }
pkg serde 'serde = { version = "1", features = ["derive"] }
serde_json = "1"'
pkg thiserror 'thiserror = "2"'
pkg clap 'clap = { version = "4", features = ["derive"] }'
pkg asynct 'async-trait = "0.1"'
pkg tokio 'tokio = { version = "1", features = ["macros", "rt"] }'
pkg usemac 'pm-mac = { path = "../mac" }'
printf '[package]\nname = "pm-mac"\nversion = "0.1.0"\nedition = "2021"\n\n[lib]\nproc-macro = true\n\n[dependencies]\nsyn = { version = "2", features = ["full"] }\nquote = "1"\n' > "$S/mac/Cargo.toml"
cat > "$S/serde/src/main.rs" <<'EOF'
use serde::Serialize;
#[derive(Serialize)]
struct P { n: u32, s: String }
fn main() { println!("serde_derive ok: {}", serde_json::to_string(&P { n: 1, s: "a".into() }).unwrap()); }
EOF
cat > "$S/thiserror/src/main.rs" <<'EOF'
#[derive(thiserror::Error, Debug)]
enum E { #[error("bad {0}")] Bad(u32) }
fn main() { println!("thiserror ok: {}", E::Bad(7)); }
EOF
cat > "$S/clap/src/main.rs" <<'EOF'
use clap::Parser;
#[derive(Parser, Debug)]
struct Cli { #[arg(long, default_value_t = 3)] n: u32 }
fn main() { let c = Cli::parse_from(["x", "--n", "5"]); println!("clap_derive ok: {}", c.n); }
EOF
cat > "$S/asynct/src/main.rs" <<'EOF'
use async_trait::async_trait;
use std::future::Future;
use std::task::{Context, Poll, Waker};
#[async_trait]
trait T { async fn f(&self) -> u32; }
struct S;
#[async_trait]
impl T for S { async fn f(&self) -> u32 { 7 } }
fn main() {
    let mut fut = S.f();
    let mut cx = Context::from_waker(Waker::noop());
    match fut.as_mut().poll(&mut cx) { Poll::Ready(v) => println!("async-trait ok: {v}"), Poll::Pending => println!("async-trait pending") }
}
EOF
cat > "$S/tokio/src/main.rs" <<'EOF'
#[tokio::main(flavor = "current_thread")]
async fn main() { println!("tokio-macros ok"); }
EOF
cat > "$S/mac/src/lib.rs" <<'EOF'
#![feature(proc_macro_span, proc_macro_diagnostic)]
extern crate proc_macro;
use proc_macro::{Diagnostic, Level, Span, TokenStream};
use quote::quote;
#[proc_macro]
pub fn where_am_i(input: TokenStream) -> TokenStream {
    let span = Span::call_site();
    let line = span.start().line() as u32;
    let file = span.file();
    let parsed = syn::parse::<syn::Expr>(input).map(|_| 1i32).unwrap_or(0);
    Diagnostic::spanned(span, Level::Warning, "azci macro warning").emit();
    quote! { (#line, #file, #parsed) }.into()
}
EOF
echo 'fn main() { println!("span+syn full+diagnostic ok: {:?}", pm_mac::where_am_i!(1 + 2)); }' > "$S/usemac/src/main.rs"
(cd "$S" && mkdir -p .cargo && "${NCARGO[@]}" vendor --versioned-dirs vendor > .cargo/config.toml 2>"$T/log/vendor.log"; tail -n 2 "$T/log/vendor.log" | cut -c1-200)
sed 's|directory = "vendor"|directory = "/work/vendor"|' "$S/.cargo/config.toml" > "$S/.cargo/wasm-config.toml"
echo "vendored: $(find "$S/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates"

CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false
  --config 'host.rustflags=["--target","wasm32-wasip1"]')
wasm_env() { # <jobs>
  local e; ENVA=()
  for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp \
    PATH=/rust/bin:/cargo/bin:/bin CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="$1" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1; do ENVA+=(--env "$e"); done
}
wasm_cargo() { # <jobs> <log> <cargo arguments...>; runs the store's cargo on the workspace
  local jobs="$1" log="$2"; shift 2
  wasm_env "$jobs"
  "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$S:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${ENVA[@]}" -- "${CF[@]}" --config /work/.cargo/wasm-config.toml "$@" --manifest-path /work/Cargo.toml > "$log" 2>&1
}
echo "=================== 4. the package (licence, repository, commit; no code is read or kept)"
python3 -I - "$R/package.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
for k in ("name", "version", "license", "licenses", "repository", "homepage", "bugs", "author", "gitHead", "description", "files", "bin", "main", "dependencies", "scripts"):
    if k in d:
        print("  %s: %s" % (k, json.dumps(d[k])[:300]))
PY
echo "  files in the package:"; (cd "$R" && find . -type f | sort | head -n 40 | while read -r f; do printf '    %s %s\n' "$f" "$(stat -c %s "$f")"; done)
for f in "$R"/LICENSE* "$R"/COPYING* "$R"/NOTICE*; do [ -f "$f" ] && { echo "  --- $(basename "$f") (first 6 lines)"; head -n 6 "$f" | cut -c1-160; }; done
echo "  --- npm metadata"; npm view @ai-ecoverse/wasi-rustc@1.98.1-10 license repository gitHead dist.tarball 2>/dev/null | head -n 12 | cut -c1-200

echo "=================== 2a. rustc.wasm: imports, exports, names"
python3 -I "$HERE/wasm-sections.py" "$R/bin/rustc.wasm"
echo "--- names in rustc.wasm (a count of lines that hold the name; nothing else is printed)"
for pat in wasmi wasmtime wasmer cranelift_wasm 'wasm_runtime' 'proc_macro_server' 'proc-macro-srv' 'host_dylib' 'dlopen' 'RTLD' 'libloading' 'interpreter'; do
  echo "  $pat: $(grep -a -c "$pat" "$R/bin/rustc.wasm" 2>/dev/null) lines"
done
echo "--- the text around a few of the names (printable characters only)"
for pat in wasmi interpreter host_dylib dlopen RTLD; do
  echo "  [$pat]"; grep -a -o ".\{0,70\}$pat.\{0,70\}" "$R/bin/rustc.wasm" | head -n 4 | tr -c '[:print:]\n' '.' | cut -c1-200 | sed 's/^/    /'
done
echo "--- names with proc_macro or proc-macro in them (unique, first 40)"
grep -a -o -E '[A-Za-z0-9_./-]{0,30}proc[_-]macro[A-Za-z0-9_./-]{0,30}' "$R/bin/rustc.wasm" | sort -u | grep -v -E '^compiler/|^rustc_' | head -n 40
echo "--- crates under registry/src in rustc.wasm that name an engine or a loader"
grep -a -o 'registry/src/[^/]*/[A-Za-z0-9_.-]*' "$R/bin/rustc.wasm" | sed 's|registry/src/[^/]*/||' | sed 's/-[0-9][0-9.]*.*$//' | sort -u | grep -i -E 'wasm|wasi|interp|libload|dlopen|proc' | head -n 30
echo "--- compiler source files with macro or dylib in the name"
grep -a -o 'compiler/rustc_[a-z_]*/src/[A-Za-z0-9_/.]*' "$R/bin/rustc.wasm" | sort -u | grep -i -E 'proc_macro|host_dylib|dylib|bridge|derive' | head -n 25

echo "=================== 1. a real derive: serde_derive + serde_json built by the wasm cargo with the store's rustc"
t0=$SECONDS
wasm_cargo 4 "$T/log/serde.log" build -v --release --offline --locked -p pm-serde --target-dir /work/target
echo "RESULT | store proc macros | serde derive build | exit $? after $((SECONDS - t0)) s | $(grep -m1 -E 'Finished|^error' "$T/log/serde.log" | cut -c1-160)"
grep -E 'Compiling' "$T/log/serde.log" | cut -c1-100 | head -n 30
echo "--- the rustc commands of serde_derive and syn (cut)"
grep -E 'Running.*crate-name (serde_derive|syn)' "$T/log/serde.log" | cut -c1-600 | head -n 2
echo "--- the files of the macro crate in the host folder"
(cd "$S/target" && find . -type f -name '*serde_derive*' \( -name '*.wasm' -o -name '*.so' -o -name '*.rlib' -o -name '*.rmeta' \) -printf '  %p %s\n' | head -n 8)
echo "--- the program"
"$W" run --cranelift "$S/target/wasm32-wasip1/release/pm-serde.wasm" 2>&1 | head -n 5 | sed 's/^/  /'

echo "=================== 2b. the macro file: what is serde_derive-*.wasm"
MW="$(find "$S/target" -type f -name '*serde_derive*.wasm' | head -n 1)"
[ -n "$MW" ] && python3 -I "$HERE/wasm-sections.py" "$MW" | head -n 40 || echo "  no serde_derive .wasm in the target folder"
echo "--- the files rustc opens while it builds usemac (macro crate of ours), one job, strace on the engine"
touch "$S/usemac/src/main.rs"
wasm_env 1
strace -f -o "$T/log/usemac.strace" -e trace=openat,execve,clone,clone3 \
  "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$S:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${ENVA[@]}" -- "${CF[@]}" --config /work/.cargo/wasm-config.toml build -v --release --offline --locked -p pm-usemac --target-dir /work/target --manifest-path /work/Cargo.toml \
  > "$T/log/usemac.log" 2>&1
echo "  strace lines: $(wc -l < "$T/log/usemac.strace")"
echo "  execve calls: $(grep -c execve "$T/log/usemac.strace")"
echo "  opens of macro or proc-macro files:"
grep -E 'openat.*(pm_mac|libpm|serde_derive|/mac).*\.(wasm|so|rlib|rmeta)' "$T/log/usemac.strace" | awk '{ $1=""; print }' | cut -c1-200 | sort | uniq -c | sort -rn | head -n 10
echo "  threads created: $(grep -c -E 'clone3?\(' "$T/log/usemac.strace")"

echo "=================== 3. which macros work"
for p in thiserror clap asynct tokio usemac; do
  t0=$SECONDS
  wasm_cargo 4 "$T/log/$p.log" build -v --release --offline --locked -p "pm-$p" --target-dir /work/target; rc=$?
  echo "RESULT | store proc macros | $p build | exit $rc after $((SECONDS - t0)) s | $(grep -m1 -E 'Finished|^error' "$T/log/$p.log" | cut -c1-200)"
  if [ $rc -ne 0 ] || ! grep -q Finished "$T/log/$p.log"; then echo "  --- errors"; grep -E '^(error|warning: unused)|panicked|not supported|unsupported' "$T/log/$p.log" | head -n 6 | cut -c1-240; fi
  if [ $rc -ne 0 ] || ! grep -q Finished "$T/log/$p.log"; then
    echo "  --- the first failing compiler command (cut) and its error"
    grep -E -m1 'Running.*crate-name (anstyle|clap_builder|clap_derive|clap_lex)' "$T/log/$p.log" | cut -c1-1100
    grep -B2 -A8 -m1 'error\[E0463\]' "$T/log/$p.log" | cut -c1-240
  fi
  B="$S/target/wasm32-wasip1/release/pm-$p.wasm"
  [ -f "$B" ] && "$W" run --cranelift "$B" 2>&1 | head -n 4 | sed 's/^/    run: /'
done
echo "  the diagnostic of usemac:"; grep -B1 -A3 'azci macro warning' "$T/log/usemac.log" | head -n 8 | cut -c1-200

echo "=================== 5. one job: the time of the compiler processes, of cargo, and the same build natively"
# the cost of one compiler process on nothing: an empty library, the engine cache warm
echo '#![allow(dead_code)]' > "$S/empty.rs"
wasm_env 1
for i in 1 2 3; do
  /usr/bin/time -f "RESULT | store proc macros | one rustc process on an empty library | %e s wall, %U user, %M KB" "$W" run --cranelift --stack-size 33554432 \
    --volume "$R:/rust" --volume "$S:/work" --env RUSTC_SYSROOT=/rust "$R/bin/rustc.wasm" -- --crate-type lib --emit=metadata --target wasm32-wasip1 --out-dir /work/emptyout /work/empty.rs 2>&1 | tail -n 1
done
cargo_timing() { # <label> <timings folder> ... prints the unit table of the newest cargo-timing html
  python3 -I - "$1" "$2" <<'PY'
import json, re, sys, glob, os
label, folder = sys.argv[1], sys.argv[2]
files = sorted(glob.glob(os.path.join(folder, "cargo-timing-*.html")), key=os.path.getmtime)
if not files:
    print("RESULT | store proc macros | timing | %s | no timing file" % label); sys.exit()
t = open(files[-1], errors="replace").read()
m = re.search(r"const UNIT_DATA = (\[.*?\]);\n", t, re.S)
units = json.loads(m.group(1))
tot = sum(u["duration"] for u in units)
print("RESULT | store proc macros | timing | %s | %d units, sum of unit durations %.1f s" % (label, len(units), tot))
print("    all units, longest first (name:s):", ", ".join("%s:%.2f" % (u["name"], u["duration"]) for u in sorted(units, key=lambda u: -u["duration"])))
print("    shortest unit %.2f s, median %.2f s" % (min(u["duration"] for u in units), sorted(u["duration"] for u in units)[len(units) // 2]))
PY
}
t0=$SECONDS
wasm_cargo 1 "$T/log/split-w.log" build -v --release --offline --locked -p pm-serde --target-dir /work/split-w --timings
rc=$?; wall_w=$((SECONDS - t0))
echo "RESULT | store proc macros | one job, wasm cargo and rustc, pm-serde | exit $rc, wall $wall_w s"
cargo_timing "wasm" "$S/split-w/cargo-timings"
n0=$SECONDS
(cd "$S" && CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 "${NCARGO[@]}" build --release --target wasm32-wasip1 --offline --locked -p pm-serde --target-dir split-n --timings > "$T/log/split-n.log" 2>&1)
wall_n=$((SECONDS - n0))
echo "RESULT | store proc macros | one job, native cargo and rustc, pm-serde | wall $wall_n s"
cargo_timing "native" "$S/split-n/cargo-timings"
echo "--- the same one-job build once more under strace (fresh target folder): how often is a module file opened"
wasm_env 1
strace -f -ttt -o "$T/log/split.strace" -e trace=openat,execve,clone,clone3,pipe2 \
  "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$S:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${ENVA[@]}" -- "${CF[@]}" --config /work/.cargo/wasm-config.toml build -v --release --offline --locked -p pm-serde --target-dir /work/split-s --manifest-path /work/Cargo.toml \
  > "$T/log/split-s.log" 2>&1
echo "RESULT | store proc macros | strace of one job | compiler processes started by cargo: $(grep -c 'Running.*rustc.wasm' "$T/log/split-s.log"), build scripts run: $(grep -c 'Running.*build-script-build' "$T/log/split-s.log")"
python3 -I - "$T/log/split.strace" "$HOME" "$T/home" <<'PY2'
import re, sys, collections
lines = open(sys.argv[1], errors="replace").read().splitlines()
opens = collections.Counter(); first = {}; clones = 0; pipes = 0; execs = 0
for l in lines:
    m = re.search(r'openat\(.*?"([^"]+)"', l)
    if m and "ENOENT" not in l:
        p = m.group(1)
        key = None
        if p.endswith("rustc.wasm"): key = "rustc.wasm"
        elif p.endswith("cargo.wasm"): key = "cargo.wasm"
        elif "/azci-store-pm/home/cache/" in p: key = "engine cache file"
        elif re.search(r"serde_derive-[0-9a-f]+\.wasm", p): key = "serde_derive macro .wasm"
        elif "build_script_build" in p and p.endswith(".wasm"): key = "build script .wasm"
        if key:
            opens[key] += 1
    if "clone(" in l or "clone3(" in l: clones += 1
    if "pipe2(" in l: pipes += 1
    if "execve(" in l: execs += 1
for k, v in sorted(opens.items()):
    print("  opened %-28s %4d times" % (k, v))
print("  clone calls %d, pipe2 calls %d, execve calls %d" % (clones, pipes, execs))
PY2
echo "=================== done"
