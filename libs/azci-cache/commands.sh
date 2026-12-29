#!/bin/bash
# The commands that bring cache.azlin.io up, in the order they run. One place for the command list.
#
#   URL=libsql://NAME.turso.io TOKEN=... bash libs/azci-cache/commands.sh STEP [flags of the command]
#
# STEP is one of: test, init-schema, init-hits-db, set-capacity, deploy, key, pool-list, fill, dry, store, evict, remove-entries, check.
# Each step is one command of `azci cache` that does what its name says (only `store` sends entries). Every value is a variable that
# the caller sets, and a step that lacks one stops with one line that names it. Values reach azci and cloudflare.py through the
# environment or standard input (azci reads a token with `--token -`, one line of standard input). Every step runs on this machine: the
# Worker is deployed from here with scripts/workers/cloudflare.py, one file of this repository without any package. Give the variables to this one command
# and do not `export` them: a step takes them out of the environment and hands each to the one program that needs it.
#
# The variables, by step:
#   URL, TOKEN       the address and the token of the ONE database the step works on: the cache database (read-write token) for init-schema,
#                    set-capacity, set-pool-list, store, dry, evict and remove-entries; the counter database for init-hits-db
#   HITS_URL, HITS_TOKEN   the counter database (evict reads its counters; deploy gives the Worker the right to count): given together
#   HIT_MARK_KEY     deploy: the key of the visitor marks (a keyed hash of the address); the Worker counts hits when it holds it with HITS_URL and HITS_TOKEN
#   READ_TOKEN       deploy: the read-only token of the cache database, which becomes the secret TURSO_READ_TOKEN of the Worker
#   CF_TOKEN, CF_ACCOUNT   deploy: the Cloudflare token (Workers Scripts edit) and the account id
#   MAX_BYTES        set-capacity: the stored bytes the database may hold (raising it later raises the capacity epoch)
#   POOL_DIR, SERIAL key and pool-list: the folder of the public keys and the pool list, and the serial of the list
#   LOCKFILES        store and dry: the Cargo.lock files that say which crates matter, separated by spaces (the value of an entry for
#                    eviction counts the files that name it); the value may stay empty
#   AZCI             the azci to run (default azci); it must be a release build, which holds the release public key
#                    (AZCI_RELEASE_PUBLIC_KEY at compile time), or `pool-list verify` and `set-pool-list` report the missing key
#                    The release build also holds the lowest serial of a pool list that it takes (AZCI_POOL_LEAST_SERIAL at compile
#                    time, the serial of the list that is current at the release); a machine with a fresh cache folder refuses lists below it

set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
AZCI="${AZCI:-azci}"
WORKER=azci-cache

# no program that is started below finds a token that it was not given: the names stay as variables of this script only
export -n URL TOKEN READ_TOKEN HITS_URL HITS_TOKEN HIT_MARK_KEY CF_TOKEN CF_ACCOUNT 2> /dev/null || true

step="${1:?usage: commands.sh test|init-schema|init-hits-db|set-capacity|deploy|key|pool-list|fill|dry|store|evict|remove-entries|check}"
shift

need() {
  for name in "$@"; do
    if [ -z "${!name:-}" ]; then
      echo "commands.sh $step: set $name" >&2
      exit 2
    fi
  done
}

# a command of `azci cache` against the database in URL, with its token on standard input
remote() {
  cmd="$1"
  shift
  printf '%s\n' "$TOKEN" | "$AZCI" cache "$cmd" --url "$URL" --token - "$@"
}

# the one program that gets the token for Cloudflare
cloudflare() {
  CLOUDFLARE_API_TOKEN="$CF_TOKEN" CLOUDFLARE_ACCOUNT_ID="$CF_ACCOUNT" python3 -I "$HERE/../../scripts/workers/cloudflare.py" "$@"
}

# good_answer URL: the live Worker answers as it should, within ten tries
good_answer() {
  for _try in 1 2 3 4 5 6 7 8 9 10; do
    if [ "$(curl -sS --max-time 20 -o /dev/null -w '%{http_code}' "$1" || true)" = 200 ]; then return 0; fi
    sleep 5
  done
  return 1
}

lock_flags() {
  for f in ${LOCKFILES:-}; do
    printf -- '--lockfile\n%s\n' "$f"
  done
}

