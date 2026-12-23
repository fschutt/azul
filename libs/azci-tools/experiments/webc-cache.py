#!/usr/bin/env python3
"""webc-cache.py: what does the compile cache of Wasmer hold for a webc tool, and does a stored LLVM artifact work as a file of that cache?

A measurement on x86_64 Linux. Nothing is stored and nothing is uploaded.

    scripts/remote.sh run <full sha> ubuntu-24.04 'DRY_RUN=<run id> python3 libs/azci-tools/experiments/webc-cache.py' --artifacts 'azci-out/webc-cache/results.txt'

The engine is the patched Wasmer of the store for x86_64: the file of the run that built it, checked against the pin of tools.json.
Part 1, the cache of one package (python, then rustc: the npm archive and the manifest of tools.json, built with `wasmer package build`):
  atoms   the engine unpacks the package. Every file over 10 kB that starts with \\0asm is an atom: its size, its sha256 in upper case, its sha384.
  A       a fresh WASMER_CACHE_DIR and `wasmer run --cranelift <package> -- --version` twice. After each run every file of the cache folder:
          its name and size, and whether the name is the sha256 (upper case) of an atom or of the package. The time and the md5 of the output.
  B       a fresh cache folder with the LLVM artifact of the store for the atom (x86-64-v3, run ARTIFACT_RUN) copied to the file name A found,
          then the same two runs: is the file kept as it is, does the folder get a second file, the time against A, the same output?
Part 2, the shape of a job: `wasmer run --cranelift --use find.webc wasmer/bash -- -c 'find --version; xargs --version'` with fresh folders.
  Which files land in the cache and whose atoms they are (the bash atom included: is it the bash 1.0.25 of the store?). Does the run ask the network for
  wasmer/bash: the connect() calls and the DNS names under strace, then the same run with no network (`unshare -n`), cold and with the warm cache.
Part 3, offline check: every artifact row (of the dry run DRY_RUN, else of artifacts.json) must have a module that is the sha384 of an atom of a stored webc
  or of a single stored wasm. Rows that match no atom, atoms with no artifact.
Each result is one line `RESULT | <step> | <verdict> | <detail>`. PACKAGES is a comma separated subset for part 1 (default python,rustc)."""
import codecs, hashlib, json, os, pathlib, platform, re, shutil, subprocess, sys, tarfile, time, urllib.request

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
OUT = pathlib.Path(os.environ.get("AZCI_OUT", REPO / "azci-out")).resolve() / "webc-cache"
TOOLS = json.loads((REPO / "libs/azci-tools/tools.json").read_text())
ENGINE_RUN = os.environ.get("ENGINE_RUN", "49031139167")           # the run that built the patched Wasmer for x86_64 (built_in_run of tools.json)
ARTIFACT_RUN = os.environ.get("ARTIFACT_RUN", "49018810775")       # the run of artifact-llvm.sh on x86_64
ARTIFACT_RUN_ARM = os.environ.get("ARTIFACT_RUN_ARM", "49022772426")  # the same on aarch64 (only its artifacts.json is read)
DRY_RUN = os.environ.get("DRY_RUN", "")                            # a dry run of the store (its dry-run-list.json is the list of rows to check)
CPU = os.environ.get("ARTIFACT_CPU", "x86-64-v3")
TARGET = "x86_64-unknown-linux-gnu"
PACKAGES = [p for p in os.environ.get("PACKAGES", "python,rustc").split(",") if p]
# What the app agent expects (section 15 of its sheet, from the manifests, not from a run). None = only the start and the end are given.
EXPECT = {
    "python": ("3FC48792E8F667333A6397FD9CE6961A5A76CD69160C5AF6AF074A32C0BAF3F4", None),
    "rustc": ("7FD87263B969EA907AFF9876860BA6ADFAD226DBE2FC62237F62CFD524935A53", None),
    "find": ("9C52A5882EB28B1B3C2F5A230D52E763E06EFD637DF5A207F39D2486957771C5", None),
    "xargs": ("481B410B1041A6BA6E8654F5966EAFD8373E1EF8B3B70F2A7CA6A7667E60D0F6", None),
    "locate": (None, ("0133ABAB", "57980")),
    "updatedb": (None, ("BC7F85FE", "A2FD40")),
}
lines = []
ATOMS = {}   # tool name -> {relative path: {size, sha256, sha384}}
FILES = {}   # tool name -> (webc path, sha256 of the file)


