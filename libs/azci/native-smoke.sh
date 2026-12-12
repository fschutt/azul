#!/usr/bin/env bash
# Native steps on a Mac: not run without the local opt-in, then a real Mach-O test binary.
#   bash libs/azci/native-smoke.sh <AzCI>
set -euo pipefail
test "$(uname)" = Darwin || { echo "needs a Mac"; exit 1; }
azci="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
base="$PWD/target/azci-native-$$"
export AZCI_HOME="$base/home"
# the master is not asked: an empty folder store stands in for it
mkdir -p "$base/nomaster"
echo '{"format":1,"tools":[],"tables":{}}' > "$base/nomaster/index.json"
export AZCI_MASTER_URL="$base/nomaster"
mkdir -p "$base/checkout/bin"
cd "$base/checkout"
git init -q .
cat > test.c <<'C'
#include <stdio.h>
#include <stdlib.h>
int main(int argc, char **argv) {
    printf("native test ran, HOME=%s\n", getenv("HOME"));
    return argc > 1 ? atoi(argv[1]) : 0;
}
C
# stands for what a build brought: a test binary for the Mac
cc -o bin/testbinary test.c
printf 'echo built in wasm > built.txt\n@macos bin/testbinary\n' > steps.txt
printf '@macos bin/testbinary 3\n' > fails.txt
printf '@macos /bin/sh -c true\n' > system.txt
git add .
"$azci" setup

echo "== off until this machine allows it"
"$azci" native
if "$azci" split steps.txt > "$base/off.log" 2>&1; then echo "FAIL: ran without the opt-in"; exit 1; fi
cat "$base/off.log"
grep 'AzCI native allow macos' "$base/off.log"
if grep 'native test ran' "$base/off.log"; then echo "FAIL: ran without the opt-in"; exit 1; fi

echo "== allowed: the WASM step, then the binary natively"
"$azci" native allow macos --busy-load 1000 --free-memory 0
"$azci" split steps.txt | tee "$base/on.log"
grep 'native test ran, HOME=.*\.azci-native' "$base/on.log"

echo "== its exit code is the run's"
if "$azci" split fails.txt > "$base/fails.log"; then echo "FAIL: a failing test passed"; exit 1; fi
grep 'failed (exit 3)' "$base/fails.log"

echo "== only files of the job, never a command of the system"
if "$azci" split system.txt > "$base/system.log"; then echo "FAIL: ran /bin/sh"; exit 1; fi
grep "not a file in the job's folder" "$base/system.log"

echo "== a busy machine: the step waits"
"$azci" native allow macos --busy-load 0 --free-memory 0
"$azci" split steps.txt > "$base/busy.log" &
waiting=$!
for _ in $(seq 90); do
  grep 'waiting for step to run' "$base/busy.log" > /dev/null && break
  sleep 1
done
grep 'waiting for step to run' "$base/busy.log"
if grep 'native test ran' "$base/busy.log"; then echo "FAIL: ran on a busy machine"; exit 1; fi
kill "$waiting"
"$azci" native forbid macos
echo "NATIVE OK"
