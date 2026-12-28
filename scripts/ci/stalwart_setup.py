#!/usr/bin/env python3
"""Starts Stalwart (the mail server of the self-hosted setup: IMAP, POP3, SMTP submission and JMAP in one
binary) on a CI runner, with users t01..t26 and the fixture's Inbox, for the real-server mail job
(scripts/ci/mail_server_job.sh). Everything lives under --dir; high ports on 127.0.0.1; nothing of the machine's
own mail setup is touched.

    python3 scripts/ci/stalwart_setup.py --dir DIR [--version v1.4.0] [--cert CERT --key KEY]

Stalwart 1.x keeps every setting as an object it serves over JMAP (the management API), and its config.json holds
only the data store. So the steps are: download the server and its CLI (checked against the hashes in PINNED); start
the server in recovery mode with a fixed administrator; apply one plan (the domain, the users, the certificate, the
listeners, the plain text sign-in on IMAP, no bans or rate limits for a test run) with `stalwart-cli apply`;
restart the server in normal mode; wait for the ports; file the fixture's Inbox in every user's mailbox over IMAP.

The user name at Stalwart is the full address (t01@example.org). Writes DIR/stalwart-env.sh (the variables the
tests read) and prints STALWART_READY at the end. Every step prints what it did; a step that fails prints the
server's log, so a wrong field name in the plan is read from the run.
"""
import argparse
import hashlib
import imaplib
import json
import os
import platform
import socket
import subprocess
import sys
import tarfile
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, '..', '..'))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(REPO, 'apps', 'mail', 'scripts'))

import mail_fixture  # noqa: E402
from imap_server import encode_mutf7  # noqa: E402

DOMAIN = 'example.org'
PASSWORD = 'fixture-password'
ADMIN = 'admin'
ADMIN_PASSWORD = 'admin-test-password-0001'
USERS = ['t%02d' % n for n in range(1, 27)]
HTTP = 8080
PORTS = {
    'smtp': 3025,
    'submission': 3587,
    'submissions': 3465,
    'imap': 3143,
    'imaps': 3993,
    'pop3': 3110,
    'pop3s': 3995,
    'sieve': 4190,
}
VERSION = 'v1.4.0'
CLI_VERSION = 'v2.0.1'
# The SHA-256 of the files for the processor of this machine: the same ones as libs/workspace-core/src/stalwart_files.rs (a test there
# reads this file). A version that is not here is not started.
MACHINE = {'x86_64': 'x86_64', 'aarch64': 'aarch64', 'arm64': 'aarch64'}.get(platform.machine(), platform.machine())
PINNED = {
    ('stalwart', 'v1.4.0', 'x86_64'): 'bd044583a66aedfeb5ca833841f3b814b0cec942f32d7351669ec65d5d3f5ba3',
    ('stalwart', 'v1.4.0', 'aarch64'): '5ecca4e9198e5ff8c98e53d019fd5847da133f4db73c649b59dc2a78c62b6f41',
    ('stalwart-cli', 'v2.0.1', 'x86_64'): 'c8d7a0525b1e4ecb15554e4abaac9cd4c675cb71e046f2b8884091ea958e3827',
    ('stalwart-cli', 'v2.0.1', 'aarch64'): '50ed6fb74fccd97d42d0c0c18921b9fc2b7ea87eb33f494d2a8263ac74d3d4f7',
}


def say(text):
    print(text, flush=True)


def download(url, path):
    say('+ download %s' % url)
    with urllib.request.urlopen(url, timeout=120) as response, open(path, 'wb') as out:
        while True:
            chunk = response.read(1 << 20)
            if not chunk:
                break
            out.write(chunk)


def checked_download(url, path, program, version):
    """Downloads `url` and compares it with the hash of PINNED."""
    wanted = PINNED.get((program, version, MACHINE))
    if wanted is None:
        raise SystemExit('%s %s for %s has no hash in PINNED of %s' % (program, version, MACHINE, __file__))
    download(url, path)
    digest = hashlib.sha256()
    with open(path, 'rb') as f:
        for block in iter(lambda: f.read(1 << 20), b''):
            digest.update(block)
    if digest.hexdigest() != wanted:
        raise SystemExit('%s: the sha256 is %s, wanted %s' % (path, digest.hexdigest(), wanted))


def wait_port(port, seconds=90, what=''):
    end = time.time() + seconds
    while time.time() < end:
        try:
            with socket.create_connection(('127.0.0.1', port), timeout=1):
                return
        except OSError:
            time.sleep(0.5)
    raise SystemExit('nothing listens on port %d %s' % (port, what))


def read_log(work):
    path = os.path.join(work, 'stalwart.log')
    return open(path, errors='replace').read()[-6000:] if os.path.exists(path) else '(no log)'


