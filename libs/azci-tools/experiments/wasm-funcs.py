"""wasm-funcs.py <module.wasm> <function index or perf report file> ...

A module without a name section has only function numbers. This reads the code section once and prints, for the functions asked for
(numbers, or any text file in which numbers follow the words "function", "func" or "wasm_function"), what kind of function it is:
size, atomic operations, memory.grow, memory.copy/fill, call_indirect, loops, calls in and out, and the sizes of its biggest callees.
Numbers count imports first (the function index space of the module). Without a request it prints the summary of the module and the
twenty functions that are called from most places. Reads the whole module, a few minutes for 116 MB."""
import re, sys, collections

def uleb(b, i):
    r = 0; s = 0
    while True:
        x = b[i]; i += 1
        r |= (x & 0x7F) << s
        if x < 0x80: return r, i
        s += 7

def sleb(b, i):
    r = 0; s = 0
    while True:
        x = b[i]; i += 1
        r |= (x & 0x7F) << s; s += 7
        if x < 0x80:
            if x & 0x40: r -= 1 << s
            return r, i

def sections(b):
    i = 8
    while i < len(b):
        sid = b[i]; i += 1
        n, i = uleb(b, i)
        yield sid, i, n
        i += n

def decode(b, start, end):
    """walks the instructions of one body (after the locals); returns counters and the direct callees"""
    c = collections.Counter(); callees = collections.Counter()
    i = start
    while i < end:
        op = b[i]; i += 1
        if op in (0x02, 0x03, 0x04):
            _, i = sleb(b, i)
            if op == 0x03: c["loop"] += 1
        elif op in (0x0C, 0x0D, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0xD2):
            _, i = uleb(b, i)
        elif op == 0x0E:
            n, i = uleb(b, i)
            for _ in range(n + 1): _, i = uleb(b, i)
        elif op == 0x10 or op == 0x12:
            f, i = uleb(b, i); callees[f] += 1; c["call"] += 1
        elif op == 0x11 or op == 0x13:
            _, i = uleb(b, i); _, i = uleb(b, i); c["call_indirect"] += 1
        elif op == 0x1C:
            n, i = uleb(b, i); i += n
        elif 0x28 <= op <= 0x3E:
            _, i = uleb(b, i); _, i = uleb(b, i); c["load_store"] += 1
        elif op in (0x3F, 0x40):
            i += 1
            if op == 0x40: c["memory.grow"] += 1
        elif op == 0x41 or op == 0x42:
            _, i = sleb(b, i)
        elif op == 0x43: i += 4
        elif op == 0x44: i += 8
        elif op == 0xD0: i += 1
        elif op == 0xFC:
            sub, i = uleb(b, i)
            if sub == 8: _, i = uleb(b, i); i += 1
            elif sub == 9 or sub == 13 or sub == 15 or sub == 16 or sub == 17: _, i = uleb(b, i)
            elif sub == 10: i += 2; c["memory.copy"] += 1
            elif sub == 11: i += 1; c["memory.fill"] += 1
            elif sub == 12 or sub == 14: _, i = uleb(b, i); _, i = uleb(b, i)
        elif op == 0xFE:
            sub, i = uleb(b, i)
            if sub == 3: i += 1
            else:
                _, i = uleb(b, i); _, i = uleb(b, i)
                if 0x10 <= sub <= 0x4E: c["atomic"] += 1
                if sub in (0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x2D, 0x2E, 0x47, 0x48, 0x49, 0x4A, 0x4B, 0x4C, 0x4D, 0x4E): c["atomic_rmw"] += 1
                if sub in (0, 1, 2): c["wait_notify"] += 1
        elif op == 0xFD:
            c["SIMD"] += 1
            raise ValueError("simd instruction at %d" % i)
        # all other opcodes have no immediates
    return c, callees

def main():
    path = sys.argv[1]
    b = open(path, "rb").read()
    nimp = 0; ntypes = 0; nfuncs = 0
    code = None
    for sid, off, n in sections(b):
        if sid == 2:
            cnt, i = uleb(b, off)
            for _ in range(cnt):
                for _ in range(2):
                    l, i = uleb(b, i); i += l
                kind = b[i]; i += 1
                if kind == 0: _, i = uleb(b, i); nimp += 1
                elif kind == 1: i += 1; f = b[i]; i += 1; _, i = uleb(b, i); (_, i) = uleb(b, i) if f & 1 else (0, i)
                elif kind == 2:
                    f = b[i]; i += 1; _, i = uleb(b, i)
                    if f & 1: _, i = uleb(b, i)
                elif kind == 3: i += 2
                else: _, i = uleb(b, i)
        elif sid == 10:
            code = (off, n)
    off, n = code
    cnt, i = uleb(b, off)
    funcs = []   # (start of body, end, locals end)
    for _ in range(cnt):
        sz, i = uleb(b, i)
        end = i + sz
        nl, j = uleb(b, i)
        for _ in range(nl): _, j = uleb(b, j); j += 1
        funcs.append((i, end, j))
        i = end
    print("module %s: %d bytes, %d imported functions, %d bodies" % (path, len(b), nimp, len(funcs)), flush=True)
    want = set()
    for a in sys.argv[2:]:
        if re.fullmatch(r"\d+", a): want.add(int(a))
        else:
            for ln in open(a, errors="replace"):
                for m in re.finditer(r"(?:function|func)[_\[\]\s$:#-]*(\d+)", ln):
                    want.add(int(m.group(1)))
    stats = {}; indeg = collections.Counter()
    for k, (s, e, j) in enumerate(funcs):
        try:
            c, callees = decode(b, j, e)
        except Exception as x:
            c, callees = collections.Counter({"error": 1}), collections.Counter()
        stats[k + nimp] = (e - s, c, callees)
        for f, n_ in callees.items(): indeg[f] += n_
    tot = collections.Counter()
    for sz, c, _ in stats.values(): tot.update(c)
    print("whole module: " + ", ".join("%s %d" % kv for kv in sorted(tot.items())))
    def show(f):
        if f not in stats:
            print("  func %d: import or outside the code section (imports are numbered first)" % f); return
        sz, c, callees = stats[f]
        big = sorted(callees, key=lambda g: -(stats[g][0] if g in stats else 0))[:4]
        print("  func %-7d size %7d B, calls in %6d, out %4d | %s | biggest callees: %s" % (
            f, sz, indeg[f], sum(callees.values()), ", ".join("%s %d" % kv for kv in sorted(c.items())),
            ", ".join("%d (%d B)" % (g, stats[g][0] if g in stats else 0) for g in big)))
    if want:
        print("functions asked for:")
        for f in sorted(want): show(f)
    print("the twenty functions with most calls in:")
    for f, n_ in indeg.most_common(20): show(f)

main()
