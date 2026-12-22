#!/usr/bin/env python3
"""The placement function in plain Python integers, to produce the test vectors in vectors.rs.

It mirrors placement/draw.rs and placement/place.rs step for step. Python integers never
overflow and never round, so what this prints is what the Rust code must compute on every
platform. Run: python3 gen_vectors.py > /tmp/vectors.txt (about two minutes), then compare
with the constants in vectors.rs. `--sim` prints the moved-fraction simulation instead.
"""
import hashlib
import sys
from fractions import Fraction

MASK64 = (1 << 64) - 1
SEED_A = 0x9E3779B97F4A7C15
SEED_B = 0xD1B54A32D192ED03
LEVEL_DC, LEVEL_SERVER, LEVEL_DISK = 1, 2, 3
SHARDS = 6
PG_COUNT = 1 << 14
MAX_RELAX = 10


def mix64(z):
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
    return z ^ (z >> 31)


def hash64(pg, pos, level, item):
    a = mix64(((pg << 32) | item) ^ SEED_A)
    b = mix64(((level << 8) | pos) ^ SEED_B)
    return mix64((a + b) & MASK64)


def neg_log2_q32(x):
    """-log2(x / 2^32) in 32.32 fixed point for x in 1..=2^32, by repeated squaring."""
    ip = x.bit_length() - 1
    m = x << (62 - ip)
    frac = 0
    for _ in range(32):
        m = (m * m) >> 62
        frac <<= 1
        if m >= (1 << 63):
            m >>= 1
            frac |= 1
    return (32 << 32) - ((ip << 32) | frac)


def cost(pg, pos, level, item):
    u = hash64(pg, pos, level, item) >> 32
    return neg_log2_q32(u + 1)


def key(pg, pos, level, item, weight):
    # smaller wins; ties by item id, then position
    return (Fraction(cost(pg, pos, level, item), weight), item, pos)


# ---- BLAKE3 for one block (inputs up to 64 bytes): enough for pg_of ----
IV = [0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19]
PERM = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8]
M32 = 0xFFFFFFFF


def _rotr(x, n):
    return ((x >> n) | (x << (32 - n))) & M32


def _g(s, a, b, c, d, x, y):
    s[a] = (s[a] + s[b] + x) & M32
    s[d] = _rotr(s[d] ^ s[a], 16)
    s[c] = (s[c] + s[d]) & M32
    s[b] = _rotr(s[b] ^ s[c], 12)
    s[a] = (s[a] + s[b] + y) & M32
    s[d] = _rotr(s[d] ^ s[a], 8)
    s[c] = (s[c] + s[d]) & M32
    s[b] = _rotr(s[b] ^ s[c], 7)


def blake3_one_block(data):
    assert len(data) <= 64
    block = data + bytes(64 - len(data))
    m = [int.from_bytes(block[i * 4:i * 4 + 4], 'little') for i in range(16)]
    s = IV[:] + IV[:4] + [0, 0, len(data), 1 | 2 | 8]
    for r in range(7):
        _g(s, 0, 4, 8, 12, m[0], m[1]); _g(s, 1, 5, 9, 13, m[2], m[3])
        _g(s, 2, 6, 10, 14, m[4], m[5]); _g(s, 3, 7, 11, 15, m[6], m[7])
        _g(s, 0, 5, 10, 15, m[8], m[9]); _g(s, 1, 6, 11, 12, m[10], m[11])
        _g(s, 2, 7, 8, 13, m[12], m[13]); _g(s, 3, 4, 9, 14, m[14], m[15])
        if r < 6:
            m = [m[PERM[i]] for i in range(16)]
    out = [s[i] ^ s[i + 8] for i in range(8)]
    return b''.join(w.to_bytes(4, 'little') for w in out)


assert blake3_one_block(b'').hex() == 'af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262'


def pg_of(chunk_id):
    h = blake3_one_block(b'azlin-pg-v1' + chunk_id)
    return int.from_bytes(h[:4], 'little') & (PG_COUNT - 1)


