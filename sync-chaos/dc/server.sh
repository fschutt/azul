#!/usr/bin/env bash
# server.sh: the server side of the sync harness's dc scenarios (run.sh --dc). It reuses the local
# test stack (the folder AZLIN_STACK names: up.sh, down.sh, lib.sh, drills/), the v1 store's chaos catalogue (azctl test chaos --store), its VM
# drills and the off-site stand-in (the mock host's WebDAV); the client side is the azcloud
# adapter (`azcloud sync`, the sync AzDrive ships), driven by the scenario's steps.
#
#   server.sh up [stage0|block]        the stack in process mode: stage0 = one node, 12 disks, 4+2,
#                                      the off-site copy to the WebDAV stand-in; block = three nodes (2+1)
#   server.sh down                     stop the stack
#   server.sh chaos <scenario> [--block]   one store chaos scenario against the running stack
#   server.sh azctl <args>             the stack's azctl
#   server.sh kill-node <n> | start-node <n>
#   server.sh offsite '<json>'         the WebDAV stand-in's fault (latency_ms, status, drop_puts, full_after_bytes)
#   server.sh damage '<json>'          the WebDAV stand-in's damage (a copied object lost or rotted)
#   server.sh offsite-wait-caught-up [secs]   until the copier's lag is under a minute
#   server.sh verify <state-dir> <root> <prefix>
#                                      a fresh device joins, syncs the prefix into an empty folder,
#                                      and its tree must equal <root> byte for byte
#   server.sh netem <port> <tc netem args...> | netem-clear
#                                      Linux: delay/loss/rate on the loopback traffic to one port
#   server.sh churn <state-dir> <key> <times>   put and delete one small object over and over
#   server.sh read-only <state-dir> on|off      the device's drive read-only, as an unpaid period
#                                      past its grace leaves it, or writable again (the token
#                                      server's dev hook)
#   server.sh drive-info <state-dir> <python expr on d>   the drive's info must satisfy it
#   server.sh policy-test              the token server's account-policy tests (cargo, in iso/)
#
# Needs: a built azctl (iso/target, `cargo build -p azctl -p azinit --features azctl/dev,azinit/dev`),
# sqld, the azcloud binary (AZCLOUD_BIN; azul's apps/drive-cli, `cargo build --release`).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
STACK="${AZLIN_STACK:-}"
[ -n "$STACK" ] && [ -f "$STACK/lib.sh" ] || { echo "server.sh: the dc scenarios need the local test stack, which is not in this repository: AZLIN_STACK names its folder (up.sh, down.sh, lib.sh)" >&2; exit 2; }
# shellcheck source=/dev/null
. "$STACK/lib.sh"
AZCLOUD="${AZCLOUD_BIN:-azcloud}"
DAV_ADMIN="${DAV_ADMIN:-http://127.0.0.1:8798}"

stack_env() {
  # shellcheck disable=SC1091
  [ -f "$STATE/env" ] && . "$STATE/env"
  return 0
}

