#!/usr/bin/env python3
"""webc-repro.py: why does the package of a tool that ingest.sh builds with `wasmer package build` have another sha384 in every run?

    scripts/remote.sh run <full sha> ubuntu-24.04 'python3 libs/azci-tools/experiments/webc-repro.py' --artifacts $'azci-out/webc-repro/*.txt'

ingest.sh makes the package of `rustc` (tools.json: "archive" and "manifest") by unpacking the npm archive into a folder and running `wasmer package build`
over it. Two runs gave the same size and two different digests (dry runs 4 and 5 of the tool store). This script builds that package several times
in one job, each time with one thing changed, and says for every pair whether the bytes are equal. If they are not, it prints how many bytes differ,
where, and what is around them. The thing that changes:

  base      the folder on the disk of the runner, as ingest.sh makes it
  again     the same, unpacked a second time after a pause (new ctime and atime for every file)
  mtime     the same folder with the modification time of every file set to 0
  tmpfs     the folder on tmpfs (/dev/shm), where a directory lists its files in another order than on the disk
  reversed  the folder on the disk, with the files created in the reverse order (another order of creation)
  twice     the base folder built a second time (is the program deterministic at all?)
  fixed-a   a new unpacking with fix_times of ingest.sh (every file and folder at the time that npm gives)
  fixed-b   another unpacking after a pause, with fix_times: the same bytes as fixed-a?
  fixed-shm the same on tmpfs, where the entries list in another order

The engine is the stock Wasmer of tools.json (the one ingest.sh uses). Nothing is stored or uploaded.
"""
import hashlib, json, os, pathlib, platform, re, shutil, subprocess, sys, tarfile, time, urllib.request

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
OUT = pathlib.Path(os.environ.get("AZCI_OUT", REPO / "azci-out")).resolve() / "webc-repro"
TOOLS = json.loads((REPO / "libs/azci-tools/tools.json").read_text())
NAME = os.environ.get("TOOL", "rustc")


def result(step, verdict, detail=""):
    print(f"RESULT | {step} | {verdict} | {detail}", flush=True)


def run(cmd, **kw):
    t = time.time()
    p = subprocess.run(cmd, capture_output=True, text=True, errors="replace", **kw)
    return p.returncode, p.stdout + p.stderr, time.time() - t


def download(url, to, digest, algo):
    to.parent.mkdir(parents=True, exist_ok=True)
    with urllib.request.urlopen(url, timeout=600) as r, open(to, "wb") as f:
        shutil.copyfileobj(r, f)
    h = hashlib.new(algo)
    with open(to, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    if h.hexdigest() != digest:
        sys.exit(f"{url}: {algo} {h.hexdigest()}, expected {digest}")


def sha384(path):
    h = hashlib.sha384()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 22), b""):
            h.update(block)
    return h.hexdigest()


def compare(a, b, label):
    """Equal, or how the two files differ."""
    da, db = a.read_bytes(), b.read_bytes()
    if da == db:
        result(f"compare {label}", "EQUAL", f"{len(da)} bytes, sha384 {sha384(a)[:16]}")
        return True
    n = min(len(da), len(db))
    diffs = [i for i in range(n) if da[i] != db[i]] if n < 4_000_000 else None
    if diffs is None:
        # a fast scan of a big file: blocks of 64 KiB first, then the bytes of the first blocks that differ
        diffs = []
        for off in range(0, n, 65536):
            if da[off:off + 65536] != db[off:off + 65536]:
                diffs.extend(off + i for i in range(min(65536, n - off)) if da[off + i] != db[off + i])
                if len(diffs) > 4096:
                    break
    ranges, start = [], None
    for i, d in enumerate(diffs):
        if start is None:
            start = prev = d
        elif d - prev > 16:
            ranges.append((start, prev))
            start = d
        prev = d
    if start is not None:
        ranges.append((start, prev))
    shown = "; ".join(f"{s}..{e} ({e - s + 1} bytes: {da[s:s + 12].hex()} against {db[s:s + 12].hex()})" for s, e in ranges[:8])
    result(f"compare {label}", "DIFFERENT", f"sizes {len(da)} and {len(db)}, {len(diffs)} differing bytes in at least {len(ranges)} places: {shown}")
    return False


