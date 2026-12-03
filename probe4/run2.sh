#!/usr/bin/env bash
# second probe run of the four-bug pass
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
./target/release/azul-doc e2e probe4 --keep-going 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | grep -v "div-as-text"
for n in probe_a1_row_center_list_height probe_a2_row_center_list_autoheight; do
  echo "=== blit debug $n ==="
  AZ_BLIT_DEBUG=1 ./target/release/azul-doc e2e probe4 --filter $n --keep-going 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | grep -v "div-as-text" | cut -c1-400
done
echo "=== whole corpus ==="
./target/release/azul-doc e2e e2e 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | grep -v "div-as-text" | grep -E "XPASS|FAIL|test result" | head -80
echo "=== xfail set, markers stripped ==="
./target/release/azul-doc e2e target/xf --keep-going 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | grep -v "div-as-text"