def start(work, binary, recovery):
    env = dict(os.environ)
    env['STALWART_RECOVERY_ADMIN'] = '%s:%s' % (ADMIN, ADMIN_PASSWORD)
    # The public address the JMAP session names for the API, uploads and downloads.
    env['STALWART_PUBLIC_URL'] = 'http://127.0.0.1:%d' % HTTP
    if recovery:
        env['STALWART_RECOVERY_MODE'] = '1'
        env['STALWART_RECOVERY_MODE_PORT'] = str(HTTP)
    log = open(os.path.join(work, 'stalwart.log'), 'a')
    process = subprocess.Popen(
        [binary, '--config=%s' % os.path.join(work, 'config.json')],
        stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, env=env, start_new_session=True)
    with open(os.path.join(work, 'stalwart.pid'), 'w') as f:
        f.write(str(process.pid))
    return process


def stop(process):
    process.terminate()
    try:
        process.wait(timeout=30)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def plan(work, cert, key):
    """The plan: one JSON object per line."""
    lines = [
        {'@type': 'upsert', 'object': 'Domain', 'matchOn': ['name'], 'value': {'dom': {
            'name': DOMAIN,
            'certificateManagement': {'@type': 'Manual'},
            'dkimManagement': {'@type': 'Manual'},
            'dnsManagement': {'@type': 'Manual'},
        }}},
        {'@type': 'create', 'object': 'Certificate', 'value': {'cert': {
            'certificate': {'@type': 'File', 'filePath': cert},
            'privateKey': {'@type': 'File', 'filePath': key},
        }}},
        {'@type': 'update', 'object': 'SystemSettings', 'value': {
            'defaultDomainId': '#dom',
            'defaultHostname': 'mail.' + DOMAIN,
            'defaultCertificateId': '#cert',
        }},
        # A test run signs in wrongly on purpose: no ban, no rate limit.
        {'@type': 'update', 'object': 'Security', 'value': {
            'authBanRate': None, 'abuseBanRate': None, 'loiterBanRate': None, 'scanBanRate': None,
        }},
        {'@type': 'update', 'object': 'Authentication', 'value': {
            'minPasswordLength': 1, 'minPasswordStrength': 'zero',
        }},
        {'@type': 'update', 'object': 'Imap', 'value': {'allowPlainTextAuth': True}},
    ]
    for user in USERS:
        lines.append({'@type': 'upsert', 'object': 'Account', 'matchOn': ['name'], 'value': {'usr-' + user: {
            '@type': 'User', 'name': user, 'domainId': '#dom',
            'credentials': {'0': {'@type': 'Password', 'secret': PASSWORD}},
        }}})
    listeners = {
        'smtp': ('smtp', False),
        'submission': ('smtp', False),
        'submissions': ('smtp', True),
        'imap': ('imap', False),
        'imaps': ('imap', True),
        'pop3': ('pop3', False),
        'pop3s': ('pop3', True),
        'sieve': ('manageSieve', False),
    }
    for name, (protocol, implicit) in listeners.items():
        lines.append({'@type': 'create', 'object': 'NetworkListener', 'value': {'ln-' + name: {
            'name': name, 'protocol': protocol, 'bind': {'127.0.0.1:%d' % PORTS[name]: True}, 'implicitTls': implicit,
        }}})
    lines.append({'@type': 'create', 'object': 'NetworkListener', 'value': {'ln-http': {
        'name': 'http', 'protocol': 'http', 'bind': {'127.0.0.1:%d' % HTTP: True}, 'implicitTls': False,
    }}})
    path = os.path.join(work, 'plan.ndjson')
    with open(path, 'w') as f:
        for line in lines:
            f.write(json.dumps(line) + '\n')
    return path


def cli(binary, *args):
    argv = [binary, '--url', 'http://127.0.0.1:%d' % HTTP, '--user', ADMIN, '--password', ADMIN_PASSWORD] + list(args)
    say('+ ' + ' '.join(a if a != ADMIN_PASSWORD else '***' for a in argv))
    return subprocess.run(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=300)