def result(step, verdict, detail=""):
    line = f"RESULT | {step} | {verdict} | {detail}"
    lines.append(line)
    print(line, flush=True)


def run(cmd, env=None, timeout=1800):
    t = time.time()
    try:
        p = subprocess.run(cmd, capture_output=True, env=env, timeout=timeout, stdin=subprocess.DEVNULL)
        return p.returncode, p.stdout, p.stderr, time.time() - t
    except subprocess.TimeoutExpired as e:
        return 124, e.stdout or b"", (e.stderr or b"") + b"\n(timeout)", time.time() - t


def file_digest(path, algo):
    h = hashlib.new(algo)
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 22), b""):
            h.update(block)
    return h.hexdigest()


def download(url, to, want, algo):
    to.parent.mkdir(parents=True, exist_ok=True)
    req = urllib.request.Request(url, headers={"User-Agent": "azci-ingest"})
    with urllib.request.urlopen(req, timeout=600) as r, open(to, "wb") as f:
        shutil.copyfileobj(r, f)
    got = file_digest(to, algo)
    if got != want:
        raise RuntimeError(f"{url}: {algo} {got}, expected {want}")


def gh_download(run_id, name, to):
    to.mkdir(parents=True, exist_ok=True)
    p = subprocess.run(["gh", "run", "download", run_id, "--repo", "fschutt/azul", "-n", name, "-D", str(to)], capture_output=True, text=True)
    if p.returncode:
        raise RuntimeError(f"gh run download {run_id}: {p.stderr.strip()[-300:]}")


def find(root, name):
    return next(pathlib.Path(root).rglob(name), None)


def files_of(cache):
    """Every file of the cache folder: (path relative to it, size)."""
    return sorted((str(p.relative_to(cache)), p.stat().st_size) for p in cache.rglob("*") if p.is_file()) if cache.is_dir() else []


def tool(name):
    return next(x for x in TOOLS["tools"] if x["name"] == name)


class Lab:
    def __init__(self):
        self.engine = None
        self.wasmer = tool("wasmer")
        self.env0 = {k: v for k, v in os.environ.items() if k not in ("GH_TOKEN", "GITHUB_TOKEN")}

    def fetch(self, name):
        """The webc of a tool: the pinned download, or built from the npm archive and the manifest of tools.json as the ingest does."""
        if name in FILES:
            return FILES[name][0]
        t = tool(name)
        if t.get("url"):
            path = OUT / "pkg" / f"{name}.webc"
            download(t["url"], path, t["sha256"], "sha256")
        else:
            folder = OUT / "pkg" / (name + "-src")
            archive = folder / t["archive"]["url"].rsplit("/", 1)[1]
            download(t["archive"]["url"], archive, t["archive"]["sha512"], "sha512")
            with tarfile.open(archive) as tar:
                tar.extractall(folder, filter="data")
            (folder / "wasmer.toml").write_text("\n".join(t["manifest"]) + "\n")
            path = OUT / "pkg" / f"{name}.webc"
            rc, out, err, _ = run([str(self.engine), "package", "build", "--out", str(path), str(folder)], env=self.env0)
            if rc:
                raise RuntimeError(f"package build {name}: {(out + err).decode()[-300:]}")
        FILES[name] = (path, file_digest(path, "sha256").upper())
        return path

    def atoms(self, name):
        """The atoms of a package as the engine unpacks them: every file over 10 kB that starts with \\0asm (the rule of artifact-llvm.sh)."""
        if name in ATOMS:
            return ATOMS[name]
        webc = self.fetch(name)
        unpacked = OUT / "atoms" / name
        rc, out, err, _ = run([str(self.engine), "package", "unpack", str(webc), "-o", str(unpacked), "--format", "webc", "--overwrite"], env=self.env0)
        atoms = {}
        for p in sorted(unpacked.rglob("*")):
            if p.is_file() and p.stat().st_size > 10_000:
                with open(p, "rb") as f:
                    if f.read(4) != b"\0asm":
                        continue
                atoms[str(p.relative_to(unpacked))] = {"size": p.stat().st_size, "sha256": file_digest(p, "sha256").upper(), "sha384": "sha384:" + file_digest(p, "sha384")}
        if not atoms:
            raise RuntimeError(f"unpack {name}: no atom found, exit {rc}: {(out + err).decode()[-200:]}")
        ATOMS[name] = atoms
        return atoms

    def who(self, sha256):
        """Which atom of which tool (of those unpacked so far) has this sha256."""
        return [f"{n}:{pathlib.PurePosixPath(a).name}" for n, d in ATOMS.items() for a, v in d.items() if v["sha256"] == sha256.upper()]

    def command(self, cache, args, flags, use=(), entry=None, target=None):
        """`wasmer run` with fresh folders: the cache (WASMER_CACHE_DIR) and a WASMER_DIR of its own."""
        env = dict(self.env0, WASMER_CACHE_DIR=str(cache), WASMER_DIR=str(cache) + "-dir")
        cmd = [str(self.engine), "run", *flags]
        for u in use:
            cmd += ["--use", str(u)]
        cmd += [target] if target else []
        cmd += entry or []
        cmd += ["--", *args]
        return env, cmd

    def go(self, label, cache, args, flags, use=(), entry=None, target=None):
        env, cmd = self.command(cache, args, flags, use, entry, target)
        rc, out, err, secs = run(cmd, env=env)
        fs = files_of(cache)
        bins = [(p, s) for p, s in fs if p.startswith("compiled/")]
        result(label, "ok" if rc == 0 else f"exit {rc}",
               f"{secs:.2f} s, output md5 {hashlib.md5(out).hexdigest()} ({out.decode(errors='replace').strip()[:70]!r}), "
               f"compiled/ {len(bins)} files: " + "; ".join(f"{p.split('/', 1)[1]} {s} bytes" for p, s in bins)
               + f" | other files in the cache folder: {[(p, s) for p, s in fs if not p.startswith('compiled/')][:12]}"
               + ("" if rc == 0 else f" | stderr {err.decode(errors='replace').strip()[-400:]!r}"))
        return rc, hashlib.md5(out).hexdigest(), secs, bins, out, err


