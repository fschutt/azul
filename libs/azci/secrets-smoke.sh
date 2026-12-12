#!/usr/bin/env bash
# Secrets through the real program, with each store: two local ones, a libsql server (the
# fake one) and a real Vault.
#   bash libs/azci/secrets-smoke.sh <AzCI built with --features test-hooks>
# For CI runners, Linux and macOS. The keyring is a file (AZ_KEYRING=file) and HOME is a
# folder under target/, so neither the system keyring nor ~/.azlin is touched.
set -euo pipefail
real="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
repo="$PWD"
base="$PWD/target/azci-secrets-$$"
mkdir -p "$base/user" "$base/checkout" "$base/out" "$base/servers"
# AzCI with a time limit: a dialog that nobody answers fails the test instead of hanging it
azci="$base/azci"
cat > "$azci" <<EOF
#!/bin/sh
exec perl -e 'alarm 300; exec @ARGV' '$real' "\$@"
EOF
chmod +x "$azci"
export HOME="$base/user" AZCI_HOME="$base/jobs" AZLIN_DATA="$base/azlin-data"
export AZ_KEYRING=file AZ_KEYRING_FILE="$base/keyring.json"
# no sheet and no password prompt: the check for the user answers "unavailable"
export AZ_BACKEND=headless
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT

source "$repo/libs/azlin-secrets/testing/servers.sh"
start_fake_libsql "$base/servers" 8795
start_vault "$base/servers" 8797

said="$base/out/said.log" # all AzCI said, but for the values it was asked to show
values="$base/out/values" # every value and token of this test, one per line
: > "$said"
: > "$values"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# AzCI, with everything it says collected
ci() {
  local status=0
  "$azci" "$@" > "$base/out/stdout" 2> "$base/out/stderr" || status=$?
  cat "$base/out/stdout"
  cat "$base/out/stderr" >&2
  cat "$base/out/stdout" "$base/out/stderr" >> "$said"
  return $status
}

# remembers a value, to search for it at the end
value() {
  echo "$1" >> "$values"
  printf %s "$1"
}

# runs a command with a pseudo terminal on its stdin and stdout
in_terminal() {
  python3 -c 'import os, pty, sys; sys.exit(os.waitstatus_to_exitcode(pty.spawn(sys.argv[1:])))' "$@"
}

# has_line <file> <text>
has() { grep -F -e "$2" "$1" > /dev/null || fail "\"$2\" is not in: $(cat "$1")"; }

# runs a job and waits; prints its number
job_of() {
  local job
  job=$(ci run "$@")
  ci wait "$job" > /dev/null || {
    ci log "$job" >&2
    return 1
  }
  echo "$job"
}

# expect <value> [run options]: a job that names TOKEN sees exactly this value, sees no
# other secret, and its log hides it
expect() {
  local wanted=$1 job other
  shift
  job=$(job_of --secret TOKEN "$@" -- \
    'export -p > env.txt; printf %s "$TOKEN" > seen.txt; echo "the token is $TOKEN"; echo "OTHER is ${OTHER-not there}"')
  ci log "$job" > "$base/out/log"
  has "$base/out/log" 'the token is ***'
  has "$base/out/log" 'OTHER is not there'
  test "$(cat "$AZCI_HOME/jobs/$job/work/seen.txt")" = "$wanted" ||
    fail "the job got $(cat "$AZCI_HOME/jobs/$job/work/seen.txt"), not $wanted"
  while read -r other; do
    if [ "$other" != "$wanted" ] && grep -F -e "$other" "$AZCI_HOME/jobs/$job/work/env.txt" > /dev/null; then
      fail "the job also sees $other"
    fi
  done < "$values"
  echo "ok: the job saw $wanted ($*)"
}

