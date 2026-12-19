"""Fill SQLite's NULL fchmod slot in the php/php-64 8.3.2102 WASIX module.

SQLite 3.48.0 built with SQLITE_WASI keeps aSyscall[14] ("fchmod") as a NULL pointer, yet robust_open() calls
osFchmod() when a new empty file has other mode bits than it asked for. Every temp file (mode 0600) does, because
the WASIX libc reports 0 for the mode bits, so the call goes through table slot 0: "RuntimeError: uninitialized element".
SQLite fixed this in 3.51.0 (check-in 4a27581f14, 2025-08-20) by making osFchmod a no-op returning 0 when there is no
fchmod. This script does the same to the built module: the slot gets the table index of a function of the same type
(i32, i32) -> i32 whose body is only `i32.const 0`. Every step is checked; anything unexpected stops the script.
usage: python3 -I patch_fchmod.py IN_MODULE OUT_MODULE
"""
import hashlib, struct, sys

def leb(b, i):
    r = s = 0
    while True:
        x = b[i]; i += 1; r |= (x & 0x7f) << s; s += 7
        if not x & 0x80: return r, i

def sleb(b, i):
    r = s = 0
    while True:
        x = b[i]; i += 1; r |= (x & 0x7f) << s; s += 7
        if not x & 0x80:
            return (r - (1 << s) if x & 0x40 else r), i

def die(msg):
    sys.exit("patch_fchmod: " + msg)

src, dst = sys.argv[1], sys.argv[2]
data = bytearray(open(src, 'rb').read())
if data[:8] != b'\0asm\1\0\0\0': die("not a wasm module")
secs = {}
i = 8
while i < len(data):
    sid = data[i]; i += 1; size, i = leb(data, i); secs.setdefault(sid, []).append((i, size)); i += size

o, _ = secs[1][0]; n, o = leb(data, o); types = []
for _k in range(n):
    if data[o] != 0x60: die("unexpected type form")
    o += 1; np_, o = leb(data, o); ps = bytes(data[o:o + np_]); o += np_
    nr, o = leb(data, o); rs = bytes(data[o:o + nr]); o += nr
    types.append((ps, rs))
o, _ = secs[2][0]; n, o = leb(data, o); nimp = 0
for _k in range(n):
    l, o = leb(data, o); o += l; l, o = leb(data, o); o += l; kind = data[o]; o += 1
    if kind == 0: _, o = leb(data, o); nimp += 1
    elif kind == 1: o += 1; fl, o = leb(data, o); _, o = leb(data, o); o = leb(data, o)[1] if fl & 1 else o
    elif kind == 2: fl, o = leb(data, o); _, o = leb(data, o); o = leb(data, o)[1] if fl & 1 else o
    elif kind == 3: o += 2
    elif kind == 4: o += 1; _, o = leb(data, o)
o, _ = secs[3][0]; n, o = leb(data, o); ftype = []
for _k in range(n): t, o = leb(data, o); ftype.append(t)
o, _ = secs[10][0]; n, o = leb(data, o); bodies = []
for _k in range(n): sz, o = leb(data, o); bodies.append(bytes(data[o:o + sz])); o += sz
o, _ = secs[9][0]; n, o = leb(data, o)
if n != 1: die("expected one element segment")
flag, o = leb(data, o)
if flag != 0 or data[o] != 0x41: die("expected an active element segment at a constant offset")
eoff, o = sleb(data, o + 1)
if data[o] != 0x0b: die("bad element offset expression")
o += 1; cnt, o = leb(data, o); elems = []
for _k in range(cnt): f, o = leb(data, o); elems.append(f)

# the data segments are passive; __wasm_init_memory (the start function) copies them. Read their addresses from it.
o, _ = secs[11][0]; n, o = leb(data, o); segs = []
for _k in range(n):
    fl, o = leb(data, o)
    if fl != 1: die("expected passive data segments")
    ln, o = leb(data, o); segs.append((o, ln)); o += ln
o, _ = secs[8][0]; start, _ = leb(data, o)
body = bodies[start - nimp]
base = {}
j = 0
while True:
    j = body.find(b'\xfc\x08', j)  # memory.init
    if j < 0: break
    seg, k = leb(body, j + 2)
    # the three i32.const operands before memory.init: dest, src offset, size
    consts = []
    p = body.rfind(b'\x41', 0, j)
    # walk back three i32.const instructions
    q = j
    for _c in range(3):
        p = body.rfind(b'\x41', 0, q)
        while True:
            try:
                v, e = sleb(body, p + 1)
            except IndexError:
                v, e = None, -1
            if e == q: break
            p = body.rfind(b'\x41', 0, p)
            if p < 0: die("cannot read the memory.init operands")
        consts.insert(0, v); q = p
    base[seg] = consts[0]
    if consts[1] != 0 or consts[2] != segs[seg][1]: die("memory.init of segment %d is not a whole copy" % seg)
    j = k

def addr_to_file(addr, n):
    for seg, b in base.items():
        fo, ln = segs[seg]
        if b <= addr and addr + n <= b + ln: return fo + addr - b
    return None

def cstr(addr):
    fo = addr_to_file(addr, 1)
    return None if fo is None else bytes(data[fo:data.index(0, fo)]).decode('latin-1')

# find SQLite's aSyscall table: {zName, pCurrent, pDefault} with "open" first and "fchmod" at index 14
names = ["open", "close", "access", "getcwd", "stat", "fstat", "ftruncate", "fcntl", "read", "pread", "pread64",
         "write", "pwrite", "pwrite64", "fchmod"]
needle = b'fchmod\0'
found = []
for seg, (fo, ln) in enumerate(segs):
    if seg not in base: continue
    blob = bytes(data[fo:fo + ln])
    for k in range(0, ln - 12 * 15, 4):
        z = struct.unpack_from('<I', blob, k)[0]
        if z == 0 or cstr(z) != "open": continue
        ok = all(cstr(struct.unpack_from('<I', blob, k + 12 * x)[0]) == names[x] for x in range(15))
        if ok: found.append(base[seg] + k)
if len(found) != 1: die("found %d SQLite syscall tables, expected 1" % len(found))
tab = found[0]
slot_addr = tab + 12 * 14 + 4
fo = addr_to_file(slot_addr, 4)
cur = struct.unpack_from('<I', data, fo)[0]
if cur != 0: die("the fchmod slot holds %d, not NULL: nothing to patch" % cur)
# the type osFchmod is called with: (i32, i32) -> i32
want = (b'\x7f\x7f', b'\x7f')
noop = None
for idx, f in enumerate(elems):
    if f < nimp: continue
    if types[ftype[f - nimp]] == want and bodies[f - nimp] == b'\x00\x41\x00\x0b':
        noop = (eoff + idx, f); break
if noop is None: die("no function (i32, i32) -> i32 { i32.const 0 } in the table")
struct.pack_into('<I', data, fo, noop[0])
open(dst, 'wb').write(data)
print("sqlite aSyscall at %d; fchmod slot at %d (file offset %d): 0 -> table index %d (function %d, i32.const 0)" % (tab, slot_addr, fo, noop[0], noop[1]))
print("in  sha256 %s" % hashlib.sha256(open(src, 'rb').read()).hexdigest())
print("out sha256 %s" % hashlib.sha256(data).hexdigest())
