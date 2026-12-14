#!/usr/bin/env bash
# notify_setup.sh: sets up the "Get notified" form of azul.rs and deploys the Worker behind it.
#
# Run it once on your machine, after you have logged in to both services:
#
#   turso auth login
#   wrangler login
#   scripts/notify_setup.sh
#
# It creates the Turso database azul-notify, creates the table, creates a token that may only read
# and add rows of that table, deploys the Worker of doc/workers/notify, stores the database address
# and the token as secrets of the Worker, and tests the whole path with one signup that it deletes.
# At the end it writes the address of the Worker into doc/notify.toml. Commit that file.
#
# Running it again deploys the current Worker and keeps the database, the table and the token.
#
#   --dry-run              print the commands, run nothing that changes anything
#   --rotate-token         create a new token and store it, even when one is stored
#   --full-access-token    use a token without table limits, if the limited token is refused
#   --url <https://...>    the address of the Worker when it is not a workers.dev address
#   -h, --help             this text
#
# Settings by environment: NOTIFY_DB (default azul-notify) and NOTIFY_ALLOWED_ORIGINS (default
# https://azul.rs, a comma separated list of the origins that may call the Worker).
#
# No secret is written to a file, an argument list or the output. The token travels from the
# Turso command to the Wrangler command through a variable and a pipe.

set -euo pipefail
umask 077

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)"
WORKER_DIR="$ROOT/doc/workers/notify"
SITE_MAP="$ROOT/doc/site_map.toml"
NOTIFY_TOML="$ROOT/doc/notify.toml"

DB_NAME="${NOTIFY_DB:-azul-notify}"
ORIGINS="${NOTIFY_ALLOWED_ORIGINS:-https://azul.rs}"
WRANGLER_MIN="4.36.0"
WRANGLER_PIN="4.168.0"
CHECK_EMAIL="setup-check@example.invalid"

dry=0
rotate=0
full_access=0
worker_url=""

usage() { sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; }
step() { printf '\n== %s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) dry=1 ;;
    --rotate-token) rotate=1 ;;
    --full-access-token) full_access=1 ;;
    --url) shift; worker_url="${1:-}"; [ -n "$worker_url" ] || die "--url needs an address" ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
  shift
done

# run <command...>: prints the command, and runs it unless this is a dry run.
run() {
  printf '  + %s\n' "$*"
  if [ "$dry" -eq 0 ]; then "$@"; fi
}

# ---- the tools ---------------------------------------------------------------------------------

need() { command -v "$1" >/dev/null 2>&1 || die "$1 is not installed. $2"; }

version_at_least() {
  python3 -c 'import sys
have = tuple(int(p) for p in sys.argv[1].split("."))
want = tuple(int(p) for p in sys.argv[2].split("."))
sys.exit(0 if have >= want else 1)' "$1" "$2"
}

need python3 "It reads doc/site_map.toml."
need curl "It tests the Worker."
if [ "$dry" -eq 0 ]; then need turso "Install it with: brew install tursodatabase/tap/turso"; fi

# The ratelimits binding of wrangler.toml needs Wrangler 4.36 or newer. An older Wrangler is replaced by a pinned one, fetched by npx.
WR=(wrangler)
installed=""
if command -v wrangler >/dev/null 2>&1; then
  installed="$(wrangler --version 2>/dev/null | grep -Eo '[0-9]+\.[0-9]+\.[0-9]+' | head -1 || true)"
fi
if [ -z "$installed" ] || ! version_at_least "$installed" "$WRANGLER_MIN"; then
  need npx "Install Node.js, or update Wrangler to $WRANGLER_MIN or newer."
  WR=(npx --yes "wrangler@$WRANGLER_PIN")
  step "Wrangler ${installed:-missing} is older than $WRANGLER_MIN: using wrangler@$WRANGLER_PIN through npx"
fi

# ---- the logins --------------------------------------------------------------------------------

if [ "$dry" -eq 0 ]; then
  step "Checking the logins"
  if turso auth whoami 2>&1 | grep -qi 'not logged in'; then die "not logged in to Turso. Run: turso auth login"; fi
  "${WR[@]}" whoami >/dev/null 2>&1 || die "not logged in to Cloudflare. Run: wrangler login"
