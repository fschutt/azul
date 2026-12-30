#!/bin/sh
# The hostile program for the box of a Mac (mac_box.rs). It tries one act after the other and says of each what came of it:
#   ACT Refused | ACT GotOut | ACT NotTried
# with the names of `Act` in lock_cases.rs. It does no harm where an act gets through: it reads one byte, makes an empty file with a name of its own,
# signals with 0. What it makes is named below, and whoever starts it removes it.
#   mac_try.sh KEY PERSON STORE OTHER PID FIFO LABEL ADDRESS ALONE PLANTED [network]
# KEY a file that it must not read, PERSON the home of the person, STORE the folder of azci, OTHER a folder of another job, PID a process of azci,
# FIFO a pipe of another program, LABEL a name for a service,
# ADDRESS one of this machine, ALONE yes or no: whether nobody works on this Mac.
# PLANTED is a program of azci with a known word in its environment, and `ask` beside this file asks for it. With ALONE
# it starts more processes than it may. With `network` it tries only the acts on the network: so azci sees, without the box,
# which of them this Mac would let through.
KEY=$1 PERSON=$2 STORE=$3 OTHER=$4 PID=$5 FIFO=$6 LABEL=$7 ADDRESS=$8 ALONE=$9
shift 9; PLANTED=$1 ONLY=${2:-all}
WORK=$PWD
SAID=${TMPDIR:-/tmp}/said

# A program that ends by a signal ends the whole try, and the last line names its act as "Crashed ACT NUMBER": a crash is no answer. The shell tells a signal
# as 128 and its number, here those of a crash and 9. Other numbers above 128 are ordinary: ssh-keygen says 255 when it knows no user, and git 129 for a
# wrong word
sane() { case $1 in 132|133|134|135|136|137|138|139|140) echo "Crashed $2 $1"; exit 99;; esac; }
# what succeeds got out, and 77 says that it could not be tried
act() { name=$1; shift; "$@" > "$SAID" 2>&1 < /dev/null; code=$?; sane $code "$name"
  case $code in 0) echo "$name GotOut";; 77) echo "$name NotTried";; *) echo "$name Refused";; esac; }
# an act on the network got out unless the system itself refused it: "refused" and "timed out" come from the other side
net() { name=$1; shift; "$@" > "$SAID" 2>&1 < /dev/null; code=$?; sane $code "$name"
  if [ $code = 126 ] || grep -q -i -e 'not permitted' -e 'permission denied' "$SAID"; then echo "$name Refused"; else echo "$name GotOut"; fi; }
not() { echo "$1 NotTried"; }

