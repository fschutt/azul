#!/usr/bin/env python3
"""What a kernel has that src/kernel.txt does not know: calls of the system, operations of prctl, requests of ioctl for every file.

    python3 libs/syscalls/kernel.py v7.1 [v7.2 ...]     reads the headers of these versions from the source of Linux
    python3 libs/syscalls/kernel.py --write v7.1         also writes what is new into src/kernel.txt, to be judged by a person
    python3 libs/syscalls/kernel.py --details v7.1       also reads the parameters of each call: `flags`, `cmd`, `option` and others say what it does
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
    if write:
        head = ''.join(line + '\n' for line in (HERE / 'kernel.txt').read_text().splitlines() if line.startswith('#'))
        (HERE / 'kernel.txt').write_text(head + ''.join(f'[{part}]\n' + ''.join(' '.join(row) + '\n' for row in rows) for part, rows in have.items()))
    print('\n'.join(wrong) or f'nothing new in {", ".join(versions)}')
    sys.exit(1 if wrong else 0)


main()
