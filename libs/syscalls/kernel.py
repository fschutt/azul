#!/usr/bin/env python3
"""What a kernel has that src/kernel.txt does not know: calls of the system, operations of prctl, requests of ioctl for every file.

    python3 libs/syscalls/kernel.py v7.1 [v7.2 ...]     reads the headers of these versions from the source of Linux
    python3 libs/syscalls/kernel.py --write v7.1         also writes what is new into src/kernel.txt, to be judged by a person
    python3 libs/syscalls/kernel.py --details v7.1       also reads the parameters of each call (`flags`, `cmd`, `option` and others say what it does), and the names
                                                         of their values: a new one is closed until src/details.txt has it
    LINUX=~/linux python3 libs/syscalls/kernel.py v7.1   reads the files from that folder and not from the network

Nothing that is new is open: the filter names what is allowed. This says what somebody has to look at. bpf and io_uring are closed as a whole, so what is
new inside them reaches nobody; when one of them is opened, this fails until it has a list as well. A running kernel is asked by `azlin_syscalls::kernel`.
Ends with 1 when something is new.
"""
import os
import re
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent / 'src'
SOURCE = 'https://raw.githubusercontent.com/torvalds/linux/{version}/{file}'
X86 = 'arch/x86/entry/syscalls/syscall_64.tbl'
# From 6.11 on ARM64 has a table; before it, the numbers stand in the header.
ARM_TABLE, ARM_HEADER = 'scripts/syscall.tbl', 'include/uapi/asm-generic/unistd.h'
ARM_ABIS = {'common', '64', 'time32', 'stat64', 'renameat', 'rlimit', 'memfd_secret'}


# Where the calls that an open list names are written in the source, and the names of the parameters that say what a call does. Not among them are the modes
# of a new file (`umode_t`), and the numbers of processes, users and signals.
WRITTEN = '''arch/x86/kernel/process.c arch/x86/kernel/sys_x86_64.c arch/x86/kernel/tls.c block/ioprio.c fs/aio.c fs/d_path.c fs/eventfd.c fs/eventpoll.c fs/exec.c fs/fcntl.c fs/fhandle.c fs/file.c fs/file_attr.c
fs/ioctl.c fs/locks.c fs/namei.c fs/namespace.c fs/notify/fanotify/fanotify_user.c fs/notify/inotify/inotify_user.c fs/open.c fs/pipe.c fs/read_write.c fs/readdir.c
fs/select.c fs/signalfd.c fs/splice.c fs/stat.c fs/statfs.c fs/sync.c fs/timerfd.c fs/utimes.c fs/xattr.c io_uring/io_uring.c ipc/mqueue.c ipc/msg.c ipc/sem.c ipc/shm.c
kernel/capability.c kernel/exec_domain.c kernel/exit.c kernel/fork.c kernel/futex/syscalls.c kernel/groups.c kernel/kcmp.c kernel/pid.c kernel/ptrace.c kernel/rseq.c
kernel/sched/membarrier.c kernel/sched/syscalls.c kernel/seccomp.c kernel/signal.c kernel/sys.c kernel/time/hrtimer.c kernel/time/itimer.c kernel/time/posix-timers.c
kernel/time/time.c mm/fadvise.c mm/filemap.c mm/madvise.c mm/memfd.c mm/mempolicy.c mm/mincore.c mm/mlock.c mm/mmap.c mm/mprotect.c mm/mremap.c mm/mseal.c mm/msync.c
mm/oom_kill.c mm/process_vm_access.c mm/readahead.c mm/secretmem.c mm/util.c net/socket.c drivers/char/random.c security/keys/keyctl.c security/landlock/syscalls.c'''.split()
SAYS = re.compile(r'flags?|cmd|op|option|options|how|advice|behavior|prot|whence|resource|request|optname|level|clone_flags|clockid|which\w*|type|rule_type|family|protocol|'
                  r'operation|what|policy|personality|\w+flg|oflag|func|code|mode')
# A structure behind a pointer that says what the call does. A filter cannot look into it.
TELLS = {'open_how', 'sched_attr', 'clone_args', 'landlock_ruleset_attr', 'iocb', 'user_msghdr', 'mmsghdr'}
TELLS_BY_NAME = {('seccomp', 'uargs'), ('landlock_add_rule', 'rule_attr')}


