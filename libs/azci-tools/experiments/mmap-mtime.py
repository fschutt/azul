#!/usr/bin/env python3
"""mmap-mtime.py <folder on the file system under test>

Does a store through a shared writable mapping change the modification time and the change time of the file, every time, or only the first time?
The exec cache of Wasmer (patch 9, wasmer-bugs/exec-cache.patch) takes a file as unchanged when its device, inode, length, modification time and
change time are the same. A store into a page that is already writable and dirty makes no page fault, and a kernel that sets the times at the fault leaves
them as they were. This script measures that on the machine it runs on, with a file of eight pages and three seconds between the steps, and prints
one RESULT line per step. It writes one file in the folder and does nothing else. Pure Python standard library, no foreign code.
Run: scripts/remote.sh run <branch> ubuntu-24.04 'python3 -I libs/azci-tools/experiments/mmap-mtime.py "$RUNNER_TEMP"'
"""
import mmap
import os
import platform
import subprocess
import sys
import time

PAGE = mmap.PAGESIZE
STEP = 3.0


def main():
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    folder = sys.argv[1]
    path = os.path.join(folder, "mmap-mtime.bin")
    lines = subprocess.run(["df", "-T", folder], capture_output=True, text=True).stdout.strip().splitlines()
    fs = lines[-1].split()[1:2] if len(lines) > 1 else []
    print("RESULT | machine | %s | kernel %s | file system %s | page %d bytes" % (platform.machine(), platform.release(), fs[0] if fs else "?", PAGE))
    with open(path, "wb") as f:
        f.truncate(8 * PAGE)
    fd = os.open(path, os.O_RDWR)
    m = mmap.mmap(fd, 8 * PAGE, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)

    def times():
        s = os.stat(path)
        return s.st_mtime_ns, s.st_ctime_ns

    seen = times()
    start = time.time()

    def step(name, action):
        nonlocal seen
        time.sleep(STEP)
        action()
        now = times()
        changed = now != seen
        print(
            "RESULT | mmap-mtime | %-52s | times changed: %-3s | mtime +%.3f s, ctime +%.3f s since the step before"
            % (name, "yes" if changed else "NO", (now[0] - seen[0]) / 1e9, (now[1] - seen[1]) / 1e9)
        )
        seen = now
        return changed

    def store(page, value):
        def do():
            m[page * PAGE] = value

        return do

    step("first store into page 0 (the page is clean)", store(0, 1))
    step("second store into page 0 (already writable and dirty)", store(0, 2))
    step("first store into page 1 (another clean page)", store(1, 1))
    step("store into page 0 again (dirty, three steps later)", store(0, 3))
    step("msync(MS_SYNC), no store", lambda: m.flush())
    step("store into page 0 after msync (cleaned, write-protected)", store(0, 4))
    step("second store into page 0 after that", store(0, 5))
    step("write(2) of one byte into page 2", lambda: os.pwrite(fd, b"x", 2 * PAGE))
    visible = os.pread(fd, 1, 0)[0]
    print("RESULT | mmap-mtime | read(2) sees the last store through the mapping: %s (byte %d)" % ("yes" if visible == 5 else "NO", visible))
    m.close()
    os.close(fd)
    print("RESULT | mmap-mtime | the run took %.1f s" % (time.time() - start))
    return 0


if __name__ == "__main__":
    sys.exit(main())
