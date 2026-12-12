#!/usr/bin/env bash
# singlepass-rustc.sh: the store's rustc.wasm ends with exit 101 under the Singlepass compiler of the patched Wasmer 7.6.0 (seen on aarch64, 4 s, 2 GB).
# What does the message say, and does it happen on x86 too?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/singlepass-rustc.sh'
# Only the engine and the store tool run. The output is capped before it is written.
set -uo pipefail
T="${RUNNER_TEMP:-$HOME}/azci-singlepass"
mkdir -p "$T/home" "$T/dl"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
KEEP_TOKEN="${GH_TOKEN:-}"
if [ -n "${WASMER_RUN:-}" ] && GH_TOKEN="$KEEP_TOKEN" gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
  W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
else
  get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
  mkdir -p "$T/wasmer" && tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"; W="$T/wasmer/bin/wasmer"
fi
unset GH_TOKEN GITHUB_TOKEN
export WASMER_DIR="$T/home"
"$W" --version
(cd "$T/dl" && mkdir -p rust && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; RW="$R/bin/rustc.wasm"
ls -l "$RW" | awk '{print $5, $NF}'
run() { # run <label> <wasmer options...>: the first lines of the output, the exit code, the time
  local label="$1"; shift
  local t0=$SECONDS code
  RUST_BACKTRACE=1 timeout 1500 "$W" run "$@" --stack-size 33554432 --volume "$R:/rust" --env RUSTC_SYSROOT=/rust "$RW" -- --version > "$T/run.out" 2>&1; code=$?
  echo "RESULT | singlepass | $label | exit $code after $((SECONDS - t0)) s, $(wc -c < "$T/run.out") bytes of output"
  head -c 6000 "$T/run.out" | head -n 40 | cut -c1-300
}
run "cranelift, cold" --cranelift
run "singlepass, cold" --singlepass
run "singlepass, second run" --singlepass
# the same with a smaller module: does Singlepass run any module of the engine smoke test?
cat > "$T/hello.wat" <<'EOF'
(module (func (export "_start")))
EOF
echo "--- a module that does nothing"
"$W" run --singlepass "$T/hello.wat" 2>&1 | head -n 5; echo "exit ${PIPESTATUS[0]}"
echo "=================== done"
