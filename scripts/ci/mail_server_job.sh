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
  [ -f "$work/stalwart/stalwart.pid" ] && kill "$(cat "$work/stalwart/stalwart.pid")" 2>/dev/null
}
trap stop_servers EXIT
core=1 smtp=1 unit=1 imap=1 setup=1 srcgate=1 lint_app=1 lint_core=1 check_shared=1 pop3=1 stalwart_setup=1 stalwart=1

echo "##### srcgate (the source rules of the repository)"
cargo test -p azlin-srcgate --no-fail-fast > "$work/srcgate.log" 2>&1
srcgate=$?
grep -E "^test result: FAILED|FAILED|^error" "$work/srcgate.log" | head -10
sed -n '/finding(s)/,+14p' "$work/srcgate.log" | cut -c1-240
echo "##### clippy of azul-mail-core (-D warnings), and a check of the crates that share DriveError"
cargo clippy -p azlin-mail-core --all-targets --no-deps -- -D warnings 2>&1 | grep -E "^(error|warning)|-->|could not compile" | head -40
lint_core=${PIPESTATUS[0]}
cargo check -p azlin-storage -p azlin-cloud-kit -p azlin-bridge -p azlin-mail-core --all-targets 2>&1 | grep -E "^error|-->|could not compile" | head -40
check_shared=${PIPESTATUS[0]}

echo "##### servers"
sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq dovecot-core dovecot-imapd dovecot-pop3d >/dev/null
sudo systemctl stop dovecot 2>/dev/null
python3 -m pip install --quiet --user aiosmtpd==1.4.6
python3 scripts/ci/mail_server_setup.py --dir "$work"
setup=$?
if [ "$setup" -ne 0 ]; then
  echo "=== the servers did not start"; sudo tail -60 "$work/dovecot.log" 2>/dev/null; tail -20 "$work/smtp.log" 2>/dev/null
  echo "=== steps: srcgate $srcgate, lint-core $lint_core, check-shared $check_shared, servers $setup, the rest skipped"
  exit 1
fi
# shellcheck disable=SC1091
. "$work/env.sh"
echo "##### Stalwart (IMAP, POP3, SMTP submission, JMAP in one server)"
python3 scripts/ci/stalwart_setup.py --dir "$work/stalwart" --cert "$work/cert.pem" --key "$work/key.pem" 2>&1 | tail -80
stalwart_setup=${PIPESTATUS[0]}
if [ "$stalwart_setup" -eq 0 ]; then
  # shellcheck disable=SC1091
  . "$work/stalwart/stalwart-env.sh"
else
  echo "=== Stalwart did not start; its tests are skipped"; tail -60 "$work/stalwart/stalwart.log" 2>/dev/null
fi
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
cargo test -p azlin-mail-core --lib --no-run 2>&1 | tail -3
timeout 600 cargo test -p azlin-mail-core --lib 2>&1 | grep -E "^test result|FAILED|panicked|^error|failed" | head -30
core=${PIPESTATUS[0]}
timeout 600 cargo test -p azlin-mail-core --features real-server --lib real_smtp_test -- --test-threads 1 --nocapture 2>&1 | tail -60
smtp=${PIPESTATUS[0]}

export MAIL_WORK="$work"
echo "##### AzMail over the stub: unit tests of the sync, the actions, the clock; then IMAP against Dovecot"
bash scripts/ci/api_stub_check.sh azlin-mail --no-clippy azlin-mail \
  --then 'cargo test -p azlin-mail --lib --no-run 2>&1 | tail -3; timeout 600 cargo test -p azlin-mail --lib -- sync:: imap_actions ui_tick sample:: mailto a_new_imap_account_sends_through_its_own_server pop3_source local_actions jmap_source sources:: migrate rules_run sieve_run event_stream spam_run writes::writes_test chips::chips_test categorize --skip azlin_sync --skip ui_migrate > "$MAIL_WORK/unit.log" 2>&1; echo $? > "$MAIL_WORK/unit.exit"; echo "=== azmail unit tests: exit $(cat $MAIL_WORK/unit.exit)"; grep -aE "test result|FAILED|panicked|error" "$MAIL_WORK/unit.log" | cut -c1-240 | head -40; tail -12 "$MAIL_WORK/unit.log" | cut -c1-240; timeout 900 cargo test -p azlin-mail --features real-server --lib real_server_test -- --test-threads 4 --nocapture > "$MAIL_WORK/imap.log" 2>&1; echo $? > "$MAIL_WORK/imap.exit"; tail -120 "$MAIL_WORK/imap.log"; timeout 600 cargo test -p azlin-mail --features real-server --lib real_pop3_test -- --test-threads 2 --nocapture > "$MAIL_WORK/pop3.log" 2>&1; echo $? > "$MAIL_WORK/pop3.exit"; tail -60 "$MAIL_WORK/pop3.log"; if [ -n "${AZMAIL_STALWART_HOST:-}" ]; then timeout 1500 cargo test -p azlin-mail --features real-server --lib real_stalwart_test -- --test-threads 3 --nocapture > "$MAIL_WORK/stalwart.log" 2>&1; echo $? > "$MAIL_WORK/stalwart.exit"; tail -150 "$MAIL_WORK/stalwart.log"; fi' 2>&1 | tail -330
unit=$(cat "$work/unit.exit" 2>/dev/null || echo 1)
imap=$(cat "$work/imap.exit" 2>/dev/null || echo 1)
pop3=$(cat "$work/pop3.exit" 2>/dev/null || echo 1)
stalwart=$(cat "$work/stalwart.exit" 2>/dev/null || echo 1)

echo "##### check and clippy of AzMail over the stub (-D warnings)"
bash scripts/ci/api_stub_check.sh azlin-appkit azlin-mail azlin-drive --no-clippy azlin-appkit --no-clippy azlin-drive 2>&1 | grep -E "^STUB " | head -40
lint_app=${PIPESTATUS[0]}

echo "##### server logs (the end)"
sudo tail -30 "$work/dovecot.log" 2>/dev/null
tail -10 "$work/smtp.log" 2>/dev/null
echo "##### Stalwart's log (the end)"
tail -40 "$work/stalwart/stalwart.log" 2>/dev/null
echo "=== steps: srcgate $srcgate, lint-core $lint_core, check-shared $check_shared, servers $setup, stalwart-setup $stalwart_setup, core-unit $core, smtp $smtp, azmail-unit $unit, imap $imap, pop3 $pop3, stalwart $stalwart, lint-azmail $lint_app"
[ "$srcgate" -eq 0 ] && [ "$lint_core" -eq 0 ] && [ "$check_shared" -eq 0 ] && [ "$setup" -eq 0 ] && [ "$stalwart_setup" -eq 0 ] && [ "$core" -eq 0 ] && [ "$smtp" -eq 0 ] && [ "$unit" -eq 0 ] && [ "$imap" -eq 0 ] && [ "$pop3" -eq 0 ] && [ "$stalwart" -eq 0 ] && [ "$lint_app" -eq 0 ]
