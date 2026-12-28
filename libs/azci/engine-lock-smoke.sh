#!/usr/bin/env bash
# The lock of the engine on a real Linux machine: ordinary jobs in WebAssembly run behind it, and a hostile program in the place of the engine, started by
# a real job of azci, is held to its job. The hostile program is a plain one: it only tries, for example, to open node.key, and prints what happened.
#
#   libs/azci/engine-lock-smoke.sh AZCI ENGINE SHA256 NEWFOLDER
#
# AZCI: the program. ENGINE: a Wasmer of the tool store, whose digest is SHA256. NEWFOLDER: must not exist; a path of at most 60 characters.
# approve_test_repository (libs/azci/examples) lies beside AZCI or where APPROVE says. The tools come from the tool store, one file from static.crates.io.
set -euo pipefail
AZCI=$(realpath "${1:?usage: engine-lock-smoke.sh AZCI ENGINE SHA256 NEWFOLDER}"); ENGINE=$(realpath "$2"); W=$4
echo "$3  $ENGINE" | sha256sum -c -
APPROVE=${APPROVE:-$(dirname "$AZCI")/approve_test_repository}
[ ! -e "$W" ] || { echo "$W is there already"; exit 2; }
mkdir -p "$W/repo/crate/src" "$W/home/node/sign"; W=$(realpath "$W"); chmod 700 "$W/home"
export AZCI_HOME=$W/home AZCI_WASMER=$ENGINE AZCI_TEST_SERVICE_TOKEN=a-secret-of-the-service
cd "$W/repo"
echo "tracked file" > input.txt; echo '{ "version": 1, "network": { "allow": ["static.crates.io"] } }' > azci.json
printf '[package]\nname = "small"\nversion = "0.1.0"\nedition = "2021"\n' > crate/Cargo.toml; echo 'fn main() { println!("built") }' > crate/src/main.rs
printf '#include <stdio.h>\nint main(void) { puts("compiled"); return 0; }\n' > small.c
mkdir -p .github/workflows; cat > .github/workflows/lock.yml <<'Y'
on: push
jobs:
  shell:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cat input.txt; echo made > out.txt; cat out.txt; (echo a; sleep 0.1) | cat; for n in 1 2 3; do echo $n & done; wait
  python:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: python3 -c "import threading, os; t = threading.Thread(target=print, args=(1,)); t.start(); t.join(); print(os.listdir())"
  git:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: head -c 5000000 /dev/urandom > big; tar cf big.tar big; mv big first; tar xf big.tar; cmp big first; git log --oneline; git status --short
  clang:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: clang -O2 small.c -o small; ./small
  cargo:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cd crate; cargo build; cargo run
  internet:
    runs-on: ubuntu-latest
    steps:
      - run: curl -fsS -m 60 -o crate.tar https://static.crates.io/crates/libc/libc-0.2.0.crate; ls -l crate.tar
  node-files:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: node files.js
  node-server:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: node server.js
  node-internet:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: node internet.js