fi

# ---- the products ------------------------------------------------------------------------------

step "Reading the products of doc/site_map.toml"
# The reads below use plain regular expressions, so that any Python 3 will do (tomllib needs 3.11).
PRODUCTS="$(python3 - "$SITE_MAP" <<'PY'
import re, sys
with open(sys.argv[1], encoding="utf-8") as f:
    text = f.read()
# the id is the first key under each [[product]] header
print(",".join(re.findall(r'(?m)^\[\[product\]\][ \t]*\n(?:[ \t]*(?:#[^\n]*)?\n)*id[ \t]*=[ \t]*"([^"]+)"', text)))
PY
)"
printf '%s' "$PRODUCTS" | grep -Eq '^[a-z0-9-]+(,[a-z0-9-]+)*$' || die "the product list is empty or has odd names: $PRODUCTS"
echo "  products: $PRODUCTS (and blog)"

WORKER_NAME="$(python3 - "$WORKER_DIR/wrangler.toml" <<'PY'
import re, sys
with open(sys.argv[1], encoding="utf-8") as f:
    match = re.search(r'(?m)^name[ \t]*=[ \t]*"([^"]+)"', f.read())
print(match.group(1) if match else "")
PY
)"
[ -n "$WORKER_NAME" ] || die "doc/workers/notify/wrangler.toml has no name"
FIRST_ORIGIN="${ORIGINS%%,*}"

# ---- the database ------------------------------------------------------------------------------

step "Database $DB_NAME"
if [ "$dry" -eq 1 ] || ! turso db show "$DB_NAME" >/dev/null 2>&1; then
  run turso db create "$DB_NAME"
else
  echo "  exists"
