#!/usr/bin/env python3
"""Starts the servers of the real-server mail job (scripts/ci/mail_server_job.sh) on a CI runner and
fills the fixture mailboxes: Dovecot (IMAP: plain on 1143, implicit TLS on 1993; POP3: plain on 1110 with STLS,
implicit TLS on 1995) and an aiosmtpd
submission server (STARTTLS on 2525, implicit TLS on 2465). Everything lives under --dir; nothing
of the machine's own mail setup is touched.

    python3 scripts/ci/mail_server_setup.py --dir DIR

Users t01..t24 (password `fixture-password`, a fake one): t01..t12 hold the fixture mailbox
(mail_fixture.py), t13 the fixture with a 9 MB message, t20 an INBOX of 2000 messages, the rest are
empty. Each test uses a user of its own, so tests change their mailbox without meeting each other.
Writes DIR/env.sh (the variables the tests read) and DIR/expect.json (what each fixture message
should look like).
"""
import argparse
import imaplib
import json
import os
import shutil
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, '..', '..'))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(REPO, 'examples', 'azul-mail', 'scripts'))

import mail_fixture  # noqa: E402
from imap_server import encode_mutf7  # noqa: E402

PASSWORD = 'fixture-password'
IMAP_PLAIN = 1143
IMAP_TLS = 1993
POP3_PLAIN = 1110
POP3_TLS = 1995
SMTP_STARTTLS = 2525
SMTP_TLS = 2465
USERS = ['t%02d' % n for n in range(1, 25)]
# t21..t24 hold the fixture too: the POP3 tests read it (POP3 cannot file mail, so the mail is there before).
FULL = USERS[:12] + USERS[20:24]
HUGE = 't13'
BULK = 't20'
BULK_COUNT = 2000


def run(argv, **kw):
    print('+ ' + ' '.join(argv), flush=True)
    return subprocess.run(argv, check=True, **kw)


def wait_port(port, seconds=30):
    end = time.time() + seconds
    while time.time() < end:
        try:
            with socket.create_connection(('127.0.0.1', port), timeout=1):
                return
        except OSError:
            time.sleep(0.2)
    raise SystemExit('nothing listens on port %d' % port)


