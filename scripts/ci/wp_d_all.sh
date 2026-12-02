#!/usr/bin/env bash
# wp_d_all.sh: the gate of AzERP (scripts/ci/wp_d_gate.sh) and the host job (scripts/ci/wp_d_host.sh: the desktop QA build, the scenario files, the
# flows) in ONE runner job: one wait in the queue, one build cache. The exit code is 0 only when both passed.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/wp_d_all.sh' --codegen \
#     --artifacts '*.txt
# api.json
# api.diff
# demo-out/wp-d/**/*.png
# demo-out/wp-d/*.txt
# demo-out/results/*'
#
# WPD_GATE names the gate's steps (default: the engine's tests and clippy, autofix - api.json before the app compiles against it -, check, apps,
# apps_clippy, doc_check), WPD_ONLY the host's (default: build, scenarios, flows). The artifacts include api.json and api.diff: what the autofix
# step made of api.json is what the branch commits.
set -uo pipefail
# a runner is disposable: the room the debug builds of the gate and the QA build of the host both need
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL /usr/local/lib/android 2>/dev/null || true
fi
WPD_GATE="${WPD_GATE:-engine_tests,engine_clippy,autofix,check,apps,apps_clippy,doc_check}" bash scripts/ci/wp_d_gate.sh
gate=$?
WPD_ONLY="${WPD_ONLY:-build,scenarios,flows}" bash scripts/ci/wp_d_host.sh
host=$?
echo "GATE $gate HOST $host"
[ "$gate" -eq 0 ] && [ "$host" -eq 0 ]
