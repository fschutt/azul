#!/usr/bin/env bash
# notify_setup.sh: deploys the Worker behind the "Get notified" form of azul.rs. It is the command of all our Workers now:
#
#   scripts/workers/deploy.sh notify [--dry-run | --check | --rollback | --forget | --rotate | --full-access-token]
#
# This name stays for the texts that point to it. --rotate-token is --rotate.
set -euo pipefail
args=()
for arg in "$@"; do
  [ "$arg" = "--rotate-token" ] && arg="--rotate"
  args+=("$arg")
done
exec "$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)/workers/deploy.sh" notify ${args[@]+"${args[@]}"}
