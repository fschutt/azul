#!/usr/bin/env python3
"""compress-bench.py name=path [name=path ...]

For each file: zstd levels 3, 19 and 22 (the last two with a long window), brotli 11 and xz -9e, with the command line programs, on all cores for zstd and xz
(brotli has one thread): the stored size, the compress time, the decompress time (one thread, output to /dev/null) and a check that what comes back is the
file (sha256). Also zstd 3 and 19 in segments of 1 MiB that each stand alone, which is what AZC1 of libs/compress does with its segments.
CODECS="zstd3 zstd19 ..." picks some of them. Files of more than 300 MB get only zstd3, zstd19 and xz unless FULL=1.
One line each: RESULT | compress | <name> | <codec> | plain <bytes> | stored <bytes> | ratio | compress <s> (<MB/s>) | decompress <s> (<MB/s of plain output>) | ok"""
import hashlib, os, subprocess, sys, time

CODECS = {
    "zstd3":   (["zstd", "-3", "-T4", "-q", "-c"], ["zstd", "-d", "-q", "-c"]),
    "zstd19":  (["zstd", "-19", "-T4", "--long=27", "-q", "-c"], ["zstd", "-d", "--long=27", "-q", "-c"]),
    "zstd22":  (["zstd", "--ultra", "-22", "-T4", "--long=27", "-q", "-c"], ["zstd", "-d", "--long=27", "-q", "-c"]),
    "zstd22w31": (["zstd", "--ultra", "-22", "-T4", "--long=31", "-q", "-c"], ["zstd", "-d", "--long=31", "-q", "-c"]),
    "brotli11": (["brotli", "-q", "11", "-w", "24", "-c"], ["brotli", "-d", "-c"]),
    "xz9e":    (["xz", "-9e", "-T4", "-c"], ["xz", "-d", "-c"]),
}
BIG = 300 * 1024 * 1024
want = os.environ.get("CODECS", "").split()
OUT = os.environ.get("BENCH_TMP") or os.getcwd()


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            b = f.read(1 << 24)
            if not b:
                break
            h.update(b)
    return h.hexdigest()


def run(cmd, src, dst):
    t = time.perf_counter()
    with open(src, "rb") as i, open(dst, "wb") as o:
        r = subprocess.run(cmd, stdin=i, stdout=o, stderr=subprocess.PIPE)
    return time.perf_counter() - t, r.returncode, r.stderr.decode(errors="replace")[:200]


def line(name, codec, plain, stored, tc, td, ok):
    print("RESULT | compress | %-22s | %-9s | plain %11d | stored %11d | ratio %5.2f | compress %7.1f s (%6.1f MB/s) | decompress %6.2f s (%7.1f MB/s) | %s" % (
        name, codec, plain, stored, plain / max(stored, 1), tc, plain / 1e6 / max(tc, 1e-9), td, plain / 1e6 / max(td, 1e-9), ok), flush=True)


def segmented(name, path, level):
    try:
        import zstandard
    except ImportError:
        print("RESULT | compress | %s | zstd%d-seg1MiB | not run: python module zstandard missing" % (name, level))
        return
    data = open(path, "rb").read()
    c = zstandard.ZstdCompressor(level=level)
    d = zstandard.ZstdDecompressor()
    seg = 1 << 20
    t = time.perf_counter()
    parts = [c.compress(data[i:i + seg]) for i in range(0, len(data), seg)]
    tc = time.perf_counter() - t
    # a segment that does not get 5 percent smaller is stored as it is, as AZC1 does
    stored = sum(min(len(p), seg) + 1 for p in parts)
    t = time.perf_counter()
    back = b"".join(d.decompress(p) for p in parts)
    td = time.perf_counter() - t
    line(name, "zstd%d-seg1MiB" % level, len(data), stored, tc, td, "ok" if back == data else "MISMATCH")


for arg in sys.argv[1:]:
    name, _, path = arg.partition("=")
    plain = os.path.getsize(path)
    digest = sha(path)
    for codec, (enc, dec) in CODECS.items():
        if want and codec not in want:
            continue
        if plain > BIG and codec in ("zstd22", "zstd22w31", "brotli11") and os.environ.get("FULL") != "1":
            continue
        z = os.path.join(OUT, "bench.%s.z" % codec)
        tc, rc, err = run(enc, path, z)
        if rc:
            print("RESULT | compress | %s | %s | FAILED %s" % (name, codec, err))
            continue
        stored = os.path.getsize(z)
        td, rc, err = run(dec, z, os.devnull)
        # the check: the decoder to a file, then its sha256 (not part of the time)
        back = os.path.join(OUT, "bench.back")
        run(dec, z, back)
        ok = "ok" if sha(back) == digest else "MISMATCH"
        line(name, codec, plain, stored, tc, td, ok)
        os.truncate(z, 0)
        os.truncate(back, 0)
    if plain < 200 * 1024 * 1024 and (not want or "seg" in want):
        for level in (3, 19):
            segmented(name, path, level)