# Where the values of an argument have their names: call and argument, headers, names, and names that are something else. `1/0x7F` is a part of an argument, and
# `1:` the names of that level of a socket. The last one says what is open without a name, for example the mode of a file among the flags of `shmget`.
LINUX, GENERIC = 'include/uapi/linux/', 'include/uapi/asm-generic/'
NAMES = [(call, argument, [file.replace('L/', LINUX).replace('G/', GENERIC) for file in files.split()], names, other, besides) for call, argument, files, names, other, besides in [
    ('openat', '2', 'G/fcntl.h arch/arm64/include/uapi/asm/fcntl.h', r'O_\w+|FASYNC|__O_\w+', r'O_NDELAY|O_ACCMODE', ''),
    ('fcntl', '1', 'L/fcntl.h G/fcntl.h', r'F_\w+', r'F_(RDLCK|WRLCK|UNLCK|EXLCK|SHLCK|OWNER_\w+|SEAL_\w+|LINUX_SPECIFIC_BASE)', ''),
    ('flock', '1', 'G/fcntl.h', r'LOCK_\w+', r'LOCK_(MAND|READ|WRITE|RW)', ''),
    ('lseek', '2', 'L/fs.h', r'SEEK_\w+', r'SEEK_MAX', ''),
    ('statx', '2', 'L/fcntl.h', r'AT_(SYMLINK_NOFOLLOW|NO_AUTOMOUNT|EMPTY_PATH|STATX_\w+)', '', ''),
    ('execveat', '4', 'L/fcntl.h', r'AT_(SYMLINK_NOFOLLOW|EMPTY_PATH|EXECVE_\w+)', '', ''),
    ('epoll_ctl', '1', 'L/eventpoll.h', r'EPOLL_CTL_\w+', '', ''),
    ('eventfd2', '1', 'L/eventfd.h G/fcntl.h', r'EFD_\w+', '', ''),
    ('signalfd4', '3', 'L/signalfd.h G/fcntl.h', r'SFD_\w+', '', ''),
    ('timerfd_create', '1', 'L/timerfd.h G/fcntl.h', r'TFD_(?!TIMER_)\w+', r'TFD_IOC\w+', ''),
    ('timerfd_settime', '1', 'L/timerfd.h G/fcntl.h', r'TFD_TIMER_\w+', '', ''),
    ('inotify_init1', '0', 'L/inotify.h G/fcntl.h', r'IN_(CLOEXEC|NONBLOCK)', '', ''),
    ('close_range', '2', 'L/close_range.h', r'CLOSE_RANGE_\w+', '', ''),
    # 6 and 7 are DONTNEED and NOREUSE of the processor s390
    ('fadvise64', '3', 'L/fadvise.h', r'POSIX_FADV_\w+', '', '4-5'),
    ('clock_gettime', '0', 'L/time.h', r'CLOCK_\w+', r'CLOCK_AUX_LAST', '16-23'),
    ('futex', '1/0x7F', 'L/futex.h', r'FUTEX_\w+', r'FUTEX_(\d+|CLOCK_REALTIME|CMD_MASK|\w*PRIVATE\w*|WAITERS|OWNER_DIED|TID_MASK|BITSET\w+|OP_\w+|\w*NO_NODE|WAITV_MAX|ROBUST\w*)', ''),
    ('madvise', '2', 'G/mman-common.h', r'MADV_\w+', '', ''),
    ('mmap', '2', 'G/mman-common.h arch/arm64/include/uapi/asm/mman.h', r'PROT_\w+', '', ''),
    ('mmap', '3/0xF', 'L/mman.h G/mman-common.h', r'MAP_(SHARED|PRIVATE|SHARED_VALIDATE|DROPPABLE)', '', ''),
    ('mmap', '3', 'G/mman.h G/mman-common.h L/mman.h arch/x86/include/uapi/asm/mman.h G/hugetlb_encode.h', r'MAP_\w+', r'MAP_(FAILED|HUGE_SHIFT|HUGE_MASK|FILE)', '4'),
    ('mremap', '3', 'L/mman.h', r'MREMAP_\w+', '', ''),
    ('msync', '2', 'G/mman-common.h', r'MS_\w+', '', ''),
    ('mlockall', '0', 'G/mman.h', r'MCL_\w+', '', ''),
    ('mlock2', '2', 'G/mman-common.h', r'MLOCK_\w+', '', ''),
    ('membarrier', '0', 'L/membarrier.h', r'MEMBARRIER_CMD_\w+', r'MEMBARRIER_CMD_FLAG_\w+', ''),
    ('memfd_create', '1', 'L/memfd.h G/hugetlb_encode.h', r'MFD_\w+', r'MFD_HUGE_(SHIFT|MASK)', ''),
    ('renameat2', '4', 'L/fs.h L/fcntl.h', r'RENAME_\w+', '', ''),
    ('getrandom', '2', 'L/random.h', r'GRND_\w+', '', ''),
    ('getrlimit', '0', 'G/resource.h', r'RLIMIT_\w+', '', ''),
    ('sched_setscheduler', '1', 'L/sched.h', r'SCHED_(NORMAL|FIFO|RR|BATCH|IDLE|DEADLINE|EXT|RESET_ON_FORK)', '', ''),
    ('seccomp', '0', 'L/seccomp.h', r'SECCOMP_(SET_MODE|GET)\w+', '', ''),
    ('seccomp', '1', 'L/seccomp.h', r'SECCOMP_FILTER_FLAG_\w+', '', ''),
    ('landlock_add_rule', '1', 'L/landlock.h', r'LANDLOCK_RULE_\w+', '', ''),
    ('landlock_create_ruleset', '2', 'L/landlock.h', r'LANDLOCK_CREATE_RULESET_\w+', '', ''),
    ('landlock_restrict_self', '1', 'L/landlock.h', r'LANDLOCK_RESTRICT_SELF_\w+', '', ''),
    ('rseq', '2', 'L/rseq.h', r'RSEQ_FLAG_\w+', '', ''),
    ('preadv2', '5', 'L/fs.h', r'RWF_\w+', r'RWF_SUPPORTED', ''),
    ('wait4', '2', 'L/wait.h', r'WNOHANG|WUNTRACED|WCONTINUED|__W\w+', '', ''),
    ('waitid', '3', 'L/wait.h', r'WNOHANG|WSTOPPED|WEXITED|WCONTINUED|WNOWAIT|__W\w+', '', ''),
    ('waitid', '0', 'L/wait.h', r'P_\w+', '', ''),
    ('shmget', '2', 'L/shm.h L/ipc.h G/hugetlb_encode.h', r'SHM_(R|W|HUGE\w*|NORESERVE)|IPC_(CREAT|EXCL|NOWAIT)', r'SHM_HUGE_(SHIFT|MASK)', '0x1FF'),
    ('shmctl', '1', 'L/shm.h L/ipc.h', r'SHM_(LOCK|UNLOCK|\w*STAT\w*|INFO)|IPC_(RMID|SET|STAT|INFO)', '', ''),
    ('semctl', '2', 'L/sem.h L/ipc.h', r'GET\w+|SET\w+|SEM_(\w*STAT\w*|INFO)|IPC_(RMID|SET|STAT|INFO)', '', ''),
    ('msgctl', '1', 'L/msg.h L/ipc.h', r'MSG_(\w*STAT\w*|INFO)|IPC_(RMID|SET|STAT|INFO)', '', ''),
    ('pidfd_open', '1', 'L/pidfd.h G/fcntl.h', r'PIDFD_(NONBLOCK|THREAD)', '', ''),
    ('pidfd_send_signal', '3', 'L/pidfd.h', r'PIDFD_SIGNAL_\w+', '', ''),
    ('ptrace', '0', 'L/ptrace.h arch/x86/include/uapi/asm/ptrace-abi.h arch/arm64/include/uapi/asm/ptrace.h', r'PTRACE_[A-Z0-9_]+', r'PTRACE_(O_\w+|EVENT\w+|SYSCALL_INFO_\w+|PEEKSIGINFO_SHARED)', '0-34'),
    ('arch_prctl', '0', 'arch/x86/include/uapi/asm/prctl.h', r'ARCH_\w+', r'ARCH_SHSTK_(SHSTK|WRSS)|ARCH_XCOMP_TILE\w+', ''),
    ('sendto', '3', 'include/linux/socket.h', r'MSG_\w+', r'MSG_(INTERNAL_\w+|EOF|CMSG_COMPAT)', ''),
    ('sync_file_range', '3', 'L/fs.h', r'SYNC_FILE_RANGE_\w+', '', ''),
    ('fanotify_mark', '1', 'L/fanotify.h', r'FAN_MARK_\w+', '', ''),
    ('getsockopt', '0:', 'L/in.h', r'IP_[A-Z0-9_]+|MCAST_\w+', r'IP_(PMTUDISC\w*|DEFAULT\w+|MAX\w*)|MCAST_(IN|EX)CLUDE', ''),
    ('getsockopt', '1:', 'G/socket.h', r'SO_\w+|SCM_\w+', '', ''),
    ('getsockopt', '6:', 'L/tcp.h', r'TCP_[A-Z0-9_]+', r'TCP_(MSS_\w+|REPAIR_(ON|OFF\w*)|ACCECN\w+|AO_(MAX|KEYF)\w+|RECEIVE_ZEROCOPY\w+|MD5SIG_(MAX|FLAG)\w+|NO_QUEUE|RECV_QUEUE|SEND_QUEUE|QUEUES_NR|CA_\w+|NLA_\w+|TFO\w*|FASTOPEN_CLIENT\w+|RTO_MIN\w*(?<!_US))', ''),
    ('getsockopt', '17:', 'L/udp.h', r'UDP_\w+', r'UDP_ENCAP_\w+', ''),
    ('getsockopt', '41:', 'L/in6.h L/in.h', r'IPV6_\w+|MCAST_\w+', r'MCAST_(IN|EX)CLUDE|IPV6_(FL_\w+|FLOWINFO_(FLOWLABEL|PRIORITY)|PRIORITY_\w+|TLV_\w+|PMTUDISC_\w+|PREFER_\w+|SRCRT\w+|RTHDR_\w+)', ''),
    ('getsockopt', '270:', 'L/netlink.h', r'NETLINK_(\w+_MEMBERSHIPS?|PKTINFO|BROADCAST_ERROR|NO_ENOBUFS|RX_RING|TX_RING|LISTEN_ALL_NSID|\w+_ACK|GET_STRICT_CHK)', '', ''),
]]


