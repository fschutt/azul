#!/usr/bin/env python3
"""Starts Radicale and Stalwart as CardDAV and CalDAV servers for the tests of libs/dav-core (feature `real-server`).
Everything lives under --dir and listens on 127.0.0.1 only (but see --allow-recovery); nothing is installed and nothing needs root.

    python3 scripts/ci/dav_server_setup.py --dir DIR [--only radicale|stalwart] [--allow-recovery]
    . DIR/dav-env.sh; cargo test -p azlin-dav-core --features real-server real_
    python3 scripts/ci/dav_server_setup.py --dir DIR --stop

Radicale runs twice: over HTTP, and over HTTPS with a certificate of its own (the TLS test). Its packages are wheels with
pinned hashes, read from the folder they are downloaded to. Stalwart is set up by scripts/ci/stalwart_setup.py, on ports of
its own. The users are t01..t20 with one password. DIR/dav-env.sh names the servers in AZDAV_SERVERS: `name url user password`,
one a line.
"""
import argparse
import hashlib
import os
import secrets
import signal
import ssl
import subprocess
import sys
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

HOST = '127.0.0.1'
RADICALE = 25232
RADICALE_TLS = 25233
STALWART_HTTP = 25280
PASSWORD = 'fixture-password'
USERS = ['t%02d' % n for n in range(1, 21)]

WHEELS = [
    ('https://files.pythonhosted.org/packages/cf/24/38465960490c84174dd6b6ad86c5b3181410a57d9fbb8818a3d2a16f3f12/radicale-3.9.3-py3-none-any.whl',
     '968c262fd82036da33667488e30aeb861dd80505429b40d10b384f07273aadc5'),
    ('https://files.pythonhosted.org/packages/07/6c/aa3f2f849e01cb6a001cd8554a88d4c77c5c1a31c95bdf1cf9301e6d9ef4/defusedxml-0.7.1-py2.py3-none-any.whl',
     'a352e7e428770286cc899e2542b6cdaedb2b4953ff269a210103ec58f6198a61'),
    ('https://files.pythonhosted.org/packages/3b/a4/ab6b7589382ca3df236e03faa71deac88cae040af60c071a78d254a62172/passlib-1.7.4-py2.py3-none-any.whl',
     'aa6bca462b8d8bda89c70b382f0c298a20b5560af6cbfa2dce410c0a2fb669f1'),
    ('https://files.pythonhosted.org/packages/68/20/6bba813bbd498c28edbbcf8253a6398cf4266ecf7bfa6129835c0a2bfbb1/vobject-0.9.9-py2.py3-none-any.whl',
     '0fbdb982065cf4d1843a5d5950c88510041c6de026bda49c3502721de1c6ac3d'),
    ('https://files.pythonhosted.org/packages/ec/57/56b9bcc3c9c6a792fcbaf139543cee77261f3651ca9da0c93f5c1221264b/python_dateutil-2.9.0.post0-py2.py3-none-any.whl',
     'a8b2bc7bffae282281c8140a97d3aa9c14da0b136dfe83f850eea9a5f7470427'),
    ('https://files.pythonhosted.org/packages/b7/ce/149a00dd41f10bc29e5921b496af8b574d8413afcd5e30dfa0ed46c2cc5e/six-1.17.0-py2.py3-none-any.whl',
     '4721f391ed90541fddacab5acf947aa0d3dc7d27b2e1e8eda2be8970586c3274'),
    ('https://files.pythonhosted.org/packages/81/c4/34e93fe5f5429d7570ec1fa436f1986fb1f00c3e0f43a589fe2bbcd22c3f/pytz-2025.2-py2.py3-none-any.whl',
     '5ddf76296dd8c44c26eb8f4b6f35488f3ccbf6fbbd7adee0b7262d43f0ec2f00'),
]


# The mail server's own release of the day the tests were written: the older ones have no Linux build any more (their files were taken
# down on 21 December 2026). Younger than 14 days: owner 2026-12-21, for this test server only.
STALWART = 'v1.3.2'
STALWART_SHA256 = {
    'stalwart-x86_64-unknown-linux-musl.tar.gz': '4013516dedf155dc5ca5d2e6e8c07fbd751211eea4d7ad0724417eacd5b04dd0',
    'stalwart-cli-x86_64-unknown-linux-musl.tar.xz': 'c8d7a0525b1e4ecb15554e4abaac9cd4c675cb71e046f2b8884091ea958e3827',
}


ALLOW_RECOVERY = False


def say(text):
    print(text, flush=True)


def wheel(work, url, wanted):
    """The wheel at `url`, checked against its hash: a zip Python reads modules from."""
    path = os.path.join(work, 'wheels', url.rsplit('/', 1)[1])
    if not os.path.exists(path):
        with urllib.request.urlopen(url, timeout=120) as response:
            data = response.read()
        with open(path, 'wb') as f:
            f.write(data)
    digest = hashlib.sha256(open(path, 'rb').read()).hexdigest()
    if digest != wanted:
        raise SystemExit('%s: the sha256 is %s, wanted %s' % (path, digest, wanted))
    # a package that opens files of its own cannot run from the zip
    folder = path[:-4]
    if not os.path.isdir(folder):
        import zipfile
        with zipfile.ZipFile(path) as z:
            z.extractall(folder)
    return folder


