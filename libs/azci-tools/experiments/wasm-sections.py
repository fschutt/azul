"""wasm-sections.py <file.wasm> [--all]: imports (by module), exports and custom section names of a wasm module.
Reads only the section headers and the import, export and custom sections. Prints at most about 150 lines."""
import sys, collections

def leb(b, i):
    r = s = 0
    while True:
        x = b[i]; i += 1
        r |= (x & 0x7F) << s; s += 7
        if not x & 0x80:
            return r, i

def name(b, i):
    n, i = leb(b, i)
    return b[i:i + n].decode("utf-8", "replace"), i + n

def limits(b, i):
    f, i = leb(b, i)
    _, i = leb(b, i)
    if f & 1:
        _, i = leb(b, i)
    return i

path = sys.argv[1]
show_all = "--all" in sys.argv
b = open(path, "rb").read()
assert b[:4] == b"\0asm", "not a wasm file"
i = 8
imports, exports, customs = [], [], []
features = []
mem_imports = []
KIND = {0: "func", 1: "table", 2: "memory", 3: "global", 4: "tag"}
while i < len(b):
    sid = b[i]; i += 1
    size, i = leb(b, i)
    end = i + size
    if sid == 2:
        n, j = leb(b, i)
        for _ in range(n):
            mod, j = name(b, j); fld, j = name(b, j)
            k = b[j]; j += 1
            if k == 0:
                _, j = leb(b, j)
            elif k == 1:
                j += 1; j = limits(b, j)
            elif k == 2:
                f0, j0 = leb(b, j)
                mn, j0 = leb(b, j0)
                mx = None
                if f0 & 1:
                    mx, j0 = leb(b, j0)
                mem_imports.append((mod, fld, f0, mn, mx))
                j = j0
            elif k == 3:
                j += 2
            elif k == 4:
                j += 1; _, j = leb(b, j)
            imports.append((mod, fld, KIND.get(k, str(k))))
    elif sid == 7:
        n, j = leb(b, i)
        for _ in range(n):
            nm, j = name(b, j)
            k = b[j]; j += 1
            _, j = leb(b, j)
            exports.append((nm, KIND.get(k, str(k))))
    elif sid == 0:
        nm, j = name(b, i)
        customs.append((nm, size))
        if nm == "target_features":
            n, j = leb(b, j)
            feats = []
            for _ in range(n):
                pre = chr(b[j]); j += 1
                f, j = name(b, j)
                feats.append(pre + f)
            features = feats
    i = end
print("%s: %d bytes, %d imports, %d exports" % (path, len(b), len(imports), len(exports)))
by = collections.Counter(m for m, _, _ in imports)
for m, c in by.most_common():
    print("  imports from %-28s %4d" % (m, c))
for m, f, k in imports:
    if show_all or m not in ("wasi_snapshot_preview1", "wasi"):
        print("    import %s . %s (%s)" % (m, f, k))
for nm, k in exports[:60 if not show_all else 100000]:
    print("    export %s (%s)" % (nm, k))
if len(exports) > 60 and not show_all:
    print("    ... %d more exports" % (len(exports) - 60))
print("  custom sections:", ", ".join("%s %d" % (n, s) for n, s in customs if s < 1 << 30)[:600])
if features:
    print("  target features:", " ".join(features))
for mod, fld, f0, mn, mx in mem_imports:
    print("  memory import %s.%s: flags %d (shared %d, memory64 %d), minimum %d pages, maximum %s pages" % (mod, fld, f0, (f0 >> 1) & 1, (f0 >> 2) & 1, mn, mx))
