#!/usr/bin/env bash
# Stalwart on a runner: start it with its plan (scripts/ci/stalwart_setup.py) and look at it. The part of the real-server
# mail job (scripts/ci/mail_server_job.sh) that tests IMAP, POP3 and JMAP against Stalwart runs these servers too;
# this script is the quick way to see whether the setup works.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/stalwart_job.sh'
set +e
work="$(mktemp -d)"
chmod 755 "$work"
stop_servers() {
  [ -f "$work/stalwart.pid" ] && kill "$(cat "$work/stalwart.pid")" 2>/dev/null
}
trap stop_servers EXIT
python3 scripts/ci/stalwart_setup.py --dir "$work"
setup=$?
echo "=== stalwart setup exit $setup"
if [ "$setup" -ne 0 ]; then
  echo "##### the server's log (the end)"
  tail -60 "$work/stalwart.log" 2>/dev/null
  exit 1
fi
. "$work/stalwart-env.sh"
python3 - <<'PY'
import base64, imaplib, json, os, poplib, smtplib, ssl, urllib.request
host = os.environ['AZMAIL_STALWART_HOST']
user = 't01@' + os.environ['AZMAIL_STALWART_DOMAIN']
password = os.environ['AZMAIL_STALWART_PASSWORD']
context = ssl.create_default_context(cafile=os.environ['AZMAIL_STALWART_CA'])
print('--- IMAP over TLS')
imap = imaplib.IMAP4_SSL(host, int(os.environ['AZMAIL_STALWART_IMAP_TLS_PORT']), ssl_context=context)
print(imap.capability())
imap.login(user, password)
print(imap.list())
print(imap.select('INBOX'))
imap.logout()
print('--- POP3 over TLS')
pop = poplib.POP3_SSL(host, int(os.environ['AZMAIL_STALWART_POP3_TLS_PORT']), context=context)
print(pop.getwelcome())
print(pop.capa())
pop.user(user); pop.pass_(password)
print(pop.stat())
print(pop.uidl()[1][:3])
pop.quit()
print('--- JMAP session')
request = urllib.request.Request('http://%s:%s/.well-known/jmap' % (host, os.environ['AZMAIL_STALWART_HTTP_PORT']))
request.add_header('Authorization', 'Basic ' + base64.b64encode(('%s:%s' % (user, password)).encode()).decode())
with urllib.request.urlopen(request, timeout=20) as response:
    print(response.status, response.url)
    session = json.loads(response.read())
print(json.dumps(session, indent=1)[:3000])
print('--- SMTP submission (STARTTLS)')
smtp = smtplib.SMTP(host, int(os.environ['AZMAIL_STALWART_SUBMISSION_PORT']))
smtp.starttls(context=context)
smtp.login(user, password)
print(smtp.noop())
smtp.quit()
PY
echo "=== steps: stalwart $?"
echo "##### the server's log (the end)"
tail -40 "$work/stalwart.log" 2>/dev/null
