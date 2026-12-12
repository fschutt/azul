"""assert-check.py <rustc.wasm> <names file or -> <native libLLVM> <native librustc_driver>

Is a compiler built with assertions? Counts texts that only a build with assertions (LLVM) or with debug assertions and ub checks (rustc)
contains, in the wasm rustc and in the native one of the official release (which has none or few). Then the names of the module:
functions called precondition_check, llvm_unreachable_internal, and so on."""
import re, sys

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
                    b = b[j + l:i + n]; break
            i += n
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

wasm, names, llvm, driver = sys.argv[1:5]
PAT = [
    ("LLVM assertions", b"isa<> used on a null pointer"),
    ("LLVM assertions", b"cast<Ty>() argument of incompatible type"),
    ("LLVM assertions", b"dyn_cast on a non-existent value"),
    ("LLVM assertions", b"UNREACHABLE executed"),
    ("LLVM assertions", b"Assertion `"),
    ("LLVM assertions", b"Enable debug output"),
    ("LLVM assertions", b"debug-only"),
    ("LLVM (any build)", b"Instruction does not dominate all uses"),
    ("LLVM (any build)", b"Broken function found"),
    ("rustc ub checks", b"unsafe precondition(s) violated"),
    ("rustc ub checks", b"is_aligned_and_not_null"),
    ("rustc ub checks", b"misaligned pointer dereference"),
    ("rustc debug", b"debug_assert"),
    ("rustc debug", b"internal compiler error: "),
    ("rustc debug", b"attempt to add with overflow"),
    ("rustc debug", b"attempt to subtract with overflow"),
    ("rustc debug", b"attempt to multiply with overflow"),
]
data = {}
for label, path in (("wasm", wasm), ("native libLLVM", llvm), ("native rustc_driver", driver)):
    try:
        data[label] = open(path, "rb").read()
    except OSError as e:
        data[label] = b""
        print("cannot read", path, e)
print("%-18s %-45s %10s %14s %18s" % ("kind", "text", "rustc.wasm", "native libLLVM", "native rustc_driver"))
for kind, p in PAT:
    print("%-18s %-45s %10d %14d %18d" % (kind, p.decode()[:45], data["wasm"].count(p), data["native libLLVM"].count(p), data["native rustc_driver"].count(p)))
print("sizes: wasm %d, libLLVM %d, rustc_driver %d bytes" % (len(data["wasm"]), len(data["native libLLVM"]), len(data["native rustc_driver"])))
if names != "-":
    nm = load_names(names)
    print("names: %d functions" % len(nm))
    for needle in ("precondition_check", "llvm_unreachable_internal", "llvm::sys::PrintStackTrace", "__assert", "assert_failed", "verifyFunction", "core..panicking..panic", "debug_assert"):
        hits = [(i, n) for i, n in nm.items() if needle.replace("::", "") in n.replace("::", "") or needle in n]
        print("  functions with '%s' in the name: %d%s" % (needle, len(hits), (" e.g. " + hits[0][1][:90]) if hits else ""))
    ids = [(i, n) for i, n in nm.items() if "llvm_unreachable_internal" in n or "llvm17llvm_unreachable" in n]
    for i, n in ids[:3]:
        print("  [%d] %s" % (i, n[:120]))
