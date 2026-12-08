#!/usr/bin/env bash
# rustup_components.sh: fetch the components of rust-toolchain.toml (clippy and rustfmt), and try again when rustup rolls back.
#
#   bash scripts/ci/rustup_components.sh
#
# The CI installs the minimal profile of the pinned toolchain. The first cargo call of a job then fetches the components that
# rust-toolchain.toml names. Now and then rustup rolls that fetch back on a file conflict
# (run 47871052613: "failed to install component: 'rustfmt-preview-x86_64-unknown-linux-gnu', detected conflict: 'bin/cargo-fmt'").
# The next try works. This script fetches the components before the first cargo call and tries again, so a conflict costs
# a few seconds and not the job.
#
# RUSTUP_COMPONENTS_TRIES is the number of tries (default 4). RUSTUP_COMPONENTS_PAUSE is the pause after the first
# failed try in seconds (default 10). The pause grows with each try.
set -uo pipefail

tries="${RUSTUP_COMPONENTS_TRIES:-4}"
pause="${RUSTUP_COMPONENTS_PAUSE:-10}"

attempt=1
while true; do
  if rustup component add clippy rustfmt; then
    exit 0
  fi
  echo "rustup_components: rustup could not fetch clippy and rustfmt (try $attempt of $tries)" >&2
  if [ "$attempt" -ge "$tries" ]; then
    echo "rustup_components: giving up after $tries tries" >&2
    exit 1
  fi
  sleep $((attempt * pause))
  attempt=$((attempt + 1))
done
