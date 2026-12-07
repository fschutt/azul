#!/usr/bin/env bash
# The AzMail half of scripts/ci/mail_protocols_check.sh. It runs on a runner, after api_stub_check.sh has put the stub of the
# engine API in the checkout (`api_stub_check.sh AzMail --then 'bash scripts/ci/mail_protocols_stub.sh'`): clippy with
# `-D warnings` over AzMail and its tests, then the unit tests of the modules for POP3, JMAP, the engines and the migration.
# The exit code is the answer.
set +e
log="${TMPDIR:-/tmp}/mail_protocols_stub.log"

cargo clippy -p AzMail --all-targets --no-deps -- -D warnings >"$log" 2>&1
clippy=$?
echo "=== AzMail clippy -D warnings: exit $clippy"
grep -E "^error|^  *--> examples/azul-mail|could not compile" "$log" | head -60

cargo test -p AzMail --lib -- pop3_source local_actions jmap_source sources:: migrate categorize --skip azlin_sync >"$log" 2>&1
tests=$?
echo "=== AzMail unit tests: exit $tests"
grep -E "^test result|FAILED|panicked|^error|^  *--> examples/azul-mail|could not compile" "$log" | head -60

echo "=== AzMail stub steps: clippy $clippy, tests $tests"
[ "$clippy" -eq 0 ] && [ "$tests" -eq 0 ]