def certificate(work):
    cert, key = os.path.join(work, 'dav-cert.pem'), os.path.join(work, 'dav-key.pem')
    if not os.path.exists(cert):
        subprocess.run(['openssl', 'req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-keyout', key,
                        '-out', cert, '-days', '3', '-subj', '/CN=localhost', '-addext', 'subjectAltName=IP:127.0.0.1,DNS:localhost',
                        '-addext', 'basicConstraints=critical,CA:FALSE', '-addext', 'extendedKeyUsage=serverAuth'],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return cert, key


def wait_http(url, seconds=60):
    end = time.time() + seconds
    while time.time() < end:
        try:
            urllib.request.urlopen(url, timeout=2)
            return
        except urllib.error.HTTPError:
            return
        except OSError:
            time.sleep(0.3)
    raise SystemExit('nothing answers at %s' % url)


def radicale(work):
    os.makedirs(os.path.join(work, 'wheels'), exist_ok=True)
    folders = [wheel(work, url, digest) for url, digest in WHEELS]
    cert, key = certificate(work)
    users = os.path.join(work, 'radicale-users')
    with open(users, 'w') as f:
        for user in USERS:
            f.write('%s:%s\n' % (user, PASSWORD))
    lines = []
    for name, port, tls in (('radicale', RADICALE, False), ('radicale-tls', RADICALE_TLS, True)):
        config = os.path.join(work, name + '.conf')
        with open(config, 'w') as f:
            f.write('[server]\nhosts = %s:%d\nssl = %s\ncertificate = %s\nkey = %s\nmax_connections = 100\n' % (HOST, port, tls, cert, key))
            f.write('[auth]\ntype = htpasswd\nhtpasswd_filename = %s\nhtpasswd_encryption = plain\ndelay = 0\n' % users)
            f.write('[storage]\nfilesystem_folder = %s\n' % os.path.join(work, name + '-data'))
            f.write('[logging]\nlevel = warning\n')
        env = dict(os.environ, PYTHONPATH=os.pathsep.join(folders))
        log = open(os.path.join(work, name + '.log'), 'a')
        process = subprocess.Popen([sys.executable, '-m', 'radicale', '--config', config], cwd=work, env=env, stdin=subprocess.DEVNULL,
                                   stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        with open(os.path.join(work, name + '.pid'), 'w') as f:
            f.write(str(process.pid))
        if not tls:
            wait_http('http://%s:%d/' % (HOST, port))
        lines.append('%s %s://%s:%d/ %%s %s' % (name, 'https' if tls else 'http', HOST, port, PASSWORD))
    say('+ Radicale answers on %d and %d' % (RADICALE, RADICALE_TLS))
    return lines, cert


def stalwart(work):
    """Stalwart. Its plan is applied once, in the server's recovery mode, which listens on EVERY address of the computer: so only
    with --allow-recovery, behind a firewall or on a runner, and with an administrator's password made for the run. After that the
    prepared data are started as they are, and all listeners of the plan are on 127.0.0.1."""
    import stalwart_setup as setup
    setup.HTTP = STALWART_HTTP
    setup.PORTS = {name: 25300 + i for i, name in enumerate(setup.PORTS)}
    setup.ADMIN_PASSWORD = secrets.token_urlsafe(24)
    home = os.path.join(work, 'stalwart')
    os.makedirs(home, exist_ok=True)
    prepared = os.path.join(home, 'prepared')
    if os.path.exists(prepared):
        setup.start(home, open(prepared).read().strip(), recovery=False)
        wait_http('http://%s:%d/' % (HOST, STALWART_HTTP))
    elif not ALLOW_RECOVERY:
        raise SystemExit('Stalwart is not prepared in %s: see --allow-recovery' % home)
    else:
        checked = setup.checked_download

        def pinned_download(url, path):
            checked(url, path)
            name, digest = url.rsplit('/', 1)[1], hashlib.sha256(open(path, 'rb').read()).hexdigest()
            if digest != STALWART_SHA256.get(name):
                raise SystemExit('%s: the sha256 is %s, not the pinned one' % (name, digest))

        setup.checked_download = pinned_download
        sys.argv = ['stalwart_setup.py', '--dir', home, '--version', STALWART]
        setup.main()
        for folder, _, files in os.walk(os.path.join(home, 'bin')):
            if 'stalwart' in files:
                with open(prepared, 'w') as f:
                    f.write(os.path.join(folder, 'stalwart'))
    return ['stalwart http://%s:%d/ %%s@%s %s' % (HOST, STALWART_HTTP, setup.DOMAIN, setup.PASSWORD)]


def stop(work):
    for name in ('radicale.pid', 'radicale-tls.pid', os.path.join('stalwart', 'stalwart.pid')):
        path = os.path.join(work, name)
        if os.path.exists(path):
            try:
                os.kill(int(open(path).read()), signal.SIGTERM)
            except ProcessLookupError:
                pass
            os.remove(path)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--dir', required=True)
    ap.add_argument('--only', choices=['radicale', 'stalwart'])
    ap.add_argument('--stop', action='store_true')
    ap.add_argument('--allow-recovery', action='store_true', help='prepare Stalwart: for some seconds it listens on every address')
    args = ap.parse_args()
    global ALLOW_RECOVERY
    ALLOW_RECOVERY = args.allow_recovery
    work = os.path.abspath(args.dir)
    os.makedirs(work, exist_ok=True)
    stop(work)
    if args.stop:
        return 0
    lines, cert = [], ''
    if args.only != 'stalwart':
        lines, cert = radicale(work)
    if args.only != 'radicale':
        lines += stalwart(work)
    with open(os.path.join(work, 'dav-env.sh'), 'w') as f:
        f.write("export AZDAV_SERVERS='%s'\n" % '\n'.join(lines))
        f.write("export AZDAV_CA='%s'\n" % cert)
        # OpenSSL has the hybrid key exchanges from version 3.5 on
        f.write("export AZDAV_TLS='%s'\n" % ('hybrid' if ssl.OPENSSL_VERSION_INFO >= (3, 5) else 'classical'))
    say('DAV_READY')
    return 0


if __name__ == '__main__':
    sys.exit(main())
