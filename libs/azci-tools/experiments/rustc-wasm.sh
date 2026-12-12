#!/usr/bin/env bash
# rustc-wasm.sh [homescoop] [cogwasm] [higan]: can a rustc that is itself WebAssembly compile
# hello world, and does the output run? For a Linux x86_64 runner:
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/rustc-wasm.sh'
# Only data files are fetched from the three projects. Their .wasm runs inside an engine; no
# host binary or script of theirs runs. ENGINES picks the engines.
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN # nothing below needs it, and it is not for foreign code
ENGINES="${ENGINES:-wasmer:cranelift wasmer:v8 wasmtime}"
[ $# -gt 0 ] || set -- homescoop cogwasm higan
ROOT="$PWD/azci-out/rustc-wasm"
mkdir -p "$ROOT/engines" "$ROOT/results"
cd "$ROOT"

get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 --create-dirs -o "$1" "$2" || echo "FETCH FAILED: $2"; }

get engines/wasmer.tar.gz https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
echo "82f7efcd2af16a79498d2edde4ea1b6588440c88e7ec82560feea92f6fd5c417  engines/wasmer.tar.gz" | sha256sum -c - || exit 1
mkdir -p engines/wasmer && tar -xzf engines/wasmer.tar.gz -C engines/wasmer
export WASMER_DIR="$ROOT/engines/wasmer"
WASMER="$WASMER_DIR/bin/wasmer"
get engines/wasmtime.tar.xz https://github.com/bytecodealliance/wasmtime/releases/download/v48.0.11/wasmtime-v48.0.11-x86_64-linux.tar.xz
echo "662d75719d9619feb70f4b365592c195dc9f62adf9707d4c7f10b0feac938192  engines/wasmtime.tar.xz" | sha256sum -c - || exit 1
tar -xJf engines/wasmtime.tar.xz -C engines
WASMTIME="$ROOT/engines/wasmtime-v48.0.11-x86_64-linux/wasmtime"
# wasi-threads (homescoop needs it) left wasmtime before 48; the 36 LTS still has it.
get engines/wasmtime36.tar.xz https://github.com/bytecodealliance/wasmtime/releases/download/v36.0.24/wasmtime-v36.0.24-x86_64-linux.tar.xz
echo "efd5a621e5dbdbb2ecd31647d11f5b74b99bea74f3bbe52f65164efbf266ee61  engines/wasmtime36.tar.xz" | sha256sum -c - || exit 1
tar -xJf engines/wasmtime36.tar.xz -C engines
WASMTIME36="$ROOT/engines/wasmtime-v36.0.24-x86_64-linux/wasmtime"
"$WASMER" --version
"$WASMTIME" --version
"$WASMER" run --help | grep -E -- '--(v8|cranelift|singlepass|stack-size|enable-)' || true
STACK=()
"$WASMER" run --help | grep -q -- '--stack-size' && STACK=(--stack-size 33554432)
ulimit -s unlimited || true

# engine <engine> <module> [hostdir:guestdir ...] -- [args ...]
engine() {
  local e="$1" module="$2" d
  shift 2
  local -a dirs=() cmd
  while [ "$1" != "--" ]; do dirs+=("$1"); shift; done
  shift
  case "$e" in
    wasmer:*)
      cmd=("$WASMER" run "--${e#wasmer:}" ${STACK[@]+"${STACK[@]}"} "$module")
      for d in ${dirs[@]+"${dirs[@]}"}; do cmd+=(--volume "$d"); done
      for d in RUST_MIN_STACK=16777216 TMPDIR=/tmp ${ENVS[@]+"${ENVS[@]}"}; do cmd+=(--env "$d"); done
      cmd+=(-- "$@")
      ;;
    wasmtime)
      cmd=("$WASMTIME" run -W max-wasm-stack=33554432)
      # THREADS=1: the old release with wasi-threads.
      [ -n "${THREADS:-}" ] && cmd=("$WASMTIME36" run -W max-wasm-stack=33554432,threads=y -S threads=y)
      for d in ${dirs[@]+"${dirs[@]}"}; do cmd+=(--dir "${d%%:*}::${d##*:}"); done
      for d in RUST_MIN_STACK=16777216 TMPDIR=/tmp ${ENVS[@]+"${ENVS[@]}"}; do cmd+=(--env "$d"); done
      cmd+=(${PRELOAD[@]+"${PRELOAD[@]}"} "$module" "$@")
      ;;
  esac
  RUST_MIN_STACK=67108864 timeout 900 "${cmd[@]}"
}
PRELOAD=()
ENVS=()

