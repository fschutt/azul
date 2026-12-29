#!/usr/bin/env bash
# smoke.sh <wasmer> <scratch folder>: runs the reproductions of this folder on a patched
# Wasmer. Prints "wasmer smoke: ok" when every one that fits this machine passes.
set -uo pipefail
W="$1"
BUGS="$(cd "$(dirname "$0")" && pwd)"
D="$2/run-$$"
# the processor of the engine; one for another processor than this computer's runs in qemu-user, where no time and no memory says anything
CPU="${AZCI_TARGET:-$(uname -m)}"; CPU="${CPU%%-*}"
emulated=0; [ "$CPU" = "$(uname -m)" ] || [ "$CPU$(uname -m)" = aarch64arm64 ] || emulated=1
mkdir -p "$D/home" "$D/link" "$D/spawn" "$D/readdir"
export WASMER_DIR="$D/home"
failed=0
result() { # result <name> <0 = passed>; a name with $( ) in it: keep the status in a variable first, $? would be the one of the $( )
  if [ "$2" -eq 0 ]; then echo "  ok   $1"; else echo "  FAIL $1"; failed=1; fi
}

"$W" --version || exit 1
case "$(uname -s)" in
  Linux)
    # the newest glibc this program asks for: older machines cannot run it
    echo "  needs glibc $(objdump -T "$W" 2>/dev/null | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -n 1 | tr -d 'GLIBC_') or newer; built on $(. /etc/os-release && echo "$PRETTY_NAME")" ;;
  Darwin) echo "  needs macOS $(otool -l "$W" | grep -A4 LC_BUILD_VERSION | awk '/minos/ {print $2}' | head -n 1) or newer" ;;
esac

echo content >"$D/link/first.txt"
"$W" run "$BUGS/hard-link-unlink.wat" --volume "$D/link:/app"
echo "  path_link, then unlink: exit $?; on disk: $(ls "$D/link" | tr '\n' ' ')"
[ "$(cat "$D/link/second.txt" 2>/dev/null)" = content ]
result "hard link reaches the disk (#7237)" $?
[ ! -e "$D/link/first.txt" ]
result "unlink deletes the first name (#7237)" $?

for compiler in cranelift singlepass; do
  mkdir -p "$D/$compiler"
  echo content >"$D/$compiler/first.txt"
  "$W" run --$compiler --disable-cache "$BUGS/hard-link-unlink.wat" --volume "$D/$compiler:/app" >/dev/null 2>&1
  [ "$(cat "$D/$compiler/second.txt" 2>/dev/null)" = content ]
  result "the $compiler compiler runs a module" $?
done

case "$CPU" in
  arm64 | aarch64)
    python3 "$BUGS/arm64-far-call.py" 1400 "$D/far.wasm"
    got="$("$W" run --cranelift --disable-cache "$D/far.wasm" --invoke go 2>&1 | head -n 1)"
    [ "$got" = 42 ]
    result "call over 128 MB (#7238), got: $got" $?
    ;;
  *) echo "  skip call over 128 MB (#7238): not an AArch64 machine" ;;
esac

