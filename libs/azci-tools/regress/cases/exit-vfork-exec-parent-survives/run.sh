#!/usr/bin/env bash
# The fixture process/atomic-wait-after-child-exit of the Wasmer tests: a parent starts a child (vfork + exec of a module without shared
# memory, and plain fork), waits for it, and then waits on an atomic of its own memory. The exit of the child must not close that memory.
# Built without wasm exceptions, as the fixture asks (##BuildEnv: WASIXCC_WASM_EXCEPTIONS=no).
set -u
export WASIXCC_WASM_EXCEPTIONS=no
wasixcc "$AZCI_CASE/child.c" -o child.wasm || exit 1
wasixcc -pthread "$AZCI_CASE/main.c" -o main.wasm || exit 1
status=0
for config in vfork_exec fork; do
  out="$("$AZCI_WASMER" run main.wasm --volume "$PWD:/home" --cwd /home -- "$config" 2>&1)"
  code=$?
  echo "config $config: exit $code: $(tr '\n' ' ' <<<"$out" | cut -c1-200)"
  grep -q 'parent survived' <<<"$out" && echo "RESULT $config survived" || { echo "RESULT $config failed"; status=1; }
done
exit $status
