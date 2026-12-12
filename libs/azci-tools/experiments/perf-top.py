"""perf-top.py <perf report lines: "pct  dso  [x] symbol"> [top]

Reads `perf report --stdio --no-children --sort dso,sym -F overhead,dso,sym` (all lines, any order), sorts by self time and prints the top
functions with their group: llvm (libLLVM and the LLVM wrapper), rustc_* (the compiler crates), core, alloc, std, other Rust crates, libc,
kernel, malloc (the allocator entry points), other. Also prints the share per group of all samples."""
import collections, re, sys

def group(dso, sym):
    d = dso.strip("[]")
    if "kernel" in d: return "kernel"
    if "libLLVM" in d: return "llvm"
    if d.startswith(("libc", "ld-linux", "libm", "libpthread", "libstdc")): return "libc"
    if re.fullmatch(r"(malloc|free|realloc|calloc|memalign|posix_memalign|aligned_alloc|_?_?rjem_?\w*|je_\w+|_rust_alloc\w*)", sym): return "malloc"
    m = re.match(r"<?([A-Za-z_][A-Za-z0-9_]*)::", sym)
    if m:
        c = m.group(1)
        if c.startswith("rustc_") or c in ("rustc_driver", "rustc"): return "rustc_*"
        if c in ("core", "alloc", "std"): return c
        if c in ("llvm",): return "llvm"
        return "other (" + c + ")"
    if sym.startswith(("LLVM", "llvm")): return "llvm"
    if "librustc_driver" in d or d == "rustc": return "other (rustc binary)"
    return "other"

rows = []
for line in open(sys.argv[1], errors="replace"):
    m = re.match(r"\s*([0-9.]+)%\s+(\S+)\s+\[(.)\]\s+(.*?)\s*$", line)
    if not m: continue
    rows.append((float(m.group(1)), m.group(2), m.group(4)))
rows.sort(key=lambda r: -r[0])
top = int(sys.argv[2]) if len(sys.argv) > 2 else 30
print("percent of all samples | group | object | function")
for p, d, s in rows[:top]:
    print("  %6.2f%%  %-22s %-24s %s" % (p, group(d, s)[:22], d[:24], s[:110]))
g = collections.Counter()
for p, d, s in rows: g[group(d, s).split(" (")[0]] += p
print("by group (sum of the listed symbols):")
for k, v in g.most_common(12): print("  %-12s %6.2f%%" % (k, v))
