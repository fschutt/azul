#!/usr/bin/env bash
# advisories.sh: is any crate that this repository locks named by a security advisory today?
#
# advisories.yml runs it every day, because an advisory comes out on a day on which nobody changes a lock file. Three questions, and all
# three are asked also when an earlier one failed:
#
#   1. cargo-deny: the RustSec database, for every Cargo.lock with the deny.toml that belongs to it. The lock of apps/azctl holds versions
#      of the locks of iso and of the workspace only (iso/scripts/supply-chain/root_lock_matches.py), so their answers count for it.
#   2. osv_guard.py: what is published at GitHub and not in RustSec, for every Cargo.lock.
#   3. ignore_dates.py: an ignored advisory whose last day is over.
#
# Compiles nothing. Needs cargo-deny, python3, and the hosts github.com, index.crates.io, static.crates.io and api.osv.dev.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

command -v cargo-deny > /dev/null || { echo "advisories.sh: cargo-deny is not installed (cargo install cargo-deny --version 0.20.2 --locked)" >&2; exit 2; }
locks=$(python3 scripts/supply-chain/lockfile_guard.py --list-locks) && [ -n "$locks" ] || { echo "advisories.sh: git names no Cargo.lock" >&2; exit 2; }

failed=()
deny() { # LOCK FOLDER ARGUMENT..: cargo-deny in FOLDER, with the deny.toml that it finds there or in a folder above
  local lock=$1 folder=$2
  shift 2
  echo "== cargo-deny: $lock"
  (cd "$folder" && cargo deny --color never "$@" check advisories) || failed+=("cargo-deny $lock")
}
for lock in $locks; do deny "$lock" . --manifest-path "${lock%Cargo.lock}Cargo.toml"; done
# without --manifest-path: with it cargo-deny does not look above iso/fuzz and iso/crates/azlin-pay-service, which have no deny.toml of their own
for folder in iso iso/azworker/token iso/azworker/watcher iso/crates/azlin-pay-service iso/fuzz; do deny "$folder/Cargo.lock" "$folder"; done

echo "== advisories that RustSec does not have"
python3 scripts/supply-chain/osv_guard.py || failed+=("osv_guard.py")
echo "== ignores with a last day"
python3 scripts/supply-chain/ignore_dates.py || failed+=("ignore_dates.py")

if [ "${#failed[@]}" -gt 0 ]; then
  printf 'FAILED: %s\n' "${failed[@]}"
  exit 1
fi
echo "no advisory is open"
