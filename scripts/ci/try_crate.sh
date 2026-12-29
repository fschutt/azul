#!/usr/bin/env bash
# Packs a finished .crate file once more and compiles what was packed, as `cargo publish` does by itself. It publishes nothing.
#
#   scripts/ci/try_crate.sh azul-0.2.0.crate
#
# scripts/publish_upstream.sh sends the crate `azul` to crates.io with --no-verify, because a build beside the token could read it. A crate on
# crates.io cannot be taken back, so a job without the token runs this first: a source file that is missing in the crate is an error here.
set -euo pipefail
[ $# -eq 1 ] && [ -s "$1" ] || { echo "::error::try_crate.sh takes one .crate file, got $#: $*"; exit 1; }
if [ -n "${CARGO_REGISTRY_TOKEN:-}" ]; then echo "::error::try_crate.sh compiles, so it does not run beside CARGO_REGISTRY_TOKEN"; exit 1; fi
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
tar xzf "$1" -C "$work"
cd "$work/$(basename "$1" .crate)"
cargo package --allow-dirty
