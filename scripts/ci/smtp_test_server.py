#!/usr/bin/env python3
"""An SMTP submission server for the real-server mail job: aiosmtpd (an independent implementation,
not AzMail's own sink) with a self-signed certificate.

    python3 smtp_test_server.py --out DIR --cert C --key K --user U --password P
        [--starttls-port 2525] [--tls-port 2465]

Two listeners on 127.0.0.1: submission with STARTTLS required (RFC 6409) and with TLS from the first
byte (RFC 8314). Both want AUTH (PLAIN or LOGIN) over the encrypted connection and accept exactly
one user. A mail is kept as `DIR/<n>.eml` (the bytes after DATA, as the client sent them) with its
envelope in `DIR/<n>.json`. A recipient `nobody@example.net` is refused with 550. The line
`SMTP_SERVER_READY` goes to stdout when both listen.
"""
import argparse
import itertools
import json
import os
import ssl
import sys
import time

from aiosmtpd.controller import Controller
from aiosmtpd.smtp import AuthResult, LoginPassword


class Keep:
    def __init__(self, out):
        self.out = out
        self.counter = itertools.count(1)

    async def handle_RCPT(self, server, session, envelope, address, rcpt_options):
        if address.lower() == 'nobody@example.net':
            return '550 5.1.1 no such user here'
        envelope.rcpt_tos.append(address)
        return '250 OK'

    async def handle_DATA(self, server, session, envelope):
        n = next(self.counter)
        with open(os.path.join(self.out, '%d.eml' % n), 'wb') as f:
            f.write(envelope.original_content)
        with open(os.path.join(self.out, '%d.json' % n), 'w') as f:
            json.dump({'from': envelope.mail_from, 'to': envelope.rcpt_tos,
                       'tls': session.ssl is not None, 'authenticated': session.authenticated}, f)
        return '250 2.0.0 stored'


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--out', required=True)
    ap.add_argument('--cert', required=True)
    ap.add_argument('--key', required=True)
    ap.add_argument('--user', required=True)
    ap.add_argument('--password', required=True)
    ap.add_argument('--starttls-port', type=int, default=2525)
    ap.add_argument('--tls-port', type=int, default=2465)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(args.cert, args.key)

    def authenticate(server, session, envelope, mechanism, auth_data):
        if (isinstance(auth_data, LoginPassword)
                and auth_data.login == args.user.encode()
                and auth_data.password == args.password.encode()):
            return AuthResult(success=True)
        return AuthResult(success=False, handled=False)

    keep = Keep(args.out)
    starttls = Controller(keep, hostname='127.0.0.1', port=args.starttls_port, tls_context=context,
                          require_starttls=True, authenticator=authenticate, auth_required=True,
                          auth_require_tls=True, auth_exclude_mechanism=['XOAUTH2'])
    implicit = Controller(keep, hostname='127.0.0.1', port=args.tls_port, ssl_context=context,
                          authenticator=authenticate, auth_required=True, auth_require_tls=False,
                          auth_exclude_mechanism=['XOAUTH2'])
    starttls.start()
    implicit.start()
    print('SMTP_SERVER_READY', flush=True)
    try:
        while True:
            time.sleep(1)
    except KeyboardInterrupt:
        pass
    finally:
        starttls.stop()
        implicit.stop()
    return 0


if __name__ == '__main__':
    sys.exit(main())
