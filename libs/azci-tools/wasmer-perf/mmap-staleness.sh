#!/usr/bin/env bash
# mmap-staleness.sh: does a write through a shared writable mapping change the identity of a host file
# (inode, size, mtime, ctime), and for how long can bytes change without it? The question of the executable cache of
# the fork branch perf/wasix-exec-cache: it trusts a file whose identity did not change since its last spawn.
#   scripts/remote.sh run ci-wip/wasmer-perf ubuntu-24.04 'WINDOW=100 bash libs/azci-tools/wasmer-perf/mmap-staleness.sh' --lineage wperf-mm --artifacts $'azci-out/wasmer-perf/*'
# A: on each file system, one mapped file: the first write, a second write to the same page 3 s later, a write to a
#    second page, a write after fsync. Every step prints whether mtime and ctime changed and whether read() sees the byte.
# B: the dirty window: one write to a page, then a write to the same page every second for WINDOW seconds. The first
#    time the mtime changes again is the time the kernel cleaned the page. Until then the bytes change and the identity does not.
# C: the cost of the guard for rustc.wasm (npm package of the store): read and sha256 of the file with the page cache
#    warm (python hashlib, which uses the SHA instructions of the CPU), and one stat.
# Nothing is kept or uploaded.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../experiments/get.sh"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$HERE/common.sh"
wp_setup mmapstale
unset GH_TOKEN GITHUB_TOKEN
WINDOW="${WINDOW:-100}"
echo "RESULT | mmap | kernel | $(uname -sr) | dirty_expire_centisecs $(cat /proc/sys/vm/dirty_expire_centisecs 2>/dev/null || echo na) | dirty_writeback_centisecs $(cat /proc/sys/vm/dirty_writeback_centisecs 2>/dev/null || echo na) | dirty_background_ratio $(cat /proc/sys/vm/dirty_background_ratio 2>/dev/null || echo na) | dirty_ratio $(cat /proc/sys/vm/dirty_ratio 2>/dev/null || echo na)"

DIRS=("$T/ext")
[ -d /dev/shm ] && DIRS+=("/dev/shm/wperf-mm")
for d in "${DIRS[@]}"; do mkdir -p "$d"; done
for d in "${DIRS[@]}"; do
  echo "RESULT | mmap | file system | $d | $({ stat -f -c '%T type 0x%t' "$d" 2>/dev/null || df "$d" | tail -n 1 | awk '{print $1}'; }) | mount $(findmnt -n -o SOURCE,FSTYPE,OPTIONS -T "$d" 2>/dev/null | cut -c1-160)"
done

cat > "$T/mmap-a.py" <<'PYA'
import mmap, os, sys, time
d = sys.argv[1]
path = os.path.join(d, "a.bin")
size = 4 << 20
with open(path, "wb") as f:
    f.write(b"\0" * size)
    f.flush()
    os.fsync(f.fileno())
