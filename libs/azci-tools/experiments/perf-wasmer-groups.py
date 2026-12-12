"""perf-wasmer-groups.py <perf report lines: "pct  dso  [x] symbol"> [top]

Reads `perf report --stdio --no-children --sort dso,sym -F overhead,dso,sym` of a Wasmer process that runs a wasm rustc, and sorts the samples into:
generated code (anonymous executable memory of the engine), wasmer libcalls (symbols of the wasmer program for memory, tables, atomics and the
wasmer_vm_* functions), wasmer other (the runtime: syscalls of WASIX, scheduling, the allocator of the host), libc (memcpy, memmove, memset and the like),
kernel, other. Prints the share of each group of all samples and the top symbols of the groups wasmer libcalls, wasmer other and libc."""
import collections, re, sys

LIBCALL = re.compile(r"wasmer_vm_|memory(32|64)?_(copy|fill|init|grow|size|atomic)|table_(get|set|copy|fill|init|grow|size)|data_drop|elem_drop|memory_atomic|raise_trap|libcall|"
                     r"probestack|func_ref|imported_memory|local_memory|wasmer_vm::(libcalls|memory|table|instance)", re.I)

def group(dso, sym):
    d = dso.strip("[]")
    if "kernel" in d:
        return "kernel"
    if d.startswith(("anon", "//anon", "JIT", "jit", "memfd", "/memfd", "unknown")) or "anon" in d or d.endswith("(deleted)"):
        return "generated code"
    if d.startswith(("libc", "ld-linux", "libm", "libpthread")):
        return "libc"
    if d.startswith("wasmer") or d.endswith("/wasmer"):
        return "wasmer libcalls" if LIBCALL.search(sym) else "wasmer other"
    return "other (" + d[:24] + ")"

rows = []
for line in open(sys.argv[1], errors="replace"):
    m = re.match(r"\s*([0-9.]+)%\s+(\S+)\s+\[(.)\]\s+(.*?)\s*$", line)
    if m:
        rows.append((float(m.group(1)), m.group(2), m.group(4)))
top = int(sys.argv[2]) if len(sys.argv) > 2 else 25
g = collections.Counter()
for p, d, s in rows:
    g[group(d, s)] += p
print("share of all samples by group:")
for k, v in g.most_common():
    print("  %-34s %6.2f%%" % (k, v))
for want in ("wasmer libcalls", "wasmer other", "libc"):
    print("--- top symbols of the group %s" % want)
    n = 0
    for p, d, s in sorted(rows, key=lambda r: -r[0]):
        if group(d, s) == want:
            print("  %6.2f%%  %-14s %s" % (p, d[:14], s[:120]))
            n += 1
            if n >= top:
                break
