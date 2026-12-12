#!/usr/bin/env bash
# ONE gate dispatch per SHA for AzMail on a GitHub runner (the runner pool is shared: one codegen, one
# libazul build, every step of the gate in one job):
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash examples/azul-mail/scripts/runner_all.sh' --codegen \
#       --artifacts $'target/pictures/azmail/*\ntarget/pictures/azmail/e2e/*/*'
#
# In order: the source rules of the repository (srcgate), the compile check and the strict lint of the
# app (runner_clippy.sh), the unit tests (runner_test.sh), the scenario files and the frame's pictures
# (runner_frame.sh). One libazul with the debug server, the e2e scripting and the test hooks serves the
# tests and the frame run. Every step runs whatever the one before said; the exit code is non-zero when
# any of them failed, and the "=== steps" block at the end says which.
set +e
export AZ_DLL_FEATURES=build-dll,test-hooks
srcgate=0 lint=0 tests=0 frame=0

echo "##### srcgate"
cargo test -p azul-srcgate --no-fail-fast 2>&1 | tail -40
srcgate=${PIPESTATUS[0]}

echo "##### lint (check + clippy -D warnings)"
bash examples/azul-mail/scripts/runner_clippy.sh
lint=$?

echo "##### unit tests"
bash examples/azul-mail/scripts/runner_test.sh
tests=$?

echo "##### frame (scenario files, harness phases, pictures)"
bash examples/azul-mail/scripts/runner_frame.sh
frame=$?

echo "=== steps: srcgate $srcgate, lint $lint, tests $tests, frame $frame"
[ "$srcgate" -eq 0 ] && [ "$lint" -eq 0 ] && [ "$tests" -eq 0 ] && [ "$frame" -eq 0 ]