def expected(name, atom_sha):
    """Does the atom's sha256 (the one I measured) equal what the app agent expected for this name?"""
    full, ends = EXPECT[name]
    if full:
        return "equal to the expected name" if atom_sha == full else f"DIFFERENT from the expected {full[:8]}...{full[-6:]}"
    return "equal to the expected start and end" if atom_sha.startswith(ends[0]) and atom_sha.endswith(ends[1]) else f"DIFFERENT from the expected {ends[0]}...{ends[1]}"


def part1(lab, arts, listing):
    for name in PACKAGES:
        webc = lab.fetch(name)
        smoke = tool(name)["smoke"]
        wsha = FILES[name][1]
        result(f"{name} package", "ok", f"{webc.stat().st_size} bytes, sha256 {wsha}")
        atoms = lab.atoms(name)
        for n, a in atoms.items():
            result(f"{name} atom {n}", "info", f"{a['size']} bytes, sha256 {a['sha256']}, {a['sha384'][:23]}"
                   + (f"; {expected(name, a['sha256'])}" if name in EXPECT and pathlib.PurePosixPath(n).stem == name else ""))
        run_flags = ["--cranelift", *smoke.get("flags", [])]
        rest = ["--entrypoint", smoke["entrypoint"]] if "entrypoint" in smoke else []
        extra = [a for a in [smoke.get("args")] if a and a != ["--version"]]

        def go(label, cache, args):
            return lab.go(f"{name} {label}", cache, args, run_flags, entry=rest, target=str(webc))[:4]

        cache_a = OUT / "cache" / f"{name}-A"
        _, md1, t1, bins1 = go("A run 1 (Cranelift, fresh cache folder)", cache_a, ["--version"])
        _, md2, t2, bins2 = go("A run 2 (same cache folder)", cache_a, ["--version"])
        smoke_md = {}
        for i, args in enumerate(extra):
            smoke_md[i] = go(f"A run 3 (smoke {args[:2]})", cache_a, args)[1]
        for path, size in bins1:
            stem = pathlib.PurePosixPath(path).name.rsplit(".", 1)[0]
            who = [n for n, a in atoms.items() if a["sha256"] == stem]
            verdict = "the file name IS the sha256 of an atom" if who else ("the file name is the sha256 of the package" if stem == wsha else "the file name is NOT the sha256 of an atom or of the package")
            result(f"{name} cache file {path}", "info", f"{size} bytes; {verdict} {who}; upper case {stem == stem.upper()}")
        result(f"{name} A run 2", "info", f"{'no new file' if bins2 == bins1 else 'the folder changed'}; run 1 {t1:.2f} s, run 2 {t2:.2f} s; output equal {md1 == md2}")
        for aname, a in atoms.items():
            entry = next((e for e in arts if e["module"] == a["sha384"] and e["cpu"] == CPU and e["target"] == TARGET), None)
            if entry is None:
                result(f"{name} artifact for {aname}", "none", f"no entry of artifacts.json has the module {a['sha384'][:23]} for {CPU}")
                continue
            src = listing.parent / entry["file"]
            placed_rel = next((p for p, s in bins1 if pathlib.PurePosixPath(p).name.rsplit(".", 1)[0] == a["sha256"]), None)
            if placed_rel is None and len(atoms) == 1 and len(bins1) == 1:
                placed_rel = bins1[0][0]
                result(f"{name} artifact for {aname}", "note", "the one file of A has another name than the sha256 of the atom: the artifact is placed under the name of that file")
            if placed_rel is None:
                placed_rel = f"{lab.wasmer['cache_subdir']}/{a['sha256']}.bin"
                result(f"{name} artifact for {aname}", "note", "A has no file with this name: placed under the folder of tools.json and the upper-case sha256 of the atom")
            cache_b = OUT / "cache" / f"{name}-B-{aname.replace('/', '_')}"
            placed = cache_b / placed_rel
            placed.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(src, placed)
            before = file_digest(placed, "sha256")
            result(f"{name} artifact for {aname}", "info", f"{entry.get('name')} {entry['compiler']} {entry['cpu']} {entry['target']}, {placed.stat().st_size} bytes, sha256 {before[:16]}, placed as {placed_rel}")
            _, mb1, tb1, lb1 = go("B run 1 (store artifact placed)", cache_b, ["--version"])
            after1 = file_digest(placed, "sha256") if placed.is_file() else "gone"
            _, mb2, tb2, lb2 = go("B run 2 (same cache folder)", cache_b, ["--version"])
            after2 = file_digest(placed, "sha256") if placed.is_file() else "gone"
            sm = [go(f"B run 3 (smoke {args[:2]})", cache_b, args)[1] == smoke_md[i] for i, args in enumerate(extra)]
            result(f"{name} artifact as cache file", "info",
                   f"file after run 1 {'kept as it is' if after1 == before else 'REWRITTEN'}, after run 2 {'kept as it is' if after2 == before else 'REWRITTEN'}; "
                   f"folder after run 1: {len(lb1)} file(s) {'(no second file)' if len(lb1) == 1 else [p for p, s in lb1]}; "
                   f"run 1 {tb1:.2f} s against {t1:.2f} s with the Cranelift compile, run 2 {tb2:.2f} s against {t2:.2f} s; "
                   f"--version output equal to A: {mb1 == md1 and mb2 == md1}; smoke output equal to A: {sm if sm else 'none'}")


