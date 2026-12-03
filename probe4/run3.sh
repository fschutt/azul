#!/usr/bin/env bash
# third probe run of the four-bug pass
set -u
mkdir -p target/xf target/xfp
python3 - <<'PY'
import glob, json, os
n = m = 0
for f in sorted(glob.glob('e2e/*.json')):
    d = json.load(open(f))
    if d.get('expect') == 'fail':
        d.pop('expect')
        json.dump(d, open('target/xf/' + os.path.basename(f), 'w'))
        n += 1
        # the same scenario judged by the PRESENT damage where it asks for the paint damage
        changed = False
        for s in d.get('steps', []):
            if s.get('op') in ('assert_damage_sound', 'assert_damage_covers_changes') and 'which' not in s:
                s['which'] = 'present'
                changed = True
        if changed:
            json.dump(d, open('target/xfp/' + os.path.basename(f), 'w'))
            m += 1
print('stripped', n, 'present variants', m)
PY
export AZ_BACKEND=headless AZ_PATCH_VERIFY=1
cargo build -r -p azul-doc 2>&1 | tail -3
echo "=== probes ==="
./target/release/azul-doc e2e probe4 --keep-going 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | grep -v "div-as-text"
echo "=== whole corpus ==="
./target/release/azul-doc e2e e2e 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | grep -v "div-as-text" | grep -E "XPASS|FAIL|test result" | head -80
echo "=== xfail set, markers stripped ==="
./target/release/azul-doc e2e target/xf --keep-going 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | grep -v "div-as-text"
echo "=== xfail set judged by the present damage ==="
./target/release/azul-doc e2e target/xfp --keep-going 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | grep -v "div-as-text"
