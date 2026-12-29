#!/usr/bin/env bash
# make-list.sh OUT_DIR SERIAL [HOLES_FILE]
#
# Writes OUT_DIR/stalwart/manifest, the list of the approved mail server (libs/workspace-core/src/stalwart_approved.rs says what is
# in it), from the build in OUT_DIR (build-community.sh). For each CPU the server is there twice: the project's own file at the
# project's address, then our Community build in our store. The project's hashes are the ones of
# libs/workspace-core/src/stalwart_files.rs, so the version must be the one that file names.
#   SERIAL      higher with every list (a date and a number: 2026122101)
#   HOLES_FILE  lines `hole ADVISORY low|medium|high|critical SINCE|- FIXED_IN`: holes found after the app was built
# Nothing is signed or uploaded here. The last lines say what is left to do.
set -euo pipefail
export LC_ALL=C
die() { printf 'make-list.sh: %s\n' "$*" >&2; exit 2; }
[ $# -ge 2 ] && [ $# -le 3 ] || die "usage: make-list.sh OUT_DIR SERIAL [HOLES_FILE]"
case "$2" in '' | 0* | *[!0-9]*) die "SERIAL is a number, higher with every list" ;; esac
[ "${#2}" -le 18 ] || die "the serial has more than 18 digits"
OUT="$(cd "$1" && pwd)"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
[ -f "$OUT/built.txt" ] || die "$OUT holds no build"
[ ! -e "$OUT/stalwart/manifest" ] || die "$OUT/stalwart/manifest is there already"
mkdir -p "$OUT/stalwart"
python3 -I - "$OUT" "$2" "${3:-}" "$HERE/../../workspace-core/src/stalwart_files.rs" "${AZLIN_MANIFEST_ISSUED:-$(date +%s)}" << 'PY'
import hashlib, os, re, shutil, sys
out, serial, holes, pins, issued = sys.argv[1:]
def stop(text): sys.exit('make-list.sh: ' + text)
built = dict(line.split(' ', 1) for line in open(os.path.join(out, 'built.txt')).read().splitlines() if not line.startswith('file '))
files = {name: (sha, int(size)) for _, name, sha, size in (line.split(' ') for line in open(os.path.join(out, 'built.txt')).read().splitlines() if line.startswith('file '))}
version, tool = built['version'], built['tool']
source = open(pins).read()
plan = open(os.path.join(os.path.dirname(pins), 'stalwart_plan.rs')).read()
for name, want in (('DEFAULT_STALWART', version), ('DEFAULT_CLI', tool)):
    if 'pub const %s: &str = "%s";' % (name, want) not in plan: stop('the app does not install %s: change %s and its hashes first' % (want, name))
official = {}
for program, triple, sha, size in re.findall(r'\(Program::(Server|Tool), \w+, "([a-z0-9_-]+)", "([0-9a-f]{64})", ([0-9_]+)\)', source):
    official[(program, triple)] = (sha, int(size.replace('_', '')))
store = 'https://tools.azlin.io/install/stalwart/'
upstream = 'https://github.com/stalwartlabs/'
lines = ['azlin-mail-server 1', 'program stalwart', 'serial ' + serial, 'issued ' + issued, 'version ' + version, 'tool ' + tool]
rows = []
for arch in ('x86_64', 'aarch64'):
    triple = arch + '-unknown-linux-musl'
    for kind, ending in (('server', 'tar.gz'), ('tool', 'tar.xz')):
        name = 'stalwart-%s-%s-linux' % (kind, arch)
        path = os.path.join(out, name + '.' + ending)
        sha, size = files[name + '.' + ending]
        data = open(path, 'rb').read()
        if hashlib.sha256(data).hexdigest() != sha or len(data) != size: stop(path + ' is not the file of built.txt')
        first_sha, first_size = official[(kind.capitalize(), triple)]
        if kind == 'server':
            lines.append('file server %s %s %d %sstalwart/releases/download/%s/stalwart-%s.tar.gz' % (triple, first_sha, first_size, upstream, version, triple))
            lines.append('file server %s %s %d %s%s' % (triple, sha, size, store, name))
        else:
            if (sha, size) != (first_sha, first_size): stop(path + ' is not the file the app knows')
            lines.append('file tool %s %s %d %scli/releases/download/%s/stalwart-cli-%s.tar.xz %s%s' % (triple, sha, size, upstream, tool, triple, store, name))
        shutil.copyfile(path, os.path.join(out, 'stalwart', name))
        rows.append(('%s-%s' % (kind, triple), name))
# The source of our build has a line too, because a signed text has to name every file of the store.
path = os.path.join(out, 'stalwart-source.tar.xz')
sha, size = files['stalwart-source.tar.xz']
data = open(path, 'rb').read()
if hashlib.sha256(data).hexdigest() != sha or len(data) != size: stop(path + ' is not the file of built.txt')
lines.append('source %s %d %sstalwart-source' % (sha, size, store))
shutil.copyfile(path, os.path.join(out, 'stalwart', 'stalwart-source'))
rows.append(('source', 'stalwart-source'))
if holes:
    number = r'[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}'
    for line in open(holes).read().splitlines():
        if not re.fullmatch(r'hole [A-Za-z0-9-]{1,40} (low|medium|high|critical) (-|%s) %s' % (number, number), line): stop('not a hole line: ' + line)
        lines.append(line)
with open(os.path.join(out, 'stalwart', 'manifest'), 'w') as f: f.write('\n'.join(lines) + '\n')
print('\n'.join(lines))
print('\nNothing is signed or uploaded yet. With the release key:')
print('  azlin_sign sign SECRET_FILE %s/stalwart/manifest %s/stalwart/manifest.sig' % (out, out))
print('Then upload these files of %s/stalwart as rows of the store, all or none:' % out)
for target, name in rows: print('  (stalwart, %s, %s)  %s' % (serial, target, name))
print('  (stalwart-install, %s, manifest) and (stalwart-install, %s, manifest.sig), last' % (serial, serial))
print('deploy the Worker (it learned the program and the names), and check:')
print('  curl -fsS %smanifest' % store)
PY