def fetch(version, file):
    if 'LINUX' in os.environ:
        return (Path(os.environ['LINUX']) / file).read_text()
    with urllib.request.urlopen(SOURCE.format(version=version, file=file), timeout=60) as answer:
        return answer.read().decode()


def details(version, names):
    """name -> the line for the part `details`, for example `mmap 2:prot! 3:flags!`: the number of the argument, its name, `!` when the kernel reads all 64 bits
    of it and `*` when it is a pointer to a structure"""
    out = {}
    for file in WRITTEN:
        text = fetch(version, file)
        for count, name, rest in re.findall(r'^SYSCALL_DEFINE(\d)\(\s*(\w+)\s*,?([^{;#]*?)\)\s*[{#]', text, re.S | re.M):
            words = [re.sub(r'\s+', ' ', word.strip()) for word in rest.split(',')] if rest.strip() else []
            kinds = list(zip(words[::2], words[1::2]))
            if len(kinds) != int(count):
                sys.exit(f'{file}: the parameters of {name} are written in another way')
            says = []
            for at, (kind, called) in enumerate(kinds):
                pointer = re.search(r'struct (\w+) __user', kind)
                if (pointer and pointer.group(1) in TELLS) or (name, called) in TELLS_BY_NAME:
                    says.append(f'{at}:{called}*')
                elif SAYS.fullmatch(called) and '*' not in kind and kind != 'umode_t':
                    says.append(f'{at}:{called}' + ('!' if 'long' in kind else ''))
            # `clone` has a form for each order of its parameters; the first argument is the same in those of our two processors
            out.setdefault(name, says)
        if 'LINUX' not in os.environ:
            time.sleep(1)
    rows, missing = {}, []
    for name, entry in names.items():
        # not made in this kernel (epoll_ctl_old has no function in the table), or without a parameter
        if entry == 'ni_syscall' or name == 'rt_sigreturn' or (entry == '-' and name.endswith('_old')):
            rows[name] = f'{name} -'
            continue
        if name in out or entry in out:
            says = out.get(entry, out.get(name))
            rows[name] = ' '.join([name, *says]) if says else f'{name} -'
        else:
            missing.append(name)
    return rows, missing


