#!/usr/bin/env bash
# All tests of azlin-secrets, with the servers: a fake libsql, a real Vault, and (where
# there is docker) a real libsql server. For CI runners.
# bash libs/azlin-secrets/testing/test.sh
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
work="$PWD/target/azlin-secrets-servers-$$"
mkdir -p "$work"
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
source "$here/servers.sh"

start_fake_libsql "$work" 8790
start_vault "$work" 8791
echo "== all tests, with the fake libsql server and Vault"
AZLIN_SECRETS_TEST_LIBSQL="http://127.0.0.1:8790 rw-token" \
AZLIN_SECRETS_TEST_VAULT="http://127.0.0.1:8791 root-token" \
    cargo test -p azlin-secrets -- --nocapture

if command -v docker > /dev/null && docker info > /dev/null 2>&1; then
    # not 8792: Vault's dev server takes the port after its own for its cluster
    start_sqld "$work" 8794
    echo "== the real libsql server"
    AZLIN_SECRETS_TEST_LIBSQL="http://127.0.0.1:8794 $SQLD_RW" \
        cargo test -p azlin-secrets a_libsql_server -- --nocapture
    docker stop "$(cat "$work/sqld.id")" > /dev/null
else
    echo "== no docker here: the real libsql server is not tested"
fi
echo "AZLIN-SECRETS OK"
