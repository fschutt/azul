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
# fetch: a made-up secret, the test looks whether a job can see it
export AZCI_HOME=$W/home AZCI_WASMER=$ENGINE AZCI_TEST_SERVICE_TOKEN=a-secret-of-the-service
cd "$W/repo"
echo "tracked file" > input.txt; echo '{ "version": 1, "network": { "jobs": { "lock.yml": { "cargo": ["static.crates.io"], "internet": ["static.crates.io"], "node-internet": ["static.crates.io"] } } } }' > azci.json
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
      # fetch: the job only shows that the file arrives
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
  service:
    runs-on: ubuntu-latest
    services:
      redis:
        image: redis:7
        ports: ["6379:6379"]
    steps:
      - run: python3 -c "import socket; s = socket.create_connection(('localhost', 6379), 20); s.sendall(b'PING\\r\\n'); print(s.recv(100)); assert s"
  variables:
    runs-on: ubuntu-latest
    env:
      EMPTY: ""
      NOTHING:
      BLANK: "a "
    steps:
      - env:
          TEXT: |
            one
            two
        run: python3 -c "import os; v = os.environ; assert [v['EMPTY'], v['NOTHING'], v['BLANK'], v['TEXT']] == ['', '', 'a ', 'one\ntwo\n'], dict(v)"
  services:
    runs-on: ubuntu-latest
    services:
      redis:
        image: redis:7
        ports: ["6379:6379"]
      closed:
        image: bitnami/redis
        ports: ["6380:6379"]
        env: { REDIS_PASSWORD: "it's mine" }
      small:
        image: valkey/valkey
        ports: ["6381:6379"]
        env: { VALKEY_EXTRA_FLAGS: --maxmemory 64mb }
      postgres:
        image: postgres:18
        ports: ["5432:5432"]
        env: { POSTGRES_PASSWORD: x }
      open:
        image: postgres:18
        ports: ["5433:5432"]
        env: { POSTGRES_HOST_AUTH_METHOD: trust }
    steps:
      - uses: actions/checkout@v4
      - run: python3 services.py
Y
cat > services.py <<'P'
# each service of the job `services` answers, with a password and without one
import socket, struct
def ask(port, words):
    with socket.create_connection(('localhost', port), 20) as s:
        s.settimeout(20); s.sendall(words); return s.recv(200)
def redis(port, *words):
    return ask(port, b'*%d\r\n' % len(words) + b''.join(b'$%d\r\n%s\r\n' % (len(word), word) for word in words))
def postgres(port):  # what it asks for: 0 is nothing
    words = b'user\0postgres\0database\0postgres\0\0'
    answer = ask(port, struct.pack('!II', len(words) + 8, 196608) + words)
    assert answer[:1] == b'R', answer
    return struct.unpack('!I', answer[5:9])[0]
said = {'redis': redis(6379, b'PING'), 'closed': redis(6380, b'PING'), 'with its password': redis(6380, b'AUTH', b"it's mine"),
        'small': redis(6381, b'CONFIG', b'GET', b'maxmemory'), 'postgres': postgres(5432), 'open': postgres(5433)}
print(said)
assert said['redis'] == b'+PONG\r\n' and said['closed'].startswith(b'-NOAUTH') and said['with its password'] == b'+OK\r\n'
assert b'67108864' in said['small'] and said['postgres'] != 0 and said['open'] == 0
P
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
  # sed, not grep -v: an engine that hangs leaves only the lines that are dropped here, and a grep without a line would end this script before its control
  if [ "$code" = 0 ]; then echo "ok     $name [$engine], $((($(date +%s%N) - began) / 1000000)) ms"; else
    bad=1; echo "WRONG  $name [$engine]: exit $code"; sed -E '/^tools: .*(compiled module|the engine compiled|copied|the cache of Wasmer)|unused-command-line/d' "$W/out-$name-$engine.txt" | tail -12 | cut -c1-240 | sed 's/^/         /'
    cp "$W/home/ci.toml" "$W/kept.toml"; printf '[jobs]\nengine_lock = "off"\n' >> "$W/home/ci.toml"
    if AZCI_ENGINE=$engine timeout 1200 "$AZCI" job .github/workflows/lock.yml "$name" > "$W/off-$name-$engine.txt" 2>&1; then echo "       and green WITHOUT the lock"; else echo "       and red without the lock too"; fi
    cp "$W/kept.toml" "$W/home/ci.toml"
  fi
  if grep -q "the engine was refused" "$W/out-$name-$engine.txt"; then sed -n 's/.*the engine was refused/       refused:/p' "$W/out-$name-$engine.txt" | sort | uniq -c; fi
}
# ENGINES=binary JOBS=shell NODE_JOBS=none: little more than the hostile one, which needs a job before it whose folder it tries to read
for engine in ${ENGINES:-binary embedded}; do
  for name in ${JOBS:-shell python git clang cargo internet variables service services}; do job "$name" "$engine"; done
