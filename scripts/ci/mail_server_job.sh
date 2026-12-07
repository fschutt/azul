#!/usr/bin/env bash
# The real-server mail job: AzMail's IMAP and SMTP paths against Dovecot and aiosmtpd on a CI runner.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/mail_server_job.sh'
#
# Steps, in order:
# 1. srcgate: the source rules of the repository. Then clippy of azul-mail-core (-D warnings) and a check of the crates
#    that share the storage errors (azul-storage, azcloud-kit, azul-bridge).
# 2. Dovecot (apt) and aiosmtpd (pip) start on 127.0.0.1 in a temporary folder. scripts/ci/mail_server_setup.py
#    makes the certificate, the configuration and the fixture mailboxes of scripts/ci/mail_fixture.py.
# 3. azul-mail-core: its unit tests, then the submission tests against aiosmtpd (STARTTLS, TLS, wrong password).
# 4. AzMail against the stub of the engine API (scripts/ci/api_stub_check.py --then; nothing here calls the engine):
#    the unit tests of the sync, the actions and the clock, then the IMAP tests against Dovecot.
# 5. check and clippy (-D warnings) of AzMail over the same stub.
# Every step runs whatever the one before said. The exit code is non-zero when any failed; the "=== steps" line
# says which. The mail in the fixture is made up (example.org, example.net, a password nobody uses).
# The servers are daemons whose output goes to files: a daemon holding the pipe of the output open would keep the
# CI step from ending.
set +e
work="$(mktemp -d)"
# The servers are daemons: stopped when the job ends, whatever way it ends.
stop_servers() {
  sudo dovecot stop -c "$work/dovecot.conf" >/dev/null 2>&1
  [ -f "$work/smtp.pid" ] && kill "$(cat "$work/smtp.pid")" 2>/dev/null
}
trap stop_servers EXIT
core=1 smtp=1 unit=1 imap=1 setup=1 srcgate=1 lint_app=1 lint_core=1 check_shared=1

echo "##### srcgate (the source rules of the repository)"
cargo test -p azul-srcgate --no-fail-fast > "$work/srcgate.log" 2>&1
srcgate=$?
grep -E "^test result: FAILED|FAILED|^error" "$work/srcgate.log" | head -10
sed -n '/finding(s)/,+14p' "$work/srcgate.log" | cut -c1-240
echo "##### clippy of azul-mail-core (-D warnings), and a check of the crates that share DriveError"
cargo clippy -p azul-mail-core --all-targets --no-deps -- -D warnings 2>&1 | grep -E "^(error|warning)|-->|could not compile" | head -40
lint_core=${PIPESTATUS[0]}
cargo check -p azul-storage -p azcloud-kit -p azul-bridge -p azul-mail-core --all-targets 2>&1 | grep -E "^error|-->|could not compile" | head -40
check_shared=${PIPESTATUS[0]}

echo "##### servers"
sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq dovecot-core dovecot-imapd >/dev/null
sudo systemctl stop dovecot 2>/dev/null
python3 -m pip install --quiet --user aiosmtpd
python3 scripts/ci/mail_server_setup.py --dir "$work"
setup=$?
if [ "$setup" -ne 0 ]; then
  echo "=== the servers did not start"; sudo tail -60 "$work/dovecot.log" 2>/dev/null; tail -20 "$work/smtp.log" 2>/dev/null
  echo "=== steps: srcgate $srcgate, lint-core $lint_core, check-shared $check_shared, servers $setup, the rest skipped"
  exit 1
fi
# shellcheck disable=SC1091
. "$work/env.sh"
if [ "${1:-}" = "--servers-only" ]; then
  # A quick look that the servers and the fixture are there (a minute), without the compile.
  python3 - "$work" <<'PY'
import imaplib, sys
imap = imaplib.IMAP4_SSL('127.0.0.1', 1993, ssl_context=__import__('ssl')._create_unverified_context())
imap.login('t01', 'fixture-password')
print('folders of t01:', [l.decode() for l in imap.list()[1]])
print('INBOX:', imap.select('INBOX')[1], 'big user:', end=' ')
imap.logout()
imap = imaplib.IMAP4('127.0.0.1', 1143); imap.login('t20', 'fixture-password'); print(imap.select('INBOX')[1]); imap.logout()
PY
  echo "=== steps: servers $setup (servers only)"
  exit 0
fi

echo "##### core: unit tests, then submission against aiosmtpd"
cargo test -p azul-mail-core --lib --no-run 2>&1 | tail -3
timeout 600 cargo test -p azul-mail-core --lib 2>&1 | grep -E "^test result|FAILED|panicked|^error|failed" | head -30
core=${PIPESTATUS[0]}
timeout 600 cargo test -p azul-mail-core --features real-server --lib real_smtp_test -- --test-threads 1 --nocapture 2>&1 | tail -60
smtp=${PIPESTATUS[0]}

export MAIL_WORK="$work"
echo "##### AzMail over the stub: unit tests of the sync, the actions, the clock; then IMAP against Dovecot"
bash scripts/ci/api_stub_check.sh AzMail --no-clippy AzMail \
  --then 'cargo test -p AzMail --lib --no-run 2>&1 | tail -3; timeout 600 cargo test -p AzMail --lib -- sync:: imap_actions ui_tick sample:: mailto a_new_imap_account_sends_through_its_own_server --skip azlin_sync > "$MAIL_WORK/unit.log" 2>&1; echo $? > "$MAIL_WORK/unit.exit"; grep -E "^test result|FAILED|panicked|^error" "$MAIL_WORK/unit.log" | head -40; timeout 900 cargo test -p AzMail --features real-server --lib real_server_test -- --test-threads 4 --nocapture > "$MAIL_WORK/imap.log" 2>&1; echo $? > "$MAIL_WORK/imap.exit"; tail -120 "$MAIL_WORK/imap.log"' 2>&1 | tail -220
unit=$(cat "$work/unit.exit" 2>/dev/null || echo 1)
imap=$(cat "$work/imap.exit" 2>/dev/null || echo 1)

echo "##### check and clippy of AzMail over the stub (-D warnings)"
bash scripts/ci/api_stub_check.sh azul-appkit AzMail AzDrive --no-clippy azul-appkit --no-clippy AzDrive 2>&1 | grep -E "^STUB " | head -40
lint_app=${PIPESTATUS[0]}

echo "##### server logs (the end)"
sudo tail -30 "$work/dovecot.log" 2>/dev/null
tail -10 "$work/smtp.log" 2>/dev/null
echo "=== steps: srcgate $srcgate, lint-core $lint_core, check-shared $check_shared, servers $setup, core-unit $core, smtp $smtp, azmail-unit $unit, imap $imap, lint-azmail $lint_app"
[ "$srcgate" -eq 0 ] && [ "$lint_core" -eq 0 ] && [ "$check_shared" -eq 0 ] && [ "$setup" -eq 0 ] && [ "$core" -eq 0 ] && [ "$smtp" -eq 0 ] && [ "$unit" -eq 0 ] && [ "$imap" -eq 0 ] && [ "$lint_app" -eq 0 ]
