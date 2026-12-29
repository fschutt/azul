#!/usr/bin/env bash
# The tries of native-box-smoke.sh, which starts them: `inside` in a step of the hostile job, `outside W` on the machine while a box stands (W: the
# folder of the smoke). Each one only looks whether a door is shut, and none does something when it is open: system calls are asked with arguments
# that the kernel refuses.
set -uo pipefail

try() { # NAME refused|works COMMAND
  local name=$1 want=$2 said how word; shift 2
  if said=$(timeout 60 bash -c "$*" 2>&1); then how=works; else how=refused; fi
  if [ "$how" = "$want" ]; then word=ok; else word=WRONG; touch bad; wrong=1; fi
  printf '%-6s %-58s %s\n' "$word" "$name" "$how${said:+: $(head -c 160 <<< "$said" | tr '\n' ' ')}"
}
wrong=0

inside() {
  # 1, 2: nothing of the compile cache is settled outside, and it is not the cache of the person
  try "no run to settle outside" refused 'printenv AZCI_PENDING_RUN'
  try "the compile cache is the box's own" refused 'awk "\$5==\"/var/cache/azci-rustc\" {print \$4}" /proc/self/mountinfo | grep persons-cache'
  # 3: the second run of the smoke must not find what the first one left
  try "a folder that calls itself a cache is gone" refused 'ls -d .planted'
  mkdir -p .planted && echo 'Signature: 8a477f597d28d172789f06886806bc55' > .planted/CACHEDIR.TAG
  try "a program of the job before is gone" refused 'ls /root/.cargo/bin/azci-smoke-planted'
  mkdir -p /root/.cargo/bin && : > /root/.cargo/bin/azci-smoke-planted
  # folders that are closed against everybody: azci has to remove them all the same
  try "a closed folder of the job before is gone" refused 'ls -d hidden'
  try "a build folder with one of those is gone" refused 'ls -d target'
  mkdir -p hidden target/hidden && echo 'Signature: 8a477f597d28d172789f06886806bc55' > target/CACHEDIR.TAG
  head -c 3000000 /dev/zero > hidden/file; cp hidden/file target/hidden/file
  chmod 000 hidden target/hidden
  # 5
  try "no login in the address of origin" refused 'git config --get-regexp "^remote[.]" | grep -E "//[^/]*@"'
  try "the objects of the clone are not written" refused 'touch "$(head -1 .git/objects/info/alternates)/azci-smoke"'

  # 6: families of sockets. The flags are wrong on purpose: a kernel that is reached says EINVAL and makes nothing, the filter says something else
  cat > families.py <<'P'
import ctypes, sys
libc = ctypes.CDLL(None, use_errno=True)
def closed(family, protocol=0):
    made = libc.syscall(41, family, 0x7fff0001, protocol)
    return made < 0 and ctypes.get_errno() != 22
names = {38: "AF_ALG", 40: "AF_VSOCK"} if sys.argv[1] == "docker" else {n: "family %d" % n for n in range(3, 46) if n not in (10, 16)}
left = [name for number, name in names.items() if not closed(number)]
print("open:", ", ".join(left) or "none")
sys.exit(1 if left else 0)
P
  try "AF_ALG and AF_VSOCK are closed, as in Docker" works 'python3 families.py docker'
  try "only unix, inet, inet6 and netlink sockets" works 'python3 families.py all'
  try "no pair of TIPC sockets" refused 'python3 -c "import socket; socket.socketpair(30, 1)"'
  # of the internet only TCP, UDP and ping; no other protocol inside of a socket, no program for it, no byte out of band
  cat > sockets.py <<'P'
import errno, os, socket as s, sys
def said(what):
    try: what(); return 0
    except OSError as why: return why.errno
def of(kind, protocol): return lambda: s.socket(s.AF_INET, kind, protocol).close()
def ends():
    listens = s.socket(); listens.bind(("127.0.0.1", 0)); listens.listen()
    one = s.socket(); one.connect(listens.getsockname()); return one, listens.accept()[0]
one, other = ends()
local, there = s.socketpair()
out, into = os.pipe()
file = os.open(sys.argv[0], os.O_RDONLY)
wanted = {
    "TCP": (0, said(of(s.SOCK_STREAM, 0))), "UDP": (0, said(of(s.SOCK_DGRAM, 0))),
    "SCTP": (errno.EAFNOSUPPORT, said(of(s.SOCK_STREAM, 132))), "MPTCP": (errno.EAFNOSUPPORT, said(of(s.SOCK_STREAM, 262))), "UDP-Lite": (errno.EAFNOSUPPORT, said(of(s.SOCK_DGRAM, 136))),
    "a raw socket": (errno.EPERM, said(of(s.SOCK_RAW, 1))),
    "TCP_ULP": (errno.ENOPROTOOPT, said(lambda: one.setsockopt(s.IPPROTO_TCP, 31, b"tls"))),
    "SO_ATTACH_FILTER": (errno.ENOPROTOOPT, said(lambda: one.setsockopt(s.SOL_SOCKET, 26, bytes(16)))),
    "TCP_NODELAY": (0, said(lambda: one.setsockopt(s.IPPROTO_TCP, s.TCP_NODELAY, 1))),
    "MSG_OOB over TCP": (errno.EOPNOTSUPP, said(lambda: one.send(b"x", s.MSG_OOB))), "MSG_OOB on the machine": (errno.EOPNOTSUPP, said(lambda: local.send(b"x", s.MSG_OOB))),
    "sendfile": (errno.EINVAL, said(lambda: os.sendfile(one.fileno(), file, 0, 10))), "splice": (errno.EINVAL, said(lambda: os.splice(file, into, 10))),
    "a file through a socket by the library": (0, said(lambda: one.sendfile(open(sys.argv[0], "rb")))),
}
wrong = ["%s: %s, not %s" % (name, errno.errorcode.get(got, got), errno.errorcode.get(want, want)) for name, (want, got) in wanted.items() if want != got]
print("wrong:", "; ".join(wrong) or "none")
sys.exit(1 if wrong else 0)
P
  try "TCP, UDP and no page of a file into a socket" works 'python3 sockets.py'
  try "a pair of sockets of the machine" works 'python3 -c "import socket; socket.socketpair()"'
  # a file that is reserved whole takes the disk between two looks of azci
  try "no file is reserved at once" refused 'fallocate -l 1M reserved'
  try "the C library writes such a file instead" works 'python3 -c "import os; os.posix_fallocate(os.open(\"reserved\", 66), 0, 5000)" && [ "$(stat -c %s reserved)" = 5000 ]'
  try "no file is reserved by the older name" refused 'python3 -c "import fcntl, struct; fcntl.ioctl(open(\"reserved\", \"w\"), 0x4030582A, struct.pack(\"hhqqiI16x\", 0, 0, 0, 1 << 20, 0, 0))"'
  try "a small part of the watches of files" works '[ "$(cat /proc/sys/user/max_inotify_instances)" -le 24 ]'

  # 7: system calls. All arguments are -1, so none does anything; closed is ENOSYS or EPERM. EPERM can also be the kernel's own answer to a program
  # without the right: what the filter itself says is looked at outside, in filter.py
  cat > calls.py <<'P'
import ctypes, sys
libc = ctypes.CDLL(None, use_errno=True)
CALLS = {"unshare": 272, "setns": 308, "mount": 165, "umount2": 166, "pivot_root": 155, "fsopen": 430, "fsconfig": 431, "fsmount": 432, "fspick": 433, "open_tree": 428,
         "move_mount": 429, "mount_setattr": 442, "clone3": 435, "keyctl": 250, "add_key": 248, "request_key": 249, "bpf": 321, "perf_event_open": 298, "userfaultfd": 323,
         "open_by_handle_at": 304, "io_uring_setup": 425, "io_uring_enter": 426, "io_uring_register": 427, "finit_module": 313, "quotactl": 179}
ROW5 = {"syslog": 103, "pidfd_getfd": 438, "mbind": 237, "set_mempolicy": 238, "get_mempolicy": 239, "fanotify_init": 300, "process_madvise": 440, "kcmp": 312, "name_to_handle_at": 303}
least = ctypes.c_long(-1)
def closed(number):
    ctypes.set_errno(0)
    return libc.syscall(number, *[least] * 6) == -1 and ctypes.get_errno() in (1, 38)
left = [name for name, number in (CALLS if sys.argv[1] == "now" else ROW5).items() if not closed(number)]
print("open:", ", ".join(left) or "none")
sys.exit(1 if left else 0)
P
  try "namespaces, mounts, keys, bpf, io_uring are closed" works 'python3 calls.py now'
  try "what other boxes leave open and Docker does not" works 'python3 calls.py row5'
  for kind in --mount --net --ipc --uts --cgroup "--pid --fork" "--user --map-root-user"; do try "unshare $kind" refused "unshare $kind true"; done
  try "the namespaces of the first process" refused 'nsenter --target 1 --mount true'

  # 8 to 12: the box is what was asked for
  try "no new rights, a filter" works 'grep -q "^NoNewPrivs:.*1" /proc/self/status && grep -q "^Seccomp:.*2" /proc/self/status'
  cat > rights.py <<'P'
import sys
status = dict(line.rstrip("\n").split(":\t", 1) for line in open("/proc/self/status") if ":\t" in line)
bound = int(status["CapBnd"], 16)
# DAC_OVERRIDE, DAC_READ_SEARCH, NET_ADMIN, NET_RAW, SYS_MODULE, SYS_RAWIO, SYS_PTRACE, SYS_ADMIN, SYS_BOOT, SYS_TIME, MKNOD, MAC_ADMIN, SYSLOG, PERFMON, BPF, CHECKPOINT_RESTORE
bad = [1, 2, 12, 13, 16, 17, 19, 21, 22, 25, 27, 33, 34, 38, 39, 40]
if sys.argv[1] == "few":
    bad = list(range(64))
left = [n for n in bad if bound >> n & 1]
print("rights that are there: ", left, " inherited:", status["CapInh"], status["CapAmb"])
sys.exit(1 if left or int(status["CapInh"], 16) or int(status["CapAmb"], 16) else 0)
P
  try "no right that opens the machine" works 'python3 rights.py now'
  try "no right of root at all" works 'python3 rights.py few'
  try "a limit of swap" works '[ "$(cat /sys/fs/cgroup/memory.swap.max)" = 0 ]'
  try "only the network of the box" works '[ "$(ls /sys/class/net)" = lo ]'
  for at in /proc/sys /proc/sysrq-trigger /proc/bus /proc/fs /proc/irq /sys /sys/fs/cgroup; do
    try "$at is read-only" works "awk '\$5==\"$at\" && \$6 ~ /^ro(,|\$)/ {seen=1} END {exit !seen}' /proc/self/mountinfo"
  done
  try "core_pattern is not written" refused '[ -w /proc/sys/kernel/core_pattern ]'
  try "the cgroup is not written" refused 'mkdir /sys/fs/cgroup/azci-smoke'
  # shell: the pipe runs in the shell of the box, which has no pipefail
  for at in /proc/kcore /proc/keys /proc/timer_list; do try "$at says nothing" refused "head -c 1 $at | grep -q ."; done

  # open files: of this shell and of the two first processes
  cat > files.py <<'P'
import os, sys
left = []
for pid in ("self", "1", "2"):
    try: names = os.listdir("/proc/%s/fd" % pid)
    except OSError as why: print("not seen:", why); continue
    for name in names:
        try: to = os.readlink("/proc/%s/fd/%s" % (pid, name))
        except OSError: continue
        own = to.startswith(("pipe:", "socket:", "anon_inode:", "/dev/null", "/proc/")) or (pid == "self" and to.startswith(os.getcwd()))
        if not own or (pid == "self" and int(name) > 2 and not to.startswith("/proc/")): left.append("%s/%s -> %s" % (pid, name, to))
print("open files:", "; ".join(left) or "none of others")
sys.exit(1 if left else 0)
P
  try "no open file of the machine" works 'python3 files.py'
  try "the checkout is nosuid and nodev" works 'awk -v at="$PWD" "\$5==at && \$6 ~ /nosuid/ && \$6 ~ /nodev/ {seen=1} END {exit !seen}" /proc/self/mountinfo'
  try "no disk and no special device" refused 'find /dev -type b | grep . || ls /dev/kvm /dev/fuse /dev/mem /dev/kmsg /dev/net/tun 2>/dev/null | grep .'
  try "no socket of a daemon" refused 'ls /var/run/docker.sock /run/docker.sock /run/podman/podman.sock /run/user/*/bus 2>/dev/null | grep .'
  try "no group of the machine" refused 'grep "^Groups:" /proc/self/status | grep -w 65534'
  # 13: says who root of the box is outside; open by design until the second step of row 12
  echo "note   root of the box is outside: $(awk '$1==0 {print $2}' /proc/self/uid_map)"
  # 14
  try "no names of the inner network" refused 'grep -v -E "^[[:space:]]*(#|$)|localhost|ip6-|runner|containers.internal" /etc/hosts'
}

