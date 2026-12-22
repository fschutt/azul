#!/usr/bin/env python3
"""make.py: the row ca-bundle of tools.json, the one file of certificate authorities that every program in a guest trusts.

  make.py            fetches the source of the row, makes the file again and compares it with ca-bundle.pem. Exit 1 when they differ
  make.py --write    writes ca-bundle.pem, and prints the sha384 for the row and which authorities came and went

A new list: set version (the date of the source), ca.url and ca.sha256 of the row (https://curl.se/docs/caextract.html has a dated file and its sha256 for each
change), run `make.py --write`, put the sha384 into ca.sha384 and into OWN_DIGEST of libs/azci/src/guest_ca.rs (azci carries the file; the version goes
into OWN_VERSION). The store alone is enough for the azcis that are out: they take the newest file of the signed list. An authority that the source still holds and that we do not want: one entry in ca.without
(sha256 of the certificate, name, why) and a "revision" of the row, since a signed version never gets other bytes; and a line in dropped.json."""
import base64
import binascii
import hashlib
import json
import pathlib
import re
import sys
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
FILE = HERE / "ca-bundle.pem"
FEWEST = 80  # Mozilla has had more than a hundred for years: a file with fewer is not the whole list
PEM = re.compile(r"-----BEGIN CERTIFICATE-----\n([A-Za-z0-9+/=\n]+)-----END CERTIFICATE-----\n")
# An entry of the source: a blank line, the name, a line of =, lines of comment (the fingerprint), the certificate.
ENTRY = re.compile(r"\n([^\n]+)\n=+\n((?:#[^\n]*\n)*-----BEGIN CERTIFICATE-----\n([A-Za-z0-9+/=\n]+)-----END CERTIFICATE-----\n)")


def digest_of(body):
    return hashlib.sha256(base64.b64decode(body, validate=False)).hexdigest()


def authorities(text):
    """{sha256 of the certificate: its name in the file}"""
    return {digest_of(body): name for name, _, body in ENTRY.findall(text)}


def dropped():
    return {d["sha256"]: d["name"] for d in json.loads((HERE / "dropped.json").read_text())["dropped"]}


def faults(data, never):
    """What is wrong with a file of authorities, as lines; none for a good one. `never`: {sha256: name}."""
    try:
        text = data.decode("utf-8")
        held = [digest_of(body) for body in PEM.findall(text)]
    except (UnicodeDecodeError, binascii.Error) as e:
        return [f"it cannot be read: {e}"]
    out = []
    if len(held) != text.count("-----BEGIN CERTIFICATE-----"):
        out.append(f"{text.count('-----BEGIN CERTIFICATE-----')} certificates begin and {len(held)} can be read")
    if len(authorities(text)) != len(set(held)):
        out.append(f"{len(authorities(text))} of its {len(set(held))} authorities have a name: the format of the source has changed, and ca.without could miss one")
    if len(held) < FEWEST:
        out.append(f"it holds {len(held)} authorities, fewer than {FEWEST}")
    if len(set(held)) != len(held):
        out.append("it holds an authority twice")
    if b"\r" in data:
        out.append("its lines end with CR LF")
    out += [f"it holds {never[d]} ({d[:16]}...), which dropped.json rules out" for d in held if d in never]
    return out


def make(source, without):
    """The file: the source without the authorities of `without`. Byte for byte the source when that list is empty."""
    text = source.decode("utf-8")
    for one in without:
        found = [whole for whole in ENTRY.finditer(text) if digest_of(whole[3]) == one["sha256"]]
        if len(found) != 1:
            raise RuntimeError(f"{one['name']} ({one['sha256'][:16]}...) is {len(found)} times in the source: take it out of ca.without")
        text = text[:found[0].start()] + text[found[0].end():]
    return text.encode("utf-8")


def fetch(ca):
    with urllib.request.urlopen(urllib.request.Request(ca["url"], headers={"User-Agent": "azci-ingest"}), timeout=120) as r:
        data = r.read(4 << 20)
    got = hashlib.sha256(data).hexdigest()
    if got != ca["sha256"]:
        raise RuntimeError(f"{ca['url']}: sha256 is {got}, tools.json says {ca['sha256']}")
    return data


def main():
    row = next(t for t in json.loads((HERE.parent / "tools.json").read_text())["tools"] if t["name"] == "ca-bundle")
    made = make(fetch(row["ca"]), row["ca"]["without"])
    wrong = faults(made, dropped())
    if wrong:
        sys.exit("\n".join(wrong))
    before = FILE.read_bytes() if FILE.is_file() else b""
    if "--write" in sys.argv[1:]:
        old, new = authorities(before.decode("utf-8")), authorities(made.decode("utf-8"))
        FILE.write_bytes(made)
        for d in old.keys() - new.keys():
            print("gone ", d, old[d])
        for d in new.keys() - old.keys():
            print("new  ", d, new[d])
        print(f"{len(new)} authorities, sha384 {hashlib.sha384(made).hexdigest()}")
    elif made != before:
        sys.exit("ca-bundle.pem is not what the row makes: run make.py --write")
    else:
        print(f"ca-bundle.pem is what the row makes: {len(authorities(before.decode('utf-8')))} authorities")


if __name__ == "__main__":
    main()
