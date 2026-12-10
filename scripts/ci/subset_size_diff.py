#!/usr/bin/env python3
"""The size difference of two libazul builds, from the JSON of scripts/libazul_size_by_crate.py.

    python3 scripts/ci/subset_size_diff.py a.json b.json [--top N] [--column owner|defined]

Prints, for the crates whose bytes differ between A and B (B minus A): the crate, its bytes in A and in B, and the
difference. Then the same per group (the engine, the storage stack, the network stack, the crypto, ...). The groups
are the prefix rules in GROUPS; a crate that no rule names is `other`. The groups are for reading, the crate rows
are the measurement.

Exit code 0 when both files were read, 2 on a bad argument or file.
"""
import argparse
import json
import sys

# (group, crate name prefixes). The first group with a matching prefix wins; crate names have `-` written as `_`.
GROUPS = (
    ("std", ("core", "alloc", "std", "compiler_builtins", "panic_", "unwind", "hashbrown", "libc", "memchr")),
    ("storage", ("azul_storage", "azcloud", "azlin_", "azul_search", "azul_forge", "azul_pay", "azul_appkit")),
    ("crypto", ("azul_crypto", "sha2", "sha3", "blake3", "aes", "chacha", "poly1305", "curve25519", "ed25519", "x25519",
                "p384", "p256", "ml_kem", "ml_dsa", "slh_dsa", "rsa", "argon2", "ring", "aws_lc", "rustls", "webpki",
                "x509", "pkcs", "der", "spki", "subtle", "zeroize", "rand", "getrandom", "digest", "crypto_", "hmac",
                "hkdf", "signature", "elliptic_curve", "ecdsa", "primeorder", "frodo", "kem")),
    ("net", ("iroh", "quinn", "noq", "tokio", "hyper", "h2", "http", "ureq", "reqwest", "hickory", "mdns", "n0_",
             "netwatch", "portmapper", "igd", "rcgen", "url", "idna", "tungstenite", "mio", "socket2", "bytes")),
    ("compress", ("azlin_compress", "azlin_preflate", "zstd", "brotli", "flate2", "miniz", "lepton", "zip", "lz4",
                  "deflate", "inflate", "png", "jpeg", "image")),
    ("db", ("turso", "rusqlite", "sqlite", "aegis", "tantivy")),
    ("engine", ("azul_core", "azul_css", "azul_layout", "azul_dll", "azul", "(anonymous", "azul C ABI")),
    ("text", ("allsorts", "ttf_parser", "rust_fontconfig", "fontdb", "rustybuzz", "unicode", "icu", "fluent",
              "hyphenation", "lopdf", "printpdf", "roxmltree", "xmlparser", "svg", "usvg", "resvg", "tiny_skia",
              "kurbo", "peniko", "swash", "harfbuzz", "cosmic")),
)


def group_of(crate):
    name = crate.replace("-", "_")
    for group, prefixes in GROUPS:
        for p in prefixes:
            if name == p or name.startswith(p):
                return group
    return "other"


def total(row):
    return sum(row.values())


def read(path):
    try:
        with open(path, encoding="utf-8") as f:
            data = json.load(f)
        return data["file_size"], data
    except (OSError, ValueError, KeyError) as e:
        print(f"cannot read {path}: {e}", file=sys.stderr)
        sys.exit(2)


def rows(data, column):
    return {crate: total(row) for crate, row in data.get(column, {}).items()}


def diff(a_rows, b_rows):
    """[(crate, bytes in A, bytes in B)] for every crate whose bytes differ, the largest change first."""
    out = []
    for crate in set(a_rows) | set(b_rows):
        a, b = a_rows.get(crate, 0), b_rows.get(crate, 0)
        if a != b:
            out.append((crate, a, b))
    out.sort(key=lambda r: -abs(r[2] - r[1]))
    return out


def by_group(a_rows, b_rows):
    """{group: (bytes in A, bytes in B)} over every crate of either side."""
    groups = {}
    for rows_, index in ((a_rows, 0), (b_rows, 1)):
        for crate, size in rows_.items():
            g = groups.setdefault(group_of(crate), [0, 0])
            g[index] += size
    return {k: tuple(v) for k, v in groups.items()}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("a")
    ap.add_argument("b")
    ap.add_argument("--top", type=int, default=40)
    ap.add_argument("--column", choices=("owner", "defined"), default="owner")
    args = ap.parse_args()

    a_size, a = read(args.a)
    b_size, b = read(args.b)
    a_rows, b_rows = rows(a, args.column), rows(b, args.column)
    print(f"A {args.a}: {a_size:,} bytes file, {sum(a_rows.values()):,} in sized symbols")
    print(f"B {args.b}: {b_size:,} bytes file, {sum(b_rows.values()):,} in sized symbols")
    print(f"B minus A: {b_size - a_size:,} bytes file, {sum(b_rows.values()) - sum(a_rows.values()):,} in sized symbols ({args.column})")
    changed = diff(a_rows, b_rows)
    print(f"\nCRATES THAT DIFFER ({len(changed)} of {len(set(a_rows) | set(b_rows))}), largest change first")
    print(f"{'crate':36} {'A':>12} {'B':>12} {'B-A':>12}")
    for crate, x, y in changed[: args.top]:
        print(f"{crate[:36]:36} {x:12,} {y:12,} {y - x:+12,}")
    if len(changed) > args.top:
        rest = changed[args.top :]
        print(f"{'(' + str(len(rest)) + ' more)':36} {sum(r[1] for r in rest):12,} {sum(r[2] for r in rest):12,} {sum(r[2] - r[1] for r in rest):+12,}")
    print("\nGROUPS")
    print(f"{'group':36} {'A':>12} {'B':>12} {'B-A':>12}")
    groups = by_group(a_rows, b_rows)
    for group, (x, y) in sorted(groups.items(), key=lambda kv: -abs(kv[1][1] - kv[1][0])):
        print(f"{group:36} {x:12,} {y:12,} {y - x:+12,}")


if __name__ == "__main__":
    main()
