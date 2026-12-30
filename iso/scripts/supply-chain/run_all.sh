#!/usr/bin/env bash
# run_all.sh — every supply-chain gate for the storage node, the CLI and the token server.
#
# WHY THIS EXISTS. The node is a static binary that runs as PID 1 on a server holding customers'
# encrypted data, and it is built from 600-odd crates. The question this directory answers is not
# "is any of them known-vulnerable" (cargo audit answers that) but the two questions that actually
# decide whether a poisoned release reaches the image:
#
#   1. Which of those crates may RUN CODE on the build machine, and did a human read that code?
#      A build script runs with the authority of whoever typed `cargo build`, before any of the
#      crate's own code is called. This is the path every significant crates.io compromise has
#      used. `scan_build_scripts.py` pins the exact bytes of every build-time entry point, so a
#      new version, a new payload, or a payload moved into another file reads as a mismatch.
#   2. Which environment variables that code may read. CI hands the build a populated environment
#      and cargo passes it unfiltered to every build script. `env_guard.py` parses the secret
#      names out of the workflow files, so a dependency reading one fails even on a run where
#      that secret was never set.
#
# Both run on a `cargo vendor` tree, which downloads sources and executes nothing. That is the
# whole reason the gates can run before the first compile.
#
# THE SCRIPTS ARE AZUL'S. They are tree-agnostic (they take --lock, --vendor, --metadata), they
# are already reviewed, and forking 100 KB of Python to change a path would mean two copies
# drifting. This wrapper points them at iso's lockfile and iso's own policy files, which ARE
# tree-specific: a crate allowed to run a build script for azul's font stack says nothing about
# this tree. If the azul checkout is not beside this one the wrapper says so and stops.
#
#   iso/scripts/supply-chain/run_all.sh                  the blocking gates
#   iso/scripts/supply-chain/run_all.sh --with-cooldown   + the publish-age floor (slow)
#   iso/scripts/supply-chain/run_all.sh --keep-vendor     leave the vendor tree in place
#   iso/scripts/supply-chain/run_all.sh --update-policy    refresh the build-script digests
#
# AZ_SC_REQUIRE=1 (CI's audit job and the weekly run): a gate whose tool is missing (cargo-deny,
# cargo-audit, cargo-vet) fails instead of being skipped, so the gate cannot pass by not running. The root
# scripts/supply-chain/run_all.sh sets it. Without it (CI's preflight, whose other jobs run these tools) the
# last line names each gate that did not run.
#
# The vendor tree is about 400 MB and is removed on exit unless --keep-vendor. Run it under the
# build lock like any other cargo command: `with_cargo_lock.sh zsh iso/scripts/supply-chain/run_all.sh`.
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ISO="$(cd "$HERE/../.." && pwd)"
AZUL_SC="${AZUL_SC:-$ISO/../scripts/supply-chain}"
cd "$ISO"

KEEP=0 COOLDOWN=0 UPDATE=0
for arg in "$@"; do
  case "$arg" in
    --keep-vendor) KEEP=1 ;;
    --with-cooldown) COOLDOWN=1 ;;
    --update-policy) UPDATE=1 ;;
    -h|--help) sed -n '2,36p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

if [ ! -d "$AZUL_SC" ]; then
  cat >&2 <<EOF
