# store-common.sh: source it. Sets up the store's rustc and cargo (npm packages of @ai-ecoverse), the patched Wasmer, the
# native rustc 1.98.1 for wasm32-wasip1, a vendored workspace with the crate `regex` (no proc macros, no build scripts),
# and the helpers wasm_cargo, native_cargo, tsum, pick_cmd.
#   . "$HERE/store-common.sh"; store_setup <name>
# Variables after store_setup: T (work folder), OUT (azci-out/engine), W (wasmer), R (rustc package), C (cargo package),
# S (workspace, mounted as /work), NCARGO, NRUSTC.
store_setup() {
  HERE="$(cd "$(dirname "${BASH_SOURCE[1]}")" && pwd)"
  T="${RUNNER_TEMP:-$HOME}/azci-$1"
  OUT="$PWD/azci-out/engine"
  mkdir -p "$T"/{dl,home,tmp,set,log} "$OUT"
  export WASMER_DIR="$T/home"
  get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
  if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
    W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
  else
    case "$(uname -m)" in aarch64) WA=aarch64;; *) WA=amd64;; esac
    get "$T/dl/wasmer.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-$WA.tar.gz"
    mkdir -p "$T/wasmer" && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/wasmer"; W="$T/wasmer/bin/wasmer"
  fi
  "$W" --version
  echo "machine: $(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB RAM"}'), $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | xargs)"
  rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
  NCARGO=(env RUSTUP_TOOLCHAIN=1.98.1 cargo)
  NRUSTC=(env RUSTUP_TOOLCHAIN=1.98.1 RUSTC_BOOTSTRAP=1 rustc)
  (cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
  (cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
  R="$T/dl/rust/package"; C="$T/dl/cargo/package"
  unset GH_TOKEN GITHUB_TOKEN # not for foreign code
  sudo apt-get install -y -qq time >/dev/null 2>&1
  S="$T/set"
  mkdir -p "$S/reg/src"
  printf '[workspace]\nresolver = "2"\nmembers = ["reg"]\n' > "$S/Cargo.toml"
  printf '[package]\nname = "pm-reg"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nregex = "1"\n' > "$S/reg/Cargo.toml"
  echo 'fn main() { let re = regex::Regex::new("a+").unwrap(); println!("{}", re.is_match("caat")); }' > "$S/reg/src/main.rs"
  (cd "$S" && mkdir -p .cargo && "${NCARGO[@]}" vendor --versioned-dirs vendor > .cargo/config.toml 2>"$T/log/vendor.log")
  sed 's|directory = "vendor"|directory = "/work/vendor"|' "$S/.cargo/config.toml" > "$S/.cargo/wasm-config.toml"
  echo "vendored: $(find "$S/vendor" -maxdepth 1 -mindepth 1 -type d | wc -l) crates, $(find "$S/vendor" -name '*.rs' | xargs cat | wc -l) lines"
  CF=(-Zroot-dir=/azci-none -Zhost-config -Ztarget-applies-to-host --config target-applies-to-host=false
    --config 'host.rustflags=["--target","wasm32-wasip1"]')
}
wasm_cargo() { # <jobs> <log> <time file> <cargo arguments...>
  local jobs="$1" log="$2" tf="$3" e; shift 3
  local ENVA=()
  for e in RUSTC=/rust/bin/rustc.wasm RUSTC_SYSROOT=/rust CARGO=/cargo/bin/cargo.wasm HOME=/home CARGO_HOME=/home/cargo TMPDIR=/tmp \
    PATH=/rust/bin:/cargo/bin:/bin CARGO_BUILD_TARGET=wasm32-wasip1 CARGO_BUILD_JOBS="$jobs" CARGO_INCREMENTAL=0 RUST_MIN_STACK=16777216 RUSTC_BOOTSTRAP=1 ${EXTRA_ENV:-}; do ENVA+=(--env "$e"); done
  /usr/bin/time -v -o "$tf" "$W" run --cranelift --stack-size 33554432 "$C/bin/cargo.wasm" \
    --volume "$R:/rust" --volume "$C:/cargo" --volume "$S:/work" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
    "${ENVA[@]}" -- "${CF[@]}" --config /work/.cargo/wasm-config.toml "$@" --manifest-path /work/Cargo.toml > "$log" 2>&1
}
native_cargo() { # <jobs> <log> <time file> <target dir> [extra cargo args]
  local jobs="$1" log="$2" tf="$3" td="$4"; shift 4
  (cd "$S" && CARGO_BUILD_JOBS="$jobs" CARGO_INCREMENTAL=0 RUSTC_BOOTSTRAP=1 /usr/bin/time -v -o "$tf" "${NCARGO[@]}" build --release --target wasm32-wasip1 --offline --locked -p "${NPKG:-pm-reg}" --target-dir "$td" "$@" > "$log" 2>&1)
}
tsum() { # <time -v file>
  python3 -I - "$1" <<'PYT'
import re, sys
t = open(sys.argv[1], errors="replace").read()
def g(p, d="0"):
    m = re.search(p, t); return m.group(1) if m else d
wall = g(r"Elapsed \(wall clock\) time.*?: ([0-9:.]+)")
w = 0.0
for x in [float(x) for x in wall.split(":")]: w = w * 60 + x
u, s_ = float(g(r"User time \(seconds\): ([0-9.]+)")), float(g(r"System time \(seconds\): ([0-9.]+)"))
print("wall %.2f s, user %.2f s, system %.2f s, peak %d MB, exit %s" % (w, u, s_, int(g(r"Maximum resident set size \(kbytes\): (\d+)")) // 1024, g(r"Exit status: (\d+)")))
PYT
}
# pick_cmd <cargo -v log> <crate name> <out json>: the compiler command of a crate: {"env": {...}, "args": [...]}
pick_cmd() {
  python3 -I - "$1" "$2" "$3" <<'PYT'
import json, re, shlex, sys
log, crate, out = sys.argv[1:4]
found = None
for line in open(log, errors="replace"):
    if "Running `" not in line: continue
    cmd = line.split("Running `", 1)[1].rstrip()
    cmd = cmd[:-1] if cmd.endswith("`") else cmd
    try: toks = shlex.split(cmd)
    except ValueError: continue
    env, i = {}, 0
    while i < len(toks) and re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", toks[i]):
        k, v = toks[i].split("=", 1); env[k] = v; i += 1
    prog, args = toks[i], toks[i + 1:]
    if "--crate-name" in args and args[args.index("--crate-name") + 1] == crate and "--crate-type" in args and args[args.index("--crate-type") + 1] == "lib":
        found = {"env": env, "args": args, "prog": prog}
if not found:
    print("no command for", crate); sys.exit(1)
json.dump(found, open(out, "w"))
print("command for %s: %d arguments, %d environment variables" % (crate, len(found["args"]), len(found["env"])))
PYT
}
# store_commands: a one-job build of the regex crate with the wasm and the native toolchain (the engine learns the modules), the
# compiler command of regex-automata for each ($T/cmd-wasm.json, $T/cmd-nat.json) and one for an empty library ($T/cmd-empty.json)
store_commands() {
  wasm_cargo 1 "$T/log/reg-wasm.log" "$T/log/reg-wasm.time" build -v --release --offline --locked -p pm-reg --target-dir /work/reg-wasm
  echo "wasm cargo build: $(tsum "$T/log/reg-wasm.time") | $(grep -m1 -E 'Finished|^error' "$T/log/reg-wasm.log" | cut -c1-100)"
  native_cargo 1 "$T/log/reg-nat.log" "$T/log/reg-nat.time" reg-nat -v
  pick_cmd "$T/log/reg-wasm.log" regex_automata "$T/cmd-wasm.json"
  pick_cmd "$T/log/reg-nat.log" regex_automata "$T/cmd-nat.json"
  echo '#![allow(dead_code)]' > "$S/empty.rs"
  cat > "$T/cmd-empty.json" <<EOF
{"env": {}, "args": ["--crate-type", "lib", "--crate-name", "empty", "--edition", "2021", "--emit=metadata", "--target", "wasm32-wasip1", "--out-dir", "/work/emptyout", "/work/empty.rs"]}
EOF
}