# step <project> <engine> <step> <expected text or file> <command...>: runs it, records one line.
step() {
  local project="$1" e="$2" name="$3" expect="$4" log="results/$1-${2/:/-}-$3.log" start=$SECONDS code ok=FAIL
  shift 4
  "$@" >"$log" 2>&1
  code=$?
  if [ $code -eq 0 ]; then
    case "$expect" in
      file:*) [ -s "${expect#file:}" ] && ok=ok ;;
      *) grep -qF -- "$expect" "$log" && ok=ok ;;
    esac
  fi
  local note=""
  [ $ok = ok ] || note="exit $code: $(grep -m1 -iE 'error|unknown|panic|failed|trap|unsupported|overflow' "$log" | cut -c1-220)"
  echo "RESULT | $project | $e | $name | $ok | $((SECONDS - start))s | $note" | tee -a results/summary.txt
  [ $ok = ok ] || { echo "--- $log (head, tail)"; head -n 12 "$log" | cut -c1-300; echo ...; tail -n 12 "$log" | cut -c1-300; echo "---"; }
  [ $ok = ok ]
}

BINARYEN="$ROOT/engines/binaryen-version_123/bin"
binaryen() {
  [ -x "$BINARYEN/wasm-merge" ] && return
  get "$ROOT/engines/binaryen.tar.gz" https://github.com/WebAssembly/binaryen/releases/download/version_123/binaryen-version_123-x86_64-linux.tar.gz
  tar -xzf "$ROOT/engines/binaryen.tar.gz" -C "$ROOT/engines"
}

# imports <module>: the import modules it asks the engine for; writes stubs for CogWasm's own.
imports() {
  python3 - "$1" <<'PY'
import sys
b = open(sys.argv[1], "rb").read()
def uleb(i):
    r = s = 0
    while True:
        x = b[i]; i += 1; r |= (x & 127) << s; s += 7
        if x < 128: return r, i
def name(i):
    n, i = uleb(i); return b[i:i + n].decode(), i + n
def limits(i):
    f, i = uleb(i); _, i = uleb(i)
    if f & 1: _, i = uleb(i)
    return i
V = {0x7F: "i32", 0x7E: "i64", 0x7D: "f32", 0x7C: "f64"}
i, types, found, stubs = 8, [], {}, {}
while i < len(b):
    sec = b[i]; n, i = uleb(i + 1); end = i + n
    if sec == 1:
        c, j = uleb(i)
        for _ in range(c):
            assert b[j] == 0x60; j += 1
            sig = []
            for _ in range(2):
                k, j = uleb(j); sig.append([V.get(x, "externref") for x in b[j:j + k]]); j += k
            types.append(sig)
    elif sec == 2:
        c, j = uleb(i)
        for _ in range(c):
            mod, j = name(j); fn, j = name(j); kind = b[j]; j += 1
            found.setdefault(mod, []).append(fn)
            if kind == 0:
                t, j = uleb(j)
                if mod in ("playground", "cogwasm", "wasix_32v1"): stubs.setdefault(mod, []).append((fn, types[t]))
            elif kind == 1: j = limits(j + 1)
            elif kind == 2: j = limits(j)
            else: j += 2
    i = end
for mod, fns in found.items():
    odd = fns if mod != "wasi_snapshot_preview1" else []
    print(f"imports {mod}: {len(fns)} {odd[:8]}")
for mod, fns in stubs.items():
    body = "".join(f'(func (export "{f}") {" ".join(f"(param {p})" for p in ps)} {" ".join(f"(result {r})" for r in rs)} {" ".join(f"({r}.const 0)" for r in rs)})\n' for f, (ps, rs) in fns)
    open(f"stub-{mod}.wat", "w").write(f"(module\n{body})\n")
    print(open(f"stub-{mod}.wat").read())
PY
}