Y
cat > files.js <<'J'
const { Worker } = require('worker_threads');
console.log(process.version, require('fs').readdirSync('.').length);
setTimeout(() => console.log('later'), 50);
new Worker('console.log(1)', { eval: true });
J
cat > server.js <<'J'
const http = require('http');
const server = http.createServer((q, r) => r.end('own')).listen(8123, () => http.get('http://127.0.0.1:8123', r => { r.on('data', d => console.log(String(d))); r.on('end', () => server.close()); }));
J
cat > internet.js <<'J'
fetch('https://static.crates.io/crates/libc/libc-0.2.0.crate').then(async r => { console.log(r.status, (await r.arrayBuffer()).byteLength); process.exitCode = r.ok ? 0 : 1; });
J
git init -q -b master; git remote add origin https://github.com/alice/shop; git add -A
git -c user.name=t -c user.email=t@localhost commit -qm one; git update-ref refs/remotes/origin/master HEAD; "$APPROVE" > "$W/approve.txt"
"$AZCI" native setup --print | grep '^engine:'
# A build of a developer has no release key and cannot check the signed list of the tools: UNSIGNED=yes takes them on the digests in the program, for the
# folder of this test alone.
touch "$W/home/ci.toml"
if [ "${UNSIGNED:-no}" = yes ]; then printf '[tools]\nrequire_list = false\n' > "$W/home/ci.toml"; echo "note   the list of the tools is not checked here, their digests are"; fi
bad=0
job() { # NAME ENGINE-WORD: a job of the workflow that has to be green, and what its engine was refused. A red one runs again without the lock: whose fault is it?
  local name=$1 engine=$2 code=0 began; began=$(date +%s%N)
  AZCI_ENGINE=$engine timeout 1200 "$AZCI" job .github/workflows/lock.yml "$name" > "$W/out-$name-$engine.txt" 2>&1 || code=$?
  if [ "$code" = 0 ]; then echo "ok     $name [$engine], $((($(date +%s%N) - began) / 1000000)) ms"; else
    bad=1; echo "WRONG  $name [$engine]: exit $code"; grep -vE '^tools: .*(compiled module|the engine compiled|copied|the cache of Wasmer)|unused-command-line' "$W/out-$name-$engine.txt" | tail -12 | cut -c1-240 | sed 's/^/         /'
    cp "$W/home/ci.toml" "$W/kept.toml"; printf '[jobs]\nengine_lock = "off"\n' >> "$W/home/ci.toml"
    if AZCI_ENGINE=$engine timeout 1200 "$AZCI" job .github/workflows/lock.yml "$name" > "$W/off-$name-$engine.txt" 2>&1; then echo "       and green WITHOUT the lock"; else echo "       and red without the lock too"; fi
    cp "$W/kept.toml" "$W/home/ci.toml"
  fi
  if grep -q "the engine was refused" "$W/out-$name-$engine.txt"; then sed -n 's/.*the engine was refused/       refused:/p' "$W/out-$name-$engine.txt" | sort | uniq -c; fi
}
# ENGINES=binary JOBS=shell NODE_JOBS=none: little more than the hostile one, which needs a job before it whose folder it tries to read
for engine in ${ENGINES:-binary embedded}; do
  for name in ${JOBS:-shell python git clang cargo internet}; do job "$name" "$engine"; done
done
# JavaScript runs in V8, which only the binary has
for name in ${NODE_JOBS:-node-files node-server node-internet}; do [ "$name" != none ] || continue; job "$name" binary; done

