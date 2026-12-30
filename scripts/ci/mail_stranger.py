#!/usr/bin/env python3
"""Asks our mail server as a stranger: may he send through it, reach its administration, or have a sign-in code sent to a foreign address?

    python3 -I scripts/ci/mail_stranger.py --server STALWART --cli STALWART-CLI --dir NEW-FOLDER

The server is the real one, with the settings that our root program makes (libs/root-program/testdata/mail-server-plan.ndjson and
mail-server-doors.ndjson; a test of the crate compares both with the program). Everything runs in a network of its own (`unshare -rn`): the real ports, addresses
of 192.0.2.0/24 that are not the loopback (the server's rules never count there), and no way out or in. So it needs no root and opens nothing
to the world. It needs a Linux that lets a user make a network of his own, ip, openssl and python3. Each question comes from an address of its own: the
server bans one that asks too much.

Each line is `ok` or `WRONG`; exit code 1 when one is wrong. A question that must be refused stands beside one that must be answered, so that a server that
answers nothing is not taken for a safe one.
"""
import argparse
import base64
import http.client
import json
import os
import pathlib
import smtplib
import ssl
import subprocess
import sys
import time
import urllib.parse

DATA = pathlib.Path(__file__).resolve().parents[2] / 'libs/root-program/testdata'
HOST, SERVER, ADMIN, DOMAIN = 'mail.example.org', '192.0.2.1', 'admin', 'example.org'
USER, PASSWORD, SECRET = 'anna@example.org', 'Quiet-Otter-Lamp-91-field', '0123456789abcdef0123456789abcdef'
EVIL = 'https://evil.example/'
# What must stay closed from outside: paths of the administration and of the sign-in for programs, and spellings of them.
CLOSED = ['/', '//', '/admin', '/admin/', '//admin', '/%61dmin', '/ADMIN', '/account', '/login', '/api', '/api/auth', '/api/auth/client', '/api/schema', '/api/discover/x',
          '/auth/register', '/auth/device', '/auth/token', '/auth/introspect', '/auth/userinfo', '/jmap', '/jmap/', '/jmap/session', '/JMAP/session', '/jmap/ws',
          '/dav/../api/schema', '/dav/%2e%2e/jmap/session', '/.well-known/../jmap/session', '/.well-known/jmap', '/.well-known/oauth-authorization-server',
          '/.well-known/openid-configuration', '/scim/v2/Users', '/metrics/prometheus', '/healthz/ready', '/book', '/calendar']
OPEN = {'/dav/cal': 401, '/.well-known/caldav': 307, '/.well-known/mta-sts.txt': 200, '/mail/config-v1.1.xml': 200, '/robots.txt': 200}
TRUST_ALL = ssl._create_unverified_context()


class Bed:
    def __init__(self):
        self.wrong = 0
        self.stranger = 1

    def say(self, good, text):
        print(('ok    ' if good else 'WRONG ') + text, flush=True)
        self.wrong += not good

    def address(self):
        self.stranger += 1
        return '192.0.2.%d' % self.stranger

    def web(self, path, tls=True, body=None, headers=None, loopback=False):
        """(status, location, the start of the body)."""
        if loopback:
            link = http.client.HTTPConnection('127.0.0.1', 8080, timeout=15)
        elif tls:
            link = http.client.HTTPSConnection(SERVER, 443, context=TRUST_ALL, source_address=(self.address(), 0), timeout=15)
        else:
            link = http.client.HTTPConnection(SERVER, 80, source_address=(self.address(), 0), timeout=15)
        more = {'Host': HOST, **({'Content-Type': 'application/json'} if body else {}), **(headers or {})}
        link.request('POST' if body else 'GET', path, json.dumps(body) if body else None, more)
        answer = link.getresponse()
        return answer.status, answer.getheader('Location') or '', answer.read(4000)

    def smtp(self, port, sender, to, login=None):
        """The answers (code) to MAIL and RCPT."""
        kind = smtplib.SMTP_SSL if port == 465 else smtplib.SMTP
        more = {'context': TRUST_ALL} if port == 465 else {}
        link = kind(SERVER, port, 'evil.example', timeout=60, source_address=(self.address(), 0), **more)
        try:
            link.ehlo()
            if login:
                if port != 465:
                    link.starttls(context=TRUST_ALL)
                    link.ehlo()
                link.login(*login)
            return link.docmd('MAIL FROM:<%s>' % sender)[0], link.docmd('RCPT TO:<%s>' % to)[0]
        finally:
            link.close()


