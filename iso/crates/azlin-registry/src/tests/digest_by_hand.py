"""Computes the two golden digests of digest_tests.rs without the code of this crate.

The rows are those of golden_changes() in testkit.rs. Their bytes are put together here from the tables in canon.rs,
rows.rs and digest.rs, and hashed with the BLAKE3 of this file, which is written from its specification.

    python3 digest_by_hand.py

It prints the digest of the registry and that of its one account, twice: first in the form before suite 3, with keys
of 32 bytes and the number of the map alone, then in the form of today, with the keys of suite 3 and the hash of the
map. The first line has the two values that stood in digest_tests.rs at that time.

Who changes the format or the golden registry changes this file too, and does not copy the values out of the failed
test.
"""
import hashlib
import struct

IV = [0x6A09E667,0xBB67AE85,0x3C6EF372,0xA54FF53A,0x510E527F,0x9B05688C,0x1F83D9AB,0x5BE0CD19]
PERM = [2,6,3,10,7,0,4,13,1,11,12,5,9,14,15,8]
M32 = 0xFFFFFFFF
START, END, PARENT, ROOT = 1, 2, 4, 8

def rotr(x, n): return ((x >> n) | (x << (32 - n))) & M32

def compress(cv, block, counter, length, flags):
    m = list(struct.unpack("<16I", block.ljust(64, b"\0")))
    v = list(cv) + IV[:4] + [counter & M32, counter >> 32, length, flags]
    def g(a, b, c, d, x, y):
        v[a] = (v[a] + v[b] + x) & M32; v[d] = rotr(v[d] ^ v[a], 16)
        v[c] = (v[c] + v[d]) & M32; v[b] = rotr(v[b] ^ v[c], 12)
        v[a] = (v[a] + v[b] + y) & M32; v[d] = rotr(v[d] ^ v[a], 8)
        v[c] = (v[c] + v[d]) & M32; v[b] = rotr(v[b] ^ v[c], 7)
    for r in range(7):
        g(0,4,8,12,m[0],m[1]); g(1,5,9,13,m[2],m[3]); g(2,6,10,14,m[4],m[5]); g(3,7,11,15,m[6],m[7])
        g(0,5,10,15,m[8],m[9]); g(1,6,11,12,m[10],m[11]); g(2,7,8,13,m[12],m[13]); g(3,4,9,14,m[14],m[15])
        m = [m[i] for i in PERM]
    return [v[i] ^ v[i + 8] for i in range(8)]

def chunk(data, counter):
    cv, blocks = IV, [data[i:i+64] for i in range(0, len(data), 64)] or [b""]
    for i, b in enumerate(blocks[:-1]):
        cv = compress(cv, b, counter, 64, START if i == 0 else 0)
    return cv, blocks[-1], counter, len(blocks[-1]), END | (START if len(blocks) == 1 else 0)