# everything a store has to do; $1 marks its values
exercise() {
  local s=$1 job rotated new

  echo "== $s: set, ls"
  printf '%s\n' "$(value "ORG-$s-5531")" | ci secret set TOKEN
  printf %s "$(value "REPO-$s-6642")" | ci secret set TOKEN --repo azul
  printf %s "$(value "ENV-$s-8812")" | ci secret set TOKEN --env prod
  printf %s "$(value "RUN-$s-4420")" | ci secret set TOKEN --runner local
  printf %s "$(value "OTHER-$s-9090")" | ci secret set OTHER
  ci secret ls > "$base/out/ls"
  cat "$base/out/ls"
  test "$(grep -c '^TOKEN ' "$base/out/ls")" = 4 || fail "ls: not 4 scopes of TOKEN"
  test "$(grep -c '^OTHER ' "$base/out/ls")" = 1 || fail "ls: OTHER"

  echo "== $s: a job gets what it names, from the narrowest scope"
  expect "RUN-$s-4420" --repo azul --env prod
  ci secret delete TOKEN --runner local --yes
  expect "ENV-$s-8812" --repo azul --env prod
  expect "REPO-$s-6642" --repo azul --env staging
  expect "ORG-$s-5531" --repo another
  expect "ORG-$s-5531"
  job=$(job_of -- 'echo "TOKEN is ${TOKEN-not there}"')
  ci log "$job" > "$base/out/log"
  has "$base/out/log" 'TOKEN is not there'

  echo "== $s: rotate"
  ci secret rotate OTHER
  job=$(job_of --secret OTHER -- 'printf %s "$OTHER" > seen.txt')
  rotated=$(cat "$AZCI_HOME/jobs/$job/work/seen.txt")
  [ "${#rotated}" = 40 ] || fail "rotate: the new value has ${#rotated} characters"
  value "$rotated" > /dev/null

  echo "== $s: get asks for you; into a pipe it refuses"
  if "$azci" secret get OTHER > "$base/out/get" 2>&1 < /dev/null; then fail "get wrote into a pipe"; fi
  if grep -F -e "$rotated" "$base/out/get" > /dev/null; then fail "get wrote the value into a pipe"; fi
  in_terminal "$azci" secret get OTHER < /dev/null | tr -d '\r' > "$base/out/get"
  grep -x -F -e "$rotated" "$base/out/get" > /dev/null || fail "get in a terminal: $(cat "$base/out/get")"

  echo "== $s: exchange"
  new=$(value "NEW-$s-1177")
  if printf %s "$new" | "$azci" secret exchange OTHER > "$base/out/get" 2>&1; then
    fail "exchange went through without asking"
  fi
  job=$(job_of --secret OTHER -- 'printf %s "$OTHER" > seen.txt')
  test "$(cat "$AZCI_HOME/jobs/$job/work/seen.txt")" = "$rotated" || fail "a refused exchange wrote"
  # DISPLAY: on Linux this goes through the window that asks, too
  DISPLAY=:99 in_terminal sh -c "printf %s '$new' | '$azci' secret exchange OTHER" < /dev/null |
    tr -d '\r' > "$base/out/get"
  grep -x -F -e "$rotated" "$base/out/get" > /dev/null || fail "exchange did not give the old value: $(cat "$base/out/get")"
  job=$(job_of --secret OTHER -- 'printf %s "$OTHER" > seen.txt')
  test "$(cat "$AZCI_HOME/jobs/$job/work/seen.txt")" = "$new" || fail "exchange did not write"

  echo "== $s: delete"
  if ci secret delete OTHER < /dev/null; then fail "deleted without a yes"; fi
  echo y | in_terminal "$azci" secret delete OTHER
  if ci run --secret OTHER -- true; then fail "a deleted secret was found"; fi
  ci secret delete TOKEN --env prod --yes
  ci secret delete TOKEN --repo azul --yes
  ci secret delete TOKEN --yes
  if ci secret delete TOKEN --yes; then fail "deleted what is not there"; fi
  ci secret ls > "$base/out/ls"
  has "$base/out/ls" 'no secrets here'
}

cd "$base/checkout"
git init -q .
echo hello > input.txt
git add input.txt
"$azci" setup

echo "=== the local store, before any store is set"
ci secret ls 2> "$base/out/err"
has "$base/out/err" 'store local'
has "$base/out/err" 'no store set'
exercise local

echo "=== a local store of its own: set --store azlin <keyring id> <file>"
ci secret set --store azlin test.second-key "$base/second.sqlite.db" --name second > "$base/out/set"
has "$base/out/set" 'second is the active store; read and write'
exercise second

echo "=== libsql: set --store, the token from stdin"
value rw-token > /dev/null
printf 'rw-token\n' | ci secret set --store libsql http://127.0.0.1:8795 - --name cloud > "$base/out/set"
has "$base/out/set" 'cloud is the active store; read and write'
exercise cloud

echo "=== vault"
value root-token > /dev/null
ci secret set --store vault http://127.0.0.1:8797 root-token > "$base/out/set"
has "$base/out/set" 'vault is the active store; read and write'
exercise vault

echo "=== a Turso account token is refused"
account=$(value eyJhbGciOiJSUzI1NiJ9.eyJvcmdfaWQiOjE3fQ.c2ln)
if ci secret set --store libsql http://127.0.0.1:8795 "$account" --name account 2> "$base/out/err"; then
  fail "an account token was taken"
fi
has "$base/out/err" 'turso db tokens create'
ci secret store > "$base/out/stores"
if grep -e ' account ' "$base/out/stores"; then fail "the refused store was saved"; fi