cmd="${1:-}"; shift || true
case "$cmd" in
  up)
    case "${1:-stage0}" in
      stage0) "$STACK/up.sh" --processes --stage0 --native-token ;;
      block) "$STACK/up.sh" --processes --native-token ;;
      *) die "server.sh up [stage0|block]" ;;
    esac
    ;;
  down) "$STACK/down.sh" ;;
  chaos)
    name="$1"; shift
    if [ "${1:-}" = --block ]; then
      "$AZCTL" test chaos --processes --no-up --scenario "$name"
    else
      "$AZCTL" test chaos --store --processes --no-up --scenario "$name"
    fi
    ;;
  azctl) "$AZCTL" "$@" ;;
  kill-node) "$AZCTL" --env dev dev node kill "$1" ;;
  start-node) "$AZCTL" --env dev dev node start "$1" ;;
  offsite) curl -fsS -X POST "$DAV_ADMIN/_fault" -H 'content-type: application/json' -d "$1" >/dev/null ;;
  damage) curl -fsS -X POST "$DAV_ADMIN/_damage" -H 'content-type: application/json' -d "$1" ;;
  offsite-wait-caught-up)
    secs="${1:-600}"
    for _ in $(seq 1 "$secs"); do
      lag="$("$AZCTL" --env dev --json offsite status --node n1 2>/dev/null | json "d.get('lag_secs', 99999)" || echo 99999)"
      [ "${lag%.*}" -lt 60 ] 2>/dev/null && { log "off-site lag ${lag}s"; exit 0; }
      sleep 1
    done
    die "the off-site copy did not catch up within ${secs}s"
    ;;
  verify)
    state="$1" root="$2" prefix="$3"
    stack_env
    fresh="$(mktemp -d "$STATE/sync-chaos-verify.XXXXXX")"
    trap 'rm -rf "$fresh"' EXIT
    "$AZCLOUD" --state-dir "$state" invite --out "$fresh/code" >/dev/null
    "$AZCLOUD" --state-dir "$fresh/state" --device-name verifier join --code-file "$fresh/code" >/dev/null
    "$AZCLOUD" --state-dir "$fresh/state" --device-name verifier sync "$fresh/root" --prefix "$prefix" >/dev/null
    # The harness's and the engines' own bookkeeping is not part of the tree.
    diff -r -x .azsync -x .azlin "$root" "$fresh/root"
    ;;
  netem)
    port="$1"; shift
    [ "$(uname)" = Linux ] || die "netem needs Linux tc"
    sudo -n tc qdisc del dev lo root 2>/dev/null || true
    sudo -n tc qdisc add dev lo root handle 1: prio bands 4
    sudo -n tc qdisc add dev lo parent 1:4 handle 40: netem "$@"
    sudo -n tc filter add dev lo parent 1: protocol ip u32 match ip dport "$port" 0xffff flowid 1:4
    ;;
  netem-clear) sudo -n tc qdisc del dev lo root 2>/dev/null || true ;;
  churn)
    state="$1" key="$2" times="$3"
    stack_env
    tmp="$(mktemp "$STATE/sync-chaos-churn.XXXXXX")"
    trap 'rm -f "$tmp"' EXIT
    for i in $(seq 1 "$times"); do
      echo "lock $i" >"$tmp"
      "$AZCLOUD" --state-dir "$state" up "$tmp" --key "$key" >/dev/null
      "$AZCLOUD" --state-dir "$state" rm "$key" >/dev/null
    done
    ;;
  read-only)
    state="$1" on="${2:-on}"
    stack_env
    drive="$("$AZCLOUD" --state-dir "$state" --json info | json "d['id']")"
    case "$on" in
      on) body='{"on": true}' ;;
      off) body='{"on": false}' ;;
      *) die "server.sh read-only <state-dir> on|off" ;;
    esac
    curl -fsS -X POST "$TOKEN_URL/v1/drives/$drive/read_only" -H 'content-type: application/json' -d "$body" >/dev/null
    # the device's next credentials are what an unpaid (or paid) refresh hands out
    "$AZCLOUD" --state-dir "$state" --json refresh >/dev/null
    ;;
  drive-info)
    state="$1" expr="$2"
    stack_env
    info="$("$AZCLOUD" --state-dir "$state" --json info)"
    ok="$(printf '%s' "$info" | json "bool($expr)")"
    [ "$ok" = True ] || die "the drive's info fails $expr: $info"
    ;;
  policy-test)
    # the Linux round compiles here; on the Mac every cargo goes through the build lock
    lock="${HOME}/Development/tools/tools/with_cargo_lock.sh"
    cd "$HERE/../../iso"
    if [ -x "$lock" ]; then
      "$lock" cargo test -p azlin-token --lib policy_tests
    else
      cargo test -p azlin-token --lib policy_tests
    fi
    ;;
  *) sed -n '2,32p' "$0" >&2; exit 2 ;;
esac
