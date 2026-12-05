#!/usr/bin/env bash
# notify_setup_test.sh: runs scripts/notify_setup.sh against stand-ins for turso, wrangler and curl.
# It checks the order of the steps, that the token reaches only the secret and never an argument or
# the output, that a second run keeps the token, and that a missing login stops the script.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
SRC="$(cd "$HERE/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

FAKE_TOKEN="tok_VALUE_0123456789_abcdef"
failures=0
check() { # check <description> <command...>
  local what="$1"; shift
  if "$@"; then echo "ok   $what"; else echo "FAIL $what"; failures=$((failures + 1)); fi
}

# a copy of the files the script reads and writes
mkdir -p "$WORK/root/scripts" "$WORK/root/doc/workers/notify" "$WORK/bin" "$WORK/state"
cp "$SRC/scripts/notify_setup.sh" "$WORK/root/scripts/"
cp "$SRC/doc/site_map.toml" "$SRC/doc/notify.toml" "$WORK/root/doc/"
cp -R "$SRC/doc/workers/notify/wrangler.toml" "$SRC/doc/workers/notify/migrations" "$WORK/root/doc/workers/notify/"

cat > "$WORK/bin/turso" <<'STUB'
#!/usr/bin/env bash
echo "turso $*" >> "$STATE/calls.log"
case "$1 $2" in
  "auth whoami") [ -f "$STATE/no-turso-login" ] && echo "You are not logged in, please login with turso auth login" || echo "You are logged in as test" ;;
  "db show") if [ "$3" = "--url" ]; then echo "libsql://azul-notify-test.turso.io"; elif [ -f "$STATE/db" ]; then :; else exit 1; fi ;;
  "db create") touch "$STATE/db" ;;
  "db shell") if [ -n "${4:-}" ]; then
      case "$4" in SELECT*) printf 'COUNT(*)\n1\n' ;; esac
    else cat > /dev/null; fi ;;
  "db tokens") echo "$FAKE_TOKEN" ;;
esac
STUB
cat > "$WORK/bin/wrangler" <<'STUB'
#!/usr/bin/env bash
echo "wrangler $*" >> "$STATE/calls.log"
case "$1" in
  --version) echo " wrangler 4.50.0" ;;
  whoami) [ -f "$STATE/no-cf-login" ] && exit 1 || echo "logged in" ;;
  deploy) echo "Deployed azul-notify triggers"
    if [ -n "${WRANGLER_OUTPUT_FILE_PATH:-}" ]; then
      echo '{"type":"deploy","version":1,"worker_name":"azul-notify","targets":["https://azul-notify.test.workers.dev"]}' > "$WRANGLER_OUTPUT_FILE_PATH"
    fi ;;
  secret) case "$2" in
      list) if [ -f "$STATE/token-set" ]; then echo '[{"name":"TURSO_AUTH_TOKEN","type":"secret_text"}]'; else echo '[]'; fi ;;
      put) printf '%s=%s\n' "$3" "$(cat)" >> "$STATE/secrets.log"; if [ "$3" = "TURSO_AUTH_TOKEN" ]; then touch "$STATE/token-set"; fi ;;
    esac ;;
esac
STUB
cat > "$WORK/bin/curl" <<'STUB'
#!/usr/bin/env bash
echo "curl $*" >> "$STATE/calls.log"
case " $* " in *" OPTIONS "*) printf 204 ;; *) printf 200 ;; esac
STUB
chmod +x "$WORK/bin/"*

export STATE="$WORK/state" FAKE_TOKEN
run_setup() { PATH="$WORK/bin:$PATH" "$WORK/root/scripts/notify_setup.sh" "$@" > "$WORK/out.log" 2>&1; }

# 1. the first run
check "the first run succeeds" run_setup
check "the address of the Worker lands in notify.toml" grep -q '^worker_url = "https://azul-notify.test.workers.dev"$' "$WORK/root/doc/notify.toml"
check "the token reaches the secret through stdin" grep -q "^TURSO_AUTH_TOKEN=$FAKE_TOKEN$" "$WORK/state/secrets.log"
check "the database address reaches the secret" grep -q '^TURSO_URL=libsql://azul-notify-test.turso.io$' "$WORK/state/secrets.log"
check "the token is not in an argument" bash -c "! grep -q '$FAKE_TOKEN' '$WORK/state/calls.log'"
check "the token is not in the output" bash -c "! grep -q '$FAKE_TOKEN' '$WORK/out.log'"
check "the token is limited to the table" grep -q 'tokens create azul-notify -p subscribers:data_read,data_add' "$WORK/state/calls.log"
check "the products come from the site map" grep -q -- '--var PRODUCTS:workspace,ui,storage-server,storage-sdk,wasm-ci' "$WORK/state/calls.log"
check "the test signup is deleted" grep -q "DELETE FROM subscribers WHERE email = 'setup-check@example.invalid'" "$WORK/state/calls.log"
check "the database is created before the table" bash -c "awk '/db create/{c=NR} /db shell azul-notify\$/{s=NR} END{exit !(c && s && c < s)}' '$WORK/state/calls.log'"

# 2. the second run keeps the token
: > "$WORK/state/calls.log"
check "the second run succeeds" run_setup
check "the second run creates no database" bash -c "! grep -q 'db create' '$WORK/state/calls.log'"
check "the second run creates no token" bash -c "! grep -q 'tokens create' '$WORK/state/calls.log'"
: > "$WORK/state/calls.log"
check "--rotate-token creates a token" bash -c "PATH='$WORK/bin:$PATH' '$WORK/root/scripts/notify_setup.sh' --rotate-token > '$WORK/out.log' 2>&1 && grep -q 'tokens create' '$WORK/state/calls.log'"

# 3. a missing login stops the script before anything is created
rm -f "$WORK/state/db" "$WORK/state/token-set"; : > "$WORK/state/calls.log"
touch "$WORK/state/no-cf-login"
check "a missing Cloudflare login stops the script" bash -c "! PATH='$WORK/bin:$PATH' '$WORK/root/scripts/notify_setup.sh' > '$WORK/out.log' 2>&1"
check "and the message names the command" grep -q 'wrangler login' "$WORK/out.log"
check "and nothing was created" bash -c "! grep -q 'db create' '$WORK/state/calls.log'"
rm -f "$WORK/state/no-cf-login"; touch "$WORK/state/no-turso-login"
check "a missing Turso login stops the script" bash -c "! PATH='$WORK/bin:$PATH' '$WORK/root/scripts/notify_setup.sh' > '$WORK/out.log' 2>&1"
check "and the message names the command" grep -q 'turso auth login' "$WORK/out.log"
rm -f "$WORK/state/no-turso-login"

# 4. the dry run changes nothing
cp "$SRC/doc/notify.toml" "$WORK/root/doc/notify.toml"; : > "$WORK/state/calls.log"; rm -f "$WORK/state/secrets.log"
check "a dry run succeeds" run_setup --dry-run
check "a dry run calls nothing but the version of wrangler" bash -c "! grep -v 'wrangler --version' '$WORK/state/calls.log' | grep -q ."
check "a dry run leaves notify.toml alone" cmp -s "$SRC/doc/notify.toml" "$WORK/root/doc/notify.toml"

[ "$failures" -eq 0 ] || { echo "$failures check(s) failed"; exit 1; }
echo "all checks passed"