echo "=== a read-only token"
ci secret store use cloud
printf %s "$(value SHARED-cloud-1234)" | ci secret set TOKEN
value ro-token > /dev/null
ci secret set --store libsql http://127.0.0.1:8795 ro-token --name readonly > "$base/out/set"
has "$base/out/set" 'readonly is the active store; its token may only read'
if printf x | ci secret set TOKEN 2> "$base/out/err"; then fail "wrote with a read-only token"; fi
has "$base/out/err" 'may only read'
expect SHARED-cloud-1234

echo "=== --store attaches a store to one run; the active one stays"
ci secret store use local
printf %s "$(value LOCAL-only-7777)" | ci secret set TOKEN
expect LOCAL-only-7777
expect SHARED-cloud-1234 --store cloud
ci secret store > "$base/out/stores"
cat "$base/out/stores"
grep -e '^\* local ' "$base/out/stores" > /dev/null || fail "the active store changed"

echo "=== a store that fails is an error, never the local one instead"
start_fake_libsql "$base/servers" 8796
dies=$!
ci secret set --store libsql http://127.0.0.1:8796 rw-token --name dies
kill "$dies"
wait "$dies" 2> /dev/null || true
before=$(ls "$AZCI_HOME/jobs" | wc -l)
if ci run --secret TOKEN -- true 2> "$base/out/err"; then fail "a job ran although its store is gone"; fi
has "$base/out/err" 'does not answer'
test "$(ls "$AZCI_HOME/jobs" | wc -l)" = "$before" || fail "a job was started"
if printf x | ci secret set TOKEN; then fail "set went somewhere else"; fi

echo "=== deleting stores"
if ci secret store delete dies; then fail "deleted the active store"; fi
ci secret store use local
if ci secret store delete local; then fail "deleted the built-in store"; fi
ci secret store use vault
printf %s "$(value KEPT-vault-2468)" | ci secret set KEPT
ci secret store use local
grep -F 'token:vault@' "$AZ_KEYRING_FILE" > /dev/null || fail "the vault token is not in the keyring"
ci secret store delete vault > "$base/out/set"
has "$base/out/set" 'still there'
if grep -F 'token:vault@' "$AZ_KEYRING_FILE" > /dev/null; then fail "the token stayed in the keyring"; fi
ci secret set --store vault http://127.0.0.1:8797 root-token > /dev/null
ci secret ls > "$base/out/ls"
has "$base/out/ls" 'KEPT'
ci secret store use local

echo "=== split passes the secrets to every step"
# a step's command is kept and shown, so it must not spell out the value
printf 'test "${TOKEN#LOCAL-only-}" != "$TOKEN"\ntest -n "$TOKEN"\n' > steps.txt
ci split steps.txt --secret TOKEN

echo "=== no value on a command line"
printf %s "$(value ARGV-check-3141)" | ci secret set ARG
job=$(ci run --secret ARG -- 'printf %s "$ARG" > seen.txt; sleep 60')
for _ in $(seq 90); do
  test -s "$AZCI_HOME/jobs/$job/work/seen.txt" && break
  sleep 1
done
test -s "$AZCI_HOME/jobs/$job/work/seen.txt" || fail "the job did not start"
ps -Ao pid,args > "$base/out/ps"
grep -e '__supervise' "$base/out/ps" > /dev/null || fail "no running job to look at"
if grep -F -e ARGV-check-3141 "$base/out/ps"; then fail "a value is on a command line"; fi
ci cancel "$job"

echo "=== to AzPasswordManager"
if printf 'correct horse battery' | "$azci" secret to-password-manager > "$base/out/get" 2>&1; then
  fail "exported without asking"
fi
in_terminal sh -c "printf %s 'correct horse battery' | '$azci' secret to-password-manager" < /dev/null |
  tr -d '\r' | tee "$base/out/get"
vault=$(ls "$AZLIN_DATA"/keys/vaults/*.azvault)
echo "the vault: $vault"

echo "=== no value and no token in what AzCI said, in its files or in the databases"
leaks=0
while read -r secret; do
  if grep -r -a -l -F -e "$secret" \
    "$said" "$HOME/.azlin" "$base/second.sqlite.db" "$vault" \
    "$base/servers/fake-8795.db" "$base/servers/fake-8795.requests" \
    "$AZCI_HOME"/jobs/*/log "$AZCI_HOME"/jobs/*/spec "$AZCI_HOME"/jobs/*/state; then
    echo "found: $secret"
    leaks=1
  fi
done < "$values"
test $leaks = 0 || fail "a value or a token is in plain text"
echo "searched for $(wc -l < "$values") values and tokens"
echo "SECRETS OK"