# ---- maps: dcs [(id)], servers [(id, dc)], disks [(id, server, weight, live)] ----
# `weight` is the disk's nominal weight: capacity x weight_milli / 1000 for In, Draining and Out
# disks, 0 for New and BurnIn ones. `live` is In (and not in the out set). A disk that left
# (Draining, Out) keeps its seat in the first pass, so the others do not shuffle; its positions
# get substitutes.
class Map:
    def __init__(self, dcs, servers, disks, rule):
        self.dcs = sorted(dcs)
        self.servers = sorted(servers)
        disks = [d if len(d) == 4 else (d[0], d[1], d[2], d[2] > 0) for d in disks]
        self.disks = sorted(disks)
        self.rule = rule  # (max_per_dc, max_per_server, whole_dc, whole_server)
        self.srv_dc = {s: d for s, d in servers}
        self.disk_srv = {k: s for k, s, w, l in self.disks}
        self.weight = {k: w for k, s, w, l in self.disks}
        self.live = {k: (l and w > 0) for k, s, w, l in self.disks}


def limits(rule, relax):
    dc, srv = rule[0], rule[1]
    return min(6, dc + relax // 2), min(6, srv + (relax + 1) // 2)


def caps(m, dl, sl):
    cap_srv = {s: 0 for s, _ in m.servers}
    for k, s, w, l in m.disks:
        if w > 0:
            cap_srv[s] += 1
    cap_srv = {s: min(sl, n) for s, n in cap_srv.items()}
    cap_dc = {d: 0 for d in m.dcs}
    for s, d in m.servers:
        cap_dc[d] += cap_srv[s]
    cap_dc = {d: min(dl, n) for d, n in cap_dc.items()}
    return cap_dc, cap_srv


def greedy(pg, level, positions, items, dl, sl):
    """items: (id, weight, cap, dc, server or None). Returns pos -> item id."""
    pairs = []
    for p in positions:
        for (iid, w, cap, dc, srv) in items:
            if cap > 0 and w > 0:
                pairs.append((key(pg, p, level, iid, w), p, iid, cap, dc, srv))
    pairs.sort(key=lambda t: t[0])
    out = {}
    n_item, n_srv, n_dc = {}, {}, {}
    for (_, p, iid, cap, dc, srv) in pairs:
        if p in out:
            continue
        if n_item.get(iid, 0) >= cap:
            continue
        if srv is not None and n_srv.get(srv, 0) >= sl:
            continue
        if n_dc.get(dc, 0) >= dl:
            continue
        out[p] = iid
        n_item[iid] = n_item.get(iid, 0) + 1
        if srv is not None:
            n_srv[srv] = n_srv.get(srv, 0) + 1
        n_dc[dc] = n_dc.get(dc, 0) + 1
    return out


def place(m, pg):
    for relax in range(MAX_RELAX + 1):
        dl, sl = limits(m.rule, relax)
        cap_dc, cap_srv = caps(m, dl, sl)
        if sum(cap_dc.values()) >= SHARDS:
            break
    else:
        return None
    whole_dc, whole_srv = m.rule[2], m.rule[3]
    positions = list(range(SHARDS))
    if whole_dc:
        a = greedy(pg, LEVEL_DC, positions, [(d, 1, cap_dc[d], d, None) for d in m.dcs], dl, sl)
        groups = [([p for p in positions if a.get(p) == d], {d}) for d in m.dcs]
    else:
        groups = [(positions, set(m.dcs))]
    out = {}
    for ps, gdcs in groups:
        if not ps:
            continue
        if whole_srv:
            srvs = [(s, 1, cap_srv[s], d, None) for s, d in m.servers if d in gdcs]
            b = greedy(pg, LEVEL_SERVER, ps, srvs, dl, sl)
            for s, d in m.servers:
                qs = [p for p in ps if b.get(p) == s]
                if not qs:
                    continue
                ks = [(k, w, 1, d, s) for k, s2, w, l in m.disks if s2 == s]
                out.update(greedy(pg, LEVEL_DISK, qs, ks, dl, sl))
        else:
            ks = [(k, w, 1, m.srv_dc[s], s) for k, s, w, l in m.disks if m.srv_dc[s] in gdcs]
            out.update(greedy(pg, LEVEL_DISK, ps, ks, dl, sl))
    if len(out) != SHARDS:
        return None
    cur = [out[p] if m.live[out[p]] else None for p in positions]
    used = substitute(m, pg, cur, relax, lambda k: False)
    if used is None:
        return None
    return cur, max(relax, used)


def substitute(m, pg, cur, relax0, dead):
    """Fills the empty positions of `cur` in position order: each takes the first live disk of
    its candidate order that is not dead, not taken, and under the limits given the positions
    filled so far, loosening step by step. Returns the most loosening used, None if a position
    stays empty."""
    used = 0
    for pos in range(SHARDS):
        if cur[pos] is not None:
            continue
        taken = [d for d in cur if d is not None]
        n_srv, n_dc = {}, {}
        for d in taken:
            s = m.disk_srv[d]
            n_srv[s] = n_srv.get(s, 0) + 1
            n_dc[m.srv_dc[s]] = n_dc.get(m.srv_dc[s], 0) + 1
        order = candidate_order(m, pg, pos)
        found = None
        for relax in range(relax0, MAX_RELAX + 1):
            dl, sl = limits(m.rule, relax)
            for k in order:
                if k in taken or dead(k):
                    continue
                s = m.disk_srv[k]
                if n_srv.get(s, 0) >= sl or n_dc.get(m.srv_dc[s], 0) >= dl:
                    continue
                found = k
                break
            if found is not None:
                used = max(used, relax)
                break
        if found is None:
            return None
        cur[pos] = found
    return used


def candidate_order(m, pg, pos):
    whole_dc, whole_srv = m.rule[2], m.rule[3]
    dc_rank = {d: i for i, d in enumerate(sorted(m.dcs, key=lambda d: key(pg, pos, LEVEL_DC, d, 1)))}
    srv_rank = {s: i for i, (s, _) in enumerate(sorted(m.servers, key=lambda t: key(pg, pos, LEVEL_SERVER, t[0], 1)))}
    ks = [(k, s, w) for k, s, w, l in m.disks if m.live[k]]
    def order(t):
        k, s, w = t
        return (dc_rank[m.srv_dc[s]] if whole_dc else 0, srv_rank[s] if whole_srv else 0, key(pg, pos, LEVEL_DISK, k, w))
    return [k for k, s, w in sorted(ks, key=order)]


def candidates(m, pg, placement, pos, n):
    disks, relax0 = placement
    others = [d for i, d in enumerate(disks) if i != pos]
    n_srv, n_dc = {}, {}
    for d in others:
        s = m.disk_srv[d]
        n_srv[s] = n_srv.get(s, 0) + 1
        n_dc[m.srv_dc[s]] = n_dc.get(m.srv_dc[s], 0) + 1
    out = [disks[pos]]
    order = candidate_order(m, pg, pos)
    for relax in range(relax0, MAX_RELAX + 1):
        dl, sl = limits(m.rule, relax)
        for k in order:
            if len(out) >= n:
                return out
            if k in out or k in others:
                continue
            s = m.disk_srv[k]
            if n_srv.get(s, 0) >= sl or n_dc.get(m.srv_dc[s], 0) >= dl:
                continue
            out.append(k)
    return out


def encode(placement):
    if placement is None:
        return bytes([255]) + bytes(24)
    disks, relax = placement
    return bytes([relax]) + b''.join(d.to_bytes(4, 'little') for d in disks)


def digest(m):
    h = hashlib.sha256()
    for pg in range(PG_COUNT):
        h.update(encode(place(m, pg)))
    return h.hexdigest()


# ---- the test maps (built the same way in vectors.rs) ----
def grid(n_dc, n_srv, n_disk, rule, weight=lambda k: 16000):
    dcs, servers, disks = [], [], []
    sid, kid = 0, 0
    for d in range(1, n_dc + 1):
        dcs.append(d)
        for _ in range(n_srv):
            sid += 1
            servers.append((sid, d))
            for _ in range(n_disk):
                kid += 1
                disks.append((kid, sid, weight(kid)))
    return Map(dcs, servers, disks, rule)


def mixed_weight(k):
    # capacity 16000 or 12000 GB alternating; disk 5 draining (keeps its seat, takes nothing);
    # disk 9 at half weight
    cap = 16000 if k % 2 == 1 else 12000
    return cap // 2 if k == 9 else cap


def grid_live(n_dc, n_srv, n_disk, rule, weight, live):
    m = grid(n_dc, n_srv, n_disk, rule, weight)
    disks = [(k, s, w, live(k)) for k, s, w, l in m.disks]
    return Map(m.dcs, m.servers, disks, m.rule)


def maps():
    return {
        'one_server': grid(1, 1, 12, (6, 6, False, False)),
        'one_server_mixed': grid_live(1, 1, 12, (6, 6, False, False), mixed_weight, lambda k: k != 5),
        'three_servers': grid(1, 3, 12, (6, 2, False, True)),
        'three_dcs_two_servers': grid(3, 2, 12, (2, 1, True, True)),
        'three_dcs_three_servers': grid(3, 3, 12, (2, 1, True, False)),
        'four_dcs_two_servers': grid(4, 2, 12, (2, 1, False, False)),
        'dc_three_out': grid_live(3, 2, 12, (2, 1, True, True), lambda k: 16000, lambda k: k <= 48),
    }


SAMPLE_PGS = [0, 1, 2, 77, 4095, 8191, 12345, 16383]


def main():
    print('pg_of:')
    for cid in [bytes(16), bytes(range(16)), bytes([0xff] * 16)]:
        print(' ', cid.hex(), pg_of(cid))
    print('costs:', [cost(7, 3, LEVEL_DISK, 11), neg_log2_q32(1), neg_log2_q32(1 << 31), neg_log2_q32(3)])
    for name, m in maps().items():
        print(name)
        for pg in SAMPLE_PGS:
            print('   ', pg, place(m, pg))
        p = place(m, 77)
        print('    candidates(77, pos 2, 5):', candidates(m, 77, p, 2, 5))
        print('    digest', digest(m))
        sys.stdout.flush()


if __name__ == "__main__" and not any(a.startswith("--sim") for a in sys.argv):
    main()


def moved(m_old, m_new, pgs):
    """(moved shards, the fewest shards any placement must move) between two maps."""
    n_moved = 0
    gain = {}
    for pg in pgs:
        a, _ = place(m_old, pg)
        b, _ = place(m_new, pg)
        for x, y in zip(a, b):
            if x != y:
                n_moved += 1
        for d in a:
            gain[d] = gain.get(d, 0) - 1
        for d in b:
            gain[d] = gain.get(d, 0) + 1
    return n_moved, sum(v for v in gain.values() if v > 0)


def with_weight(m, disk, w):
    disks = [(k, s, (w if k == disk else ww), l) for k, s, ww, l in m.disks]
    return Map(m.dcs, m.servers, disks, m.rule)


def signed_out(m, pred):
    """The disks matching pred leave (Out): they keep their seat and take nothing."""
    disks = [(k, s, w, (l and not pred(k, s))) for k, s, w, l in m.disks]
    return Map(m.dcs, m.servers, disks, m.rule)


def with_disk(m, server, disk, w=16000):
    return Map(m.dcs, m.servers, m.disks + [(disk, server, w, True)], m.rule)


def sim(pgs):
    for name, m in maps().items():
        if name in ('one_server_mixed', 'dc_three_out'):
            continue
        last_srv = m.servers[-1][0]
        first_disk = m.disks[0][0]
        for label, m2 in [('disk joins', with_disk(m, last_srv, 999)),
                          ('disk leaves', signed_out(m, lambda k, s: k == first_disk)),
                          ('disk to half weight', with_weight(m, first_disk, 8000))]:
            mv, opt = moved(m, m2, pgs)
            print(f'{name:26} {label:20} moved {mv:6} optimum {opt:6} ratio {mv / max(opt, 1):.3f}')
        sys.stdout.flush()


if __name__ == '__main__' and '--sim' in sys.argv and '--sim-servers' not in sys.argv:
    sim(range(0, PG_COUNT, int(sys.argv[-1]) if sys.argv[-1].isdigit() else 1))


def without_server(m, server):
    return signed_out(m, lambda k, s: s == server)


def with_server(m, dc, server, first_disk, n=12):
    disks = m.disks + [(first_disk + i, server, 16000, True) for i in range(n)]
    return Map(m.dcs, m.servers + [(server, dc)], disks, m.rule)


def sim_servers(pgs):
    ms = maps()
    for name in ('three_servers', 'three_dcs_two_servers', 'three_dcs_three_servers', 'four_dcs_two_servers'):
        m = ms[name]
        last_dc = m.dcs[-1]
        for label, m2 in [('server leaves', without_server(m, m.servers[0][0])),
                          ('server joins', with_server(m, last_dc, 900, 9000))]:
            mv, opt = moved(m, m2, pgs)
            print(f'{name:26} {label:20} moved {mv:6} optimum {opt:6} ratio {mv / max(opt, 1):.3f}')
        sys.stdout.flush()


if __name__ == '__main__' and '--sim-servers' in sys.argv:
    sim_servers(range(0, PG_COUNT, 8))
