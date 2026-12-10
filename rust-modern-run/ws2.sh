#!/usr/bin/env bash
# RUSTC_WORKSPACE_WRAPPER for the profile step: cargo calls it as `ws2.sh <rustc> <args...>` for workspace members only.
# It names the crate, then asks rustc for the time of each pass and the statistics of the macro expansion (nightly flags).
rustc="$1"
shift
name=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--crate-name" ]; then name="$a"; fi
  prev="$a"
done
echo "### CRATE $name" >&2
exec "$rustc" "$@" -Ztime-passes -Zmacro-stats
