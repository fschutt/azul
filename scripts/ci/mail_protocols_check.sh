#!/usr/bin/env bash
# A quick look at the mail protocols' code on a runner: the unit tests and clippy of azul-mail-core, then AzMail over the
# stub of the engine API (clippy -D warnings, and the unit tests of the POP3 and JMAP sources, the folder commands of a
# POP3 account, the sending of a JMAP account, the migration and the categories). No servers; scripts/ci/mail_server_job.sh
# has those.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/mail_protocols_check.sh'
set +e
log="${TMPDIR:-/tmp}/mail_protocols_core.log"

echo "##### core: unit tests"
cargo test -p azul-mail-core --lib >"$log" 2>&1
core=$?
grep -E "^test result|FAILED|panicked|^error|^  *--> examples/azul-mail|could not compile" "$log" | head -60

echo "##### core: clippy (-D warnings)"
cargo clippy -p azul-mail-core --all-targets --no-deps -- -D warnings >"$log" 2>&1
lint_core=$?
grep -E "^error|^  *--> examples/azul-mail|could not compile" "$log" | head -60

echo "##### bridge: the relay key"
cargo test -p azul-bridge --lib -- relay >"$log" 2>&1
bridge=$?
grep -E "^test result|FAILED|panicked|^error|^  *--> examples/azul-bridge|could not compile" "$log" | head -40

echo "##### AzMail over the stub: clippy and the unit tests of the new modules"
bash scripts/ci/api_stub_check.sh AzMail --then 'bash scripts/ci/mail_protocols_stub.sh' 2>&1 | tail -150
app=${PIPESTATUS[0]}

echo "=== steps: core $core, lint-core $lint_core, bridge $bridge, azmail $app"
[ "$core" -eq 0 ] && [ "$lint_core" -eq 0 ] && [ "$bridge" -eq 0 ] && [ "$app" -eq 0 ]
