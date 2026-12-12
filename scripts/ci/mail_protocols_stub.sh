#!/usr/bin/env bash
# The AzMail half of scripts/ci/mail_protocols_check.sh. It runs on a runner, after api_stub_check.sh has put the stub of the
# engine API in the checkout (`api_stub_check.sh azlin-mail --then 'bash scripts/ci/mail_protocols_stub.sh'`): clippy with
# `-D warnings` over AzMail and its tests, then the unit tests of the modules for POP3, JMAP, the engines and the migration.
# The exit code is the answer.
set +e
log="${TMPDIR:-/tmp}/mail_protocols_stub.log"

# The stub's types are no repr(C): the two ctypes lints are allowed as api_stub_check.py allows them for its own clippy.
cargo clippy -p azlin-mail --all-targets --no-deps -- -D warnings -A improper_ctypes_definitions -A improper_ctypes >"$log" 2>&1
clippy=$?
echo "=== AzMail clippy -D warnings: exit $clippy"
grep -E "^error|^  *--> apps/mail|could not compile" "$log" | head -60

# The tests of ui_migrate say words: they run in the gate, over the real engine, and are skipped over the stub.
cargo test -p azlin-mail --lib -- pop3_source local_actions jmap_source sources:: migrate rules_run sieve_run event_stream spam_run writes::writes_test chips::chips_test categorize --skip azlin_sync --skip ui_migrate >"$log" 2>&1
tests=$?
echo "=== AzMail unit tests: exit $tests"
grep -E "^test result|FAILED|panicked|^error|could not compile" "$log" | head -60

echo "=== AzMail stub steps: clippy $clippy, tests $tests"
[ "$clippy" -eq 0 ] && [ "$tests" -eq 0 ]
