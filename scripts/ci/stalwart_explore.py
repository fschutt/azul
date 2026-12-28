#!/usr/bin/env python3
"""What Stalwart 1.x says about a domain it signs for: the DKIM keys it made and the DNS records it expects.

AzWorkspace installs Stalwart on a server over SSH and publishes the DKIM records of the keys Stalwart itself made, so
the installer has to read them from the server. This job shows, on a runner, what the CLI answers (the shape of the
text the installer parses): the plan of the installer applied in recovery mode, then `query`, `get` and the help of
the CLI. Nothing is asserted; every answer is printed.

    python3 scripts/ci/stalwart_explore.py --dir DIR [--domain example.org] [--version v1.4.0]
"""
import argparse
import json
import os
import subprocess
import sys
import tarfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, '..', '..', 'apps', 'mail', 'scripts'))

import stalwart_setup as S  # noqa: E402


def say(text):
    print(text, flush=True)


def run(binary, *args):
    argv = [binary, '--url', 'http://127.0.0.1:%d' % S.HTTP, '--user', S.ADMIN, '--password', S.ADMIN_PASSWORD] + list(args)
    say('+ stalwart-cli ' + ' '.join(args))
    done = subprocess.run(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
    say(done.stdout[-6000:])
    say('(exit %d)' % done.returncode)
    return done


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--dir', required=True)
    ap.add_argument('--domain', default='example.org')
    ap.add_argument('--version', default=os.environ.get('STALWART_VERSION', S.VERSION))
    args = ap.parse_args()
    work = os.path.abspath(args.dir)
    os.makedirs(work, exist_ok=True)
    os.chmod(work, 0o755)

    tgz = os.path.join(work, 'stalwart.tar.gz')
    S.checked_download('https://github.com/stalwartlabs/stalwart/releases/download/%s/stalwart-%s-unknown-linux-musl.tar.gz' % (args.version, S.MACHINE), tgz, 'stalwart', args.version)
    with tarfile.open(tgz) as t:
        t.extractall(os.path.join(work, 'bin'))
    xz = os.path.join(work, 'stalwart-cli.tar.xz')
    S.checked_download('https://github.com/stalwartlabs/cli/releases/download/%s/stalwart-cli-%s-unknown-linux-musl.tar.xz' % (S.CLI_VERSION, S.MACHINE), xz, 'stalwart-cli', S.CLI_VERSION)
    with tarfile.open(xz) as t:
        t.extractall(os.path.join(work, 'bin'))
    binary = cli = None
    for folder, _, files in os.walk(os.path.join(work, 'bin')):
        for name in files:
            if name == 'stalwart':
                binary = os.path.join(folder, name)
            if name == 'stalwart-cli':
                cli = os.path.join(folder, name)
    os.chmod(binary, 0o755)
    os.chmod(cli, 0o755)
    say('+ %s' % subprocess.run([binary, '--version'], capture_output=True, text=True).stdout.strip())
    say('+ sha256 of the archives was checked against PINNED')

    os.makedirs(os.path.join(work, 'data'), exist_ok=True)
    with open(os.path.join(work, 'config.json'), 'w') as f:
        json.dump({'@type': 'RocksDb', 'path': os.path.join(work, 'data')}, f)
    from mail_server_setup import certificate
    cert, key, _ = certificate(work)

    process = S.start(work, binary, recovery=True)
    S.wait_port(S.HTTP, 120, 'in recovery mode')
    say('+ recovery mode is up')
    domain = args.domain
    plan = [
        {'@type': 'upsert', 'object': 'Domain', 'matchOn': ['name'], 'value': {'dom': {
            'name': domain,
            'certificateManagement': {'@type': 'Manual'},
            'dkimManagement': {'@type': 'Automatic'},
            'dnsManagement': {'@type': 'Manual'},
        }}},
        {'@type': 'create', 'object': 'Certificate', 'value': {'cert': {
            'certificate': {'@type': 'File', 'filePath': cert},
            'privateKey': {'@type': 'File', 'filePath': key},
        }}},
        {'@type': 'update', 'object': 'SystemSettings', 'value': {
            'defaultDomainId': '#dom', 'defaultHostname': 'mail.' + domain, 'defaultCertificateId': '#cert',
        }},
    ]
    path = os.path.join(work, 'plan.ndjson')
    with open(path, 'w') as f:
        for line in plan:
            f.write(json.dumps(line) + '\n')
    say('--- the plan, dry run and apply')
    run(cli, 'apply', '--file', path, '--dry-run')
    run(cli, 'apply', '--file', path)

    say('--- the schema: what describe says')
    listing = run(cli, 'describe')
    for obj in ('CertificateManagement', 'AcmeChallengeType', 'AcmeRenewBefore', 'UserRoles', 'DkimManagement', 'DnsManagement', 'NetworkListenerProtocol', 'Certificate', 'Credential', 'Password'):
        run(cli, 'describe', obj)
    run(cli, 'apply', '--help')
    run(cli, 'create', '--help')
    run(cli, 'snapshot', '--help')
    say('--- what the CLI knows')
    run(cli, '--help')
    run(cli, 'query', '--help')
    run(cli, 'get', '--help')
    done = run(cli, 'query', 'Domain')
    run(cli, 'query', 'DkimSignature')
    ids = []
    for token in done.stdout.replace('"', ' ').replace(',', ' ').split():
        if len(token) <= 8 and token.isalnum() and token.lower() == token:
            ids.append(token)
    for ident in ids[:3]:
        run(cli, 'get', 'Domain', ident)
        run(cli, 'query', 'DkimSignature', '--where', 'domainId=%s' % ident)
    run(cli, 'query', 'DkimSignature', '--json')
    run(cli, 'query', 'Domain', '--json')
    S.stop(process)

    say('--- normal mode, the same questions again (does the server make its keys only now?)')
    process = S.start(work, binary, recovery=False)
    try:
        S.wait_port(S.HTTP, 60, '(http)')
    except SystemExit:
        say(S.read_log(work))
    keys = run(cli, 'query', 'DkimSignature', '--json')
    run(cli, 'query', 'DkimSignature', '--json', '--fields', 'selector,publicKey,stage')
    run(cli, 'query', 'Domain', '--json')
    for ident in ids[:1]:
        run(cli, 'get', 'Domain', ident, '--json', '--fields', 'dnsZoneFile')
        run(cli, 'get', 'Domain', ident)
    key_ids = []
    for token in keys.stdout.replace('"', ' ').replace(',', ' ').replace('[', ' ').replace(']', ' ').replace('{', ' ').replace('}', ' ').replace(':', ' ').split():
        if len(token) == 12 and token.isalnum() and token.lower() == token:
            key_ids.append(token)
    for ident in key_ids[:2]:
        run(cli, 'get', 'DkimSignature', ident, '--json')
    run(cli, 'query', 'Account', '--json')
    say('+ environment variables instead of arguments: STALWART_URL, STALWART_USER, STALWART_PASSWORD')
    env = dict(os.environ, STALWART_URL='http://127.0.0.1:%d' % S.HTTP, STALWART_USER=S.ADMIN, STALWART_PASSWORD=S.ADMIN_PASSWORD)
    done = subprocess.run([cli, 'query', 'DkimSignature'], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=60)
    say(done.stdout[-2000:])
    say('(exit %d)' % done.returncode)
    for url in ('/healthz/live', '/healthz/ready'):
        try:
            import urllib.request
            with urllib.request.urlopen('http://127.0.0.1:%d%s' % (S.HTTP, url), timeout=10) as response:
                say('+ GET %s -> %d' % (url, response.status))
        except Exception as e:  # noqa: BLE001 (a probe: say what it got)
            say('+ GET %s -> %s' % (url, e))
    S.stop(process)
    say(S.read_log(work))
    say('EXPLORE_DONE')
    return 0


if __name__ == '__main__':
    sys.exit(main())