error: the gate scripts are not at $AZUL_SC (azul's scripts/supply-chain)
EOF
  exit 2
fi

VENDOR="${AZ_SC_VENDOR:-$ISO/target/sc-vendor}"
META="${AZ_SC_META:-$ISO/target/sc-metadata.json}"
REPORTS="${AZ_SC_REPORTS:-$ISO/target/sc-reports}"
mkdir -p "$REPORTS" "$(dirname "$META")"

created_vendor=0
cleanup() { [ "$KEEP" = 0 ] && [ "$created_vendor" = 1 ] && rm -rf "$VENDOR"; }
trap cleanup EXIT

step() { printf '\n\033[1m== %s\033[0m\n' "$1"; }
rc=0
REQUIRE="${AZ_SC_REQUIRE:-0}"
# a missing tool: skipped by hand, a failure under AZ_SC_REQUIRE=1
left_out=""
missing() { echo "$1" >&2; left_out="$left_out ${1%% *}"; [ "$REQUIRE" = 1 ] && rc=1; return 0; }

if [ ! -d "$VENDOR" ]; then
  step "cargo vendor (downloads sources; runs nothing)"
  created_vendor=1
  cargo vendor --locked --versioned-dirs "$VENDOR" >/dev/null || { echo "cargo vendor failed" >&2; exit 1; }
  echo "vendored $(find "$VENDOR" -maxdepth 1 -mindepth 1 -type d | wc -l | tr -d ' ') crates"
else
  echo "reusing $VENDOR"
fi

cargo metadata --format-version=1 --locked --all-features >"$META" || rc=1

if [ "$UPDATE" = 1 ]; then
  step "refreshing the build-script policy skeleton (review the diff: a changed digest is the signal)"
  python3 "$AZUL_SC/scan_build_scripts.py" --vendor "$VENDOR" --metadata "$META" \
    --policy "$HERE/build-script-policy.toml" --update
  echo "now read the diff of $HERE/build-script-policy.toml before committing it"
  exit 0
fi

step "1/6  Lockfile integrity (vendor checksums, yanked versions, index checksums)"
python3 "$AZUL_SC/lockfile_guard.py" --lock "$ISO/Cargo.lock" --vendor "$VENDOR" \
  --check vendor --check yanked --check cksum \
  --json "$REPORTS/lockfile.json" || rc=1

step "1b   AzCtl's lock holds only what iso's or azul's gates judged (it links azctl by path)"
# apps/azctl/Cargo.lock holds azctl's tree again and azul's beside it. No gate reads it, so each crate in it has to be
# the exact version of iso's lock (azctl's tree) or of azul's (the rest).
python3 "$HERE/root_lock_matches.py" "$ISO/../apps/azctl/Cargo.lock" "$ISO/Cargo.lock" || rc=1

step "1c   The lock of the payments holds only what iso's or azul's gates judged"
# crates/azlin-pay-service is a program for a site, with an HTTPS client that no server has.
python3 "$HERE/root_lock_matches.py" --either crates/azlin-pay-service/Cargo.lock "$ISO/Cargo.lock" || rc=1

step "2/6  Environment access from build-time code"
# --workflows: this repository's workflow files hold the secret names that must never be read by
# a dependency, even on a run where they are not set.
# env_guard reports; the verdict is this tree's, so the exact exceptions in env-exceptions.txt (crate
# and variable, each with its reason) are the only reads that do not fail it.
python3 "$AZUL_SC/env_guard.py" --vendor "$VENDOR" --metadata "$META" \
  --workflows "$ISO/../.github/workflows" \
  --json "$REPORTS/env.json" --report-only
python3 - "$REPORTS/env.json" "$HERE/env-exceptions.txt" <<'PY' || rc=1
import json, sys
report = json.load(open(sys.argv[1]))
allowed = set()
for line in open(sys.argv[2]):
    line = line.strip()
    if line and not line.startswith("#"):
        crate, var = line.split()[:2]
        allowed.add((crate, var))
left = [v for v in report.get("violations", []) if (v["name"], v["var"]) not in allowed]
for v in left:
    print("FORBIDDEN %s %s reads %s at %s" % (v["name"], v["version"], v["var"], ", ".join(v["sites"])))
excepted = len(report.get("violations", [])) - len(left)
print("env: %d forbidden read(s), %d of them documented exceptions" % (len(report.get("violations", [])), excepted))
sys.exit(1 if left else 0)
PY

step "3/6  Build-time code execution policy (build.rs / proc-macro)"
if [ -s "$HERE/build-script-policy.toml" ]; then
  python3 "$AZUL_SC/scan_build_scripts.py" --vendor "$VENDOR" --metadata "$META" \
    --policy "$HERE/build-script-policy.toml" --json "$REPORTS/build-scripts.json" || rc=1
else
  echo "no build-script-policy.toml yet: run with --update-policy, then review every entry" >&2
  rc=1
fi

step "4/6  cargo-deny (advisories, licenses, sources, banned crates)"
if command -v cargo-deny >/dev/null; then
  cargo deny --locked check 2>&1 | tee "$REPORTS/deny.txt" | tail -40
  [ "${PIPESTATUS[0]}" = 0 ] || rc=1
  for w in azworker/token azworker/watcher; do
    [ -f "$w/deny.toml" ] || continue
    echo "-- $w"
    (cd "$w" && cargo deny --locked check 2>&1 | tail -20) || rc=1
  done
  # The payments run in the sandbox of a site: iso/deny.toml, for that target too.
  echo "-- crates/azlin-pay-service"
  (cd crates/azlin-pay-service && cargo deny --locked --target wasm32-wasip1 --target x86_64-unknown-linux-gnu check 2>&1 | tail -20) || rc=1
  # The fuzz crate has a lock of its own and uses iso/deny.toml. It is never shipped: advisories only.
  echo "-- fuzz"
  (cd fuzz && cargo deny --locked check advisories 2>&1 | tail -20) || rc=1
else
  missing "cargo-deny not installed (cargo install cargo-deny --version 0.20.2 --locked)"
fi

step "5/6  cargo-audit (a second opinion on the same advisory database)"
# It reads the whole lockfile, where deny reads its graph, and it does not read deny.toml: its
# ignores are deny.toml's (the one list, each with its reason), so neither can pass what the other
# would have to explain (ARCH27 C34).
if command -v cargo-audit >/dev/null; then
  ignores=()
  while IFS= read -r id; do ignores+=(--ignore "$id"); done \
    < <(grep -o 'id = "RUSTSEC-[0-9]*-[0-9]*"' "$ISO/deny.toml" | grep -o 'RUSTSEC-[0-9-]*' | sort -u)
  cargo audit ${ignores[@]+"${ignores[@]}"} 2>&1 | tee "$REPORTS/audit.txt" | tail -30
  [ "${PIPESTATUS[0]}" = 0 ] || rc=1
else
  missing "cargo-audit not installed (cargo install cargo-audit --version 0.22.2 --locked)"
fi

step "5b   Advisories that RustSec does not have (OSV; the locks of iso and AzCtl)"
# cargo-deny and cargo-audit read RustSec. OSV adds what is published at GitHub only.
python3 "$AZUL_SC/osv_guard.py" --lock iso/Cargo.lock --lock iso/azworker/token/Cargo.lock \
  --lock iso/azworker/watcher/Cargo.lock --lock iso/crates/azlin-pay-service/Cargo.lock \
  --lock iso/fuzz/Cargo.lock --lock apps/azctl/Cargo.lock \
  --json "$REPORTS/osv.json" || rc=1

step "6/6  cargo-vet (per-version audit state)"
# The store is iso/supply-chain. `cargo vet` rewrites config.toml and drops every comment, so the
# reasoning lives here. `cargo vet init` exempted every crate already in the tree: the gate passes
# from the day it is switched on, and a NEW crate or an existing one at a NEW VERSION fails until
# somebody audits that version or exempts it deliberately (with a `notes` line saying why, as the
# trust-store bump's two exemptions do). The exemptions are a record of the debt, not a clean
# bill of health. They shrink through the six imported audit sets (the same azul imports; public
# sets of organisations that review for their own production use) and through
# `cargo vet diff <crate> <old> <new>` + `cargo vet certify` for what we read ourselves.
# `--locked` uses the committed imports.lock and fetches nothing, so every run judges the same
# set; refreshing the imports (`cargo vet` without it) is a deliberate, reviewable change. The
# workspace's own crates are path dependencies and carry `audit-as-crates-io = false`.
if command -v cargo-vet >/dev/null && [ -d "$ISO/supply-chain" ]; then
  cargo vet --locked 2>&1 | tee "$REPORTS/vet.txt" | tail -30
  [ "${PIPESTATUS[0]}" = 0 ] || rc=1
else
  missing "cargo-vet not set up for iso (cargo vet init), or not installed: skipped"
fi

step "extra  The token issuer's RSA (RUSTSEC-2023-0071 is fixed in rsa 0.10.0 and stays fixed)"
# The issuer signs client-supplied blinded messages through `rsa`. Every lock of iso holds the
# constant-time release, the issuer's key stays the Randomized (blinded) variant, and no deny.toml
# ignores the advisory again: checked on every run, not remembered.
python3 "$HERE/n19_triggers.py" || rc=1

if [ "$COOLDOWN" = 1 ]; then
  step "extra  Publish-age cooldown (one crates.io request per crate — slow)"
  # A version younger than the floor is refused: a release published from a stolen credential is
  # typically yanked within hours, so the floor turns that window into a non-event.
  python3 "$AZUL_SC/lockfile_guard.py" --lock "$ISO/Cargo.lock" --check cooldown \
    --min-age-days 14 --exempt-file "$HERE/cooldown-exempt.txt" || rc=1
fi

printf '\n'
if [ "$rc" = 0 ] && [ -n "$left_out" ]; then echo "the supply-chain gates that ran have passed; NOT run:$left_out (reports in $REPORTS)"
elif [ "$rc" = 0 ]; then echo "every supply-chain gate passed (reports in $REPORTS)"
else echo "a supply-chain gate FAILED (reports in $REPORTS)"; fi
exit "$rc"