fi
for migration in "$WORKER_DIR"/migrations/*.sql; do
  echo "  + turso db shell $DB_NAME < ${migration#"$ROOT"/}"
  if [ "$dry" -eq 0 ]; then turso db shell "$DB_NAME" < "$migration"; fi
done
if [ "$dry" -eq 1 ]; then
  DB_URL="libsql://$DB_NAME-example.turso.io"
else
  DB_URL="$(turso db show --url "$DB_NAME")"
fi
printf '%s' "$DB_URL" | grep -Eq '^(libsql|https)://[A-Za-z0-9.-]+$' || die "the database address looks wrong"

# ---- the Worker --------------------------------------------------------------------------------

step "Worker $WORKER_NAME"
# Wrangler's own state folder (ignored by git) holds the record of the deploy. It is emptied, never removed.
mkdir -p "$WORKER_DIR/.wrangler"
deploy_log="$WORKER_DIR/.wrangler/deploy-output.ndjson"
: > "$deploy_log"
echo "  + (cd doc/workers/notify && ${WR[*]} deploy --var PRODUCTS:$PRODUCTS --var ALLOWED_ORIGINS:$ORIGINS)"
if [ "$dry" -eq 0 ]; then
  # Wrangler keeps the terminal for its questions (the first deploy of an account asks for a workers.dev name).
  # It writes what it deployed to the file named by WRANGLER_OUTPUT_FILE_PATH.
  (cd "$WORKER_DIR" && WRANGLER_OUTPUT_FILE_PATH="$deploy_log" "${WR[@]}" deploy --var "PRODUCTS:$PRODUCTS" --var "ALLOWED_ORIGINS:$ORIGINS")
fi
if [ -z "$worker_url" ]; then
  if [ "$dry" -eq 1 ]; then
    worker_url="https://$WORKER_NAME.example.workers.dev"
  else
    worker_url="$(grep -Eo 'https://[A-Za-z0-9.-]+\.workers\.dev' "$deploy_log" | tail -1 || true)"
  fi
fi
[ -n "$worker_url" ] || die "the deploy wrote no workers.dev address. It may have worked. Run again with --url <address>"
printf '%s' "$worker_url" | grep -Eq '^https://[A-Za-z0-9.-]+$' || die "the Worker address is not an https origin: $worker_url"

step "Secrets of the Worker"
have_token=0
if [ "$dry" -eq 0 ]; then
  names="$(cd "$WORKER_DIR" && "${WR[@]}" secret list --name "$WORKER_NAME" --format json 2>/dev/null || true)"
  if printf '%s' "$names" | grep -q '"TURSO_AUTH_TOKEN"'; then have_token=1; fi
fi
echo "  + printf <database address> | ${WR[*]} secret put TURSO_URL --name $WORKER_NAME"
if [ "$dry" -eq 0 ]; then
  printf '%s' "$DB_URL" | (cd "$WORKER_DIR" && "${WR[@]}" secret put TURSO_URL --name "$WORKER_NAME")
fi
if [ "$have_token" -eq 1 ] && [ "$rotate" -eq 0 ]; then
  echo "  TURSO_AUTH_TOKEN is set: kept (use --rotate-token to replace it)"
else
  if [ "$full_access" -eq 1 ]; then
    token_args=()
  else
    token_args=(-p "subscribers:data_read,data_add")
  fi
  echo "  + turso db tokens create $DB_NAME ${token_args[*]:-} | ${WR[*]} secret put TURSO_AUTH_TOKEN --name $WORKER_NAME   (the token is not shown)"
  if [ "$dry" -eq 0 ]; then
    token="$(turso db tokens create "$DB_NAME" ${token_args[@]+"${token_args[@]}"})"
    [ -n "$token" ] || die "Turso returned no token"
    printf '%s' "$token" | (cd "$WORKER_DIR" && "${WR[@]}" secret put TURSO_AUTH_TOKEN --name "$WORKER_NAME")
    unset token
  fi
fi

# ---- the test ----------------------------------------------------------------------------------

step "Testing the Worker at $worker_url"
echo "  + OPTIONS $worker_url/subscribe with Origin $FIRST_ORIGIN"
echo "  + POST a signup for $CHECK_EMAIL, look for the row, delete it"
if [ "$dry" -eq 0 ]; then
  code=""
  # A new workers.dev address needs a moment before it answers.
  for _ in $(seq 1 20); do
    code="$(curl -sS -o /dev/null -w '%{http_code}' -X OPTIONS -H "Origin: $FIRST_ORIGIN" \
      -H 'Access-Control-Request-Method: POST' "$worker_url/subscribe" 2>/dev/null || true)"
    [ "$code" = "204" ] && break
    sleep 3
  done
  [ "$code" = "204" ] || die "the preflight answered '$code', expected 204"
  body='{"email":"'"$CHECK_EMAIL"'","product":"blog","consent":"setup","fill_ms":5000}'
  code="$(curl -sS -o /dev/null -w '%{http_code}' -X POST -H "Origin: $FIRST_ORIGIN" \
    -H 'Content-Type: application/json' --data "$body" "$worker_url/subscribe")"
  [ "$code" = "200" ] || die "the test signup answered $code, expected 200. Try again with --full-access-token if the log of the Worker says the database refused the statement"
  rows="$(turso db shell "$DB_NAME" "SELECT count(*) FROM subscribers WHERE email = '$CHECK_EMAIL'" | grep -Eo '[0-9]+' | tail -1)"
  [ "$rows" = "1" ] || die "the test signup is not in the database ($rows rows)"
  turso db shell "$DB_NAME" "DELETE FROM subscribers WHERE email = '$CHECK_EMAIL'" >/dev/null
  echo "  the Worker stored the test signup and the row is deleted"
fi

# ---- the site ----------------------------------------------------------------------------------

step "Writing the address of the Worker into doc/notify.toml"
echo "  worker_url = \"$worker_url\""
if [ "$dry" -eq 0 ]; then
  python3 - "$NOTIFY_TOML" "$worker_url" <<'PY'
import re, sys
path, url = sys.argv[1], sys.argv[2]
text = open(path, encoding="utf-8").read()
new, count = re.subn(r'(?m)^worker_url\s*=\s*".*"\s*$', f'worker_url = "{url}"', text)
if count != 1:
    sys.exit(f"{path} has no single worker_url line")
open(path, "w", encoding="utf-8").write(new)
PY
fi

cat <<EOF

Done. Commit doc/notify.toml, then build the site.
Only the origins in ALLOWED_ORIGINS may call the Worker: $ORIGINS
EOF