def parse_connects(text):
    """The peers of the connect() calls in an strace log: {peer: result}."""
    peers = {}
    for line in text.splitlines():
        if "connect(" not in line:
            continue
        fam = re.search(r"sa_family=(AF_\w+)", line)
        port = re.search(r"htons\((\d+)\)", line)
        a4 = re.search(r'inet_addr\("([^"]+)"\)', line)
        a6 = re.search(r'inet_pton\(AF_INET6, "([^"]+)"', line)
        path = re.search(r'sun_path="([^"]*)"', line)
        rc = re.search(r"\) += (-?\d+(?: \w+)?)", line)
        if not fam:
            continue
        if port and (a4 or a6):
            peer = f"{(a4 or a6).group(1)}:{port.group(1)}"
        elif path:
            peer = f"unix {path.group(1)}"
        else:
            peer = fam.group(1)
        peers[peer] = rc.group(1) if rc else "?"
    return peers


def dns_names(text):
    """The names asked of the resolver, read from the payloads of the send calls in an strace log (best effort)."""
    names = set()
    for m in re.finditer(r'(?:send\w*\(\d+, |iov_base=)"((?:[^"\\]|\\.)*)"', text):
        try:
            data = codecs.escape_decode(m.group(1).encode())[0]
        except Exception:
            continue
        i, labels = 12, []
        while len(data) > 12 and i < len(data) and 0 < data[i] < 64 and i + 1 + data[i] <= len(data):
            labels.append(data[i + 1:i + 1 + data[i]].decode("ascii", "replace"))
            i += 1 + data[i]
        if len(labels) >= 2 and all(re.fullmatch(r"[a-zA-Z0-9_-]+", l) for l in labels) and 12 < len(data) < 300:
            names.add(".".join(labels))
    return sorted(names)


