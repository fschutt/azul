#!/bin/bash
# The commands that bring cache.azlin.io up, in the order they run. One place, no other command list.
#
#   bash libs/azci-cache/commands.sh STEP
#
# STEP is one of: test, schema, capacity, deploy, key, pool-list, fill, dry, store, evict, check. Every step reads its secrets from FILES
# and passes them on without printing them; no step puts a token on a command line. No step uses a GitHub runner: the Worker is
# deployed from this machine with the pinned wrangler (the same one tools-worker.yml pins).
#
# Files (change them with the variables, never the script):
#   URL_FILE        the address of the new Turso database (libsql://...)
#   READWRITE_FILE  its read-write token: used by `azci cache store` only, on this machine only, never on a box
#   READONLY_FILE   its read-only token: becomes the secret TURSO_READ_TOKEN of the Worker
#   CF_TOKEN_FILE, CF_ACCOUNT_FILE   the Cloudflare token (Workers Scripts edit) and the account id
# The azci in AZCI must be a release build (it holds the release public key: AZCI_RELEASE_PUBLIC_KEY from
# briefs/release_public_key_suite3_2026-12-15.hex at compile time), or `pool-list verify` and `store --pool-list` say that it has none.

set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
URL_FILE="${URL_FILE:-$HOME/Downloads/wasix-cache-1-url.txt}"
READWRITE_FILE="${READWRITE_FILE:-$HOME/Downloads/wasix-cache-1-readwrite.txt}"
READONLY_FILE="${READONLY_FILE:-$HOME/Downloads/wasix-cache-1-readonly.txt}"
CF_TOKEN_FILE="${CF_TOKEN_FILE:?set CF_TOKEN_FILE to the file with the Cloudflare token}"
CF_ACCOUNT_FILE="${CF_ACCOUNT_FILE:?set CF_ACCOUNT_FILE to the file with the Cloudflare account id}"
AZCI="${AZCI:-azci}"
WRANGLER="wrangler@4.168.0"
# the payload the database may hold, in bytes: about 80 percent of the storage of the plan (the database file is a little larger than
# the payload: indexes and pages). 4 GB is 80 percent of a 5 GB plan.
MAX_BYTES="${MAX_BYTES:-4000000000}"
# the pool list: the folder it is made in, its serial, and the script of the release signature
POOL_DIR="${POOL_DIR:-$HOME/azci-pool-list}"
SERIAL="${SERIAL:-1}"
RELEASE_SIGN="${RELEASE_SIGN:-tools/release_sign.sh}"
# the Cargo.lock files that say which crates matter (the value of an entry for eviction counts the files that name it)
LOCKS="${LOCKS:-$HOME/Development/azul/Cargo.lock $HOME/Development/m4p/mapedit3/Cargo.lock $HOME/Development/m4p/Cargo.lock}"

store() {
  "$AZCI" cache store --url-file "$URL_FILE" --token-file "$READWRITE_FILE" "$@"
}

lock_flags() {
  for f in $LOCKS; do
    [ -f "$f" ] && printf -- '--lockfile\n%s\n' "$f"
  done
}

step="${1:?usage: commands.sh test|schema|capacity|deploy|key|pool-list|fill|dry|store|evict|check}"
case "$step" in
  test)
    # the Worker against the fake database (needs node and python3); the tests of azci are `cargo test -p azlin-azci -- cache`
    node "$HERE/test.mjs"
    ;;
  schema)
    # creates the tables, or migrates them: safe to run again
    store --schema
    ;;
  capacity)
    # the size the cache may fill; raising it later raises the capacity epoch and lets evicted entries come back
    store --max-bytes "$MAX_BYTES"
    ;;
  deploy)
    # the Worker, from this machine: read-only token and address as secrets, piped from the files and never printed
    cd "$HERE/worker"
    (
      export CLOUDFLARE_API_TOKEN="$(head -n 1 "$CF_TOKEN_FILE" | tr -d '[:space:]')"
      export CLOUDFLARE_ACCOUNT_ID="$(head -n 1 "$CF_ACCOUNT_FILE" | tr -d '[:space:]')"
      export TURSO_READ_URL="$(head -n 1 "$URL_FILE" | tr -d '[:space:]')"
      export TURSO_READ_TOKEN="$(head -n 1 "$READONLY_FILE" | tr -d '[:space:]')"
      npx --yes "$WRANGLER" deploy
      node secrets.mjs | npx --yes "$WRANGLER" secret bulk
    )
    ;;
  key)
    # the key this machine signs entries with, and its public half as a file for the pool list
    mkdir -p "$POOL_DIR"
    "$AZCI" cache pool-key --create
    "$AZCI" cache pool-key --public > "$POOL_DIR/key-$(hostname -s).hex"
    ;;
  pool-list)
    # the unsigned text; the release key signs the bytes of the file (the label is its first line); then the pair is checked and stored.
    # Step 1 (here): make the text. Step 2 (coordinator): sign it. Step 3 (here, run again with SIGNED=1): check and store.
    mkdir -p "$POOL_DIR"
    if [ "${SIGNED:-}" != 1 ]; then
      "$AZCI" cache pool-list text --serial "$SERIAL" "$POOL_DIR"/key-*.hex > "$POOL_DIR/pool-list"
      echo "now sign it:  $RELEASE_SIGN $POOL_DIR/pool-list $POOL_DIR/pool-list.sig   and run this step again with SIGNED=1"
    else
      "$AZCI" cache pool-list verify "$POOL_DIR/pool-list" "$POOL_DIR/pool-list.sig"
      store --pool-list "$POOL_DIR/pool-list" --quorum 1
    fi
    ;;
  fill)
    # the first fill: build each project twice with the cache on and AZCI_CACHE_VERIFY=1, so every entry was compiled again at least
    # once and was equal (the store sends only such entries). Run it in each project folder, with cargo and the cache of this machine.
    echo "in each project (azul, mapedit3, the root of m4p):"
    echo "  export RUSTC_WRAPPER=\"\$($AZCI cache env | sed -n 's/^export RUSTC_WRAPPER=//p')\" AZCI_CACHE_VERIFY=1"
    echo "  cargo build --locked && cargo clean && cargo build --locked"
    ;;
  dry)
    # what would go and why the rest stays; sends and writes no row
    store --dry $(lock_flags | tr '\n' ' ')
    ;;
  store)
    store $(lock_flags | tr '\n' ' ')
    ;;
  evict)
    store --evict $(lock_flags | tr '\n' ' ')
    ;;
  check)
    curl -fsS https://cache.azlin.io/v2/status.json
    echo
    "$AZCI" cache stats
    ;;
  *)
    echo "unknown step $step" >&2
    exit 2
    ;;
esac
