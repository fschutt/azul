#!/usr/bin/env bash
# End to end with a real Wasmer: bash libs/azci/smoke.sh <path to AzCI>
# Uses a small git checkout of its own under target/.
set -euo pipefail
azci="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
base="$PWD/target/azci-smoke-$$"
export AZCI_HOME="$base/home"
mkdir -p "$base/nomaster"
echo '{"format":1,"tools":[],"tables":{}}' > "$base/nomaster/index.json"
export AZCI_MASTER_URL="$base/nomaster"
mkdir -p "$base/checkout"
cd "$base/checkout"
git init -q .
echo "tracked file" > input.txt
echo "not tracked" > secret.txt
printf 'echo one; sleep 4\nsleep 4\nsleep 4\necho four; sleep 4\n' > steps.txt
git add input.txt steps.txt

echo "== setup"
"$azci" setup

echo "== run, wait, log"
job=$("$azci" run -- 'cat input.txt; echo made inside wasmer > out.txt; ls; ls /Users /home/runner 2>&1; true')
"$azci" wait "$job"
"$azci" log "$job"
grep -q 'tracked file' <<< "$("$azci" log "$job")"
files="$("$azci" files "$job")"
if grep -q secret.txt <<< "$files"; then echo "an untracked file was copied"; exit 1; fi

echo "== files, get"
"$azci" files "$job"
"$azci" get "$job" out.txt "$base/got.txt"
grep -q 'made inside wasmer' "$base/got.txt"
if "$azci" get "$job" ../spec "$base/no.txt"; then echo "got a file from outside the work folder"; exit 1; fi

echo "== exit code"
job=$("$azci" run -- 'echo going to fail; exit 7')
code=0; "$azci" wait "$job" || code=$?
test "$code" = 7

echo "== engines"
for engine in cranelift singlepass llvm v8; do
  job=$("$azci" run --engine "wasmer:$engine" -- 'echo ran with an engine')
  if "$azci" wait "$job"; then
    echo "ENGINE $engine: ok"
  else
    echo "ENGINE $engine: does not run here"; "$azci" log "$job" -n 3
    case $engine in cranelift | singlepass) exit 1 ;; esac
  fi
  grep -q "engine: wasmer:$engine" <<< "$("$azci" status "$job")"
done
if "$azci" run --engine wasmer:magic -- true; then echo "an unknown engine was taken"; exit 1; fi

echo "== GitHub's variables"
git -c user.name=smoke -c user.email=smoke@example.org commit -qm smoke
git remote add origin git@github.com:someone/thing.git
# a runner of GitHub has its own, which would win
job=$(env -u GITHUB_SHA -u GITHUB_REF -u GITHUB_REPOSITORY "$azci" run -- \
  'echo "CI=$CI $GITHUB_REPOSITORY $GITHUB_SHA $GITHUB_REF"; echo a=1 >> "$GITHUB_OUTPUT"; cat "$GITHUB_OUTPUT" "$GITHUB_ENV"')
"$azci" wait "$job" || { "$azci" log "$job"; exit 1; }
"$azci" log "$job"
grep -q "CI=true someone/thing $(git rev-parse HEAD) refs/heads/" <<< "$("$azci" log "$job")"
grep -qx 'a=1' <<< "$("$azci" log "$job")"

echo "== files and cancel while running"
job=$("$azci" run -- 'echo started > early.txt; echo hello from a running job; sleep 600')
for _ in $(seq 60); do grep -q early.txt <<< "$("$azci" files "$job")" && break; sleep 1; done
"$azci" files "$job" | grep early.txt
"$azci" status "$job"
"$azci" cancel "$job"
grep -q cancelled <<< "$("$azci" status "$job")"

echo "== split"
"$azci" split steps.txt -j 4

echo "== status"
"$azci" status

echo "== a patched tool of the tool store is never listed silently"
sqlite3 "$base/tools.db" "CREATE TABLE tools (name TEXT, version TEXT, target TEXT, size INTEGER, provenance TEXT);
INSERT INTO tools VALUES ('gh', '2.0', 'wasm32-wasix', 1000, '{\"patches\":[{\"file\":\"a.patch\",\"why\":\"no TLS without it\"}]}');
INSERT INTO tools VALUES ('bash', '1.0', 'wasm32-wasix', 2000, '{\"patches\":[]}');
INSERT INTO tools VALUES ('old', '1', 'wasm32-wasix', 1, NULL);"
AZCI_SQLITE="$base/tools.db" "$azci" tool ls | tee "$base/tools.log"
grep -q '^gh .* patched$' "$base/tools.log"
grep -q 'warning: gh 2.0 is patched (a.patch): no TLS without it' "$base/tools.log"
grep -q '^bash .* original$' "$base/tools.log"
grep -q '^old .* not recorded$' "$base/tools.log"
echo "SMOKE OK"