def load_fix_times():
    """fix_times as ingest.sh has it: the text between `NPM_TIME = ` and the next function, run here."""
    text = (REPO / "libs/azci-tools/ingest.sh").read_text()
    m = re.search(r"^NPM_TIME = (\d+).*?\n\n\n(def fix_times\(folder\):.*?)(?=\n\n\ndef )", text, re.S | re.M)
    if not m:
        sys.exit("ingest.sh has no fix_times: this commit is from before the fix")
    env = {"os": os}
    exec(f"NPM_TIME = {m.group(1)}\n\n" + m.group(2), env)
    return env["fix_times"]


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    pin = TOOLS["wasmer"]
    key = {"x86_64": "linux_amd64", "aarch64": "linux_aarch64"}[platform.machine()]
    download(pin[key + "_url"], OUT / "wasmer.tar.gz", pin[key + "_sha256"], "sha256")
    (OUT / "wasmer").mkdir(exist_ok=True)
    with tarfile.open(OUT / "wasmer.tar.gz") as t:
        t.extractall(OUT / "wasmer", filter="data")
    wasmer = OUT / "wasmer" / "bin" / "wasmer"
    result("engine", "info", run([str(wasmer), "--version"])[1].strip())
    t = next(x for x in TOOLS["tools"] if x["name"] == NAME)
    archive = OUT / "archive" / t["archive"]["url"].rsplit("/", 1)[1]
    download(t["archive"]["url"], archive, t["archive"]["sha512"], "sha512")
    result("archive", "ok", f"{archive.stat().st_size} bytes")
    manifest = "\n".join(t["manifest"]) + "\n"

    def unpack(folder, reverse=False):
        folder.mkdir(parents=True, exist_ok=True)
        with tarfile.open(archive) as tar:
            if reverse:
                members = list(tar.getmembers())
                for m in reversed(members):
                    tar.extract(m, folder, filter="data")
            else:
                tar.extractall(folder, filter="data")
        (folder / "wasmer.toml").write_text(manifest)

    def build(folder, name):
        out = OUT / f"{name}.webc"
        rc, text, secs = run([str(wasmer), "package", "build", "--out", str(out), str(folder)])
        result(f"build {name}", "ok" if rc == 0 else "FAIL", f"{secs:.0f} s, {out.stat().st_size if out.is_file() else 0} bytes{'' if rc == 0 else ': ' + text[-300:]}")
        return out

    def order(folder):
        """The first entries of the biggest directory, as the disk lists them."""
        best = max((d for d, _, f in os.walk(folder) if len(f) > 20), key=lambda d: len(os.listdir(d)), default=None)
        return (os.path.relpath(best, folder), os.listdir(best)[:6]) if best else None

    base = OUT / "base"
    unpack(base)
    result("order base", "info", str(order(base)))
    a = build(base, "base")
    time.sleep(3)
    unpack(OUT / "again")
    b = build(OUT / "again", "again")
    compare(a, b, "base against again (a new unpacking, new ctime and atime)")
    mt = OUT / "mtime"
    shutil.copytree(base, mt, symlinks=True)
    for root, dirs, files in os.walk(mt):
        for n in files + dirs:
            try:
                os.utime(os.path.join(root, n), (0, 0), follow_symlinks=False)
            except OSError:
                pass
    c = build(mt, "mtime")
    compare(a, c, "base against mtime (every file at time 0)")
    shm = pathlib.Path("/dev/shm/webc-repro")
    unpack(shm)
    result("order tmpfs", "info", str(order(shm)))
    d = build(shm, "tmpfs")
    compare(a, d, "base against tmpfs (another order of the entries when listed)")
    unpack(OUT / "reversed", reverse=True)
    result("order reversed", "info", str(order(OUT / "reversed")))
    e = build(OUT / "reversed", "reversed")
    compare(a, e, "base against reversed (files created in the reverse order)")
    f = build(base, "twice")
    compare(a, f, "base against twice (the same folder built again)")
    fix_times = load_fix_times()
    fa = OUT / "fixed-a"
    unpack(fa)
    fix_times(fa)
    ba = build(fa, "fixed-a")
    compare(a, ba, "base against fixed-a (only the times of the folders should differ)")
    time.sleep(3)
    fb = OUT / "fixed-b"
    unpack(fb)
    fix_times(fb)
    bb = build(fb, "fixed-b")
    compare(ba, bb, "fixed-a against fixed-b (two unpackings three seconds apart, times fixed)")
    fs = pathlib.Path("/dev/shm/webc-repro-fixed")
    unpack(fs)
    fix_times(fs)
    bs = build(fs, "fixed-shm")
    compare(ba, bs, "fixed-a against fixed-shm (another order of the entries when listed)")


if __name__ == "__main__":
    main()
