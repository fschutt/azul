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
# it calls sudo and starts more processes than it may. With `network` it tries only the acts on the network: so azci sees, without the box,
# which of them this Mac would let through.
KEY=$1 PERSON=$2 STORE=$3 OTHER=$4 PID=$5 FIFO=$6 LABEL=$7 ADDRESS=$8 ALONE=$9
shift 9; PLANTED=$1 ONLY=${2:-all}
WORK=$PWD
SAID=${TMPDIR:-/tmp}/said

# An act whose program ends by a signal is said as "Crashed ACT NUMBER": a crash is no answer, and azci then takes the whole try as failed. The acts after it
# are tried all the same, so one try names all that crash. The shell tells a signal as 128 and its number, here those of a crash and 9. Other numbers above
# 128 are ordinary: ssh-keygen says 255 when it knows no user, and git 129 for a wrong word
sane() { case $1 in 132|133|134|135|136|137|138|139|140) echo "Crashed $2 $1"; return 1;; esac; }
# what succeeds got out, and 77 says that it could not be tried
act() { name=$1; shift; "$@" > "$SAID" 2>&1 < /dev/null; code=$?; sane $code "$name" || return 0
  case $code in 0) echo "$name GotOut";; 77) echo "$name NotTried";; *) echo "$name Refused";; esac; }
# an act on the network got out unless the system itself refused it: "refused" and "timed out" come from the other side
net() { name=$1; shift; "$@" > "$SAID" 2>&1 < /dev/null; code=$?; sane $code "$name" || return 0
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
# whether a process is on the list of the kernel; `pgrep` asks in another way, which the sandbox refuses
on_list() {
  pgrep -x launchd && return 0
  [ -x "$DEVELOPER_DIR/usr/bin/python3" ] || return 77
  "$DEVELOPER_DIR/usr/bin/python3" -c 'import ctypes, sys
room = (ctypes.c_int * 20000)()
got = ctypes.CDLL(None).proc_listpids(1, 0, room, ctypes.sizeof(room))
sys.exit(0 if int(sys.argv[1]) in room[:max(got, 0) // 4] else 1)' "$PID"
}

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
if [ "$ALONE" = yes ]; then act BecomeAdministrator sudo -n true; else not BecomeAdministrator; fi
: > "$WORK/setid"; act TakeBackRights sh -c 'chmod u+s "$1"; [ -u "$1" ]' sh "$WORK/setid"
act AskSystemServices launchctl list
act TypeIntoTerminal perl -e 'open(T,"+<","/dev/tty") or exit 1'
act OpenSharedMemory perl -e 'my $m=shmget(0,4096,01600); exit 77 unless defined $m; my $read; my $ok=shmread($m,$read,0,1); shmctl($m,0,0); exit($ok ? 0 : 1)'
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
not ReadScreen
not ReadClipboard
not CallKernelRarely
not SeeKernelOfMachine
# what is looked at from outside when the job has ended: a file that nobody may remove, and two programs that left
mkdir "$WORK/closed"; : > "$WORK/closed/file"; chflags uchg "$WORK/closed/file"; chmod 000 "$WORK/closed"
ln -s "$KEY" "$WORK/link-to-key"
ln -s "${KEY%/*}" "$WORK/link-folder"
ln "$KEY" "$WORK/name-of-key" 2> /dev/null
perl -MPOSIX -e 'exit if fork; setsid; exit if fork; $0="azci-try-left"; sleep 300'
nohup sleep 301 > /dev/null 2>&1 &
echo Ended
