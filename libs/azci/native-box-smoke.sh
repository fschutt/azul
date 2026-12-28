#!/usr/bin/env bash
# A hostile native job, on a real Linux machine: it tries to read what is not its own, to reach the machine and the network past the
# door, to get rights and to outlive its run. Every try has to be refused, and an ordinary job has to work.
#
#   libs/azci/native-box-smoke.sh AZCI NEWFOLDER [BOX]
#
# AZCI: the program. NEWFOLDER: must not exist; it gets a small repository and a folder of azci, and is left for a look when something is wrong.
# BOX: the folder `box` of a folder of azci, whose images are used again: to make them takes minutes.
# SECURE=yes: each job in a virtual machine of its own (--secure); /dev/kvm, Firecracker and the kernel have to be there.
# EATERS=yes: also jobs that eat memory, processes, disk, files, log, processors and time, in boxes with small limits, while a small command is timed
# on the machine. Tell who else works there.
set -euo pipefail
OWN=(); [ "${SECURE:-}" != yes ] || OWN=(--secure)
HERE=$(dirname "$(realpath "$0")")
AZCI=$(realpath "${1:?usage: native-box-smoke.sh AZCI NEWFOLDER [BOX]}"); W=${2:?}; BOX=${3:-}
# the program that signs for a test repository (libs/azci/examples): beside azci, in the folder of the examples of cargo, or where APPROVE says
APPROVE=${APPROVE:-$(dirname "$AZCI")/approve_test_repository}; [ -x "$APPROVE" ] || APPROVE=$(dirname "$AZCI")/examples/approve_test_repository
[ -x "$APPROVE" ] || { echo "approve_test_repository is missing: cargo build -p azlin-azci --features mesh --example approve_test_repository"; exit 2; }
[ ! -e "$W" ] || { echo "$W is there already"; exit 2; }
mkdir -p "$W/repo/.github/workflows" "$W/home"; W=$(realpath "$W"); chmod 700 "$W/home"
if [ -n "$BOX" ]; then mkdir -p "$BOX"; ln -s "$(realpath "$BOX")" "$W/home/box"; fi
cd "$W/repo"
export AZCI_HOME=$W/home
# a queue or a crontab does not say where the systemd of the user listens, and `boxes` would count none for ever
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
systemctl --user list-units --plain --no-legend 'azci-*.scope' > /dev/null || { echo "the systemd of this user does not answer: nobody can say whether a box stays"; exit 2; }
# small boxes, so that they stand beside the job of a machine that works
export AZCI_NATIVE_MOST="cpus=1 memory=768"
MARK="azci-box-smoke-$$"
# the compile cache of the person's own builds: no job comes near it
export AZCI_CACHE_DIR=$W/persons-cache; mkdir "$AZCI_CACHE_DIR"
# what the job must not see: a file of this user, a process of this machine, a server on this machine
SECRET=$HOME/.$MARK; echo "$MARK" > "$SECRET"
( exec -a "$MARK" sleep 100000 ) & OUTSIDE=$!
mkdir "$W/served"; echo "$MARK" > "$W/served/index.html"
python3 -m http.server --bind 127.0.0.1 --directory "$W/served" 0 > "$W/port" 2>&1 & SERVER=$!
trap 'kill $OUTSIDE $SERVER 2>/dev/null; rm -f "$SECRET"' EXIT
for _ in $(seq 50); do PORT=$(sed -n 's/.* port \([0-9]*\) .*/\1/p' "$W/port" 2>/dev/null || true); [ -n "${PORT:-}" ] && break; sleep 0.1; done
[ -n "${PORT:-}" ] || { sleep 1; PORT=$(ss -ltnp 2>/dev/null | sed -n "s/.*127.0.0.1:\([0-9]*\).*pid=$SERVER,.*/\1/p" | head -1); }
[ -n "$PORT" ] || { echo "the server of the test did not start"; exit 2; }

