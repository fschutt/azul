"""Computes the two golden digests of digest_tests.rs without the code of this crate.

The rows are those of golden_changes() in testkit.rs. Their bytes are put together here from the tables in canon.rs,
rows.rs and digest.rs, and hashed with the SHA-384 of Python.

    python3 digest_by_hand.py

It prints the digest of the registry and that of its one account.

Who changes the format or the golden registry changes this file too, and does not copy the values out of the failed
test. Before a change it prints the two values that stand in digest_tests.rs: so the program and the crate agree.
"""
import hashlib
import struct


def hash48(domain, parts):
    """The hash of libs/seams/src/hash.rs: SHA-384 over a fixed text and then the domain and each part behind its length."""
    h = hashlib.sha384(b"azlin-hash48-v1\0")
    for part in [domain.encode(), *parts]:
        h.update(struct.pack("<Q", len(part)) + part)
    return h.digest()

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
section = lambda rows: [b"\1" + r for r in rows] + [b"\0"]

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


def registry():
    signer = lambda b: blob(u16(3) + rep(b, SIG))
    seal = lambda b: blob(u16(3) + rep(b, KEM))
    pair = lambda kem, sig: blob(u16(3) + rep(kem, KEM) + rep(sig, SIG))
    acct, owner, app = rep(0x11, 16), rep(0x21, 16), rep(0x22, 16)
    device, pending, revoked = rep(0x31, 16), rep(0x32, 16), rep(0x33, 16)
    hours = lambda n: u64(n * 3600)
    policy = (hours(1) + u8(1) + u8(10) + u8(1) + u8(0) + NONE + hours(72) + u8(0)
              + u8(2) + u8(1) + u8(0) + blob(b"\xf0\x0d"))
    account = (acct + word("business") + u16(0) + some(u16(2)) + u8(1) + u8(UNPAID) + some(DAY(40)) + u8(1) + u8(1)
               + some(blob(rep(0xA1, 40))) + some(blob(rep(0xE1, 90))) + u64(3) + some(DAY(30)) + u64(100 << 30)
               + some(u64(120 << 30)) + u32(25) + u64(90 * 86400) + many([u16(1), u16(2)])
               + many([word("audit"), word("future_thing"), word("team")]) + u64(9) + some(DAY(12)) + policy + u32(5)
               + some(rep(0x71, 48)) + some(seal(0x72)) + some(seal(0x73)) + some(u16(0) + u16(3) + u16(1)))
    # who has been invited has no keys yet, so a member's keys may be missing; behind them comes their number
    k1 = some(pair(0x82, 0x83)) + u32(2)
    k2 = some(pair(0x84, 0x85)) + u32(1)
    k3 = pair(0xB1, 0xB2) + some(u8(1) + u8(2) + POINT)
    m_owner = (acct + owner + word("person") + word("owner") + NONE + u8(1) + u8(2) + k1 + some(u64(50 << 30))
               + u64(4) + DAY(0) + NONE + NONE)
    app_facts = blob(b"azmail\n") + some(DAY(60))
    m_app = (acct + app + word("app") + word("member") + some(rep(0x91, 16)) + u8(0) + u8(3) + k2 + NONE + u64(7)
             + DAY(1) + some(DAY(20)) + some(app_facts + some(word("platform"))))
    tail = some(u8(0)) + some(blob(rep(0xB3, 20))) + some(blob(rep(0xB4, 30))) + some(rep(0xB5, 32)) + some(DAY(8))
    # the credential that the device named, the number of its question, the one it got, how often the storage was set
    # back, and the answers that never reached it with their day; behind them the day on which two asked with its key
    last = (some(some(rep(0xC1, 16)) + u32(3) + rep(0xC2, 16) + u64(1) + many([rep(0xC3, 16) + DAY(10)]))
            + some(DAY(9)))
    d_active = device + acct + owner + k3 + u8(1) + u8(0) + NONE + tail + DAY(10) + last + u64(2) + NONE
    d_pending = (pending + acct + owner + k3 + u8(0) + u8(2) + some(u64(1_800_172_800 + 3600)) + NONE * 5 + DAY(10)
                 + NONE + NONE + u64(5) + NONE)
    d_revoked = revoked + acct + owner + k3 + u8(2) + u8(0) + NONE + tail + DAY(10) + last + u64(2) + some(u64(6))
    r_device = u8(0) + revoked + DAY(12) + u8(2) + NONE
    r_member = u8(1) + acct + app + DAY(20) + u8(3) + NONE
    r_second = u8(2) + u16(0) + u32(2) + DAY(13) + u8(4) + some(DAY(14))
    r_third = u8(2) + u16(0) + u32(3) + DAY(14) + u8(4) + NONE
    log = [acct + DAY(11) + u8(7) + some(u8(0) + owner) + word("device_removed"),
           acct + DAY(12) + u8(3) + some(u8(2)) + word("")]
    a = ([acct + b"\1" + account] + section([m_owner, m_app])
         + section([d_active, d_pending, d_revoked]) + section([r_device, r_member]) + section(log))
    first = u64(1_700_000_000)
    anchors = (many([signer(0xE2) + first + NONE + NONE])
               + many([signer(0xE3) + first + some(u64(1_900_000_000)) + some(u64(1_850_000_000))])
               + many([u16(0) + signer(0xE4) + first + NONE + NONE])
               + u8(1) + u64(6) + map_hash("map 6"))
    key = (u16(0) + u8(1) + u32(3) + signer(0xF1) + some(blob(rep(0xF2, 60))) + u64(1_799_000_000)
           + u64(1_801_600_000) + u8(3) + some(u8(4))
           + many([u64(1) + blob(rep(0xF3, 48)), u64(2) + blob(rep(0xF4, 48))]))
    of_account = hash48("azlin-account-state-v1", a)
    m = ([b"\1", acct, of_account, b"\0"] + section([r_device, r_member, r_second, r_third])
         + [anchors + many([u64(1), u64(2), u64(3)])] + section([key]))
    return hash48("azlin-registry-state-v1", m).hex(), of_account.hex()

of_registry, of_account = registry()
print(f"registry {of_registry}, account {of_account}")