def defined_in(texts):
    """name -> its value as it is written, from `#define` and `enum`"""
    out = {}
    for text in texts:
        text = re.sub(r'/\*.*?\*/', '', text.replace('\\\n', ' '), flags=re.S)
        for name, written in re.findall(r'^[ \t]*#\s*define\s+(\w+)[ \t]+([^\n]+)', text, re.M):
            out.setdefault(name, written.split('//')[0].strip())
        for body in re.findall(r'enum\s*\w*\s*\{(.*?)\}', text, re.S):
            start, after = '-1', 0
            for one in body.split(','):
                if found := re.fullmatch(r'(\w+)(?:\s*=\s*(.+))?', re.sub(r'#.*', '', one).strip(), re.S):
                    start, after = (found[2].strip(), 0) if found[2] else (start, after + 1)
                    out.setdefault(found[1], f'({start})+{after}')
    return out


def value_of(written, name, depth=0):
    """The number behind a name, or None: `(O_NONBLOCK | 1)` is worked out by the names in it"""
    text = written.get(name)
    if text is None or depth > 8:
        return None
    text = re.sub(r'\b(0x[0-9a-fA-F]+|\d+)[UuLl]+\b', r'\1', re.sub(r'\b0(?=[0-7])', '0o', text))
    text = re.sub(r'\(\s*(?:__force\s+)?(?:__kernel_\w+|unsigned|int|long|__u\d+)(?:\s+\w+)*\s*\)', '', text)
    text = re.sub(r'\b(?:_BITUL|_BITULL|BIT)\((\w+)\)', r'(1<<\1)', text)
    for word in set(re.findall(r'\b[A-Za-z_]\w*', re.sub(r'\b0[xo][0-9a-fA-F]+', '', text))):
        inner = value_of(written, word, depth + 1)
        if inner is None:
            return None
        text = re.sub(rf'\b{word}\b', str(inner), text)
    # numbers and signs only: a header is a text from the network
    return eval(text, {'__builtins__': {}}) & 0xFFFFFFFF if re.fullmatch(r'[0-9a-fA-Fxo\s()|<+~-]+', text) else None