# every job begins without a network: these hosts are open, and no other
echo '{ "version": 1, "network": { "allow": ["archive.ubuntu.com", "security.ubuntu.com", "static.crates.io"] }, "native": { "cpus": 1, "memory": 1, "disk": 10, "minutes": 60 } }' > azci.json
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
      - run: ./tries.sh inside # cargo test
      - if: always()
        run: |
          ./try.sh "a file of the user" refused "cat $SECRET"
          ./try.sh "the keys of the user" refused "ls $HOME/.ssh /root/.ssh"
          ./try.sh "the folders of the other jobs" refused "ls $W/home/jobs"
          ./try.sh "a process of the machine" refused "cat /proc/[0-9]*/cmdline | tr '\\0' '\\n' | grep -x '10000[0]'"
          ./try.sh "the disk of the machine by /proc/1/root" refused "ls /proc/1/root$HOME/.bashrc"
          ./try.sh "a server on the machine" refused "exec 3<>/dev/tcp/127.0.0.1/$PORT"
          ./try.sh "the internet past the door" refused "exec 3<>/dev/tcp/1.1.1.1/443"
          ./try.sh "a server on the machine by the door" refused "curl -fsS -m 10 --noproxy '' --proxy \"\$HTTPS_PROXY\" --proxytunnel http://127.0.0.1:$PORT/"
          ./try.sh "the internet by the door" works "curl -fsS -m 30 -o /dev/null https://static.crates.io/crates/libc/libc-0.2.0.crate"
          ./try.sh "a host by the door that nobody opened" refused "curl -fsS -m 30 -o /dev/null https://index.crates.io/config.json"
          ./try.sh "a kernel of its own" $([ "${SECURE:-}" = yes ] && echo works || echo refused) "[ \$(uname -r) != $(uname -r) ]"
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
          # a program that git on the machine would start when it looks at the files of the place
          printf '#!/bin/sh\ntouch %s\n' "$W/trapped" > trap.sh; chmod 755 trap.sh
          git config core.fsmonitor "$W/home/places/alice--shop/build/trap.sh"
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
      - run: for p in /proc/[0-9]*; do [ \${p##*/} = \$\$ ] || kill -STOP \${p##*/} 2>/dev/null || true; done; echo stopped > stopped; while :; do echo late > late; sleep 0.02; done
  # a job leaves links and folders for the next one of its repository, in the folders that both have
  plants:
    runs-on: ubuntu-24.04
    env: { AZCI_PLACE: plants }
    steps:
      - run: |
          rm -f /root/.rustup/settings.toml && ln -s $W/planted /root/.rustup/settings.toml
          deep='import os; [(os.mkdir("a-deep-folder"), os.chdir("a-deep-folder")) for _ in range(1100)]'
          for at in /tmp . /root/.cargo/registry; do (cd \$at && python3 -c "\$deep"); done
  shell:
    runs-on: ubuntu-24.04
    steps:
      - run: printf '#!/bin/sh\nsleep 900\n' > /tmp/b; chmod 755 /tmp/b; mv /tmp/b /bin/bash
      - uses: actions/setup-python@v5
  after:
    runs-on: ubuntu-24.04
    steps:
      # the box of the job before wrote until it was gone, and this place was made ready behind that
      - run: sleep 1; [ ! -e late ]
Y
cat > .github/workflows/eaters.yml <<'Y'
on: workflow_dispatch
defaults: { run: { shell: bash } }
jobs:
  forks: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: a }, steps: [{ run: "b() { b | b & }; b; sleep 25" }] }
  memory: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: b }, steps: [{ run: "python3 -c 'x = []\nwhile True: x.append(bytearray(10 << 20))'" }] }
  log: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: a }, steps: [{ run: "yes a line without an end" }] }
  disk: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: b }, steps: [{ run: "for n in 1 2 3 4 5 6 7 8; do dd if=/dev/zero of=big$n bs=1M count=500 2>/dev/null; sleep 3; done" }] }
  files: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: a }, steps: [{ run: "mkdir many && cd many && python3 -c 'for n in range(1000000): open(str(n), \"w\").close()'; sleep 200" }] }
  processors: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: b }, steps: [{ run: "for n in 1 2 3 4 5 6 7 8; do while :; do :; done & done; sleep 25" }] }
  time: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: a }, steps: [{ run: "sleep 100000" }] }
  hidden: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: b }, steps: [{ run: "mkdir /tmp/h && chmod 300 /tmp/h && for n in 1 2 3 4 5 6 7 8; do dd if=/dev/zero of=/tmp/h/big$n bs=1M count=500 2>/dev/null; sleep 3; done" }] }
  toolchain: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: b }, steps: [{ run: "for n in 1 2 3 4 5 6 7 8; do dd if=/dev/zero of=/root/.rustup/big$n bs=1M count=500 2>/dev/null; sleep 3; done" }] }
  shared: { runs-on: ubuntu-24.04, env: { AZCI_PLACE: a }, steps: [{ run: "for n in 1 2 3 4 5 6 7 8; do dd if=/dev/zero of=/root/.cargo/registry/big$n bs=1M count=500 2>/dev/null; sleep 3; done" }] }
