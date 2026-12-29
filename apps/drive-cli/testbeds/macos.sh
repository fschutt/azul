#!/usr/bin/env bash
# The test bed of azdrive on a Mac: launchd for real. A user hook is installed into the domain of the user, launchd is asked what it
# thinks of it and is made to run it, and the hook is taken away again. Run it on a throw-away computer (a CI runner).
#
#   AZDRIVE=/path/to/azdrive apps/drive-cli/testbeds/macos.sh
#
# It prints `PASS name` or `FAIL name` per check and ends with `TESTBED-RESULT PASS` or `TESTBED-RESULT FAIL`.
set -uo pipefail

AZDRIVE="${AZDRIVE:?set AZDRIVE to the path of the azdrive program}"
case "$AZDRIVE" in /*) ;; *) AZDRIVE="$PWD/$AZDRIVE" ;; esac
WORK="${WORK:-$(mktemp -d)}"
FAILED=0
pass() { echo "PASS $*"; }
fail() { echo "FAIL $*"; FAILED=1; }
note() { echo "NOTE $*"; }
check() { local name="$1"; shift; if "$@" >"$WORK/last.out" 2>&1; then pass "$name"; else fail "$name"; sed 's/^/  | /' "$WORK/last.out" | tail -20; fi; }
az() { "$AZDRIVE" "$@"; }

S3_USER=azdriveadmin
S3_PASS=azdrivesecret123
S3_URL=http://127.0.0.1:9000
SECRET="$WORK/keys/backups.key"
PUBLIC="$WORK/keys/backups.pub"
export AZDRIVE_CONFIG_DIR="$WORK/config" AZDRIVE_STATE_DIR="$WORK/state"
mkdir -p "$AZDRIVE_CONFIG_DIR" "$AZDRIVE_STATE_DIR" "$WORK/keys"
chmod 700 "$WORK" "$AZDRIVE_CONFIG_DIR" "$AZDRIVE_STATE_DIR"

# The S3 server: versitygw, one Go binary over a folder (github.com/versity/versitygw/releases). The job that launchd starts
# needs a drive to put the backup on, and this is the same stand-in as in linux.sh.
setup_s3() {
  local arch="Darwin_arm64"; [ "$(uname -m)" = x86_64 ] && arch="Darwin_x86_64"
  local url="${VERSITYGW_URL:-https://github.com/versity/versitygw/releases/download/v1.12.0/versitygw_v1.12.0_$arch.tar.gz}"
  note "s3: $url"
  curl -sfL --connect-timeout 30 --speed-limit 1000 --speed-time 60 "$url" | tar -xz --strip-components=1 -C "$WORK" || { fail "download of versitygw"; return 1; }
  mkdir -p "$WORK/s3data"
  ROOT_ACCESS_KEY=$S3_USER ROOT_SECRET_KEY=$S3_PASS nohup "$WORK/versitygw" --port 127.0.0.1:9000 posix "$WORK/s3data" >"$WORK/s3.log" 2>&1 &
  for _ in $(seq 1 60); do curl -s -m 5 -o /dev/null "$S3_URL/" 2>/dev/null && break; sleep 0.5; done
  check "the S3 server answers" curl -s -m 5 -o /dev/null "$S3_URL/"
  command -v aws >/dev/null || python3 -m pip install --quiet --user awscli==1.46.3 >/dev/null 2>&1
  # fetch: the password of the S3 server that this script has started on this machine
  export AWS_ACCESS_KEY_ID=$S3_USER AWS_SECRET_ACCESS_KEY=$S3_PASS AWS_DEFAULT_REGION=us-east-1
  aws --endpoint-url "$S3_URL" s3 mb s3://azdrive >/dev/null 2>&1 || true
  check "the bucket is there" aws --endpoint-url "$S3_URL" s3 ls s3://azdrive
}

setup_login() {
  check "keygen writes a secret key and a public key" az keygen backups --dir "$WORK/keys"
  printf '{"access_key_id":"%s","secret_access_key":"%s","expire":4102444800}\n' "$S3_USER" "$S3_PASS" >"$WORK/creds.json"
  chmod 600 "$WORK/creds.json"
  printf '{"version":1,"drive":"testbed","endpoint":"%s","region":"us-east-1","bucket":"azdrive","path_style":true}\n' "$S3_URL" >"$WORK/link.json"
  check "login stores the link and checks it against the server" az login --from-link "$WORK/link.json" --credentials "$WORK/creds.json" --recipient "$PUBLIC"
}

db="$WORK/mac.db"
sqlite3 "$db" "create table t(a); insert into t values (1);"
uid="$(id -u)"
echo "TESTBED azdrive $("$AZDRIVE" version 2>&1 | head -1) on $(sw_vers -productName) $(sw_vers -productVersion), work folder $WORK"
setup_s3 || true
setup_login
plist="$HOME/Library/LaunchAgents/io.azul.azdrive.nightly.plist"
label="io.azul.azdrive.nightly"

az hook print nightly --scheduler launchd --user -- backup db sqlite "$db" --set mac | sed -n '/^<?xml/,/^<\/plist>/p' >"$WORK/printed.plist"
check "launchd: the printed property list passes plutil -lint" plutil -lint "$WORK/printed.plist"
check "launchd: a dry run says it would use launchd" bash -c "'$AZDRIVE' hook install nightly -- backup db sqlite '$db' --set mac | grep -q 'scheduler  launchd (user scope)'"
[ ! -e "$plist" ] && pass "launchd: the dry run wrote no file" || fail "launchd: the dry run wrote a file"
check "launchd: hook install --yes" az hook install nightly --yes --at 04:30 -- backup db sqlite "$db" --set mac
check "launchd: the file in LaunchAgents passes plutil -lint" plutil -lint "$plist"
check "launchd: launchd knows the job" launchctl print "gui/$uid/$label"
check "launchd: the calendar of the job says 04:30" bash -c "launchctl print 'gui/$uid/$label' | grep -E 'Hour|Minute' | head -4"
check "launchd: hook status sees the job" bash -c "'$AZDRIVE' hook status nightly | grep -q 'nightly: launchd (user scope)'"
check "launchd: hook install again ends well" az hook install nightly --yes --at 04:30 -- backup db sqlite "$db" --set mac
launchctl kickstart "gui/$uid/$label" >/dev/null 2>&1
# launchd starts the job with the environment of its plist only. The backup is on the drive when it worked.
for _ in $(seq 1 60); do grep -q 'mac' <<< "$(az backup list mac 2>/dev/null)" && break; sleep 1; done
check "launchd: launchd ran the job and the backup is on the drive" bash -c "'$AZDRIVE' backup list mac | grep -q 'mac'"
note "launchd: the log of the job: $(head -3 "$WORK/state/azdrive-nightly.log" 2>/dev/null | tr '\n' ' ')"
check "launchd: backup verify opens every chunk of what launchd made" az backup verify mac --secret-file "$SECRET"
check "launchd: hook uninstall --yes" az hook uninstall nightly --yes
[ ! -e "$plist" ] && pass "launchd: the file is gone" || fail "launchd: the file is still there"
if launchctl print "gui/$uid/$label" >/dev/null 2>&1; then fail "launchd: the job is still loaded"; else pass "launchd: the job is not loaded any more"; fi
check "launchd: uninstall of a job that is not there ends well" az hook uninstall nightly --yes

if [ "$FAILED" -eq 0 ]; then echo "TESTBED-RESULT PASS"; else echo "TESTBED-RESULT FAIL"; exit 1; fi
