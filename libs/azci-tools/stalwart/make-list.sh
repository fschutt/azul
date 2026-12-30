#!/usr/bin/env bash
# make-list.sh OUT_DIR SERIAL [HOLES_FILE]
#
# Writes OUT_DIR/stalwart/manifest, the list of the approved mail server (libs/workspace-core/src/stalwart_approved.rs says what is
# in it), from the build in OUT_DIR (build-community.sh): our Community build for each CPU, and its source, all in our store.
# The version must be the one the app installs (libs/workspace-core/src/stalwart_plan.rs). The app knows the project's own files of
# that version itself and tries them after ours.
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
python3 -I - "$OUT" "$2" "${3:-}" "$HERE/../../workspace-core/src/stalwart_plan.rs" "${AZLIN_MANIFEST_ISSUED:-$(date +%s)}" << 'PY'
import hashlib, os, re, shutil, sys
out, serial, holes, plan, issued = sys.argv[1:]
def stop(text): sys.exit('make-list.sh: ' + text)
built = dict(line.split(' ', 1) for line in open(os.path.join(out, 'built.txt')).read().splitlines() if not line.startswith('file '))
files = {name: (sha, int(size)) for _, name, sha, size in (line.split(' ') for line in open(os.path.join(out, 'built.txt')).read().splitlines() if line.startswith('file '))}
version = built['version']
if 'pub const DEFAULT_STALWART: &str = "%s";' % version not in open(plan).read(): stop('the app does not install %s: change DEFAULT_STALWART and its hashes first' % version)
store = 'https://tools.azlin.io/install/stalwart/'
lines = ['azlin-mail-server 1', 'program stalwart', 'serial ' + serial, 'issued ' + issued, 'version ' + version]
rows = []
def put(file, target, kind):
    """Copies one file of the build under its name in the store and writes its line. The file has to be the one of built.txt."""
    path, name = os.path.join(out, file), file.split('.tar.')[0]
    sha, size = files[file]
    data = open(path, 'rb').read()
    if hashlib.sha256(data).hexdigest() != sha or len(data) != size: stop(path + ' is not the file of built.txt')
    lines.append('%s %s %d %s%s' % (kind, sha, size, store, name))
    shutil.copyfile(path, os.path.join(out, 'stalwart', name))
    rows.append((target, name))
for arch in ('x86_64', 'aarch64'):
    triple = arch + '-unknown-linux-musl'
    put('stalwart-server-%s-linux.tar.gz' % arch, 'server-' + triple, 'file server ' + triple)
# The source of our build has a line too, because a signed text has to name every file of the store.
put('stalwart-source.tar.xz', 'source', 'source')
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