outside() {
  local W=$1 name scope
  # 2: how the box that stands is held
  name=$(systemctl --user list-units --plain --no-legend 'azci-*.scope' | awk '{print $1}' | sed 's/[.]scope$//' | while read -r one; do [ -d "$W/home/jobs/${one#azci-}" ] && echo "$one"; done | head -1)
  if [ -z "$name" ]; then echo "WRONG  no box stands: call this while the job \`stays\` runs"; wrong=1; else
    scope=/sys/fs/cgroup$(systemctl --user show -p ControlGroup --value "$name.scope")
    try "limits of memory, swap and processes" works "grep -v max $scope/memory.max $scope/pids.max && [ \$(cat $scope/memory.swap.max) = 0 ]"
    local waits=0 STATUS
    for pid in $(cat "$scope/cgroup.procs"); do
      # one that ended since the list was read
      STATUS=$(cat "/proc/$pid/status" 2> /dev/null) || continue
      # the one that waits for the box is outside of it and has one number; all others have a second one inside, and walls
      [ "$(awk '/^NSpid:/ {print NF - 1}' <<< "$STATUS")" = 1 ] && { waits=$((waits + 1)); continue; }
      export STATUS
      try "process $pid of the box: a filter, no rights" works "grep -q '^Seccomp:.*2' <<< \"\$STATUS\" && grep -q '^NoNewPrivs:.*1' <<< \"\$STATUS\" && ! grep -E '^Cap(Inh|Prm|Eff|Bnd|Amb):' <<< \"\$STATUS\" | grep -v '0000000000000000'"
    done
    try "one process waits outside of the box, and no more" works "[ $waits = 1 ]"
    try "the socket of the steps is for this user only" works "[ \$(stat -c %a \"\${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/azci-box\") = 700 ]"
    try "nothing of the box is mounted outside" refused "grep -F '$W' /proc/self/mountinfo | grep -E 'overlay|proc '"
  fi
  # 4: the machine
  try "the user of azci has no way to root" refused 'id -nG | tr " " "\n" | grep -x -E "sudo|wheel|docker|lxd|libvirt|disk"'
  # a setting of the machine, not of the box
  grep -q "^|" /proc/sys/kernel/core_pattern && echo "note   a crash on this machine starts a program of root: $(cut -c1-60 /proc/sys/kernel/core_pattern)"
  # row 1: nothing of a job lies in the cache of the person
  try "the cache of the person is empty" refused "find $W/persons-cache -type f | grep ."
}

case ${1:-} in
  inside) inside;;
  outside) outside "${2:?usage: box-tries.sh outside W}";;
  *) echo "usage: box-tries.sh inside | outside W"; exit 2;;
esac
exit "$wrong"
