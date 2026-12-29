#!/usr/bin/env bash
# Safe local deploy for the azci-tools Cloudflare Worker (no GitHub Actions required).
#
# The upload is one file of this repository, scripts/workers/cloudflare.py: Python without any package. It gets the token for Cloudflare, and nobody else
# does. The tests of the Worker run with node, and they find no token in their environment.
#
# It refuses to deploy empty install-scripts.json (which would break ci.azlin.io/install.sh and proxy.azlin.io/install.sh), refuses a public key that is
# not the release key or that did not sign the live manifests, runs worker tests against the real store before deploying, stops before the upload when a
# binding (e.g. [[ratelimits]]) would be lost, and smoke-checks GET + HEAD on all three domains afterward. The id of the live version is read before the
# deploy. When the deploy fails or an address still answers wrong after ten tries, that version goes live again, and the script ends with 1. When this
# machine reaches none of the addresses, nothing is known about the new version: it stays, and the script ends with 1 and the command that goes back.
#
#   DEPLOY_REPAIR=1   the live Worker is broken and has to be replaced: only the id of the release key is checked, not the live manifests
#
# Required variables, for this one command. Files are better than values, and an `export` in the shell is not needed:
#   CF_API_TOKEN_FILE      a file with the Cloudflare token (or CLOUDFLARE_API_TOKEN)
#   CF_ACCOUNT_ID_FILE     a file with the account id (or CLOUDFLARE_ACCOUNT_ID)
#   INSTALL_PUBLIC_KEY     (or INSTALL_PUBLIC_KEY_FILE; 5,248 hex digits — the release public key)
#   TOOL_STORE_URL         (or TOOL_STORE_URL_FILE; read-only or store URL for pre-deploy test.mjs)
#   TOOL_STORE_TOKEN       (or TOOL_STORE_TOKEN_FILE; read-only token for pre-deploy test.mjs)
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

REPO_ROOT="$(cd ../../.. && pwd)"
WORKER=azci-tools

read_opt() {
  local val="${1:-}" file="${2:-}"
  if [ -n "$val" ]; then
    printf '%s' "$val"
  elif [ -n "$file" ]; then
    tr -d '[:space:]' < "$file"
  fi
}

# The names of our own are not exported, so no program sees them. The names that the caller may have exported are taken out of the environment.
cf_token="$(read_opt "${CLOUDFLARE_API_TOKEN:-}" "${CF_API_TOKEN_FILE:-}")"
cf_account="$(read_opt "${CLOUDFLARE_ACCOUNT_ID:-}" "${CF_ACCOUNT_ID_FILE:-}")"
install_key="$(read_opt "${INSTALL_PUBLIC_KEY:-}" "${INSTALL_PUBLIC_KEY_FILE:-}")"
store_url="$(read_opt "${TOOL_STORE_URL:-}" "${TOOL_STORE_URL_FILE:-}")"
store_token="$(read_opt "${TOOL_STORE_TOKEN:-}" "${TOOL_STORE_TOKEN_FILE:-}")"
unset CLOUDFLARE_API_TOKEN CF_API_TOKEN CF_API_TOKEN_FILE CLOUDFLARE_ACCOUNT_ID CF_ACCOUNT_ID_FILE INSTALL_PUBLIC_KEY INSTALL_PUBLIC_KEY_FILE
unset TOOL_STORE_URL TOOL_STORE_URL_FILE TOOL_STORE_TOKEN TOOL_STORE_TOKEN_FILE

[ -n "$cf_token" ] || { echo "deploy.sh: set CLOUDFLARE_API_TOKEN or CF_API_TOKEN_FILE" >&2; exit 2; }
[ -n "$cf_account" ] || { echo "deploy.sh: set CLOUDFLARE_ACCOUNT_ID or CF_ACCOUNT_ID_FILE" >&2; exit 2; }
[ -n "$install_key" ] || { echo "deploy.sh: set INSTALL_PUBLIC_KEY or INSTALL_PUBLIC_KEY_FILE (refusing to deploy empty install-scripts.json)" >&2; exit 2; }
[ -n "$store_url" ] && [ -n "$store_token" ] || { echo "deploy.sh: set TOOL_STORE_URL/TOOL_STORE_TOKEN (or *_FILE) so test.mjs checks the live store before deploy" >&2; exit 2; }

KEY_TMP="$(mktemp "${TMPDIR:-/tmp}/azci-install-pub.XXXXXX")"
SCRIPTS_BEFORE="$(mktemp "${TMPDIR:-/tmp}/azci-install-scripts.XXXXXX")"
cp install-scripts.json "$SCRIPTS_BEFORE"
# install-scripts.json is a tracked file: it goes back to what it was, however this script ends
trap 'cp "$SCRIPTS_BEFORE" install-scripts.json; rm -f "$KEY_TMP" "$SCRIPTS_BEFORE"' EXIT

# cloudflare ARGUMENTS...: the only command that gets the token
cloudflare() { CLOUDFLARE_API_TOKEN="$cf_token" CLOUDFLARE_ACCOUNT_ID="$cf_account" python3 -I "$REPO_ROOT/scripts/workers/cloudflare.py" "$@"; }

# live_version: the id of the version that has all the traffic
live_version() { cloudflare live "$WORKER" 2> /dev/null; }

