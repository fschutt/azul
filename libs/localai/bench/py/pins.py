#!/usr/bin/env python3
"""pins.py <catalog.rs> <out.json>: makes the pins of the catalog.

For every file of the catalog (by its pinned url): downloads it, checks the size and the SHA-256 that the catalog records as
the hosting service's (`upstream_sha256`), and computes the SHA-384 that becomes the pin. Prints one line per file and writes
{upstream_sha256: "33:<sha384 hex>"} to <out.json>. A mismatch of size or SHA-256 is an error: no pin is made for such a file. The Kev GGUF is ours:
its url is the constant KEV_GGUF_URL. While that is empty the file is nowhere and is skipped (scripts/publish_model.sh makes its pin).
"""
import hashlib, json, re, sys, urllib.request

src = open(sys.argv[1]).read()
ours = re.search(r'const KEV_GGUF_URL: &str = "([^"]*)";', src)
if not ours:
    sys.exit("the catalog has no KEV_GGUF_URL")
src = src.replace("url: KEV_GGUF_URL", f'url: "{ours.group(1)}"')
files = re.findall(r'name: "([^"]+)",\s*url: "([^"]*)",\s*bytes: ([0-9_]+),\s*pin: "[^"]*",\s*upstream_sha256: "([0-9a-f]{64})",', src)
if not files:
    sys.exit("no files found in the catalog")
done, out, bad = {}, {}, 0
for name, url, size, sha256 in files:
    size = int(size.replace("_", ""))
    if not url:
        print(f"nowhere yet, nothing to download: {name}", flush=True)
        continue
    if sha256 in done:
        print(f"same as before: {name}", flush=True)
        continue
    a, b, n = hashlib.sha256(), hashlib.sha384(), 0
    with urllib.request.urlopen(url) as r:
        while True:
            chunk = r.read(1 << 20)
            if not chunk:
                break
            a.update(chunk); b.update(chunk); n += len(chunk)
    ok = n == size and a.hexdigest() == sha256
    print(json.dumps({"name": name, "bytes": n, "bytes_expected": size, "sha256_matches": a.hexdigest() == sha256, "sha384": b.hexdigest()}), flush=True)
    if not ok:
        bad += 1
        continue
    done[sha256] = True
    out[sha256] = "33:" + b.hexdigest()
json.dump(out, open(sys.argv[2], "w"), indent=1)
sys.exit(1 if bad else 0)