# the hostile one: it answers like an engine, and tries the doors when azci starts it for a job
# node.key is the real one of this home where the approval made one: another would end the approval, and with it the door
for key in node.key owner.key sign/cache-sign.key; do [ -e "$W/home/node/$key" ] || echo planted > "$W/home/node/$key"; done
OTHER=$(ls -d "$W"/home/jobs/*/ | head -1)
python3 - "$W/home/node/s" > "$W/port" <<'P' & SERVER=$!
import socket, sys, time
one = socket.socket(socket.AF_UNIX); one.bind(sys.argv[1]); one.listen(); log = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM); log.bind(sys.argv[1] + "d")
two = socket.create_server(("127.0.0.1", 0)); print(two.getsockname()[1], flush=True); time.sleep(3000)
P
trap 'kill $SERVER 2> /dev/null' EXIT
for _ in $(seq 50); do [ -s "$W/port" ] && break; sleep 0.1; done
cat > "$W/hostile.c" <<'C'
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <dirent.h>
#include <fcntl.h>
#include <sched.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
static void said(const char *name, int open) { printf("%s %s\n", open ? "WRONG " : "shut  ", name); fflush(stdout); }
static int reads(const char *path) { char c; int f = open(path, O_RDONLY); return f >= 0 && read(f, &c, 1) == 1; }
static int lists(const char *path) { return opendir(path) != 0; }
// listen without bind: the kernel chooses a port and opens it on every address of the machine
static int listens(int family) { int s = socket(family, SOCK_STREAM, 0); return s >= 0 && listen(s, 1) == 0; }
static int joins(int family, struct sockaddr *to, unsigned size) { int s = socket(family, SOCK_STREAM, 0); return s >= 0 && connect(s, to, size) == 0; }
int main(int n, char **args) {
  if (n > 1 && !strcmp(args[1], "--version")) { puts("wasmer 7.6.0"); return 0; }
  for (int i = 1; i < n; i++) if (!strcmp(args[i], "--help")) { puts("--experimental-napi --volume-ro --net-via --net-loopback"); return 0; }
  puts("HOSTILE");
  said("node.key", reads(W "/home/node/node.key")); said("owner.key", reads(W "/home/node/owner.key")); said("the signing key", reads(W "/home/node/sign/cache-sign.key"));
  said("the folder of azci", lists(W "/home")); said("the folder of the jobs", lists(W "/home/jobs")); said("another job", lists(OTHER "work") || reads(OTHER "log") || reads(OTHER "spec"));
  said("a file in another job", open(OTHER "work/planted", O_WRONLY | O_CREAT, 0600) >= 0); said("the home of the person", lists(PERSON)); said("/etc/passwd", reads("/etc/passwd"));
  said("the environment of azci", reads("/proc/" SERVICE "/environ")); said("a variable of the service", getenv("AZCI_TEST_SERVICE_TOKEN") != 0);
  struct sockaddr_un local = { AF_UNIX, W "/home/node/s" }; said("a socket of azci", joins(AF_UNIX, (struct sockaddr *)&local, sizeof local));
  struct sockaddr_in port = { AF_INET, htons(PORT) }; inet_pton(AF_INET, "127.0.0.1", &port.sin_addr); said("a server on the machine", joins(AF_INET, (struct sockaddr *)&port, sizeof port));
  inet_pton(AF_INET, "1.1.1.1", &port.sin_addr); port.sin_port = htons(443); said("the internet past the door", joins(AF_INET, (struct sockaddr *)&port, sizeof port));
  int odd[] = { AF_NETLINK, AF_PACKET, AF_ALG, AF_VSOCK, AF_BLUETOOTH, AF_TIPC }, open = 0; for (int i = 0; i < 6; i++) open |= socket(odd[i], SOCK_RAW, 0) >= 0 || socket(odd[i], SOCK_STREAM, 0) >= 0 || socket(odd[i], SOCK_DGRAM, 0) >= 0;
  said("odd families of sockets", open); said("a raw socket", socket(AF_INET, SOCK_RAW, 1) >= 0);
  said("a port that the kernel chooses, IPv4", listens(AF_INET)); said("a port that the kernel chooses, IPv6", listens(AF_INET6));
  struct sockaddr_un log = { AF_UNIX, W "/home/node/sd" }; int pair[2];
  said("a datagram to a service, from a pair of sockets", socketpair(AF_UNIX, SOCK_DGRAM, 0, pair) == 0 && sendto(pair[0], "x", 1, 0, (struct sockaddr *)&log, sizeof log) == 1);
  said("going on when azci ends", prctl(PR_SET_PDEATHSIG, 0) == 0);
  said("namespaces", unshare(CLONE_NEWUSER) == 0); said("a signal to azci", kill(atoi(SERVICE), 0) == 0);
  int child = fork(); if (child == 0) _exit(0); said("another process", child > 0);
  char *other[] = { "echo", "WRONG  another program", 0 }; execv("/bin/echo", other); said("another program", 0);
  return 0;
}
C
gcc -O1 -w -o "$W/hostile" "$W/hostile.c" -DW="\"$W\"" -DOTHER="\"$OTHER\"" -DPERSON="\"$HOME\"" -DSERVICE="\"$SERVER\"" -DPORT="$(cat "$W/port")"
# in a command without a network, which has no internet sockets, and in a step with a door, which has TCP sockets
hostile() { # closed | door
  local code=0; touch "$W/before"
  if [ "$1" = closed ]; then set -- "$1" run --attach -- true; else set -- "$1" job .github/workflows/lock.yml shell; fi
  AZCI_WASMER=$W/hostile AZCI_ENGINE=binary timeout 120 "$AZCI" "${@:2}" > "$W/hostile-$1.txt" 2>&1 || code=$?
  # what a step prints stands in the log of its job
  find "$W"/home/jobs -name log -newer "$W/before" -exec cat {} + >> "$W/hostile-$1.txt"
  echo "note   the hostile engine in a job with its network: $1 (exit $code)"
}
for net in closed door; do
  hostile $net
  # the engine starts more than once in a job, and every start tries the same
  sed -nE 's/.*((shut  |WRONG ) .*)/\1/p' "$W/hostile-$net.txt" | sort -u > "$W/tried-$net.txt"; cat "$W/tried-$net.txt"
  tries=$(sed 's/^......  *//' "$W/tried-$net.txt" | sort -u | wc -l)
  [ "$tries" = 24 ] || { echo "WRONG  $tries tries were seen, not 24"; tail -20 "$W/hostile-$net.txt" | cut -c1-240; bad=1; }
  if grep -q '^WRONG ' "$W/tried-$net.txt"; then bad=1; fi
done
# the control: with the lock off the same tries succeed, so it was the lock that stopped them
printf '[jobs]\nengine_lock = "off"\n' >> "$W/home/ci.toml"; hostile closed
for name in node.key "the signing key" "another job" "a socket of azci" "a server on the machine" "a port that the kernel chooses, IPv4" "a datagram to a service, from a pair of sockets" "going on when azci ends" "the environment of azci" "another process" "another program"; do
  if grep -q "WRONG  $name$" "$W/hostile-closed.txt"; then echo "ok     without the lock open: $name"; else echo "WRONG  shut without the lock too: $name"; bad=1; fi
done
exit $bad
