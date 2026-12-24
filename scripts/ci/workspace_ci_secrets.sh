#!/usr/bin/env bash
# workspace_ci_secrets.sh: a secret goes from the form of AzWorkspace to a running job of an azci without a keyring, and is replaced,
# made anew and deleted (apps/workspace/src/ws_secrets_job_test.rs). The keyring is a file of the run (AZ_KEYRING=file), so the
# library must have the feature test-hooks. azci takes its engine from the tool store: the first run needs the network.
#
#   AZ_LINK_PATH=<folder of libazul.so with test-hooks> bash scripts/ci/workspace_ci_secrets.sh
set -euo pipefail
target="${CARGO_TARGET_DIR:-target}"
: "${AZ_LINK_PATH:?the folder of the library with test-hooks}"
export LD_LIBRARY_PATH="$AZ_LINK_PATH${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
# the azci of the install script: no window, no keyring. A target folder of its own keeps it apart from the one with a window.
cargo build --locked -p azlin-azci --no-default-features --features metrics-db --target-dir "$target/headless-azci"
# with test-hooks the person at the terminal is a stand-in (AZWORKSPACE_TEST_PERSON); a build for users has none
cargo build --locked -p azlin-workspace --features test-hooks --bin AzWorkspace
work="$(mktemp -d)"
trap 'rm -r "${work:?}"' EXIT
export AZ_KEYRING=file AZ_KEYRING_FILE="$work/keyring.json" AZ_BACKEND=headless
case "$target" in /*) ;; *) target="$PWD/$target" ;; esac
# azci asks only a program that no other account can change, whatever the umask of this one is
install -m 755 "$target/debug/AzWorkspace" "$work/AzWorkspace"
export AZWORKSPACE_TEST_AZCI="$target/headless-azci/debug/azci" AZWORKSPACE_TEST_PROGRAM="$work/AzWorkspace"
cargo test --locked -p azlin-workspace --lib a_secret_typed_into_the_window -- --nocapture | tee "$work/said.txt"
# the test says so when it had no programs: that is no pass here
if grep "LEFT OUT" "$work/said.txt"; then exit 1; fi
grep -q "1 passed" "$work/said.txt"