def file_mail(user, items):
    """Files `items` (folder, flags, date, bytes) in the user's mailbox, over the plain IMAP port."""
    imap = imaplib.IMAP4('127.0.0.1', PORTS['imap'])
    imap.login('%s@%s' % (user, DOMAIN), PASSWORD)
    for folder, flags, when, data in items:
        flag_text = '(%s)' % ' '.join(flags) if flags else None
        status, answer = imap.append(encode_mutf7(folder), flag_text, imaplib.Time2Internaldate(when), data)
        if status != 'OK':
            raise SystemExit('APPEND to %r for %s: %s %s' % (folder, user, status, answer))
    imap.logout()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--dir', required=True)
    ap.add_argument('--version', default=os.environ.get('STALWART_VERSION', VERSION))
    ap.add_argument('--cert')
    ap.add_argument('--key')
    args = ap.parse_args()
    work = os.path.abspath(args.dir)
    os.makedirs(work, exist_ok=True)
    os.chmod(work, 0o755)
    cert = args.cert or os.path.join(work, 'cert.pem')
    key = args.key or os.path.join(work, 'key.pem')
    if not os.path.exists(cert):
        from mail_server_setup import certificate
        cert, key, _ = certificate(work)
    # The certificate names the host the tests connect to.
    say('+ certificate %s' % cert)

    # 1. The server and its CLI.
    tgz = os.path.join(work, 'stalwart.tar.gz')
    checked_download('https://github.com/stalwartlabs/stalwart/releases/download/%s/stalwart-%s-unknown-linux-musl.tar.gz' % (args.version, MACHINE), tgz, 'stalwart', args.version)
    with tarfile.open(tgz) as t:
        t.extractall(os.path.join(work, 'bin'))
    xz = os.path.join(work, 'stalwart-cli.tar.xz')
    checked_download('https://github.com/stalwartlabs/cli/releases/download/%s/stalwart-cli-%s-unknown-linux-musl.tar.xz' % (CLI_VERSION, MACHINE), xz, 'stalwart-cli', CLI_VERSION)
    with tarfile.open(xz) as t:
        t.extractall(os.path.join(work, 'bin'))
    binary = None
    cli_binary = None
    for folder, _, files in os.walk(os.path.join(work, 'bin')):
        for name in files:
            if name == 'stalwart':
                binary = os.path.join(folder, name)
            if name == 'stalwart-cli':
                cli_binary = os.path.join(folder, name)
    if not binary or not cli_binary:
        raise SystemExit('the archives hold no stalwart and stalwart-cli: %s' % sorted(os.listdir(os.path.join(work, 'bin'))))
    os.chmod(binary, 0o755)
    os.chmod(cli_binary, 0o755)
    say('+ %s' % subprocess.run([binary, '--version'], capture_output=True, text=True).stdout.strip())

    # 2. Recovery mode, the plan.
    os.makedirs(os.path.join(work, 'data'), exist_ok=True)
    with open(os.path.join(work, 'config.json'), 'w') as f:
        json.dump({'@type': 'RocksDb', 'path': os.path.join(work, 'data')}, f)
    process = start(work, binary, recovery=True)
    try:
        wait_port(HTTP, 120, 'in recovery mode')
    except SystemExit:
        say(read_log(work))
        raise
    say('+ the server is up in recovery mode')
    for url in ('/healthz/live', '/.well-known/jmap', '/jmap/session'):
        try:
            request = urllib.request.Request('http://127.0.0.1:%d%s' % (HTTP, url))
            import base64
            request.add_header('Authorization', 'Basic ' + base64.b64encode(('%s:%s' % (ADMIN, ADMIN_PASSWORD)).encode()).decode())
            with urllib.request.urlopen(request, timeout=10) as response:
                say('+ GET %s -> %d %s' % (url, response.status, response.read(1500).decode(errors='replace')))
        except Exception as e:  # noqa: BLE001 (a probe: say what it got)
            say('+ GET %s -> %s' % (url, e))
    path = plan(work, cert, key)
    dry = cli(cli_binary, 'apply', '--file', path, '--dry-run')
    say(dry.stdout[-4000:])
    applied = cli(cli_binary, 'apply', '--file', path)
    say(applied.stdout[-4000:])
    if applied.returncode != 0:
        say(read_log(work))
        raise SystemExit('the plan was not applied (exit %d)' % applied.returncode)
    stop(process)

    # 3. Normal mode; the listeners of the plan.
    process = start(work, binary, recovery=False)
    try:
        for name in ('imap', 'imaps', 'pop3', 'pop3s', 'submission', 'submissions', 'smtp'):
            wait_port(PORTS[name], 120, '(%s)' % name)
        wait_port(HTTP, 60, '(http)')
    except SystemExit:
        say(read_log(work))
        raise
    say('+ every listener is up')

    # 4. The fixture's Inbox in every mailbox.
    inbox = [m for m in mail_fixture.messages() if m[0] == 'INBOX']
    for user in USERS:
        file_mail(user, inbox)
    say('+ %d messages in each of %d mailboxes' % (len(inbox), len(USERS)))

    with open(os.path.join(work, 'stalwart-env.sh'), 'w') as f:
        f.write('''export AZMAIL_STALWART_HOST=127.0.0.1
export AZMAIL_STALWART_DOMAIN=%(domain)s
export AZMAIL_STALWART_PASSWORD=%(password)s
export AZMAIL_STALWART_IMAP_PLAIN_PORT=%(imap)d
export AZMAIL_STALWART_IMAP_TLS_PORT=%(imaps)d
export AZMAIL_STALWART_POP3_PLAIN_PORT=%(pop3)d
export AZMAIL_STALWART_POP3_TLS_PORT=%(pop3s)d
export AZMAIL_STALWART_SUBMISSION_PORT=%(submission)d
export AZMAIL_STALWART_SUBMISSIONS_PORT=%(submissions)d
export AZMAIL_STALWART_SMTP_PORT=%(smtp)d
export AZMAIL_STALWART_SIEVE_PORT=%(sieve)d
export AZMAIL_STALWART_HTTP_PORT=%(http)d
export AZMAIL_STALWART_CA=%(cert)s
export AZMAIL_STALWART_INBOX=%(inbox)d
''' % dict(PORTS, domain=DOMAIN, password=PASSWORD, http=HTTP, cert=cert, inbox=len(inbox)))
    say('STALWART_READY')
    return 0


if __name__ == '__main__':
    sys.exit(main())
