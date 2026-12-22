#!/usr/bin/env bash
# run.sh: the sync chaos harness.
#
#   run.sh --list                         every scenario: class, mode, the rules it proves
#   run.sh [--host] [--scenario ID]...    what runs on this machine, against the reference engine
#   run.sh --selftest                     each scenario against the reference AND the unsafe mutants it
#                                         names: it must pass on the first and fail on each mutant
#   run.sh --host --adapter azcloud       the same scenarios against `azcloud sync` (needs a stack)
#   run.sh --vm <guest> [args]            the vm scenarios in a QEMU/KVM guest (vm/run-vm.sh, Linux)
#   run.sh --dc [--scenario ID]           the server scenarios against a running stack (dc/server.sh)
#   --full also runs the slow ones; --json FILE writes the results.
#
# Python 3.11+ (tomllib). SYNCCHAOS_WORK sets the sandbox folder (default local/state/sync-chaos).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
if [ "${1:-}" = --vm ]; then
  shift
  exec "$HERE/vm/run-vm.sh" "$@"
fi
cd "$HERE"
exec python3 -m synchaos "$@"
