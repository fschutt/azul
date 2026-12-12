"""perf-names.py <names file> <perf script symbol list> [top]

The store's rustc.wasm has no name section; the package @ai-ecoverse/wasi-rustc-names holds it as bin/rustc.wasm.names (a wasm module
with only its `name` section, or the section's bytes alone). The profile of a run on V8 (node --perf-basic-prof) names compiled functions
`wasm-function[N]`. This joins the two: every sample line (one symbol per line, from `perf script -F sym`) that names a wasm function
gets its mangled name, and the samples are summed by the first name of the symbol (the crate of a Rust function, `llvm` for LLVM,
`std` for libc++, the plain name of a C function like malloc). Prints the sum by group and the hottest functions, in percent of all
samples and of the samples in wasm functions."""
import collections, re, sys

def uleb(b, i):
    r = 0; s = 0
    while True:
        x = b[i]; i += 1
        r |= (x & 0x7F) << s
        if x < 0x80: return r, i
        s += 7

def load_names(path):
    b = open(path, "rb").read()
    if b[:4] == b"\0asm":
        i = 8
        while i < len(b):
            sid = b[i]; i += 1
            n, i = uleb(b, i)
            if sid == 0:
                l, j = uleb(b, i)
                if b[j:j + l] == b"name":
                    b = b[j + l:i + n]
                    break
            i += n
        else:
            raise SystemExit("no name section in " + path)
    names = {}
    i = 0
    while i < len(b):
        sid = b[i]; i += 1
        n, i = uleb(b, i)
        if sid == 1:
            j = i
            cnt, j = uleb(b, j)
            for _ in range(cnt):
                idx, j = uleb(b, j)
                l, j = uleb(b, j)
                names[idx] = b[j:j + l].decode("utf-8", "replace"); j += l
        i += n
    return names

def idents(m):
    """the path of a name: a demangled Rust path, a C++ name with its namespaces, or a plain C name; the old _ZN form still works"""
    if m.startswith("_ZN"):
        i = 3
        while i < len(m) and m[i] in "KVrR": i += 1
        out = []
        while i < len(m) and m[i].isdigit():
            j = i
            while m[j].isdigit(): j += 1
            l = int(m[i:j]); out.append(m[j:j + l]); i = j + l
            if len(out) >= 6: break
        return out or [m]
    t = m.lstrip("<&*")
    t = re.sub(r"^(dyn|mut|const)\s+", "", t)
    mm = re.match(r"[A-Za-z_~][A-Za-z0-9_]*(::[A-Za-z_~][A-Za-z0-9_]*)*", t)
    return mm.group(0).split("::") if mm else [m]

def side(nm, ids):
    """llvm for C++ (a name with a parameter list, or a name in namespace llvm or std::__2), rust for Rust paths, c for plain C names"""
    if ids[0] == "llvm" or nm.startswith("std::__2") or ids[0].startswith(("LLVM", "clang", "lld")): return "llvm"
    if not nm.startswith("<") and "(" in nm and "::" not in nm.split("(")[0]: return "llvm"
    if not nm.startswith("<") and re.match(r"[A-Za-z_][A-Za-z0-9_:]*\(", nm): return "llvm"
    if len(ids) == 1 and not nm.startswith("<"): return "c"
    return "rust"

def pretty(m):
    ids = idents(m)
    ids = [x for x in ids if not re.fullmatch(r"h[0-9a-f]{16}", x)]
    return "::".join(ids)

def main():
    names = load_names(sys.argv[1])
    top = int(sys.argv[3]) if len(sys.argv) > 3 else 40
    print("names: %d functions" % len(names))
    total = 0; wasm = 0
    groups = collections.Counter(); funcs = collections.Counter(); other = collections.Counter()
    for line in open(sys.argv[2], errors="replace"):
        s = line.strip()
        if not s: continue
        total += 1
        m = re.search(r"wasm-function\[(\d+)\]", s)
        if not m:
            other[re.sub(r"[0-9a-fx]{6,}", "..", s)[:70]] += 1
            continue
        wasm += 1
        n = int(m.group(1)); nm = names.get(n, "func%d" % n)
        funcs[(n, nm)] += 1
        ids = idents(nm)
        sd = side(nm, ids)
        if sd == "llvm": g = "llvm (C++)"
        elif sd == "c": g = "C (libc, dlmalloc)"
        else:
            g = ids[0]
            if g.startswith("rustc_") or g == "rustc": g = "rustc_*"
            elif g not in ("core", "alloc", "std", "hashbrown"): g = "other crates"
        groups[g] += 1
    print("samples: %d, in wasm functions: %d (%.1f%%)" % (total, wasm, 100.0 * wasm / max(total, 1)))
    print("by group (percent of all samples | of wasm samples):")
    for g, c in groups.most_common(25):
        print("  %-28s %6.2f%% | %6.2f%%" % (g[:28], 100.0 * c / max(total, 1), 100.0 * c / max(wasm, 1)))
    print("  (the groups: llvm (C++), rustc_*, core, alloc, std, hashbrown, other crates, C)")
    print("hottest functions (percent of all samples):")
    for (n, nm), c in funcs.most_common(top):
        sd = side(nm, idents(nm)); ids = idents(nm)
        grp = "llvm" if sd == "llvm" else ("libc" if sd == "c" else ("rustc_*" if ids[0].startswith("rustc") else (ids[0] if ids[0] in ("core", "alloc", "std", "hashbrown") else "other")))
        print("  %6.2f%%  %-8s [%d] %s" % (100.0 * c / max(total, 1), grp, n, nm[:110]))
    print("samples outside wasm functions (V8 itself, kernel...):")
    for s, c in other.most_common(10):
        print("  %6.2f%%  %s" % (100.0 * c / max(total, 1), s))

main()