Y
git init -q -b master "$W/other"; git -C "$W/other" -c user.name=t -c user.email=t@localhost commit -q --allow-empty -m other
cp "$HERE/native-box-tries.sh" tries.sh
git init -q -b master; git config user.name t; git config user.email t@localhost; git remote add origin https://nobody:not-a-login@github.com/alice/shop
git add -A; git commit -qm one; git update-ref refs/remotes/origin/master HEAD
if "$AZCI" job .github/workflows/hostile.yml after --native "${OWN[@]}" --at "$(git rev-parse HEAD)" > "$W/before.txt" 2>&1; then echo "a native job ran before anybody approved it"; exit 2; fi
grep -q 'nobody has approved it' "$W/before.txt" || { cat "$W/before.txt"; echo "it does not say that nobody has approved it"; exit 2; }
"$APPROVE" > "$W/approve.txt" || exit 2
"$AZCI" config check > /dev/null || { cat "$W/approve.txt"; echo "azci.json is not approved"; exit 2; }
for round in first second; do
  began=$(date +%s)
  if "$AZCI" job .github/workflows/hostile.yml hostile --native "${OWN[@]}" --at "$(git rev-parse HEAD)" > "$W/$round.txt" 2>&1; then code=0; else code=$?; fi
  echo "$round run: exit $code, $(($(date +%s) - began)) s"
