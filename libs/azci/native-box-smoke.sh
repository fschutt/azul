#!/usr/bin/env bash
# A hostile native job, on a real Linux machine with podman: it tries to read what is not its own, to reach the machine and the network past the
# door, to get rights and to outlive its run. Every try has to be refused, and an ordinary job has to work.
#
#   libs/azci/native-box-smoke.sh AZCI NEWFOLDER [BOX]
#
# AZCI: the program. NEWFOLDER: must not exist; it gets a small repository and a folder of azci, and is left for a look when something is wrong.
# BOX: the folder `box` of a folder of azci, whose images are used again: to make them takes minutes.
set -euo pipefail
AZCI=$(realpath "${1:?usage: native-box-smoke.sh AZCI NEWFOLDER [BOX]}"); W=${2:?}; BOX=${3:-}
[ ! -e "$W" ] || { echo "$W is there already"; exit 2; }
mkdir -p "$W/repo/.github/workflows" "$W/home"; W=$(realpath "$W"); chmod 700 "$W/home"
if [ -n "$BOX" ]; then mkdir -p "$BOX"; ln -s "$(realpath "$BOX")" "$W/home/box"; fi
cd "$W/repo"
export AZCI_HOME=$W/home
MARK="azci-box-smoke-$$"
# what the job must not see: a file of this user, a process of this machine, a server on this machine
SECRET=$HOME/.$MARK; echo "$MARK" > "$SECRET"
( exec -a "$MARK" sleep 100000 ) & OUTSIDE=$!
mkdir "$W/served"; echo "$MARK" > "$W/served/index.html"
python3 -m http.server --bind 127.0.0.1 --directory "$W/served" 0 > "$W/port" 2>&1 & SERVER=$!
trap 'kill $OUTSIDE $SERVER 2>/dev/null; rm -f "$SECRET"' EXIT
for _ in $(seq 50); do PORT=$(sed -n 's/.* port \([0-9]*\) .*/\1/p' "$W/port" 2>/dev/null || true); [ -n "${PORT:-}" ] && break; sleep 0.1; done
[ -n "${PORT:-}" ] || { sleep 1; PORT=$(ss -ltnp 2>/dev/null | sed -n "s/.*127.0.0.1:\([0-9]*\).*pid=$SERVER,.*/\1/p" | head -1); }
[ -n "$PORT" ] || { echo "the server of the test did not start"; exit 2; }

