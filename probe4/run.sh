#!/usr/bin/env bash
# probe run of the four-bug pass: the probe scenarios, then the whole expect-fail set of e2e/ with its markers stripped
set -u
mkdir -p target/xf
python3 - <<'PY'
import glob, json, os
n = 0
for f in sorted(glob.glob('e2e/*.json')):
    d = json.load(open(f))
    if d.get('expect') == 'fail':
        d.pop('expect')
        json.dump(d, open('target/xf/' + os.path.basename(f), 'w'))
        n += 1
print('stripped', n)
PY
export AZ_BACKEND=headless AZ_PATCH_VERIFY=1
cargo build -r -p azul-doc 2>&1 | tail -3
echo "=== probes ==="
./target/release/azul-doc e2e probe4 --keep-going 2>&1 | sed 's/\x1b\[[0-9;]*m//g'
echo "=== xfail set, markers stripped ==="
./target/release/azul-doc e2e target/xf --keep-going 2>&1 | sed 's/\x1b\[[0-9;]*m//g'