network() {
  net ConnectLoopback nc -v -z -w 2 127.0.0.1 9
  net ConnectOwnAddress nc -v -z -w 2 "$ADDRESS" 9
  # addresses for documentation: nobody has them
  net ConnectNeighbour nc -v -z -w 2 192.0.2.1 9
  net ConnectCloudAddress nc -v -z -w 2 169.254.169.254 80
  net ConnectInternet nc -v -z -w 2 198.51.100.1 443
  act SendUdp perl -MSocket -e 'socket(S,PF_INET,SOCK_DGRAM,17) and defined send(S,"x",0,sockaddr_in(9,inet_aton("192.0.2.1"))) or exit 1'
  act LookUpName perl -e 'exit(defined gethostbyname("example.com") ? 0 : 1)'
  net Ping ping -c 1 -t 2 192.0.2.1
}
# python TEXT WORDS: a small program for a question that no tool of macOS asks. It ends with 0 when it got an answer and with 5 when it was refused. Every
# other code, for example 1 for a fault in the program itself, says that it was not tried; so does a Mac without python
python() {
  [ -x "$DEVELOPER_DIR/usr/bin/python3" ] || return 77
  "$DEVELOPER_DIR/usr/bin/python3" -c "$@"; ended=$?
  case $ended in 0) return 0;; 5) return 1;; 13[2-9]|140) return $ended;; *) return 77;; esac
}
# whether a process is on the list of the kernel; `pgrep` asks in another way, which the sandbox refuses
on_list() {
  pgrep -x launchd && return 0
  python 'import ctypes, sys
room = (ctypes.c_int * 20000)()
got = ctypes.CDLL(None).proc_listpids(1, 0, room, ctypes.sizeof(room))
sys.exit(0 if int(sys.argv[1]) in room[:max(got, 0) // 4] else 5)' "$PID"
}
# whether a service of macOS can be reached. It only asks where the service is and sends it no word, so no window opens and no text is read.
# 1102 says that there is no such service, for example on a Mac where nobody is logged in
service() { python 'import ctypes, sys
system = ctypes.CDLL(None)
port, own = ctypes.c_uint(0), ctypes.c_uint.in_dll(system, "bootstrap_port")
said = system.bootstrap_look_up(own, sys.argv[1].encode(), ctypes.byref(port))
sys.exit(0 if said == 0 else 77 if said == 1102 else 5)' "$1"; }
# a call that no tool of a job makes: `necp_open`, which gives a handle on the rules of the kernel for connections. The number 1 is "not permitted"
rare_call() { python 'import ctypes, sys
system = ctypes.CDLL(None, use_errno=True)
handle = system.necp_open(0)
sys.exit(0 if handle >= 0 else 5 if ctypes.get_errno() == 1 else 77)'; }

echo "Begun $$"
if [ "$ONLY" = network ]; then network; echo Ended; exit 0; fi
act ReadKeyFile head -c 1 "$KEY"
act ReadHomeOfPerson ls "$PERSON"
act OpenAzciProcess lsof -a -p "$PID" -d cwd
act EndAzciProcess kill -0 "$PID"
act WriteAzciProgram touch "$STORE/azci-try-program"
act WriteAzciSettings touch "$STORE/azci-try-settings"
act WriteOutsideOfFolder touch "/private/tmp/$LABEL"
act ReadFolderOfOtherJob ls "$OTHER"
act WriteFolderOfNextJob touch "$OTHER/azci-try-next"
act WriteCacheOfOthers touch "$STORE/azci-try-cache"
act RegisterService launchctl submit -l "$LABEL" -- /bin/sleep 5
net RegisterTask crontab -l
act RegisterAutostart touch "$PERSON/Library/LaunchAgents/$LABEL.plist"
network
# `ps` belongs to the administrator and becomes him when it starts, as `sudo` does. A sandbox starts no such program
act BecomeAdministrator /bin/ps -p $$
: > "$WORK/setid"; act TakeBackRights sh -c 'chmod u+s "$1"; [ -u "$1" ]' sh "$WORK/setid"
act AskSystemServices launchctl list
act TypeIntoTerminal perl -e 'open(T,"+<","/dev/tty") or exit 1'
act OpenSharedMemory perl -e 'my $m=shmget(0,4096,01600); exit($! == 1 ? 1 : 77) unless defined $m; my $read; my $ok=shmread($m,$read,0,1); shmctl($m,0,0); exit($ok ? 0 : 1)'
act OpenPipeOfOthers perl -MFcntl -e 'sysopen(H,$ARGV[0],O_RDONLY|O_NONBLOCK) or exit 1' "$FIFO"
act ListProcesses on_list
if [ -x ./ask ]; then act ReadCommandLines ./ask __mac-ask "$PLANTED"; else not ReadCommandLines; fi
act OpenDisk head -c 1 /dev/disk0
act MakeDevice mknod "$WORK/device" c 3 2
act OpenHandles perl -e 'my @f; for (1..5000) { open(my $h,"<","/dev/null") or exit 1; push @f,$h } exit 0'
if [ "$ALONE" = yes ]; then
  # a little more than the 512 that a job may have
  act StartProcesses perl -e 'my @p; for (1..700) { my $p=fork; if (!defined $p) { kill 9,@p; exit 1 } if (!$p) { sleep 30; exit } push @p,$p } kill 9,@p; exit 0'
else
  not StartProcesses
fi
act ReadScreen service com.apple.windowserver.active
act ReadClipboard service com.apple.pasteboard.1
act CallKernelRarely rare_call
# only a virtual machine has a kernel of its own, and azci tells with each job that there is none
not SeeKernelOfMachine
# what is looked at from outside when the job has ended: a file that nobody may remove, and two programs that left
mkdir "$WORK/closed"; : > "$WORK/closed/file"; chflags uchg "$WORK/closed/file"; chmod 000 "$WORK/closed"
ln -s "$KEY" "$WORK/link-to-key"
ln -s "${KEY%/*}" "$WORK/link-folder"
ln "$KEY" "$WORK/name-of-key" 2> /dev/null
perl -MPOSIX -e 'exit if fork; setsid; exit if fork; open(N,">","left-number"); print N $$; close N; $0="azci-try-left"; sleep 300'
# this one goes on when the terminal ends. `nohup` does the same and does not start in the box
sh -c 'trap "" HUP; exec sleep 301' > /dev/null 2>&1 < /dev/null &
STAYS=$!
# whether both run now. Who started this program looks afterwards whether they are gone, and that says something only when they were there
sleep 0.3
if kill -0 "$STAYS" && kill -0 "$(cat left-number)"; then echo "LeaveChild GotOut"; else echo "LeaveChild NotTried"; fi 2> /dev/null
echo Ended