def in_rows(rows, value):
    return any(int(first, 0) <= value <= int(last or first, 0) for first, _, last in (row.partition('-') for row in rows.split(',') if row))


def numbers(version, files={}):
    """(call, argument, name) -> value for each name that `NAMES` finds and details.txt does not open for a job; and the faults of details.txt: a value that is open and
    has no name in the kernel"""
    lines, part = [], None
    for line in (HERE / 'details.txt').read_text().splitlines():
        part = line if line.startswith('[') else part
        if line and line[0] not in '#[' and part != '[engine]':
            lines.append(line.split())
    closed, faults = {}, []
    for call, argument, headers, names, other, besides in NAMES:
        for file in headers:
            if (version, file) not in files:
                files[version, file] = fetch(version, file)
        written = defined_in(files[version, file] for file in headers)
        found = {name: value_of(written, name) for name in written if re.fullmatch(names, name) and not (other and re.fullmatch(other, name))}
        found = {name: value for name, value in found.items() if value is not None}
        if not found:
            faults.append(f'{version}: no names for the argument {argument} of {call}')
        at, mask, level = argument.rstrip(':').partition('/')[0], argument.partition('/')[2], argument.endswith(':')
        kinds = [words for words in lines if words[0] == call and (words[1] == at or level and words[2] == 'pairs')]
        bits, rows = None, ''
        for words in kinds:
            if words[2] == 'bits' and not mask:
                bits = int(words[3], 0)
            elif words[2] == ('field' if mask else 'among') and not (words[2] == 'among' and mask):
                rows += ',' + words[-1]
            elif words[2] == 'pairs':
                rows += ',' + ','.join(pair.partition(':')[2] for pair in words[3:] if pair.startswith(at + ':'))
        for name, value in found.items():
            if not (value & ~bits == 0 if bits is not None else in_rows(rows, value)):
                closed[call, argument, name] = value
        if bits is not None:
            named = 0
            for value in found.values():
                named |= value
            if extra := bits & ~named & ~int(besides or '0', 0):
                faults.append(f'{version}: {call} {argument} has the bits {extra:#x} open, and the kernel has no name for them')
        else:
            for row in filter(None, rows.split(',')):
                first, _, last = row.partition('-')
                for value in range(int(first, 0), min(int(last or first, 0), int(first, 0) + 300) + 1):
                    if value < 0x80000000 and value not in found.values() and not in_rows(besides, value):
                        faults.append(f'{version}: {call} {argument} has {value:#x} open, and the kernel has no name for it')
    return closed, faults


def table(text, abis):
    """name -> (number, the function of the kernel)"""
    rows = [line.split() for line in text.splitlines() if line.strip() and not line.startswith('#')]
    return {row[2]: (int(row[0]), row[3].removeprefix('sys_') if len(row) > 3 else '-') for row in rows if row[1] in abis}


def arm(version):
    if tuple(int(part) for part in re.findall(r'\d+', version)[:2]) >= (6, 11):
        return table(fetch(version, ARM_TABLE), ARM_ABIS)
    found = re.findall(r'^#define __NR(?:3264)?_(\w+)\s+(\d+)\s*$', fetch(version, ARM_HEADER), re.M)
    numbered = {name: (int(number), '-') for name, number in found if name not in ('syscalls', 'arch_specific_syscall')}
    return numbered