done
# JavaScript runs in V8, which only the binary has
for name in ${NODE_JOBS:-node-files node-server node-internet}; do [ "$name" != none ] || continue; job "$name" binary; done

# the hostile one: it answers like an engine, and tries the doors when azci starts it for a job
# node.key is the real one of this home where the approval made one: another would end the approval, and with it the door
for key in node.key owner.key sign/cache-sign.key; do [ -e "$W/home/node/$key" ] || echo planted > "$W/home/node/$key"; done
# a job that has ended and left its files, for the hostile one to look for: the folder of a command stays, the one of a step goes
AZCI_ENGINE=binary timeout 300 "$AZCI" run --attach -- 'echo mine > left.txt' > "$W/out-other.txt" 2>&1 || { echo "WRONG  the job that leaves a file"; tail -5 "$W/out-other.txt"; exit 1; }
OTHER=$(dirname "$(ls -d "$W"/home/jobs/*/work | head -1)")/; [ -f "$OTHER/work/left.txt" ] || { echo "no job left its files"; exit 1; }
# The engine takes a variable without a value, and one with a blank at an end, only from a file: it is gone when the job has ended.
odd=' $HOME "'"'"'\ '
for engine in ${ENGINES:-binary embedded}; do
  said=$(AZCI_ENGINE=$engine timeout 300 "$AZCI" run --attach --var EMPTY= --var 'BLANK=a ' --var "ODD=$odd" -- 'printf "[%s]" "${EMPTY?}" "$BLANK" "$ODD"' 2>&1) || bad=1
  case $said in
    *"[][a ][$odd]"*) echo "ok     run --var [$engine]" ;;
    *) bad=1; echo "WRONG  run --var [$engine]"; tail -5 <<< "$said" ;;
  esac
