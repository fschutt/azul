#!/usr/bin/env bash
# azchat_p2p_proof.sh: AzChat's peer to peer proof in one job: the desktop QA build of AzChat (scripts/ci/desktop_e2e_build.sh), then two
# apps that chat over iroh against the stand-in of the meetings service with the chat over the peers only (scripts/azchat_p2p_proof.py).
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/azchat_p2p_proof.sh' --codegen --artifacts 'demo-out/azchat-p2p/**'
#
# The last lines are one `STEP <name> <exit>` each; the exit code is 0 only when all passed.
set -uo pipefail
names=()
codes=()
step() {
  local name="$1"
  shift
  echo "=== STEP $name: $*"
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code"
  return 0
}

python3 -c 'import cryptography' 2>/dev/null || python3 -m pip install --quiet --user cryptography==51.0.1 || exit 1
step build bash scripts/ci/desktop_e2e_build.sh linux AzChat
mkdir -p demo-out/azchat-p2p
step proof python3 scripts/azchat_p2p_proof.py --bin demo-out/apps/AzChat-e2e-linux --out "$PWD/demo-out/azchat-p2p" --timeout 300

echo
overall=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || overall=1
done
exit "$overall"
