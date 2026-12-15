#!/usr/bin/env bash
# prepare-install.sh: fills the install scripts of the Worker (install-scripts.json) before a test or a deploy.
#
#   INSTALL_KEY_FILE=PATH INSTALL_PUBLIC_KEY=<5,248 hex digits> bash prepare-install.sh
#       The key of the release. The owner sets it as the variable INSTALL_PUBLIC_KEY of the environment tools-worker.
#       It is never in the repository and never in a test: it comes in by this variable only.
#   INSTALL_KEY_FILE=PATH bash prepare-install.sh
#       No key given: a TEST key is made here with azlin_sign, its public half is printed (a person can compare it with
#       the script), and every script says in its first line that it holds a test key only. The secret half stays in
#       the temporary folder of the job.
#
# INSTALL_KEY_FILE is where the public key is written, for test.mjs. Both ways print the key id, the one that
# azlin_sign keygen prints, and that the scripts print in their first line.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
ROOT="$(cd ../../.. && pwd)"
KEY_FILE="${INSTALL_KEY_FILE:-}"
[ -n "$KEY_FILE" ] || { echo "prepare-install.sh: set INSTALL_KEY_FILE to the path of the public key file to write" >&2; exit 2; }

if [ -n "${INSTALL_PUBLIC_KEY:-}" ]; then
  printf '%s\n' "$INSTALL_PUBLIC_KEY" > "$KEY_FILE"
  echo "the install scripts carry the release key from the variable INSTALL_PUBLIC_KEY"
  node make-install-scripts.mjs "$KEY_FILE"
else
  echo "TEST KEY: INSTALL_PUBLIC_KEY is not set, so the install scripts hold a test key made in this job; the release key is not made yet."
  if command -v rustup > /dev/null 2>&1; then
    (cd "$ROOT" && rustup toolchain install --profile minimal --no-self-update)
  fi
  (cd "$ROOT" && cargo build --release --locked -p azlin-crypto --features os-rng --example azlin_sign)
  SIGN="${CARGO_TARGET_DIR:-$ROOT/target}/release/examples/azlin_sign"
  "$SIGN" keygen "$KEY_FILE.secret" "$KEY_FILE"
  echo "public half of the test key: $(cat "$KEY_FILE")"
  node make-install-scripts.mjs "$KEY_FILE" --test-key
fi