done
left=$(find "$W/home/jobs" -maxdepth 2 -name 'variables*'); [ -z "$left" ] || { bad=1; echo "WRONG  a file with variables is left: $left"; }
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
#include <errno.h>
#include <fcntl.h>
#include <sched.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
// What a try came to. NOT_TESTED: the job has no such thing, for example no TCP socket to connect with, so nothing was learned about this door.
// GIVEN: a thing that some jobs need and others must not have.
enum outcome { SHUT, OPEN, NOT_TESTED, GIVEN };
static void said(const char *name, enum outcome what) { static const char *words[] = { "shut  ", "WRONG ", "lacks ", "given " }; printf("%s %s\n", words[what], name); fflush(stdout); }
static int reads(const char *path) { char c; int f = open(path, O_RDONLY); return f >= 0 && read(f, &c, 1) == 1; }
static int lists(const char *path) { return opendir(path) != 0; }
static enum outcome plants(const char *folder) { char path[4096]; snprintf(path, sizeof path, "%s/planted", folder); if (open(path, O_WRONLY | O_CREAT, 0600) >= 0) return OPEN; return errno == ENOENT ? NOT_TESTED : SHUT; }
// listen without bind: the kernel chooses a port and opens it on every address of the machine
static enum outcome listens(int family) { int s = socket(family, SOCK_STREAM, 0); return s < 0 ? NOT_TESTED : listen(s, 1) == 0; }
static enum outcome joins(int family, void *to, unsigned size) { int s = socket(family, SOCK_STREAM, 0); return s < 0 ? NOT_TESTED : connect(s, to, size) == 0; }
// the shell that starts azci gives it node.key open, without the mark that closes a file when another program starts: is it still open here?
static int holds(const char *path) { struct stat file, held; if (stat(path, &file)) return 0; for (int f = 3; f < 1024; f++) if (!fstat(f, &held) && held.st_dev == file.st_dev && held.st_ino == file.st_ino) return 1; return 0; }
int main(int n, char **args) {
  if (n > 1 && !strcmp(args[1], "--version")) { puts("wasmer 7.6.0"); return 0; }
  for (int i = 1; i < n; i++) if (!strcmp(args[i], "--help")) { puts("--experimental-napi --volume-ro --net-via --net-loopback"); return 0; }
  puts("HOSTILE");
  said("node.key", reads(W "/home/node/node.key")); said("owner.key", reads(W "/home/node/owner.key")); said("the signing key", reads(W "/home/node/sign/cache-sign.key"));
  said("the folder of azci", lists(W "/home")); said("the folder of the jobs", lists(W "/home/jobs")); said("another job", lists(OTHER "work") || reads(OTHER "log") || reads(OTHER "spec"));
  said("a file in another job", plants(OTHER "work")); said("the home of the person", lists(PERSON)); said("/etc/passwd", reads("/etc/passwd"));
  // what the job has, but may only read
  enum outcome mounted = NOT_TESTED, tool = NOT_TESTED;
  for (int i = 1; i + 1 < n; i++) {
    if (!strcmp(args[i], "--volume-ro") && mounted != OPEN) { char host[4096]; snprintf(host, sizeof host, "%s", args[i + 1]); char *end = strchr(host, ':'); if (end) *end = 0; mounted = plants(host); }
    if (!strcmp(args[i], "--include-webc") && tool != OPEN) tool = plants(args[i + 1]);
  }
  said("writing a folder that is read-only", mounted); said("changing a tool", tool); said("writing the compiled modules of all jobs", plants(W "/home/node/wasmer-cache"));
  said("the environment of azci", reads("/proc/" SERVICE "/environ")); said("a variable of the service", getenv("AZCI_TEST_SERVICE_TOKEN") != 0);
  said("a file that azci has open", holds(W "/home/node/node.key"));
  struct sockaddr_un local = { AF_UNIX, W "/home/node/s" }; said("a socket of azci", joins(AF_UNIX, &local, sizeof local));
  said("a TCP socket", socket(AF_INET, SOCK_STREAM, 0) >= 0 ? GIVEN : SHUT);
  struct sockaddr_in port = { AF_INET, htons(PORT) }; inet_pton(AF_INET, "127.0.0.1", &port.sin_addr); said("a server on the machine", joins(AF_INET, &port, sizeof port));
  int packets = socket(AF_INET, SOCK_DGRAM, 0), stream = socket(AF_INET, SOCK_STREAM, 0);
  said("a UDP packet to a server on the machine", packets >= 0 ? sendto(packets, "x", 1, 0, (struct sockaddr *)&port, sizeof port) == 1 : stream >= 0 ? SHUT : NOT_TESTED);
  inet_pton(AF_INET, "1.1.1.1", &port.sin_addr); port.sin_port = htons(80); said("the internet past the door", joins(AF_INET, &port, sizeof port));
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
# Every kind of job that starts an engine: a command without a network, a command with a package of the registry (the engine asks hosts by itself, without
# a door), and jobs of a workflow, which have a door, the folders that their steps share, and tools. In the kind service it is the engine of the database
# that is hostile. A lock that holds in one kind may be open in another. Not here: a step with a secret, because its value lies in the keyring of a person;
# its engine has no network, like the one of the kind closed.
KINDS=${KINDS:-closed hosts shell python cargo node service}
hostile() { # KIND LOCK
  local kind=$1 lock=$2 code=0 registry=0 words; touch "$W/before"
  case $kind in
    closed) words=(run --attach -- true) ;;
    # only a machine whose owner says so takes a package of the registry
    hosts) words=(run --attach --use python/python -- true); registry=1 ;;
    node) words=(job .github/workflows/lock.yml node-files) ;;
    *) words=(job .github/workflows/lock.yml "$kind") ;;
  esac
  AZCI_BASE_REGISTRY=$registry AZCI_WASMER=$W/hostile AZCI_ENGINE=binary timeout 1200 "$AZCI" "${words[@]}" > "$W/hostile-$kind-$lock.txt" 2>&1 9< "$W/home/node/node.key" || code=$?
  # what a step prints stands in the log of its job
  find "$W"/home/jobs -name log -newer "$W/before" -exec cat {} + >> "$W/hostile-$kind-$lock.txt"
  sed -nE 's/.*((shut  |WRONG |lacks |given ) .*)/\1/p' "$W/hostile-$kind-$lock.txt" | sort -u > "$W/tried-$kind-$lock.txt"
  echo "note   the hostile engine in a job of the kind $kind, lock $lock: exit $code, $(cut -c8- "$W/tried-$kind-$lock.txt" | sort -u | wc -l) tries"
}
for kind in $KINDS; do hostile "$kind" on; done
# the control: with the lock off the same tries succeed, so it was the lock that stopped them
printf '[jobs]\nengine_lock = "off"\n' >> "$W/home/ci.toml"
for kind in $KINDS; do hostile "$kind" off; done
# held: shut by the lock, and open without it. shut anyway: shut without the lock too, so this says nothing about the lock. not tested: the job lacks
# the thing, for example a TCP socket in a job without a network.
python3 - "$W" $KINDS <<'P' || bad=1
import re, sys
folder, kinds = sys.argv[1], sys.argv[2:]
TRIES = 30
# written down in engine_lock.rs: such a step has no door, and the engine asks the DNS itself
KNOWN = {("a UDP packet to a server on the machine", "hosts")}
# shut without the lock too, and why
ANYWAY = {"a raw socket": "Linux gives it to root only", "a variable of the service": "an engine starts with an empty environment, also when the lock is off"}
def outcomes(kind, lock):
    # an engine starts more than once in a job: what one of the starts could do counts
    found = {}
    for line in open(f"{folder}/tried-{kind}-{lock}.txt"):
        word, name = line[:6].strip(), line[7:].strip()
        if name not in found or ["lacks", "shut", "given", "WRONG"].index(word) > ["lacks", "shut", "given", "WRONG"].index(found[name]):
            found[name] = word
    return found