def part2(lab):
    for n in ("find", "azci-bash", "coreutils"):
        lab.atoms(n)
    find_webc = lab.fetch("find")
    flags = ["--cranelift"]
    script = "find --version; xargs --version"
    result("job shape", "info", f"wasmer run --cranelift --use find-0.10.1.webc wasmer/bash -- -c '{script}'")
    cache_x = OUT / "cache" / "job-X"
    rc, md1, t1, bins1, out, err = lab.go("job run 1 (fresh cache folder)", cache_x, ["-c", script], flags, use=[find_webc], target="wasmer/bash")
    for p, s in bins1:
        stem = pathlib.PurePosixPath(p).name.rsplit(".", 1)[0]
        result(f"job cache file {pathlib.PurePosixPath(p).name}", "info", f"{s} bytes; name is the sha256 of: {lab.who(stem) or 'NO known atom'}")
    names = {pathlib.PurePosixPath(p).name.rsplit(".", 1)[0] for p, s in bins1}
    fa = lab.atoms("find")
    for cmd_name in ("find", "xargs", "locate", "updatedb"):
        a = next((v for k, v in fa.items() if pathlib.PurePosixPath(k).name == cmd_name), None)
        if a is None:
            result(f"expected {cmd_name}", "none", "no atom of this name in the unpacked find package")
            continue
        result(f"expected {cmd_name}", "info", f"atom sha256 {a['sha256']}: {expected(cmd_name, a['sha256'])}; file in the cache: {'yes' if a['sha256'] in names else 'no'}")
    for tname in ("azci-bash", "coreutils"):
        for k, v in lab.atoms(tname).items():
            result(f"store {tname} {tool(tname)['version']} atom {k}", "info", f"sha256 {v['sha256']}; file in the cache: {'yes' if v['sha256'] in names else 'no'}")
    unknown = sorted(names - {v["sha256"] for d in ATOMS.values() for v in d.values()})
    result("job cache files that are no atom of a stored tool", "info", f"{len(unknown)}: {unknown}")
    # what Wasmer fetched: files of the cache folder that are no compiled module
    stray = []
    for p, s in files_of(cache_x):
        if not p.startswith("compiled/"):
            stray.append((p, s, file_digest(cache_x / p, "sha256").upper()))
    pin = tool("azci-bash")["sha256"].upper()
    result("job files of the registry package", "info", f"{len(stray)} files outside compiled/, the first {[(p, s, d[:16]) for p, s, d in stray][:12]}; the store's bash webc is {pin[:16]}: "
           + ("a cache file has it" if any(d == pin for _, _, d in stray) else "no cache file has this sha256"))
    rc2, md2, t2, bins2, out2, err2 = lab.go("job run 2 (same cache folder)", cache_x, ["-c", script], flags, use=[find_webc], target="wasmer/bash")
    result("job run 2", "info", f"{'no new file' if bins2 == bins1 else 'the folder changed'}; run 1 {t1:.2f} s, run 2 {t2:.2f} s; output equal {md1 == md2}")
    # the network
    tr = subprocess.run("command -v strace || (sudo apt-get install -y -qq strace >/dev/null 2>&1 && command -v strace)", shell=True, capture_output=True, text=True)
    if tr.returncode:
        result("network: connect calls", "not measured", "strace is not available on this runner")
    else:
        cache_y = OUT / "cache" / "job-Y"
        log = OUT / "strace-job.txt"
        env, cmd = lab.command(cache_y, ["-c", script], flags, use=[find_webc], target="wasmer/bash")
        rc, out, err, secs = run(["strace", "-f", "-s", "400", "-e", "trace=connect,send,sendto,sendmsg,sendmmsg", "-o", str(log), *cmd], env=env, timeout=900)
        text = log.read_text(errors="replace") if log.is_file() else ""
        peers = parse_connects(text)
        result("network: connect calls of the job (fresh cache folder, strace -f)", "ok" if rc == 0 else f"exit {rc}",
               f"{secs:.1f} s; {len(peers)} distinct peers: {sorted(peers)[:12]}; names asked of the resolver: {dns_names(text)[:12]}; log {log.name} {len(text)} bytes")
    if subprocess.run("sudo -n true && command -v unshare", shell=True, capture_output=True).returncode:
        result("network: no network", "not measured", "sudo or unshare is not available on this runner")
        return
    cache_z = OUT / "cache" / "job-Z"
    env, cmd = lab.command(cache_z, ["-c", script], flags, use=[find_webc], target="wasmer/bash")
    rc, out, err, secs = run(["sudo", "unshare", "-n", "env", *[f"{k}={v}" for k, v in env.items() if k.startswith("WASMER_")], *cmd], timeout=300)
    result("network: no network, fresh cache folder", "ok" if rc == 0 else f"exit {rc}", f"{secs:.1f} s; output {out.decode(errors='replace').strip()[:80]!r}; stderr {err.decode(errors='replace').strip()[-500:]!r}")
    env, cmd = lab.command(cache_x, ["-c", script], flags, use=[find_webc], target="wasmer/bash")
    rc, out, err, secs = run(["sudo", "unshare", "-n", "env", *[f"{k}={v}" for k, v in env.items() if k.startswith("WASMER_")], *cmd], timeout=300)
    result("network: no network, the warm cache folder of run 1", "ok" if rc == 0 else f"exit {rc}", f"{secs:.1f} s; output md5 {hashlib.md5(out).hexdigest()} (equal to run 1: {hashlib.md5(out).hexdigest() == md1}); stderr {err.decode(errors='replace').strip()[-500:]!r}")