def node(data, counter):
    if len(data) <= 1024: return chunk(data, counter)
    n = (len(data) - 1) // 1024
    left = 1024 * (1 << (n.bit_length() - 1))
    l, r = compress(*node(data[:left], counter)), compress(*node(data[left:], counter + left // 1024))
    return IV, struct.pack("<16I", *l, *r), 0, 64, PARENT

def blake3(data):
    cv, block, counter, length, flags = node(data, 0)
    return struct.pack("<8I", *compress(cv, block, 0, length, flags | ROOT))

# known answers of BLAKE3: for no bytes, and for "abc"
assert blake3(b"").hex() == "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
assert blake3(b"abc").hex() == "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"

u8 = lambda n: bytes([n])
u16 = lambda n: struct.pack(">H", n)
u32 = lambda n: struct.pack(">I", n)
u64 = lambda n: struct.pack(">Q", n)
blob = lambda b: u64(len(b)) + b
word = lambda s: blob(s.encode())
some = lambda b: b"\1" + b
NONE = b"\0"
many = lambda items: u64(len(items)) + b"".join(items)
DAY = lambda n: u64((1_800_000_000 + n * 86_400) // 86_400 * 86_400)
rep = lambda byte, n: bytes([byte]) * n
section = lambda rows: b"".join(b"\1" + r for r in rows) + b"\0"

POINT = bytes.fromhex("046b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296"
                      "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5")
assert len(POINT) == 65
P = 2**256 - 2**224 + 2**192 + 2**96 - 1
B = 0x5AC635D8AA3A93E7B3EBBD55769886BC651D06B0CC53B0F63BCE3C3E27D2604B
x, y = int.from_bytes(POINT[1:33], "big"), int.from_bytes(POINT[33:], "big")
assert (y * y - (x * x * x - 3 * x + B)) % P == 0, "the point is not on P-256"
KEM, SIG = 97 + 1568, 32 + 2592   # P-384 and ML-KEM-1024; Ed25519 and ML-DSA-87

# the hash of the text of a cluster map (libs/cluster-map/src/names.rs)
map_hash = lambda text: hashlib.sha384(b"azlin-map-1" + b"\0" + text.encode()).digest()

UNPAID = 1  # the first bit of `holds`: ReadOnlyWhy::Unpaid


def registry(suite3):
    signer = (lambda b: blob(u16(3) + rep(b, SIG))) if suite3 else (lambda b: rep(b, 32))
    seal = (lambda b: blob(u16(3) + rep(b, KEM))) if suite3 else (lambda b: rep(b, 32))
    pair = lambda kem, sig: blob(u16(3) + rep(kem, KEM) + rep(sig, SIG))
    acct, owner, app = rep(0x11, 16), rep(0x21, 16), rep(0x22, 16)
    device, pending, revoked, family = rep(0x31, 16), rep(0x32, 16), rep(0x33, 16), rep(0x41, 16)
    hours = lambda n: u64(n * 3600)
    policy = (hours(1) + u8(1) + u8(10) + u8(1) + u8(0) + NONE + hours(48) + u8(0) + hours(72)
              + u8(0) + u8(2) + u8(1) + u8(0) + blob(b"\xf0\x0d"))
    account = (acct + word("business") + u16(0) + some(u16(2)) + u8(1) + u8(UNPAID) + some(DAY(40)) + u8(1)
               + some(blob(rep(0xA1, 40))) + some(blob(rep(0xE1, 90))) + u64(3) + some(DAY(30)) + u64(100 << 30)
               + (some(u64(120 << 30)) if suite3 else b"") + u32(25) + u64(90 * 86400) + many([u16(1), u16(2)])
               + many([word("audit"), word("future_thing"), word("team")]) + u64(9) + some(DAY(12)) + policy + u32(5)
               + some(rep(0x71, 48 if suite3 else 32)) + some(seal(0x72)) + some(seal(0x73)) + some(u16(0) + u16(3) + u16(1)))
    # who has been invited has no keys yet, so a member's keys may be missing; behind them comes their number
    k1 = some(pair(0x82, 0x83)) + u32(2) if suite3 else rep(0x81, 32) + rep(0x82, 32) + some(blob(rep(0x83, 24)))
    k2 = some(pair(0x84, 0x85)) + u32(1) if suite3 else rep(0x84, 32) + rep(0x85, 32) + NONE
    k3 = pair(0xB1, 0xB2) + some(u8(1) + u8(2) + POINT) if suite3 else rep(0xB1, 32) + rep(0xB2, 32) + NONE
    m_owner = (acct + owner + word("person") + word("owner") + NONE + u8(1) + u8(2) + k1 + some(u64(50 << 30))
               + u64(4) + DAY(0) + NONE + NONE)
    app_facts = blob(b"azmail\n") + some(DAY(60)) if suite3 else word("azmail") + blob(b"\1\2\3") + DAY(60)
    m_app = (acct + app + word("app") + word("member") + some(rep(0x91, 16)) + u8(0) + u8(3) + k2 + NONE + u64(7)
             + DAY(1) + some(DAY(20)) + some(app_facts + some(word("platform"))))
    tail = some(u8(0)) + some(blob(rep(0xB3, 20))) + some(blob(rep(0xB4, 30))) + some(rep(0xB5, 32)) + some(DAY(8))
    d_active = device + acct + owner + k3 + u8(1) + u8(0) + NONE + tail + DAY(10) + u64(2) + NONE
    d_pending = (pending + acct + owner + k3 + u8(0) + u8(2) + some(u64(1_800_172_800 + 3600)) + NONE * 5 + DAY(10)
                 + u64(5) + NONE)
    d_revoked = revoked + acct + owner + k3 + u8(2) + u8(0) + NONE + tail + DAY(10) + u64(2) + some(u64(6))
    fam = (family + acct + owner + device + rep(0xC1, 32) + many([rep(0xC2, 32), rep(0xC3, 32)]) + u32(2) + u8(1)
           + DAY(0) + DAY(9) + DAY(10) + some(DAY(11)) + some(u8(0)))
    r_family = u8(0) + family + DAY(11) + u8(0) + NONE
    r_device = u8(1) + revoked + DAY(12) + u8(6) + NONE
    r_member = u8(2) + acct + app + DAY(20) + u8(7) + NONE
    r_nonce = u8(3) + rep(0xD1, 16) + DAY(13) + u8(8) + some(DAY(14))
    r_epoch = u8(4) + u16(0) + u32(3) + DAY(14) + u8(9) + NONE
    log = [acct + DAY(11) + u8(0) + some(u8(0) + owner) + word("family"),
           acct + DAY(12) + u8(5) + some(u8(2)) + word("")]
    a = (b"azlin-account-state-v1\x01" + acct + b"\1" + account + section([m_owner, m_app])
         + section([d_active, d_pending, d_revoked]) + section([fam]) + section([r_family, r_device, r_member])
         + section(log))
    first = u64(1_700_000_000)
    anchors = (many([signer(0xE2) + first + NONE + NONE])
               + many([signer(0xE3) + first + some(u64(1_900_000_000)) + some(u64(1_850_000_000))])
               + many([u16(0) + signer(0xE4) + first + NONE + NONE])
               + (u8(1) + u64(6) + map_hash("map 6") if suite3 else u64(6)))
    key = (u16(0) + u8(1) + u32(3) + signer(0xF1) + some(blob(rep(0xF2, 60))) + u64(1_799_000_000)
           + u64(1_801_600_000) + u8(3) + some(u8(4))
           + many([u64(1) + blob(rep(0xF3, 48)), u64(2) + blob(rep(0xF4, 48))]))
    of_account = blake3(a)
    m = (b"azlin-registry-state-v1\x01" + section([acct + of_account])
         + section([r_family, r_device, r_member, r_nonce, r_epoch]) + anchors + many([u64(1), u64(2), u64(3)])
         + section([key]))
    return blake3(m).hex(), of_account.hex()

for name, suite3 in (("keys of 32 bytes", False), ("keys of suite 3", True)):
    of_registry, of_account = registry(suite3)
    print(f"{name}: registry {of_registry}, account {of_account}")
