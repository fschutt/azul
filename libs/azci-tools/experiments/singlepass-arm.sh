#!/usr/bin/env bash
# singlepass-arm.sh: the store's rustc.wasm ends with exit 101 under the Singlepass compiler on aarch64 Linux (4 s, 2 GB; it runs on x86).
# What does the message say? The stock Wasmer 7.6.0 release for aarch64 is enough, it has Singlepass.
#   gh workflow run remote.yml --repo fschutt/azul --ref ci-wip/azci-tools -f ref=ci-wip/azci-tools -f os=ubuntu-22.04-arm -f command='bash libs/azci-tools/experiments/singlepass-arm.sh' -f tag=<tag> -f codegen=false -f artifacts=''
# Only the engine and the store tool run. The output is capped before it is written.
set -uo pipefail
T="${RUNNER_TEMP:-$HOME}/azci-singlepass-arm"
mkdir -p "$T/home" "$T/dl" "$T/stock"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
unset GH_TOKEN GITHUB_TOKEN
echo "machine: $(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}'), kernel $(uname -r)"
get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-aarch64.tar.gz && tar -xzf "$T/wasmer.tar.gz" -C "$T/stock"
W="$T/stock/bin/wasmer"
"$W" --version
(cd "$T/dl" && mkdir -p rust && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; RW="$R/bin/rustc.wasm"
export WASMER_DIR="$T/home"
run() { # run <label> <wasmer options...>
  local label="$1"; shift
  local t0=$SECONDS code
  RUST_BACKTRACE=full timeout 1500 "$W" run "$@" --stack-size 33554432 --volume "$R:/rust" --env RUSTC_SYSROOT=/rust "$RW" -- --version > "$T/run.out" 2>&1; code=$?
  echo "RESULT | singlepass arm | $label | exit $code after $((SECONDS - t0)) s, $(wc -c < "$T/run.out") bytes of output"
  head -c 8000 "$T/run.out" | head -n 60 | cut -c1-300
}
run "singlepass, stock Wasmer" --singlepass
cat > "$T/hello.wat" <<'EOF'
(module (func (export "_start")))
EOF
echo "--- a module that does nothing"
"$W" run --singlepass "$T/hello.wat" 2>&1 | head -n 5; echo "exit ${PIPESTATUS[0]}"
echo "=================== done"