homescoop() {
  mkdir -p homescoop && (cd homescoop && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null && tar -xzf ./*.tgz) || { echo "RESULT | homescoop | - | fetch | FAIL"; return; }
  local p="$ROOT/homescoop/package" e w
  # its driver script (not run here) passes the sysroot in this variable too
  ENVS=(RUSTC_SYSROOT=/sysroot)
  THREADS=1
  imports "$p/bin/rustc.wasm"
  for e in $ENGINES; do
    w="$ROOT/work/homescoop-${e/:/-}"
    mkdir -p "$w/tmp"
    echo 'fn main() { println!("hello from a wasm rustc"); }' >"$w/hello.rs"
    local rustc="$p/bin/rustc.wasm"
    # wasmtime has no WASIX. Its two imports (pipes and child processes, for proc macros)
    # become stubs inside the module; a --preload is too late for the wasi-threads linker.
    if [ "$e" = wasmtime ]; then
      binaryen
      rustc="$ROOT/homescoop/rustc-merged.wasm"
      "$BINARYEN/wasm-merge" "$p/bin/rustc.wasm" main "$ROOT/stub-wasix_32v1.wat" wasix_32v1 -o "$rustc" --all-features --skip-export-conflicts || echo "wasm-merge failed"
    fi
    step homescoop "$e" version "rustc 1." engine "$e" "$rustc" "$p:/sysroot" "$w:/work" "$w/tmp:/tmp" -- --version
    step homescoop "$e" compile "file:$w/hello.wasm" engine "$e" "$rustc" "$p:/sysroot" "$w:/work" "$w/tmp:/tmp" -- \
      --sysroot /sysroot --target wasm32-wasip1 /work/hello.rs -o /work/hello.wasm &&
      step homescoop "$e" run-output "hello from a wasm rustc" engine "$e" "$w/hello.wasm" --
  done
  ENVS=()
  THREADS=
}

cogwasm() {
  local base=https://github.com/TeamNodeCraft/CogWasm/releases/download/repl d="$ROOT/cogwasm" e w
  mkdir -p "$d" && cd "$d" || return
  get manifest.json "$base/manifest.json"
  python3 -c 'import json; m=json.load(open("manifest.json")); print("commit", m["commit"])
for f, p in [(m["rustc"]["file"], "rustc.wasm"), (m["wild"]["file"], "wild.wasm")] + [(s["file"], "sysroot/" + s["path"]) for s in m["sysroot"]]: print(f, p)' >files.txt
  cat files.txt
  tail -n +2 files.txt | while read -r f p; do get "$f" "$base/$f"; mkdir -p "$(dirname "$p")"; gunzip -c "$f" >"$p"; done
  imports rustc.wasm
  # Its three own imports are the browser page's. wasmtime takes stubs as preloads; wasmer
  # needs them merged into the module (binaryen).
  binaryen
  local -a merge=() preload=()
  local s m
  for s in stub-*.wat; do m="${s#stub-}"; m="${m%.wat}"; merge+=("$s" "$m"); preload+=(--preload "$m=$d/$s"); done
  "$BINARYEN/wasm-merge" rustc.wasm main "${merge[@]}" -o rustc-merged.wasm --all-features --skip-export-conflicts || echo "wasm-merge failed"
  cd "$ROOT" || return
  local lib=/sysroot/lib/rustlib/wasm32-unknown-unknown/lib
  for e in $ENGINES; do
    w="$ROOT/work/cogwasm-${e/:/-}"
    mkdir -p "$w/tmp"
    # Its sysroot has core and alloc only (no std, so no println): hello world is a function.
    printf '%s\n' '#![no_std]' '#[panic_handler] fn p(_: &core::panic::PanicInfo) -> ! { loop {} }' \
      '#[unsafe(no_mangle)] pub extern "C" fn add(a: i32, b: i32) -> i32 { a + b }' >"$w/hello.rs"
    local rustc="$d/rustc-merged.wasm"
    PRELOAD=()
    if [ "$e" = wasmtime ]; then rustc="$d/rustc.wasm"; PRELOAD=("${preload[@]}"); fi
    step cogwasm "$e" version "rustc 1." engine "$e" "$rustc" "$d/sysroot:/sysroot" "$w:/work" "$w/tmp:/tmp" -- --version
    step cogwasm "$e" compile "file:$w/hello.o" engine "$e" "$rustc" "$d/sysroot:/sysroot" "$w:/work" "$w/tmp:/tmp" -- \
      /work/hello.rs --crate-name hello --crate-type=cdylib --edition=2021 --target=wasm32-unknown-unknown --sysroot /sysroot \
      -Copt-level=2 -Cpanic=abort -Zcodegen-backend=cranelift -Ccodegen-units=1 --emit=obj -o /work/hello.o
    PRELOAD=()
    [ -s "$w/hello.o" ] || continue
    step cogwasm "$e" link "file:$w/out.wasm" engine "$e" "$d/wild.wasm" "$d/sysroot:/sysroot" "$w:/work" "$w/tmp:/tmp" -- \
      -flavor wasm --no-entry --export=add /work/hello.o $(cd "$d/sysroot" && ls lib/rustlib/wasm32-unknown-unknown/lib/*.rlib | sed "s|^|/sysroot/|") -o /work/out.wasm || continue
    if [ "$e" = wasmtime ]; then
      step cogwasm "$e" run-output "42" "$WASMTIME" run --invoke add "$w/out.wasm" 40 2
    else
      step cogwasm "$e" run-output "42" "$WASMER" run "--${e#wasmer:}" --invoke add "$w/out.wasm" 40 2
    fi
  done
}

higan() {
  local base=https://jakku-sakura.com/rust d="$ROOT/higan" e w f
  mkdir -p "$d" && cd "$d" || return
  get rustc.wasm "$base/rustc.wasm?v=6"
  get manifest.json "$base/sysroot/manifest.json?v=13"
  python3 -c 'import json; [print(f["path"]) for f in json.load(open("manifest.json"))["files"] if "/wasm32-wasip1/" in f["path"]]' >files.txt
  while read -r f; do get "sysroot/$f" "$base/sysroot/$f"; done <files.txt
  get lld.wasm "$base/linker/lld-llvm.wasm"
  for f in crt1-command.o alloc-shim.o libc.a; do get "wasi/$f" "$base/linker/wasi/$f"; done
  ls -l rustc.wasm lld.wasm wasi
  sha256sum rustc.wasm lld.wasm
  imports rustc.wasm
  cd "$ROOT" || return
  for e in $ENGINES; do
    w="$ROOT/work/higan-${e/:/-}"
    mkdir -p "$w/tmp"
    echo 'fn main() { println!("hello from a wasm rustc"); }' >"$w/hello.rs"
    step higan "$e" version "rustc 1." engine "$e" "$d/rustc.wasm" "$d/sysroot:/sysroot" "$w:/work" "$w/tmp:/tmp" -- --version
    step higan "$e" compile "file:$w/hello.o" engine "$e" "$d/rustc.wasm" "$d/sysroot:/sysroot" "$w:/work" "$w/tmp:/tmp" -- \
      /work/hello.rs --sysroot /sysroot --target wasm32-wasip1 --edition 2024 --crate-type bin --emit=obj \
      -C codegen-units=1 -C opt-level=1 -C debuginfo=0 -o /work/hello.o || continue
    step higan "$e" link "file:$w/out.wasm" engine "$e" "$d/lld.wasm" "$d/sysroot:/sysroot" "$d/wasi:/wasi" "$w:/work" "$w/tmp:/tmp" -- \
      -flavor wasm --export=_start -z stack-size=1048576 --stack-first -L/wasi /wasi/crt1-command.o /work/hello.o \
      $(cd "$d/sysroot" && ls lib/rustlib/wasm32-wasip1/lib/*.rlib | sed "s|^|/sysroot/|") /wasi/alloc-shim.o /wasi/libc.a -o /work/out.wasm &&
      step higan "$e" run-output "hello from a wasm rustc" engine "$e" "$w/out.wasm" --
  done
}

for project in "$@"; do
  echo "=================== $project"
  cd "$ROOT" && "$project"
done
cd "$ROOT"
echo "=================== summary"
cat results/summary.txt
