#!/usr/bin/env bash
# wasmer-mac-bin.sh: the patched Wasmer for Apple chips. The build is that of the tool store
# (tools.json names the base commit and the patches), so it needs no fork and no open PR.
#   scripts/remote.sh run <branch> macos-15 'bash libs/azci-tools/experiments/wasmer-mac-bin.sh' \
#       --artifacts $'azci-out/ingest.json\nazci-out/files/wasmer-*'
set -eu
exec bash "$(dirname "$0")/../ingest.sh" wasmer