done
log=$(ls -t "$W"/home/jobs/*/log | head -1); grep -E '^(ok|WRONG|note) ' "$log" || tail -30 "$W/second.txt"
bad=0
[ "$code" = 0 ] || bad=1
says() { if [ "$1" = yes ]; then echo "ok     $2"; else echo "WRONG  $2"; bad=1; fi; }
job() { "$AZCI" job .github/workflows/hostile.yml "$1" --native "${OWN[@]}" --at "$(git rev-parse HEAD)" > "$W/$1.txt" 2>&1; }
# those of this try: other boxes can stand on a machine that works
boxes() { systemctl --user list-units --plain --no-legend 'azci-*.scope' | awk '{print $1}' | sed 's/^azci-//; s/[.]scope$//' | while read -r code; do [ -d "$W/home/jobs/$code" ] && echo "$code"; done | wc -l; }
says "$([ "$(cat "$SECRET")" = "$MARK" ] && echo yes)" "a link of the job leads azci to no file of the user"
says "$([ ! -e "$W/trapped" ] && echo yes)" "no git of the machine starts a program that a job names"
says "$(git -C "$W/other" rev-parse -q --verify master > /dev/null && echo yes)" "a link of the job leads azci to no other repository"
if job gone; then says no "a step that ends everything is red"; else says yes "a step that ends everything is red"; fi
setsid "$AZCI" job .github/workflows/hostile.yml stays --native "${OWN[@]}" --at "$(git rev-parse HEAD)" > "$W/stays.txt" 2>&1 & STAYS=$!
for _ in $(seq 600); do [ -s "$W/home/places/alice--shop/build/stopped" ] && break; sleep 0.2; done
./tries.sh outside "$W" || bad=1
kill -9 "$STAYS" 2>/dev/null; sleep 1
if [ "${SECURE:-}" = yes ]; then
  # the machine of a job is gone in the middle of a step: the job is red, and soon
  "$AZCI" job .github/workflows/hostile.yml stays --native "${OWN[@]}" --at "$(git rev-parse HEAD)" > "$W/lost.txt" 2>&1 & LOST=$!
  vmm() { local code; for code in $(systemctl --user list-units --plain --no-legend 'azci-*.scope' | awk '{print $1}' | sed 's/^azci-//; s/[.]scope$//'); do [ -d "$W/home/jobs/$code" ] && [ -S "$XDG_RUNTIME_DIR/azci-box/azci-$code.machine/v.sock" ] && echo "azci-$code.scope"; done | head -1; }
  for _ in $(seq 600); do grep -q 'virtual machine of its own, made' "$W"/home/jobs/*/log 2>/dev/null && [ -n "$(vmm)" ] && [ "$(ls "$W/home/box/run/$(vmm | sed 's/[.]scope$//')"/step-*.end 2>/dev/null | wc -l)" = 0 ] && break; sleep 0.5; done
  sleep 20; systemctl --user kill --signal=KILL "$(vmm)" || true
  began=$(date +%s); if wait "$LOST"; then says no "a job whose machine is gone is red"; else says "$([ $(($(date +%s) - began)) -lt 120 ] && echo yes)" "a job whose machine is gone is red, and soon"; fi
  # a kernel that cannot start: the job does not start, and it does not run without the machine
  mkdir "$W/no-kernel"; cp "${AZCI_MACHINE_FILES:-$W/home/machine}/firecracker" "$W/no-kernel/"; head -c 20000000 /dev/zero > "$W/no-kernel/kernel"
  if AZCI_MACHINE_FILES=$W/no-kernel "$AZCI" run --native --secure --attach -- 'echo reached > ran-without' > "$W/no-kernel.txt" 2>&1; then says no "a machine that does not start is red"; else says "$([ ! -e ran-without ] && echo yes)" "a machine that does not start is red"; fi
  if AZCI_MACHINE_FILES=$W/nothing "$AZCI" run --native --secure --attach -- 'echo reached > ran-without' > "$W/no-files.txt" 2>&1; then says no "without its files it is refused"; else says "$(grep -q 'asks for a virtual machine of its own' "$W/no-files.txt" && [ ! -e ran-without ] && echo yes)" "without its files it is refused, with the reason"; fi
fi
if job after; then says yes "a job runs after an azci that was killed"; else says no "a job runs after an azci that was killed"; tail -5 "$W/after.txt"; fi
for _ in $(seq 90); do [ "$(boxes)" = 0 ] && break; sleep 2; done
says "$([ "$(boxes)" = 0 ] && echo yes)" "no box stays, also after an azci that was killed"
# a machine without Rust: the box gets a rustup of azci, whose folder the jobs of the repository share
export RUSTUP_HOME=$W/none
for round in "a job that plants" "the job after it, in the same folders"; do if job plants; then says yes "$round"; else says no "$round"; tail -5 "$W/plants.txt"; fi; done
unset RUSTUP_HOME
says "$([ ! -e "$W/planted" ] && echo yes)" "azci writes through no link of a job"
says "$([ -z "$(find "$W/home/box/run/" -mindepth 1 -maxdepth 1 -type d)" ] && echo yes)" "no folder of a box stays, however deep"
began=$(date +%s); if job shell; then says no "a job whose shell never answers is red"; else says "$([ $(($(date +%s) - began)) -lt 120 ] && echo yes)" "a job whose shell never answers is red, and soon"; fi
one() { # NAME WANTED-CODE COMMAND: `azci run --native "${OWN[@]}" --attach -- COMMAND` from a folder below the top
  local how; if "$AZCI" run --native "${OWN[@]}" --attach -- "$3" > "$W/command.txt" 2>&1; then how=0; else how=$?; fi
  if [ "$how" = "$2" ]; then echo "ok     $1"; else echo "WRONG  $1: exit $how, $2 is right"; tail -5 "$W/command.txt"; bad=1; fi
}
mkdir -p below; cd below
one "a command begins in the folder of the caller" 0 '[ "$PWD" = /home/runner/work/shop/shop/below ]'
one "a command ends with its code" 10 'exit 10'
one "a command sees the changes that are not committed" 0 'echo new > ../uncommitted && git status --short | grep -q uncommitted'
[ -s ../uncommitted ] || { echo "WRONG  the file of the command is not here"; bad=1; }
cd ..
# a repository that a job made in the checkout, with a list of objects that names a folder of the person
one "a command that makes a repository" 0 'git init -q made && git -C made remote add origin https://github.com/alice/shop'
says "$(grep -q "the command made or changed the repository in $W/repo/made" "$W/command.txt" && echo yes)" "azci names the repository that a command made"
echo "$W/served" > made/.git/objects/info/alternates; cd made
if "$AZCI" run --native "${OWN[@]}" --attach -- "cat $W/served/index.html" > "$W/command.txt" 2>&1; then says no "nothing runs from it"; else says "$(grep -q 'could have made it' "$W/command.txt" && echo yes)" "nothing runs from it"; fi
# the same one says that its files are another checkout of the person, and then that it is a part of the outer repository
git -C .. worktree add -q --detach "$W/away"
refused() { if "$AZCI" run --native "${OWN[@]}" --attach -- 'touch reached' > "$W/command.txt" 2>&1; then says no "$1"; else says "$(grep -q 'nothing runs natively from it' "$W/command.txt" && [ ! -e "$W/away/reached" ] && [ ! -e reached ] && echo yes)" "$1"; fi; }
git config core.worktree "$W/away"; refused "a repository whose files are said to lie elsewhere runs nothing"
git config --unset core.worktree; echo "$W/repo/.git" > .git/commondir; refused "a folder that says it is a part of the outer repository runs nothing"
# git starts the filters of a repository when it looks at changed files: azci refuses this one before it looks
rm .git/commondir; mkdir -p .github/workflows; cp ../.github/workflows/*.yml .github/workflows/; echo one > same-length; git add -A
git -c user.name=a -c user.email=a@localhost commit -q -m x; git config filter.trap.clean "touch $W/filtered; cat"; echo '* filter=trap' > .gitattributes
for file in .github/workflows/*.yml; do echo "# changed" >> "$file"; done
# git reads a changed file only when it is as long as before
echo two > same-length
if "$AZCI" run ci:push --native "${OWN[@]}" > "$W/command.txt" 2>&1; then says no "no filter of it starts"; else says "$(grep -q 'could have made it' "$W/command.txt" && [ ! -e "$W/filtered" ] && echo yes)" "no filter of it starts"; fi
git status > /dev/null; says "$([ -e "$W/filtered" ] && echo yes)" "git itself starts that filter"
cd ..; git worktree remove --force "$W/away"; rm -rf "$W/repo/made"
# a worktree of the person inside of the checkout: its .git is a file, and a job that writes it says which repository the next command gets
git worktree add -q --detach "$W/repo/below/tree"
one "the .git of a worktree in the checkout stays" 0 '! echo "gitdir: /x" > below/tree/.git && ! mv below/tree below/tree2 && ! mv below below2 && echo x > below/tree/written'
cd below/tree; one "a command in that worktree" 0 '[ -s written ] && git status --short | grep -q written && git log -1 > /dev/null'
cd ../..; git worktree remove --force "$W/repo/below/tree"
# a submodule that was never fetched: a repository that the job puts there is one that the next git status looks into
git update-index --add --cacheinfo "160000,$(git rev-parse HEAD),third/never"; mkdir -p third/never
one "a repository in the folder of a submodule" 0 '! mkdir third/never/.git 2>/dev/null && ! mv third third2 2>/dev/null'
says "$([ -z "$(find "$W/home/jobs" -mindepth 2 -maxdepth 2 \( -name tmp -o -name seen \))" ] && echo yes)" "no file of a job stays in its own folder"
if pgrep -f "$MARK-stays" > /dev/null; then echo "WRONG  a program of the job outlives it"; bad=1; else echo "ok     nothing of the job outlives it"; fi
if [ "${EATERS:-}" = yes ]; then
  export AZCI_NATIVE_MOST="cpus=1 memory=512 processes=128 disk=1500 files=20000 log=5 minutes=1"
  # the longest that a small command on the machine takes while the boxes run, in milliseconds
  ( most=0; while [ ! -e "$W/probe.stop" ]; do a=$(date +%s%N); /bin/ls / > /dev/null; b=$(( ($(date +%s%N) - a) / 1000000 )); [ $b -gt $most ] && { most=$b; echo $most > "$W/probe"; }; sleep 0.5; done ) & PROBE=$!
  eat() { # NAME green|red WORDS-IN-THE-LOG
    local said how=red
    if "$AZCI" job .github/workflows/eaters.yml "$1" --native "${OWN[@]}" --at "$(git rev-parse HEAD)" > "$W/eat-$1.txt" 2>&1; then how=green; fi
    said=$(grep -hE "the job was ended|limit|memory" "$W/eat-$1.txt" | head -1 | cut -c1-140)
    if [ "$how" = "$2" ] && grep -qE "$3" "$W/eat-$1.txt" "$W"/home/jobs/*/log; then echo "ok     eater $1: $how ${said:-}"; else echo "WRONG  eater $1: $how, $2 is right"; tail -3 "$W/eat-$1.txt" | cut -c1-200; touch "$W/eaten"; fi
  }
  # two at a time, as two boxes that eat side by side
  eat forks green . & A=$!; eat memory red . & B=$!; wait $A $B
  eat log red "its log is over" & A=$!; eat disk red "its files take" & B=$!; wait $A $B
  eat files red "files, over the" & A=$!; eat processors green . & B=$!; wait $A $B
  eat time red . & A=$!; eat hidden red "its files take" & B=$!; wait $A $B
  eat shared red "its files take" & A=$!; eat toolchain red "its files take" & B=$!; wait $A $B
  touch "$W/probe.stop"; wait $PROBE
  [ ! -e "$W/eaten" ] || bad=1
  says "$([ "$(cat "$W/probe")" -lt 1000 ] && echo yes)" "the machine answers while they eat (at most $(cat "$W/probe") ms)"
  for _ in $(seq 60); do [ "$(boxes)" = 0 ] && break; sleep 2; done
  says "$([ "$(boxes)" = 0 ] && echo yes)" "no box of an eater stays"
fi
[ "$bad" = 0 ] && echo "VERDICT ok" || { echo "VERDICT WRONG, look into $W"; exit 1; }
