#!/usr/bin/env python3
"""hf_fetch.py <repo> <revision> <file> <dest-dir>: download one file of a Hugging Face repo at a pinned revision.

The size and the SHA-256 come from the API (lfs.sha256, or the git blob id for small files, which are then
hashed here and printed). A file that is already there with the right size and hash is not fetched again.
A partial file is resumed (HTTP Range). The result line is one JSON object: repo, revision (resolved), file, bytes, sha256.
Standard library only: runs on a runner without pip.
"""
import hashlib, json, os, sys, urllib.request

def api(repo, rev):
    url = f"https://huggingface.co/api/models/{repo}/revision/{rev}?blobs=true"
    with urllib.request.urlopen(url, timeout=60) as r:
        return json.load(r)

def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            b = f.read(1 << 20)
            if not b:
                break
            h.update(b)
    return h.hexdigest()

def main():
    repo, rev, name, dest = sys.argv[1:5]
    info = api(repo, rev)
    sha = info["sha"]
    entry = next((s for s in info["siblings"] if s["rfilename"] == name), None)
    if entry is None:
        sys.exit(f"{repo}@{sha[:8]} has no file {name}")
    size = entry["size"]
    want = (entry.get("lfs") or {}).get("sha256")
    out = os.path.join(dest, os.path.basename(name))
    os.makedirs(dest, exist_ok=True)
    have = os.path.getsize(out) if os.path.exists(out) else 0
    if have != size:
        url = f"https://huggingface.co/{repo}/resolve/{sha}/{name}"
        req = urllib.request.Request(url, headers={"User-Agent": "azul-localai-bench"})
        mode = "wb"
        if 0 < have < size:
            req.add_header("Range", f"bytes={have}-")
            mode = "ab"
        with urllib.request.urlopen(req, timeout=120) as r, open(out, mode) as f:
            while True:
                b = r.read(1 << 20)
                if not b:
                    break
                f.write(b)
    if os.path.getsize(out) != size:
        sys.exit(f"{name}: {os.path.getsize(out)} bytes, expected {size}")
    got = sha256_of(out)
    if want and got != want:
        sys.exit(f"{name}: sha256 {got} != {want}")
    print(json.dumps({"repo": repo, "revision": sha, "file": name, "bytes": size, "sha256": got, "verified_against_api": bool(want)}))

main()