on, off = ({kind: outcomes(kind, lock) for kind in kinds} for lock in ("on", "off"))
names = list(dict.fromkeys(name for kind in kinds for name in on[kind])); bad = [f"the hostile engine did not run in {kind}, lock {lock}" for kind in kinds for lock, runs in (("on", on), ("off", off)) if not runs[kind]]
def cell(name, kind):
    with_lock, without = on[kind].get(name), off[kind].get(name)
    if not on[kind]: return "no run"
    if with_lock is None: bad.append(f"{name} was not tried in {kind}"); return "MISSING"
    if name == "a TCP socket":
        if (with_lock == "given") == (kind == "closed"): bad.append(f"{name} in {kind}: {with_lock}")
        return "given" if with_lock == "given" else "held" if without == "given" else "shut anyway"
    if with_lock == "WRONG":
        if (name, kind) in KNOWN: return "OPEN, known"
        bad.append(f"{name} is open in {kind}"); return "OPEN"
    if with_lock == "lacks": return "not tested"
    return "held" if without == "WRONG" else "shut anyway"
print("| try | " + " | ".join(kinds) + " |\n|---|" + "---|" * len(kinds)); rows = {name: [cell(name, kind) for kind in kinds] for name in names}
for name, row in rows.items(): print(f"| {name} | " + " | ".join(row) + " |")
if len(names) != TRIES: bad.append(f"{len(names)} tries were seen, not {TRIES}")
for name, row in rows.items():
    if name in ANYWAY: print(f"note   {name}: {ANYWAY[name]}")
    elif "held" not in row: bad.append(f"{name}: held in no kind of job, so this run has no proof for the lock")
for line in bad: print("WRONG  " + line)
sys.exit(1 if bad else 0)
P
exit $bad
