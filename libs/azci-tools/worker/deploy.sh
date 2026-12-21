#!/usr/bin/env bash
# Safe local deploy for the azci-tools Cloudflare Worker (no GitHub Actions required).
#
# Uses the exact wrangler version pinned in .github/workflows/tools-worker.yml, refuses to
# deploy empty install-scripts.json (which would break ci.azlin.io/install.sh and
# proxy.azlin.io/install.sh), refuses a public key that is not the release key or that did not sign
# the live manifests, runs worker tests against the real store before deploying,
# stops at a dry run of wrangler that drops a binding (e.g. [[ratelimits]]) before anything is live,
# and smoke-checks GET + HEAD on all three domains afterward. A check that fails after the deploy rolls it back.
#
# Required env vars:
#   CLOUDFLARE_API_TOKEN   (or CF_API_TOKEN_FILE pointing at a token file)
#   CLOUDFLARE_ACCOUNT_ID  (or CF_ACCOUNT_ID_FILE pointing at an account-id file)
#   INSTALL_PUBLIC_KEY     (or INSTALL_PUBLIC_KEY_FILE; 5,248 hex digits — the release public key)
#   TOOL_STORE_URL         (or TOOL_STORE_URL_FILE; read-only or store URL for pre-deploy test.mjs)
#   TOOL_STORE_TOKEN       (or TOOL_STORE_TOKEN_FILE; read-only token for pre-deploy test.mjs)
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

REPO_ROOT="$(cd ../../.. && pwd)"
WORKFLOW="$REPO_ROOT/.github/workflows/tools-worker.yml"

read_opt() {
  local val="${1:-}" file="${2:-}"
  if [ -n "$val" ]; then
    printf '%s' "$val"
  elif [ -n "$file" ]; then
    tr -d '[:space:]' < "$file"
  fi
}

CLOUDFLARE_API_TOKEN="$(read_opt "${CLOUDFLARE_API_TOKEN:-}" "${CF_API_TOKEN_FILE:-}")"
CLOUDFLARE_ACCOUNT_ID="$(read_opt "${CLOUDFLARE_ACCOUNT_ID:-}" "${CF_ACCOUNT_ID_FILE:-}")"
INSTALL_PUBLIC_KEY="$(read_opt "${INSTALL_PUBLIC_KEY:-}" "${INSTALL_PUBLIC_KEY_FILE:-}")"
TOOL_STORE_URL="$(read_opt "${TOOL_STORE_URL:-}" "${TOOL_STORE_URL_FILE:-}")"
TOOL_STORE_TOKEN="$(read_opt "${TOOL_STORE_TOKEN:-}" "${TOOL_STORE_TOKEN_FILE:-}")"

[ -n "$CLOUDFLARE_API_TOKEN" ] || { echo "deploy.sh: set CLOUDFLARE_API_TOKEN or CF_API_TOKEN_FILE" >&2; exit 2; }
[ -n "$CLOUDFLARE_ACCOUNT_ID" ] || { echo "deploy.sh: set CLOUDFLARE_ACCOUNT_ID or CF_ACCOUNT_ID_FILE" >&2; exit 2; }
[ -n "$INSTALL_PUBLIC_KEY" ] || { echo "deploy.sh: set INSTALL_PUBLIC_KEY or INSTALL_PUBLIC_KEY_FILE (refusing to deploy empty install-scripts.json)" >&2; exit 2; }
[ -n "$TOOL_STORE_URL" ] && [ -n "$TOOL_STORE_TOKEN" ] || { echo "deploy.sh: set TOOL_STORE_URL/TOOL_STORE_TOKEN (or *_FILE) so test.mjs checks the live store before deploy" >&2; exit 2; }

WRANGLER_SPEC="$(grep -oE 'wrangler@[0-9]+\.[0-9]+\.[0-9]+' "$WORKFLOW" | head -n 1 || true)"
[ -n "$WRANGLER_SPEC" ] || { echo "deploy.sh: could not read pinned wrangler version from $WORKFLOW" >&2; exit 2; }

export CLOUDFLARE_API_TOKEN CLOUDFLARE_ACCOUNT_ID INSTALL_PUBLIC_KEY TOOL_STORE_URL TOOL_STORE_TOKEN