def part3(lab, arts_x86):
    names = {}   # module -> name, from the artifacts.json of the artifact runs
    for a in arts_x86:
        names.setdefault(a["module"], a.get("name"))
    try:
        gh_download(ARTIFACT_RUN_ARM, "remote-Linux", OUT / "artifact-run-arm")
        for a in json.loads(find(OUT / "artifact-run-arm", "artifacts.json").read_text())["artifacts"]:
            names.setdefault(a["module"], a.get("name"))
    except Exception as e:
        result("artifacts.json of the arm run", "not measured", f"run {ARTIFACT_RUN_ARM}: {e}")
    rows, source, tools_rows = [], "", {}
    if DRY_RUN:
        try:
            gh_download(DRY_RUN, "remote-Linux", OUT / "dry-run")
            lst = json.loads(find(OUT / "dry-run", "dry-run-list.json").read_text())
            rows = [(o["key"][1], o["key"][6], o["key"][7], o["digest"]) for o in lst["objects"] if o["key"][0] == "artifacts"]
            tools_rows = {o["key"][1]: o["digest"] for o in lst["objects"] if o["key"][0] == "tools"}
            source = f"the dry-run list of run {DRY_RUN} ({len(lst['objects'])} objects)"
        except Exception as e:
            result("dry-run list", "not measured", f"run {DRY_RUN}: {e}; the rows are taken from artifacts.json instead")
    if not rows:
        tools_rows = {}
        for root in ("artifact-run", "artifact-run-arm"):
            f = find(OUT / root, "artifacts.json")
            if f:
                rows += [(a["module"], a["target"], a["cpu"], "") for a in json.loads(f.read_text())["artifacts"]]
        source = f"artifacts.json of runs {ARTIFACT_RUN} and {ARTIFACT_RUN_ARM}"
    result("rows", "info", f"{len(rows)} artifact rows from {source}")
    # the atoms of every stored webc
    done, skipped = [], []
    for t in TOOLS["tools"]:
        n = t["name"]
        if (t.get("get") == "package" and str(t.get("url", "")).endswith(".webc")) or (n in ("rustc", "cargo") and t.get("archive")):
            try:
                a = lab.atoms(n)
                done.append(n)
                stored = tools_rows.get(n)
                mine = "sha384:" + file_digest(FILES[n][0], "sha384")
                result(f"stored package {n} {t['version']}", "info", f"{len(a)} atoms over 10 kB, the file {FILES[n][0].stat().st_size} bytes: "
                       + ("not in the list" if not stored else ("equal to the digest in the list" if stored == mine else f"digest in the list {stored[:23]}, mine {mine[:23]} (built here: the file differs between builds, the atoms are compared)")))
            except Exception as e:
                skipped.append(n)
                result(f"stored package {n}", "FAIL", str(e)[:300])
        elif t.get("get") == "build" and n not in ("wasmer", "azul-srcgate", "diff"):
            skipped.append(n)
    result("single wasm and other tools not available in this run", "info", f"{[n for n in skipped if n not in done]} are built with wasixcc or cargo by the ingest; diff and azul-srcgate too; no artifact row is named after them (read from artifact-llvm.sh)")
    index = {}  # module -> [tool:file]
    for n in done:
        for k, v in ATOMS[n].items():
            index.setdefault(v["sha384"], []).append(f"{n}:{pathlib.PurePosixPath(k).name}")
    unmatched = 0
    per_module = {}
    for module, target, cpu, _ in rows:
        hit = index.get(module)
        per_module.setdefault(module, set()).add(target)
        if hit:
            result(f"row {names.get(module) or '?'} {target} {cpu}", "match", f"{module[:23]} = atom {hit}")
        else:
            unmatched += 1
            result(f"row {names.get(module) or 'name not known'} {target} {cpu}", "NO ATOM", f"{module}")
    result("rows with no atom", "info", f"{unmatched} of {len(rows)}")
    lonely = []
    for n in done:
        for k, v in ATOMS[n].items():
            if v["sha384"] not in per_module:
                lonely.append(f"{n}:{pathlib.PurePosixPath(k).name} {v['size']} bytes {v['sha384'][:23]}")
    result("atoms over 10 kB with no artifact row", "info", f"{len(lonely)}: " + "; ".join(lonely))
    one_target = [f"{index[m][0]} only {sorted(t)}" for m, t in per_module.items() if len(t) == 1 and m in index]
    result("atoms with an artifact for one target only", "info", f"{len(one_target)}: {one_target}")