time.sleep(3)
fd = os.open(path, os.O_RDWR)
m = mmap.mmap(fd, size, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
def ident():
    s = os.stat(path)
    return (s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns)
def step(name, before, byte_at, value):
    after = ident()
    seen = os.pread(fd, 1, byte_at)[0] == value
    print("RESULT | mmap | A | %s | %s | inode same %s | size same %s | mtime changed %s | ctime changed %s | read() sees the byte %s" % (
        d, name, before[0] == after[0], before[1] == after[1], before[2] != after[2], before[3] != after[3], seen), flush=True)
    return after
i0 = ident()
m[0] = 1
i1 = step("first write to page 0", i0, 0, 1)
time.sleep(3)
i1b = ident()
print("RESULT | mmap | A | %s | 3 s later without a write | mtime changed %s | ctime changed %s" % (d, i1[2] != i1b[2], i1[3] != i1b[3]), flush=True)
m[1] = 2
i2 = step("second write to page 0, 3 s after the first, page still dirty", i1b, 1, 2)
m[4096] = 3
i3 = step("first write to page 1", i2, 4096, 3)
os.fsync(fd)
i3b = ident()
m[2] = 4
i4 = step("write to page 0 after fsync", i3b, 2, 4)
m.flush()
i4b = ident()
m[3] = 5
i5 = step("write to page 0 after msync(MS_SYNC)", i4b, 3, 5)
# the guard: fsync through a second descriptor that was opened for reading only, as the spawn of a program has it
rfd = os.open(path, os.O_RDONLY)
m[4] = 6
i6 = ident()
t = time.perf_counter()
os.fsync(rfd)
fsync_ms = (time.perf_counter() - t) * 1000
i6b = ident()
m[5] = 7
i7 = step("write to page 0 after fsync of a read-only descriptor (the page was dirty before it)", i6b, 5, 7)
print("RESULT | mmap | A | %s | fsync of the read-only descriptor with a dirty page took %.2f ms, it changed mtime %s ctime %s" % (d, fsync_ms, i6[2] != i6b[2], i6[3] != i6b[3]), flush=True)
t = time.perf_counter()
for _ in range(1000):
    os.fsync(rfd)
print("RESULT | mmap | A | %s | fsync of the read-only descriptor of a clean file: %.1f us per call over 1000 calls" % (d, (time.perf_counter() - t) * 1000), flush=True)
m.close(); os.close(fd); os.close(rfd)
PYA

cat > "$T/mmap-b.py" <<'PYB'
import mmap, os, sys, time
d, window = sys.argv[1], int(sys.argv[2])
path = os.path.join(d, "b.bin")
size = 4 << 20
with open(path, "wb") as f:
    f.write(b"\0" * size)
    f.flush()
    os.fsync(f.fileno())
time.sleep(3)
fd = os.open(path, os.O_RDWR)
m = mmap.mmap(fd, size, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
m[0] = 1
t0 = time.monotonic()
base = os.stat(path)
silent = 0
cleaned = None
last = base.st_mtime_ns
while time.monotonic() - t0 < window:
    time.sleep(1)
    v = (int(time.monotonic() - t0) % 250) + 2
    m[1] = v
    s = os.stat(path)
    if s.st_mtime_ns != last:
        cleaned = time.monotonic() - t0
        break
    silent += 1
if cleaned is None:
    print("RESULT | mmap | B | %s | %d writes to the same dirty page over %d s: the mtime never changed after the first write | the bytes changed %d times with the same identity" % (d, silent, window, silent), flush=True)
else:
    print("RESULT | mmap | B | %s | the first write at 0 s, %d writes to the same page without any change of mtime, the mtime changed again after %.1f s (the kernel had cleaned the page) | the window of silent changes was %.1f s" % (d, silent, cleaned, cleaned), flush=True)
m.close(); os.close(fd)
PYB

echo "=================== A: one write after the other, 3 s apart"
for d in "${DIRS[@]}"; do python3 -I "$T/mmap-a.py" "$d"; done
echo "=================== B: how long do writes to a dirty page keep the identity (WINDOW=$WINDOW s)"
PIDS=()
for d in "${DIRS[@]}"; do python3 -I "$T/mmap-b.py" "$d" "$WINDOW" > "$T/log/mmap-b-$(echo "$d" | tr / _).txt" 2>&1 & PIDS+=($!); done
wait "${PIDS[@]}"
cat "$T"/log/mmap-b-*.txt

echo "=================== C: what a re-read costs for rustc.wasm"
(cd "$T/dl" && mkdir -p rust && cd rust && get_npm @ai-ecoverse/wasi-rustc@1.98.1-10 && tar -xzf ./*.tgz)
R="$T/dl/rust/package/bin/rustc.wasm"
if [ -f "$R" ]; then
  python3 -I - "$R" <<'PYC'
import hashlib, os, statistics, sys, time
p = sys.argv[1]
size = os.path.getsize(p)
reads, hashes, stats = [], [], []
for i in range(7):
    t = time.perf_counter()
    with open(p, "rb") as f:
        data = f.read()
    t1 = time.perf_counter()
    h = hashlib.sha256(data).hexdigest()
    t2 = time.perf_counter()
    reads.append((t1 - t) * 1000); hashes.append((t2 - t1) * 1000)
    del data
for i in range(2000):
    t = time.perf_counter_ns(); os.stat(p); stats.append(time.perf_counter_ns() - t)
# the first round may still fill the page cache: report all rounds and the median of the later ones
print("RESULT | mmap | C | rustc.wasm %d bytes | read() into memory ms per round %s | sha256 ms per round %s" % (size, " ".join("%.1f" % x for x in reads), " ".join("%.1f" % x for x in hashes)))
print("RESULT | mmap | C | median of rounds 2-7: read %.1f ms, sha256 %.1f ms, together %.1f ms | stat of the file %.2f us median (2000 calls)" % (
    statistics.median(reads[1:]), statistics.median(hashes[1:]), statistics.median(reads[1:]) + statistics.median(hashes[1:]), statistics.median(stats) / 1000))
PYC
  python3 -I - "$R" <<'PYF'
import os, sys, time
p = sys.argv[1]
fd = os.open(p, os.O_RDONLY)
times = []
for i in range(20):
    t = time.perf_counter()
    os.fsync(fd)
    times.append((time.perf_counter() - t) * 1000)
print("RESULT | mmap | C | fsync of rustc.wasm through a read-only descriptor, ms per call, first 3 then the median of the rest: %s | %.3f" % (" ".join("%.3f" % x for x in times[:3]), sorted(times[3:])[len(times[3:]) // 2]))
os.close(fd)
PYF
  grep -m1 -o -E '\bsha_ni\b|\bsha2\b' /proc/cpuinfo | head -n 1 | sed 's/^/RESULT | mmap | C | cpu has the SHA instructions: /'
else
  echo "RESULT | mmap | C | rustc.wasm did not unpack"
fi
echo "RESULT | mmap | done | after $((SECONDS - START)) s"