case "$step" in
  test)
    # the Worker against the fake database (needs node and python3); the tests of azci are `cargo test -p azlin-azci -- cache`
    node "$HERE/test.mjs"
    ;;
  init-schema)
    # creates the tables, or migrates them: safe to run again
    need URL TOKEN
    remote init-schema "$@"
    ;;
  init-hits-db)
    # the table of the hit counters, in the second database (URL and TOKEN are those of that database); safe to run again, run it
    # before `deploy` gives the Worker the counter database
    need URL TOKEN
    remote init-hits-db "$@"
    ;;
  set-capacity)
    # the size the cache may fill; raising it later raises the capacity epoch and lets evicted entries come back
    need URL TOKEN MAX_BYTES
    remote set-capacity "$MAX_BYTES" "$@"
    ;;
  deploy)
    # the Worker, from this machine: the read-only token and the address (and the counter database when HITS_URL and HITS_TOKEN are
    # given) as secrets of the new version, from standard input and kept out of every log. When the new version does not answer, the one before goes
    # live again.
    need CF_TOKEN CF_ACCOUNT URL READ_TOKEN
    node "$HERE/test.mjs"
    if [ -z "${HITS_URL:-}" ] || [ -z "${HITS_TOKEN:-}" ]; then
      echo "no HITS_URL and HITS_TOKEN: the Worker is deployed without the counter database and counts no hit" >&2
    fi
    secrets="$(TURSO_READ_URL="$URL" TURSO_READ_TOKEN="$READ_TOKEN" TURSO_HITS_URL="${HITS_URL:-}" TURSO_HITS_TOKEN="${HITS_TOKEN:-}" HIT_MARK_KEY="${HIT_MARK_KEY:-}" \
      node "$HERE/worker/secrets.mjs")"
    code=0
    before="$(cloudflare live "$WORKER")" || code=$?
    # 3: there is no such Worker yet, so this is its first deploy
    [ "$code" = 0 ] || [ "$code" = 3 ] || { echo "commands.sh deploy: the id of the live version cannot be read, so there would be no way back: nothing was deployed" >&2; exit 1; }
    failed=""
    printf '%s' "$secrets" | cloudflare deploy "$HERE/worker" --message "commands.sh deploy" --secrets || failed="the deploy ended with an error"
    [ -n "$failed" ] || good_answer https://cache.azlin.io/v2/status.json || failed="https://cache.azlin.io/v2/status.json gives no good answer after ten tries"
    if [ -n "$failed" ]; then
      echo "commands.sh deploy: $failed" >&2
      if [ -n "$before" ] && [ "$(cloudflare live "$WORKER" || true)" != "$before" ]; then cloudflare go-to "$WORKER" "$before" --message "commands.sh deploy: the new version failed"; fi
      echo "live now: $(cloudflare live "$WORKER" || echo unknown) (before: ${before:-none})" >&2
      exit 1
    fi
    echo "live: $(cloudflare live "$WORKER") (before: ${before:-none})"
    ;;
  key)
    # the key this machine signs entries with, and its public half as a file for the pool list
    need POOL_DIR
    mkdir -p "$POOL_DIR"
    "$AZCI" cache pool-key --create
    "$AZCI" cache pool-key --public > "$POOL_DIR/key-$(hostname -s).hex"
    ;;
  pool-list)
    # the unsigned text; the release key signs the bytes of the file; then the pair is checked and stored.
    # Step 1 (here): make the text. Step 2 (the release key): sign it. Step 3 (here, run again with SIGNED=1): check and store.
    need POOL_DIR
    mkdir -p "$POOL_DIR"
    if [ "${SIGNED:-}" != 1 ]; then
      need SERIAL
      # each key file is called after the host of its key. QUORUM=1: one signer is enough, for a list whose keys are all the owner's
      set --
      for key in "$POOL_DIR"/key-*.hex; do host="${key##*/key-}"; set -- "$@" --host "${host%.hex}" "$key"; done
      "$AZCI" cache pool-list text --serial "$SERIAL" ${QUORUM:+--quorum "$QUORUM"} "$@" > "$POOL_DIR/pool-list"
      echo "now the release key signs $POOL_DIR/pool-list (the signature goes to $POOL_DIR/pool-list.sig); run this step again with SIGNED=1"
    else
      need URL TOKEN
      "$AZCI" cache pool-list verify "$POOL_DIR/pool-list" "$POOL_DIR/pool-list.sig"
      remote set-pool-list "$POOL_DIR/pool-list" ${QUORUM:+--quorum "$QUORUM"} "$@"
    fi
    ;;
  fill)
    # the first fill: build each project twice with the cache on and AZCI_CACHE_VERIFY=1, so every entry was compiled again at least
    # once and was equal (the store sends only such entries). Run it in each project folder, with cargo and the cache of this machine.
    echo "in each project:"
    echo "  export RUSTC_WRAPPER=\"\$($AZCI cache env | sed -n 's/^export RUSTC_WRAPPER=//p')\" AZCI_CACHE_VERIFY=1"
    echo "  cargo build --locked && cargo clean && cargo build --locked"
    ;;
  dry)
    # what `store` would send and why the rest stays; a --dry lists the plan
    need URL TOKEN
    remote store --dry $(lock_flags | tr '\n' ' ') "$@"
    ;;
  store)
    # the only step that sends entries
    need URL TOKEN
    remote store $(lock_flags | tr '\n' ' ') "$@"
    ;;
  evict)
    # takes the entries of least value out when the database is over 90 percent of its capacity; `evict --dry` lists them first.
    # With HITS_URL and HITS_TOKEN the hits of the last 90 days count (both tokens go in on standard input, the cache token first).
    need URL TOKEN
    if [ -n "${HITS_URL:-}" ] && [ -n "${HITS_TOKEN:-}" ]; then
      printf '%s\n%s\n' "$TOKEN" "$HITS_TOKEN" | "$AZCI" cache evict --url "$URL" --token - --hits-url "$HITS_URL" --hits-token - "$@"
    else
      echo "no HITS_URL and HITS_TOKEN: the entries are ranked by the saved time and the lock files alone" >&2
      remote evict "$@"
    fi
    ;;
  remove-entries)
    # takes entries out of the cache database, always with --dry first:
    #   commands.sh remove-entries --signer KEYID --day YYYY-MM-DD --dry     (or --keys-file FILE instead of --signer and --day)
    # then the same line with --dry taken out. The files that only these entries name go with them; the size of the database is recorded.
    need URL TOKEN
    remote remove-entries "$@"
    ;;
  check)
    curl -fsS -m 60 https://cache.azlin.io/v2/status.json
    echo
    "$AZCI" cache stats
    ;;
  *)
    echo "unknown step $step" >&2
    exit 2
    ;;
esac