# the features of a module are detected once and then remembered, so a start does not validate the module again
python3 "$BUGS/features-big.py" 4000 1000 "$D/features-big.wasm"
FEAT="$D/features-home"; mkdir -p "$FEAT"
timed() { python3 -c 'import subprocess, sys, time
t = time.time()
r = subprocess.run(sys.argv[1:], capture_output=True, text=True)
lines = r.stdout.strip().splitlines()
print("%.2f %s" % (time.time() - t, lines[-1] if lines else "no output"))' "$@"; }
first="$(WASMER_DIR="$FEAT" timed "$W" run --singlepass "$D/features-big.wasm" --invoke go)"
remembered="$(find "$FEAT/cache/features" -type f 2>/dev/null | wc -l | tr -d ' ')"   # <cache dir>/features/v1-<version>/<sha256>.txt
second="$(WASMER_DIR="$FEAT" timed "$W" run --singlepass "$D/features-big.wasm" --invoke go)"
mv "$FEAT/cache/features" "$FEAT/cache/features-off" 2>/dev/null
third="$(WASMER_DIR="$FEAT" timed "$W" run --singlepass "$D/features-big.wasm" --invoke go)"
echo "  start of a $(( $(wc -c <"$D/features-big.wasm") / 1048576 )) MB module (seconds, result): first $first; features remembered $second; features removed, detected again $third"
[ "$remembered" = 1 ] && [ "${second#* }" = 42 ] && [ "${third#* }" = 42 ]
result "the features of a module are remembered (files in cache/features: $remembered)" $?

if command -v wasixcc >/dev/null; then
  wasixcc "$BUGS/spawn-open-fd.c" -o "$D/spawn/spawn-open-fd.wasm"
  out="$("$W" run "$D/spawn/spawn-open-fd.wasm" --volume "$D/spawn:/app" 2>&1)"
  grep -q 'child ran' <<<"$out"
  status=$?
  result "posix_spawn opens onto a used descriptor (#7236): $(tr '\n' ' ' <<<"$out" | cut -c1-120)" $status
  wasixcc "$BUGS/readdir-big.c" -o "$D/readdir/readdir-big.wasm"
  out="$(perl -e 'alarm shift; exec @ARGV' 120 "$W" run "$D/readdir/readdir-big.wasm" --volume "$D/readdir:/app" 2>&1)"
  status=$?
  result "a directory of 20000 files lists fast (readdir cache): $(tr '\n' ' ' <<<"$out" | cut -c1-120)" $status
  if [ -r /proc/self/status ]; then
    mkdir -p "$D/waiters"
    wasixcc -pthread "$BUGS/exit-with-waiting-thread.c" -o "$D/waiters/exit-with-waiting-thread.wasm"
    "$W" run "$D/waiters/exit-with-waiting-thread.wasm" --volume "$D/waiters:/app" >"$D/waiters/out.txt" 2>&1 &
    wp=$!
    for _ in $(seq 1 240); do grep -q 'children done' "$D/waiters/out.txt" && break; sleep 0.5; done
    rss="$(awk '/VmRSS/ {print int($2 / 1024)}' /proc/$wp/status)"
    threads="$(awk '/Threads/ {print $2}' /proc/$wp/status)"
    wait $wp
    [ -n "$rss" ] && { [ $emulated = 1 ] || [ "$rss" -lt 1000 ]; }
    result "threads left waiting by an ended process are stopped: after 24 children $rss MB, $threads threads" $?
  fi
  # a file that is spawned again is not read and hashed again; a file changed under the same path runs the bytes that are on disk
  mkdir -p "$D/exec"
  wasixcc "$BUGS/exec-cache.c" -o "$D/exec/exec-cache.wasm"
  for tag in A B; do
    child="$D/exec/child-$(tr A-Z a-z <<<"$tag").wasm"
    wasixcc "-DTAG=\"$tag\"" "$BUGS/exec-cache-child.c" -o "$child"
    python3 "$BUGS/pad-wasm.py" "$child" 60
  done
  out="$(perl -e 'alarm shift; exec @ARGV' 300 "$W" run "$D/exec/exec-cache.wasm" --volume "$D/exec:/app" -- 12 2>&1)"
  wrong="$(grep -c 'WRONG' <<<"$out")"
  [ "$wrong" = 0 ] && grep -q 'exec-cache: all steps ran the bytes on disk' <<<"$out"
  result "a changed file runs the bytes on disk (exec cache): $wrong wrong steps" $?
  median="$(awk '/spawn ms:/ {print $6}' <<<"$out")"
  [ -n "$median" ] && { [ $emulated = 1 ] || [ "${median%.*}" -lt 30 ]; }
  result "a spawn of a 60 MB file that was spawned before takes under 30 ms (exec cache): median ${median:-none} ms" $?
else
  echo "  skip posix_spawn (#7236), the big directory, the waiting threads and the exec cache: no wasixcc to compile the reproductions"
fi

# the node tool needs Wasmer's N-API, which is not a default feature
read -r url want < <(python3 -c 'import json, sys; s = next(t["source"] for t in json.load(open(sys.argv[1]))["tools"] if t["name"] == "node"); print(s["url"], s["sha256"])' "$BUGS/../tools.json")
curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$D/node.webc" "$url"
python3 -c 'import hashlib, sys; sys.exit(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest() != sys.argv[2])' "$D/node.webc" "$want"
result "the node tool is the file that tools.json names" $?
got="$("$W" run --experimental-napi "$D/node.webc" --entrypoint node -- -e 'console.log(6 * 7)' 2>&1 | tail -n 1)"
[ "$got" = 42 ]
status=$?
result "runs the node tool, got: $(cut -c1-120 <<<"$got")" $status
cp "$BUGS/napi-worker.js" "$D/"
got="$(perl -e 'alarm shift; exec @ARGV' 180 "$W" run --experimental-napi "$D/node.webc" --entrypoint node --volume "$D:/w" -- /w/napi-worker.js 2>&1 | tail -n 1)"
[ "$got" = "worker 42" ]
status=$?
result "a Worker starts in node, got: $(cut -c1-120 <<<"$got")" $status
cp "$BUGS/napi-busy-worker.js" "$D/"
got="$(perl -e 'alarm shift; exec @ARGV' 180 "$W" run --experimental-napi "$D/node.webc" --entrypoint node --volume "$D:/w" -- /w/napi-busy-worker.js 2>&1 | tail -n 1)"
[ "$got" = "worker terminated" ]
status=$?
result "terminate() ends a busy Worker, got: $(cut -c1-120 <<<"$got")" $status

[ $failed -eq 0 ] && echo "wasmer smoke: ok"
exit $failed