def main():
    if platform.machine() != "x86_64" or not sys.platform.startswith("linux"):
        sys.exit("x86_64 Linux only: not run on arm64")
    OUT.mkdir(parents=True, exist_ok=True)
    cpuinfo = pathlib.Path("/proc/cpuinfo").read_text().splitlines()
    flags = next((l.split(":", 1)[1].split() for l in cpuinfo if l.startswith("flags")), [])
    model = next((l.split(":", 1)[1].strip() for l in cpuinfo if l.startswith("model name")), "?")
    result("machine", "info", f"{platform.platform()} | {platform.machine()} | {os.cpu_count()} cpus | {model} | features of {CPU} present: "
           + ", ".join(f"{f} {'yes' if f in flags else 'NO'}" for f in ["avx", "avx2", "bmi1", "bmi2", "fma", "abm"]) + " | not run on arm64")
    lab = Lab()
    gh_download(ENGINE_RUN, "remote-Linux", OUT / "engine-run")
    lab.engine = find(OUT / "engine-run", f"wasmer-7.6.0-{TARGET}")
    if lab.engine is None:
        sys.exit("no engine file in the artifact of run " + ENGINE_RUN)
    pin = lab.wasmer["engines"][TARGET]
    got = file_digest(lab.engine, "sha384")
    result("engine", "ok" if got == pin["sha384"] else "FAIL",
           f"run {ENGINE_RUN}, {lab.engine.stat().st_size} bytes, sha384 {got[:16]} {'equal to' if got == pin['sha384'] else 'DIFFERENT from'} the pin of tools.json")
    lab.engine.chmod(0o755)
    lab.env0["WASMER_DIR"] = str(OUT / "home")
    rc, out, err, _ = run([str(lab.engine), "--version"], env=lab.env0)
    result("engine version", "ok" if rc == 0 else "FAIL", out.decode().strip())
    result("cache folder the engine is expected to use", "info", lab.wasmer["cache_subdir"] + " (tools.json, cache_subdir)")
    gh_download(ARTIFACT_RUN, "remote-Linux", OUT / "artifact-run")
    listing = find(OUT / "artifact-run", "artifacts.json")
    arts = json.loads(listing.read_text())["artifacts"]
    result("artifacts", "info", f"run {ARTIFACT_RUN}: {len(arts)} entries, cpu {sorted({a['cpu'] for a in arts})}, compiler {sorted({a['compiler'] for a in arts})}, target {sorted({a['target'] for a in arts})}")
    for step, fn in (("part 1", lambda: part1(lab, arts, listing)), ("part 2", lambda: part2(lab)), ("part 3", lambda: part3(lab, arts))):
        try:
            fn()
        except BaseException as e:  # a failed part must not hide the others
            result(step, "FAIL", f"{type(e).__name__}: {str(e)[:400]}")
    (OUT / "results.txt").write_text("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