def basic(name, secret):
    return {'Authorization': 'Basic ' + base64.b64encode(('%s:%s' % (name, secret)).encode()).decode()}


def started(server, work, recovery):
    env = dict(os.environ, STALWART_RECOVERY_ADMIN='%s:%s' % (ADMIN, SECRET), STALWART_PUBLIC_URL='https://' + HOST)
    if recovery:
        env.update(STALWART_RECOVERY_MODE='1', STALWART_RECOVERY_MODE_PORT='8080')
    log = open(work / 'log', 'a')
    process = subprocess.Popen([server, '--config=%s' % (work / 'config.json')], env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
    for _ in range(240):
        if process.poll() is not None:
            break
        try:
            link = http.client.HTTPConnection('127.0.0.1', 8080, timeout=2)
            link.request('GET', '/healthz/live')
            if link.getresponse().status == 200:
                return process
        except OSError:
            pass
        time.sleep(0.25)
    process.kill()
    sys.exit('the server does not start: ' + (work / 'log').read_text()[-2000:])


def stopped(process):
    process.terminate()
    process.wait(timeout=60)


def set_up(args, work):
    subprocess.run(['openssl', 'req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-days', '9', '-keyout', str(work / 'key.pem'),
                    '-out', str(work / 'cert.pem'), '-subj', '/CN=' + HOST, '-addext', 'subjectAltName=DNS:' + HOST], check=True, stderr=subprocess.DEVNULL)
    (work / 'data').mkdir()
    (work / 'config.json').write_text(json.dumps({'@type': 'RocksDb', 'path': str(work / 'data')}))
    plan = (DATA / 'mail-server-plan.ndjson').read_text().replace('/etc/stalwart/tls/', str(work) + '/')
    plan += json.dumps({'@type': 'upsert', 'object': 'Account', 'matchOn': ['name', 'domainId'], 'value': {'usr-anna': {
        '@type': 'User', 'name': 'anna', 'domainId': '#dom', 'credentials': {'0': {'@type': 'Password', 'secret': PASSWORD}}}}}) + '\n'
    (work / 'plan.ndjson').write_text(plan)
    process = started(args.server, work, recovery=True)
    for file in (work / 'plan.ndjson', DATA / 'mail-server-doors.ndjson'):
        done = subprocess.run([args.cli, '--url', 'http://127.0.0.1:8080', '--user', ADMIN, '--password', SECRET, 'apply', '--file', str(file)], stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        if done.returncode != 0:
            stopped(process)
            sys.exit('%s was not applied: %s' % (file.name, done.stdout[-2000:]))
    stopped(process)
    return started(args.server, work, recovery=False)


def relay(bed):
    print('== may a stranger send through it?')
    foreign, third = 'a@evil.example', 'b@third.example'
    for port in (25, 587, 465):
        for sender, to in [(foreign, third), (USER, third), ('postmaster@' + DOMAIN, third), ('', third), (foreign, 'b%third.example@' + DOMAIN), (foreign, 'third.example!b@' + DOMAIN)]:
            mail, rcpt = bed.smtp(port, sender, to)
            bed.say(rcpt >= 500, 'port %d refuses <%s> to <%s> (%d, %d)' % (port, sender, to, mail, rcpt))
    for port in (587, 465):
        mail, rcpt = bed.smtp(port, foreign, USER)
        bed.say(mail >= 500, 'port %d takes nothing without a sign-in (%d)' % (port, mail))
        mail, rcpt = bed.smtp(port, 'ben@' + DOMAIN, third, (USER, PASSWORD))
        bed.say(mail >= 500, 'port %d: a mailbox does not send as another one (%d)' % (port, mail))
        mail, rcpt = bed.smtp(port, USER, third, (USER, PASSWORD))
        bed.say((mail, rcpt) == (250, 250), 'port %d: a mailbox that signed in sends to the world (%d, %d)' % (port, mail, rcpt))
    mail, rcpt = bed.smtp(25, foreign, USER)
    bed.say((mail, rcpt) == (250, 250), 'port 25 takes mail for a mailbox of ours (%d, %d)' % (mail, rcpt))


def administration(bed):
    print('== does the administration answer on the public ports?')
    for path in CLOSED:
        for tls in (True, False):
            status = bed.web(path, tls)[0]
            bed.say(status in (400, 404), '%s%s answers %d' % ('https' if tls else 'http ', path, status))
    for name in (ADMIN, ADMIN.upper(), ' ' + ADMIN + ' '):
        for path in ('/jmap/session', '/api/schema'):
            status = bed.web(path, headers=basic(name, SECRET))[0]
            bed.say(status == 404, 'the secret of the administrator (as "%s") opens nothing at %s (%d)' % (name, path, status))
    status = bed.web('/jmap/session', headers=basic(ADMIN, SECRET), loopback=True)[0]
    bed.say(status == 200, 'on the server itself the administrator gets in (%d)' % status)
    for path, wanted in OPEN.items():
        status = bed.web(path)[0]
        bed.say(status == wanted, 'mail programs still get https%s (%d)' % (path, status))
        bed.say(bed.web(path, tls=False)[0] == 404, 'and nothing at http%s, where a password could be read on the way' % path)
    config = bed.web('/mail/config-v1.1.xml')[2].lower()
    bed.say(b'imap' in config and b'password-cleartext' in config and b'oauth2' not in config, 'the set-up file for mail programs names the password and no other sign-in')


def sign_in_link(bed):
    print('== does a link of a stranger get a sign-in code? (asked on the server itself, where no path is closed)')

    def code(client, address):
        query = urllib.parse.urlencode({'response_type': 'code', 'client_id': client, 'redirect_uri': address, 'scope': 'openid', 'state': 's', 'code_challenge': 'E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM', 'code_challenge_method': 'S256'})
        status, _, said = bed.web('/api/auth', body={'type': 'authCode', 'accountName': USER, 'accountSecret': PASSWORD, 'query': query}, loopback=True)
        return status, said.decode(errors='replace')

    def registered(address):
        status, _, said = bed.web('/auth/register', body={'client_name': 'x', 'redirect_uris': [address], 'token_endpoint_auth_method': 'none'}, loopback=True)
        return status, json.loads(said).get('client_id', '')

    status, _ = registered(EVIL)
    bed.say(status == 400, 'a program with %s is not registered (%d)' % (EVIL, status))
    mine = 'http://127.0.0.1/cb'
    status, client = registered(mine)
    bed.say(status == 201 and bool(client), 'a program on the computer of the person is registered (%d)' % status)
    status, said = code(client, mine)
    bed.say('"consentRequired"' in said, 'at its own address the person is asked, so the question is put rightly (%d %s)' % (status, said[:60]))
    for name, who in [('that program', client), ('an unknown program', 'x'), ('no program', ''), ('a program at the foreign address', EVIL + 'client.json')]:
        for address in (EVIL, 'http://127.0.0.1@evil.example/', 'http://127.0.0.1.evil.example/cb'):
            status, said = code(who, address)
            bed.say('"type":"invalid"' in said and 'code=' not in said, '%s gets no code sent to %s (%d %s)' % (name, address, status, said[:90]))


def main():
    parser = argparse.ArgumentParser()
    for name in ('--server', '--cli', '--dir'):
        parser.add_argument(name, required=True, type=lambda text: str(pathlib.Path(text).resolve()))
    parser.add_argument('--inside', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.inside:
        pathlib.Path(args.dir).mkdir(parents=True)
        again = [sys.executable, '-I', str(pathlib.Path(__file__).resolve()), '--server', args.server, '--cli', args.cli, '--dir', args.dir, '--inside']
        return subprocess.run(['unshare', '-rn', '--kill-child', *again]).returncode
    for line in ['link set lo up', 'link add d0 type dummy'] + ['addr add 192.0.2.%d/24 dev d0' % n for n in range(1, 255)] + ['link set d0 up']:
        subprocess.run(['ip', *line.split()], check=True)
    bed, work = Bed(), pathlib.Path(args.dir)
    print(subprocess.run([args.server, '--version'], capture_output=True, text=True).stdout.strip(), os.uname().machine)
    process = set_up(args, work)
    try:
        relay(bed)
        administration(bed)
        sign_in_link(bed)
    finally:
        stopped(process)
    print('all good' if bed.wrong == 0 else '%d wrong' % bed.wrong)
    return 1 if bed.wrong else 0


if __name__ == '__main__':
    sys.exit(main())
