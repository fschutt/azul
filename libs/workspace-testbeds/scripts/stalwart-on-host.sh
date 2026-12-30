#!/usr/bin/env bash
# stalwart-on-host.sh USER@HOST [more options of azworkspace-vmtest]
#
# Sets Stalwart up on a computer you own, twice, and compares the two states.
# The computer is changed for real: use a new virtual machine.
# The options are the ones of azworkspace-vmtest (--port, --key, --domain, --mailbox, --accept-host-key).
# For a server with another processor build azlin-root for it and name it with --program.
set -euo pipefail

if [ $# -lt 1 ] || [ "$1" = "-h" ] || [ "$1" = "--help" ]; then
  sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
fi

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
program="${AZWORKSPACE_VMTEST:-}"
if [ -z "$program" ]; then
  (cd "$root" && cargo build --release -p azlin-workspace-testbeds -p azlin-root --bin azworkspace-vmtest --bin azlin-root)
  program="$root/target/release/azworkspace-vmtest"
fi
exec "$program" "$@"