def certificate(work):
    cert, key = os.path.join(work, 'cert.pem'), os.path.join(work, 'key.pem')
    run(['openssl', 'req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1',
         '-nodes', '-keyout', key, '-out', cert, '-days', '2', '-subj', '/CN=localhost',
         '-addext', 'subjectAltName=IP:127.0.0.1,DNS:localhost',
         '-addext', 'basicConstraints=critical,CA:FALSE',
         '-addext', 'keyUsage=critical,digitalSignature',
         '-addext', 'extendedKeyUsage=serverAuth'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    dh = os.path.join(work, 'dh.pem')
    run(['openssl', 'dhparam', '-dsaparam', '-out', dh, '2048'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return cert, key, dh


def dovecot_conf(work, cert, key, dh):
    uid, gid = os.getuid(), os.getgid()
    with open(os.path.join(work, 'users'), 'w') as f:
        for user in USERS:
            f.write('%s:{PLAIN}%s\n' % (user, PASSWORD))
    for sub in ('run', 'state', 'mail', 'home'):
        os.makedirs(os.path.join(work, sub), exist_ok=True)
    conf = os.path.join(work, 'dovecot.conf')
    with open(conf, 'w') as f:
        f.write(f'''base_dir = {work}/run
state_dir = {work}/state
log_path = {work}/dovecot.log
info_log_path = {work}/dovecot.log
protocols = imap pop3
listen = 127.0.0.1
mail_uid = {uid}
mail_gid = {gid}
first_valid_uid = 1
mail_location = maildir:{work}/mail/%u:LAYOUT=fs
disable_plaintext_auth = no
auth_mechanisms = plain login
ssl = yes
ssl_cert = <{cert}
ssl_key = <{key}
ssl_dh = <{dh}
passdb {{
  driver = passwd-file
  args = scheme=PLAIN username_format=%u {work}/users
}}
userdb {{
  driver = static
  args = uid={uid} gid={gid} home={work}/home/%u
}}
service imap-login {{
  inet_listener imap {{
    port = {IMAP_PLAIN}
  }}
  inet_listener imaps {{
    port = {IMAP_TLS}
    ssl = yes
  }}
}}
service pop3-login {{
  inet_listener pop3 {{
    port = {POP3_PLAIN}
  }}
  inet_listener pop3s {{
    port = {POP3_TLS}
    ssl = yes
  }}
}}
namespace inbox {{
  inbox = yes
  separator = /
  mailbox Drafts {{
    special_use = \\Drafts
  }}
  mailbox Sent {{
    special_use = \\Sent
  }}
  mailbox Junk {{
    special_use = \\Junk
  }}
  mailbox Trash {{
    special_use = \\Trash
  }}
  mailbox Archive {{
    special_use = \\Archive
  }}
}}
''')
    return conf


def wait_login(user, seconds=30):
    """Waits until `user` can sign in (the auth service starts a moment after the listeners)."""
    end = time.time() + seconds
    while True:
        try:
            imap = imaplib.IMAP4('127.0.0.1', IMAP_PLAIN)
            imap.login(user, PASSWORD)
            imap.logout()
            return
        except (imaplib.IMAP4.error, OSError) as e:
            if time.time() > end:
                raise SystemExit('%s cannot sign in: %s' % (user, e))
            time.sleep(1)


def file_mail(user, folders, items):
    """Creates `folders` and files `items` (folder, flags, date, bytes) in the user's mailbox."""
    imap = imaplib.IMAP4('127.0.0.1', IMAP_PLAIN)
    imap.login(user, PASSWORD)
    for name, _ in folders:
        status, data = imap.create(encode_mutf7(name))
        if status != 'OK':
            raise SystemExit('CREATE %r for %s: %s %s' % (name, user, status, data))
    for folder, flags, when, data in items:
        flag_text = '(%s)' % ' '.join(flags) if flags else None
        status, answer = imap.append(encode_mutf7(folder), flag_text, imaplib.Time2Internaldate(when), data)
        if status != 'OK':
            raise SystemExit('APPEND to %r for %s: %s %s' % (folder, user, status, answer))
    imap.logout()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--dir', required=True)
    args = ap.parse_args()
    work = os.path.abspath(args.dir)
    os.makedirs(work, exist_ok=True)
    # mktemp makes a folder only its owner can enter; Dovecot's login and auth processes run as
    # users of their own and must read the users file and the certificate in it.
    os.chmod(work, 0o755)
    cert, key, dh = certificate(work)
    conf = dovecot_conf(work, cert, key, dh)
    # Dovecot's master must start as root; its processes run as this user (mail_uid). Its output goes to
    # a file: a daemon that held the pipe of this script's output open would keep the CI step from ending.
    started = os.path.join(work, 'dovecot-start.log')
    with open(started, 'w') as log:
        code = subprocess.call(['sudo', 'dovecot', '-c', conf], stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
    print(open(started).read(), end='')
    if code != 0:
        raise SystemExit('dovecot did not start (exit %d)' % code)
    wait_port(IMAP_PLAIN)
    wait_port(IMAP_TLS)
    wait_port(POP3_PLAIN)
    wait_port(POP3_TLS)
    wait_login('t01')

    small = mail_fixture.messages()
    for user in FULL:
        file_mail(user, mail_fixture.FOLDERS, small)
    file_mail(HUGE, mail_fixture.FOLDERS, mail_fixture.messages(huge=True))
    file_mail(BULK, [], mail_fixture.many(BULK_COUNT))
    with open(os.path.join(work, 'expect.json'), 'w') as f:
        json.dump(mail_fixture.EXPECT, f, indent=1, ensure_ascii=False)

    out = os.path.join(work, 'smtp-out')
    smtp = subprocess.Popen(
        [sys.executable, os.path.join(HERE, 'smtp_test_server.py'), '--out', out, '--cert', cert, '--key', key,
         '--user', 't01', '--password', PASSWORD, '--starttls-port', str(SMTP_STARTTLS), '--tls-port', str(SMTP_TLS)],
        stdin=subprocess.DEVNULL, stdout=open(os.path.join(work, 'smtp.log'), 'w'), stderr=subprocess.STDOUT,
        start_new_session=True)
    wait_port(SMTP_STARTTLS)
    wait_port(SMTP_TLS)
    with open(os.path.join(work, 'smtp.pid'), 'w') as f:
        f.write(str(smtp.pid))
    with open(os.path.join(work, 'env.sh'), 'w') as f:
        f.write(f'''export AZMAIL_REAL_HOST=127.0.0.1
export AZMAIL_REAL_IMAP_PLAIN_PORT={IMAP_PLAIN}
export AZMAIL_REAL_IMAP_TLS_PORT={IMAP_TLS}
export AZMAIL_REAL_POP3_PLAIN_PORT={POP3_PLAIN}
export AZMAIL_REAL_POP3_TLS_PORT={POP3_TLS}
export AZMAIL_REAL_SMTP_STARTTLS_PORT={SMTP_STARTTLS}
export AZMAIL_REAL_SMTP_TLS_PORT={SMTP_TLS}
export AZMAIL_REAL_CA={cert}
export AZMAIL_REAL_PASSWORD={PASSWORD}
export AZMAIL_REAL_SMTP_USER=t01
export AZMAIL_REAL_SMTP_OUT={out}
export AZMAIL_REAL_EXPECT={work}/expect.json
export AZMAIL_REAL_BULK={BULK_COUNT}
''')
    print('MAIL_SERVERS_READY', flush=True)
    return 0


if __name__ == '__main__':
    sys.exit(main())
