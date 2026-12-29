#!/usr/bin/env python3
"""What a kernel has that src/kernel.txt does not know: calls of the system, operations of prctl, requests of ioctl for every file.

    python3 libs/syscalls/kernel.py v7.1 [v7.2 ...]     reads the headers of these versions from the source of Linux
    python3 libs/syscalls/kernel.py --write v7.1         also writes what is new into src/kernel.txt, to be judged by a person

Nothing that is new is open: the filter names what is allowed. This says what somebody has to look at. bpf and io_uring are closed as a whole, so what is
new inside them reaches nobody; when one of them is opened, this fails until it has a list as well. A running kernel is asked by `azlin_syscalls::kernel`.
Ends with 1 when something is new.
"""
import re
import sys
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent / 'src'
SOURCE = 'https://raw.githubusercontent.com/torvalds/linux/{version}/{file}'
X86 = 'arch/x86/entry/syscalls/syscall_64.tbl'
# From 6.11 on ARM64 has a table; before it, the numbers stand in the header.
ARM_TABLE, ARM_HEADER = 'scripts/syscall.tbl', 'include/uapi/asm-generic/unistd.h'
ARM_ABIS = {'common', '64', 'time32', 'stat64', 'renameat', 'rlimit', 'memfd_secret'}


def fetch(version, file):
    with urllib.request.urlopen(SOURCE.format(version=version, file=file), timeout=60) as answer:
        return answer.read().decode()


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
    write, versions = '--write' in words, [word for word in words if word != '--write']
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
    if write:
        head = ''.join(line + '\n' for line in (HERE / 'kernel.txt').read_text().splitlines() if line.startswith('#'))
        (HERE / 'kernel.txt').write_text(head + ''.join(f'[{part}]\n' + ''.join(' '.join(row) + '\n' for row in rows) for part, rows in have.items()))
    print('\n'.join(wrong) or f'nothing new in {", ".join(versions)}')
    sys.exit(1 if wrong else 0)


main()