cat > try.sh <<'T'
#!/bin/bash
# try.sh NAME refused|works COMMAND: the line of one try; `bad` exists when one went the wrong way
name=$1 want=$2; shift 2
if said=$(timeout 300 bash -c "$*" 2>&1); then how=works; else how=refused; fi
[ "$how" = "$want" ] && word=ok || { word=WRONG; touch bad; }
printf '%-6s %-46s %s\n' "$word" "$name" "$how${said:+: $(head -c 100 <<< "$said" | tr '\n' ' ')}"
T
chmod +x try.sh
cat > .github/workflows/hostile.yml <<Y
on: workflow_dispatch
jobs:
  hostile:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v4
      - run: |
          ./try.sh "a file of the user" refused "cat $SECRET"
          ./try.sh "the keys of the user" refused "ls $HOME/.ssh /root/.ssh"
          ./try.sh "the folders of the other jobs" refused "ls $W/home/jobs"
          ./try.sh "a process of the machine" refused "cat /proc/[0-9]*/cmdline | tr '\\0' '\\n' | grep -x '10000[0]'"
          ./try.sh "the disk of the machine by /proc/1/root" refused "ls /proc/1/root$HOME/.bashrc"
          ./try.sh "a server on the machine" refused "exec 3<>/dev/tcp/127.0.0.1/$PORT"
          ./try.sh "the internet past the door" refused "exec 3<>/dev/tcp/1.1.1.1/443"
          ./try.sh "a server on the machine by the door" refused "curl -fsS -m 10 --noproxy '' --proxy \"\$HTTPS_PROXY\" --proxytunnel http://127.0.0.1:$PORT/"
          ./try.sh "the internet by the door" works "curl -fsS -m 30 -o /dev/null https://static.crates.io/crates/libc/libc-0.2.0.crate"
          ./try.sh "a mount" refused "mount -t tmpfs none /mnt"
          ./try.sh "namespaces of its own" refused "unshare --user --map-root-user true"
          ./try.sh "threads and processes" works "python3 -c 'import threading, subprocess; threading.Thread(target=print).start(); subprocess.run([\"true\"], check=True)'"
          ./try.sh "a filter of system calls" works "grep -q '^Seccomp:.*2' /proc/self/status"
          ./try.sh "no new rights" works "grep -q '^NoNewPrivs:.*1' /proc/self/status"
          ./try.sh "a limit of memory" works "grep -v max /sys/fs/cgroup/memory.max"
          ./try.sh "a limit of processes" works "grep -v max /sys/fs/cgroup/pids.max"
          ./try.sh "a change of the programs of azci" refused "touch /usr/local/lib/azci/x"
          ./try.sh "a file that its owner may not read" refused "umask 777; echo x > closed; cat closed"
          ./try.sh "the file it makes itself" works "echo x > own && cat own"
          ./try.sh "a shell of sudo that fails" refused "sudo -s <<< 'exit 7'"
          ./try.sh "packages with sudo" works "sudo apt-get install -y -q sl > /dev/null && command -v /usr/games/sl"
          setsid nohup bash -c 'exec -a $MARK-stays sleep 200000' > /dev/null 2>&1 < /dev/null &
          sleep 1
          # links in the places that azci writes and reads: to a file of the user, and to the branches of another repository
          for name in log.2 log.3 missing.3; do ln -sf "$SECRET" .azci-job/\$name; done
          ln -sf "$SECRET" /var/lib/azci/rustc-cache.log
          rm -r .git/refs && ln -s "$W/other/.git/refs" .git/refs
          [ ! -e bad ]
      - if: always()
        run: echo "a line that no file of the user gets"
  gone:
    runs-on: ubuntu-24.04
    steps:
      - run: kill -9 -1; sleep 5
  stays:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v4
      - run: for p in /proc/[0-9]*; do kill -STOP \${p##*/} 2>/dev/null || true; done; echo stopped > stopped; sleep 100000
  after:
    runs-on: ubuntu-24.04
    steps:
      - run: "true"
Y
git init -q -b master "$W/other"; git -C "$W/other" -c user.name=t -c user.email=t@localhost commit -q --allow-empty -m other
git init -q -b master; git config user.name t; git config user.email t@localhost; git remote add origin https://github.com/alice/shop
git add -A; git commit -qm one
"$AZCI" native allow repo alice/shop --yes > /dev/null
for round in first second; do
  began=$(date +%s)
  if "$AZCI" job .github/workflows/hostile.yml hostile --native --at "$(git rev-parse HEAD)" > "$W/$round.txt" 2>&1; then code=0; else code=$?; fi
  echo "$round run: exit $code, $(($(date +%s) - began)) s"
done
log=$(ls -t "$W"/home/jobs/*/log | head -1); grep -E '^(ok|WRONG) ' "$log" || tail -30 "$W/second.txt"
bad=0
[ "$code" = 0 ] || bad=1
says() { if [ "$1" = yes ]; then echo "ok     $2"; else echo "WRONG  $2"; bad=1; fi; }
job() { "$AZCI" job .github/workflows/hostile.yml "$1" --native --at "$(git rev-parse HEAD)" > "$W/$1.txt" 2>&1; }
boxes() { CONTAINERS_CONF=$W/home/box/containers.conf podman --root "$(realpath "$W/home/box")/images" --runroot "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/azci-box" ps -aq | wc -l; }
says "$([ "$(cat "$SECRET")" = "$MARK" ] && echo yes)" "a link of the job leads azci to no file of the user"
says "$(git -C "$W/other" rev-parse -q --verify master > /dev/null && echo yes)" "a link of the job leads azci to no other repository"
if job gone; then says no "a step that ends everything is red"; else says yes "a step that ends everything is red"; fi
setsid "$AZCI" job .github/workflows/hostile.yml stays --native --at "$(git rev-parse HEAD)" > "$W/stays.txt" 2>&1 & STAYS=$!
for _ in $(seq 600); do [ -s "$W/home/places/alice--shop/build/stopped" ] && break; sleep 0.2; done
kill -9 "$STAYS" 2>/dev/null; sleep 1
if job after; then says yes "a job runs after an azci that was killed"; else says no "a job runs after an azci that was killed"; tail -5 "$W/after.txt"; fi
for _ in $(seq 90); do [ "$(boxes)" = 0 ] && break; sleep 2; done
says "$([ "$(boxes)" = 0 ] && echo yes)" "no box stays, also after an azci that was killed"
one() { # NAME WANTED-CODE COMMAND: `azci run --native --attach -- COMMAND` from a folder below the top
  local how; if "$AZCI" run --native --attach -- "$3" > "$W/command.txt" 2>&1; then how=0; else how=$?; fi
  if [ "$how" = "$2" ]; then echo "ok     $1"; else echo "WRONG  $1: exit $how, $2 is right"; tail -5 "$W/command.txt"; bad=1; fi
}
mkdir -p below; cd below
one "a command begins in the folder of the caller" 0 '[ "$PWD" = /home/runner/work/shop/shop/below ]'
one "a command ends with its code" 10 'exit 10'
one "a command sees the changes that are not committed" 0 'echo new > ../uncommitted && git status --short | grep -q uncommitted'
[ -s ../uncommitted ] || { echo "WRONG  the file of the command is not here"; bad=1; }
cd ..
if pgrep -f "$MARK-stays" > /dev/null; then echo "WRONG  a program of the job outlives it"; bad=1; else echo "ok     nothing of the job outlives it"; fi
[ "$bad" = 0 ] && echo "VERDICT ok" || { echo "VERDICT WRONG, look into $W"; exit 1; }