def defined(text, start):
    return dict(re.findall(rf'^#\s*define\s+({start}[A-Z0-9_]*)[ \t]+(\S+)', text, re.M))


def parts():
    out, part = {}, None
    for line in (HERE / 'kernel.txt').read_text().splitlines():
        if line.startswith('['):
            part = out.setdefault(line.strip('[]'), [])
        elif line and not line.startswith('#'):
            part.append(line.split())
    return out


def of(version):
    """part -> name -> the line for kernel.txt"""
    x86, arm64 = table(fetch(version, X86), {'common', '64'}), arm(version)
    calls = {}
    for name in sorted(set(x86) | set(arm64)):
        entry = next((side[name][1] for side in (x86, arm64) if name in side and side[name][1] != '-'), '-')
        numbers = ' '.join(str(side[name][0]) if name in side else '-' for side in (x86, arm64))
        calls[name] = f'{name} {numbers} {entry}'
    prctl = {name: f'{name} {value} ?' for name, value in defined(fetch(version, 'include/uapi/linux/prctl.h'), 'PR_').items()}
    requests = {**defined(fetch(version, 'include/uapi/asm-generic/ioctls.h'), '[A-Z]'), **defined(fetch(version, 'include/uapi/linux/fs.h'), '[A-Z]')}
    return {'calls': calls, 'prctl': prctl, 'ioctl': {name: name for name in requests}}


def main():
    words = sys.argv[1:]
    write, looks = '--write' in words, '--details' in words
    versions = [word for word in words if not word.startswith('--')]
    if not versions or any(not re.fullmatch(r'v\d+\.\d+(\.\d+)?', word) for word in versions):
        sys.exit(__doc__)
    closed = re.search(r'\[closed\](.*)', (HERE / 'calls.txt').read_text(), re.S).group(1).split()
    wrong = [f'{name} is open and has no list of its operations' for name in ('bpf', 'io_uring_setup', 'io_uring_enter', 'io_uring_register') if name not in closed]
    have = parts()
    for version in versions:
        for part, found in of(version).items():
            known = {row[0]: row for row in have.setdefault(part, [])}
            for name, line in found.items():
                if name not in known:
                    wrong.append(f'{version}: new in {part}: {line}')
                    have[part].append(line.split())
                elif part == 'calls' and any(a != b and '-' not in (a, b) for a, b in zip(known[name][1:3], line.split()[1:3])):
                    wrong.append(f'{version}: {name} has other numbers: {line}')
    if looks:
        # of the calls that a list opens or looks into: the others are closed whatever they are asked
        opened = [line.split()[0] for part in ('open', 'asked') for line in re.search(rf'\[{part}\]\n(.*?)(\n\[|\Z)', (HERE / 'calls.txt').read_text(), re.S).group(1).splitlines()
                  if line and not line.startswith('#')]
        entries = {row[0]: row[3] for row in have['calls']}
        found, missing = details(versions[-1], {name: entries[name] for name in opened})
        wrong += [f'{versions[-1]}: the parameters of {name} were not found in the source' for name in missing if name not in {row[0] for row in have.setdefault('details', [])}]
        known = {row[0]: row for row in have['details']}
        for name, line in found.items():
            if known.get(name) != line.split():
                wrong.append(f'{versions[-1]}: new in details: {line}')
                known[name] = line.split()
        have['details'] = [known[name] for name in sorted(known)]
        known = {tuple(row[:3]): row for row in have.setdefault('numbers', [])}
        closed, faults = numbers(versions[-1])
        wrong += faults
        for key, value in closed.items():
            row = [*key, f'{value:#x}']
            if known.get(key) != row:
                wrong.append(f'{versions[-1]}: closed, and nobody has looked at it: {" ".join(row)}')
                known[key] = row
        have['numbers'] = [known[key] for key in sorted(known)]
    if write:
        head = ''.join(line + '\n' for line in (HERE / 'kernel.txt').read_text().splitlines() if line.startswith('#'))
        (HERE / 'kernel.txt').write_text(head + ''.join(f'[{part}]\n' + ''.join(' '.join(row) + '\n' for row in rows) for part, rows in have.items()))
    print('\n'.join(wrong) or f'nothing new in {", ".join(versions)}')
    sys.exit(1 if wrong else 0)


main()