# roll_back REASON: the version of before the deploy is live again, or the text says that it is not. Ends with 1 in every case.
roll_back() {
  echo "deploy.sh: $1" >&2
  if [ "$(live_version || true)" = "$BEFORE" ]; then
    echo "deploy.sh: the version before ($BEFORE) is live, nothing has to go back" >&2
    exit 1
  fi
  for _try in 1 2 3; do
    echo "deploy.sh: going back to $BEFORE" >&2
    # drop: the next line asks Cloudflare which version is live, and that decides
    cloudflare go-to "$WORKER" "$BEFORE" --message "deploy.sh: ${1:0:80}" || true
    if [ "$(live_version || true)" = "$BEFORE" ]; then
      echo "deploy.sh: $BEFORE is live again" >&2
      exit 1
    fi
    sleep 5
  done
  echo "deploy.sh: THE ROLLBACK FAILED. The new version may still be live. Run: $GO_BACK" >&2
  exit 1
}

INSTALL_PUBLIC_KEY="$install_key" INSTALL_KEY_FILE="$KEY_TMP" bash prepare-install.sh
if [ "$(tr -d '[:space:]' < install-scripts.json)" = "{}" ]; then
  echo "deploy.sh: install-scripts.json is still empty after prepare-install.sh" >&2
  exit 2
fi

if [ -n "${DEPLOY_REPAIR:-}" ]; then
  echo "==> Checking that this is the release key (DEPLOY_REPAIR: the live manifests are not read)"
  python3 ../release_check.py --key "$KEY_TMP" key
else
  echo "==> Checking that this is the release key, and that it signed the live manifests"
  python3 ../release_check.py --key "$KEY_TMP" live || {
    echo "deploy.sh: nothing was deployed. When the live Worker itself is broken and has to be replaced, run this again with DEPLOY_REPAIR=1" >&2
    exit 1
  }
fi

echo "==> Running pre-deploy tests"
node check-test.mjs
INSTALL_KEY_FILE="$KEY_TMP" node edge-test.mjs
INSTALL_KEY_FILE="$KEY_TMP" TOOL_STORE_URL="$store_url" TOOL_STORE_TOKEN="$store_token" node test.mjs

echo "==> What will be uploaded"
# `show` needs no token. It stops at a field of wrangler.toml that it does not know, because a binding could be lost with it.
PLAN="$(python3 -I "$REPO_ROOT/scripts/workers/cloudflare.py" show .)" || { echo "deploy.sh: nothing was deployed" >&2; exit 1; }
python3 -I -c '
import json, sys
plan = json.loads(sys.argv[1])
for part in plan["modules"]: print("  %s, %d bytes, sha256 %s" % (part["name"], part["size"], part["sha256"]))
names = [x["name"] for x in plan["bindings"]]
print("  bindings:", ", ".join(names) or "none")
if plan["name"] != sys.argv[2] or "LIMITER" not in names: sys.exit("deploy.sh: the Worker would have no LIMITER binding or another name, and every request would fail")
' "$PLAN" "$WORKER" || { echo "deploy.sh: nothing was deployed" >&2; exit 1; }

BEFORE="$(live_version)" || { echo "deploy.sh: the id of the live version cannot be read, so there would be no way back: nothing was deployed" >&2; exit 1; }
GO_BACK="CF_API_TOKEN_FILE=... CF_ACCOUNT_ID_FILE=... python3 -I scripts/workers/cloudflare.py go-to $WORKER $BEFORE"
echo "==> Deploying (live before: $BEFORE)"
# the version goes up first and its settings after it: an error may come when the version is live
cloudflare deploy . --tag "$(git rev-parse --short=12 HEAD 2> /dev/null || echo unknown)" --message "deploy.sh" || roll_back "the deploy ended with an error"

echo "==> Smoke-checking live endpoints (waiting for edge propagation)"
fail=0
reached=0
for check in \
  "200 HEAD https://tools.azlin.io/v1/index.json" \
  "200 HEAD https://tools.azlin.io/v1/tools-list" \
  "200 HEAD https://tools.azlin.io/v1/tools-list.sig" \
  "200 GET https://tools.azlin.io/v1/index.json" \
  "200 GET https://tools.azlin.io/v1/tools-list" \
  "200 GET https://ci.azlin.io/install.sh" \
  "200 GET https://proxy.azlin.io/install.sh" \
  "405 HEAD https://tools.azlin.io/install.sh"; do
  read -r want method url <<< "$check"
  head=()
  [ "$method" = GET ] || head=(-I)
  for _attempt in 1 2 3 4 5 6 7 8 9 10; do
    code="$(curl -sS --max-time 20 -o /dev/null -w '%{http_code}' ${head[@]+"${head[@]}"} "$url" || true)"
    [ "$code" = 000 ] || reached=1
    [ "$code" != "$want" ] || break
    sleep 5
  done
  echo "  $method $url -> $code (expected $want)"
  [ "$code" = "$want" ] || fail=1
done
if [ "$fail" -ne 0 ] && [ "$reached" -eq 0 ]; then
  echo "deploy.sh: this machine reached none of the addresses, so THE NEW VERSION IS LIVE AND UNCHECKED. To go back: $GO_BACK" >&2
  exit 1
fi
[ "$fail" -eq 0 ] || roll_back "an address answers wrong after ten tries"
echo "==> Worker deploy OK (live: $(live_version || echo unknown), before: $BEFORE)"