KEY_TMP="$(mktemp "${TMPDIR:-/tmp}/azci-install-pub.XXXXXX")"
DEPLOY_LOG="$(mktemp "${TMPDIR:-/tmp}/azci-wrangler-deploy.XXXXXX")"
SCRIPTS_BEFORE="$(mktemp "${TMPDIR:-/tmp}/azci-install-scripts.XXXXXX")"
cp install-scripts.json "$SCRIPTS_BEFORE"
# install-scripts.json is a tracked file: it goes back to what it was, however this script ends
trap 'cp "$SCRIPTS_BEFORE" install-scripts.json; rm -f "$KEY_TMP" "$DEPLOY_LOG" "$SCRIPTS_BEFORE"' EXIT

wrangler() { npx --yes "$WRANGLER_SPEC" "$@"; }

# bindings_ok LOG: wrangler read every field of wrangler.toml, and the Worker keeps its rate limiter
bindings_ok() {
  if grep -q "Unexpected fields found" "$1"; then
    echo "deploy.sh: wrangler does not know a field of wrangler.toml, so a binding would be dropped" >&2
    return 1
  fi
  if grep -q "No bindings found\." "$1" || ! grep -q "env\.LIMITER" "$1"; then
    echo "deploy.sh: the Worker would have no LIMITER binding, and every request would fail" >&2
    return 1
  fi
}

roll_back() {
  echo "deploy.sh: $1. Rolling back to the version before." >&2
  if wrangler rollback --yes --message "deploy.sh: $1" --config wrangler.toml; then
    echo "deploy.sh: rolled back" >&2
  else
    echo "deploy.sh: THE ROLLBACK FAILED, the new version is still live. Run: npx $WRANGLER_SPEC rollback --config wrangler.toml" >&2
  fi
  exit 1
}

INSTALL_KEY_FILE="$KEY_TMP" bash prepare-install.sh
if [ "$(tr -d '[:space:]' < install-scripts.json)" = "{}" ]; then
  echo "deploy.sh: install-scripts.json is still empty after prepare-install.sh" >&2
  exit 2
fi

echo "==> Checking that this is the release key, and that it signed the live manifests"
python3 ../release_check.py --key "$KEY_TMP" live

echo "==> Running pre-deploy tests"
node check-test.mjs
INSTALL_KEY_FILE="$KEY_TMP" node edge-test.mjs
INSTALL_KEY_FILE="$KEY_TMP" node test.mjs

echo "==> Dry run with $WRANGLER_SPEC"
wrangler deploy --dry-run --config wrangler.toml 2>&1 | tee "$DEPLOY_LOG"
bindings_ok "$DEPLOY_LOG" || { echo "deploy.sh: nothing was deployed" >&2; exit 1; }

echo "==> Deploying with $WRANGLER_SPEC"
wrangler deploy --config wrangler.toml 2>&1 | tee "$DEPLOY_LOG"
bindings_ok "$DEPLOY_LOG" || roll_back "the live Worker lacks a binding"

echo "==> Smoke-checking live endpoints (waiting for edge propagation)"
fail=0
for check in \
  "HEAD https://tools.azlin.io/v1/index.json" \
  "HEAD https://tools.azlin.io/v1/tools-list" \
  "HEAD https://tools.azlin.io/v1/tools-list.sig" \
  "GET https://tools.azlin.io/v1/index.json" \
  "GET https://tools.azlin.io/v1/tools-list" \
  "GET https://ci.azlin.io/install.sh" \
  "GET https://proxy.azlin.io/install.sh"; do
  method="${check%% *}"
  url="${check#* }"
  code="000"
  for _attempt in 1 2 3 4 5 6; do
    if [ "$method" = "HEAD" ]; then
      code="$(curl -sS -o /dev/null -w '%{http_code}' -I "$url" || true)"
    else
      code="$(curl -sS -o /dev/null -w '%{http_code}' "$url" || true)"
    fi
    [ "$code" = "200" ] && break
    sleep 3
  done
  echo "  $method $url -> $code"
  [ "$code" = "200" ] || fail=1
done
install_head="$(curl -sS -o /dev/null -w '%{http_code}' -I https://tools.azlin.io/install.sh || true)"
echo "  HEAD https://tools.azlin.io/install.sh -> $install_head (expected 405)"
[ "$install_head" = "405" ] || fail=1
[ "$fail" -eq 0 ] || roll_back "the live smoke check failed"
echo "==> Worker deploy OK ($WRANGLER_SPEC)"
