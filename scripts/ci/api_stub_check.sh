#!/usr/bin/env bash
# api_stub_check.sh <package> [<package>...] [--target <triple>]: azul-appkit and the apps type-checked against a STUB of the azul API (no libazul, no codegen):
# the stub is generated from api.json and takes the place of dll/ in the runner's checkout; `cargo check --lib --tests` and `cargo clippy --all-targets --no-deps -- -D warnings`
# then run for each package, the gate's own commands. Minutes, not the full gate's hour. See scripts/ci/api_stub_check.py for what it proves and what it does not.
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/api_stub_check.sh azlin-appkit azlin-notes azlin-contacts azlin-tasks'
# A package is `name` or `name:feature,feature` (`azul-appkit` alone is `azul-appkit:azul`). It changes the checkout (dll/, Cargo.lock): a runner's, never a developer's.
# Options: --no-clippy <package> (check it, do not lint it: a crate whose lints are another work's), --extra-rs <file> (Rust items appended to the stub), --target <triple> (one more platform), --dry-run.
# RUNS ON A RUNNER; NEVER ON THE 8 GB MAC: a parse check of the generated stub alone (rustfmt --check) peaked at 8.8 GB there; cargo, rustc and clippy on it are the same class.
set -uo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
python3 -c 'import tomllib' 2>/dev/null || python3 -m pip install --quiet --user tomli==2.2.1 || exit 1
exec python3 "$here/api_stub_check.py" check "$@"
