#!/usr/bin/env python3
"""check.py: the checks of libs/azci-tools that need no engine and no network. Run it before a landing and after a change of tools.json or patches.json.
    python3 libs/azci-tools/check.py
Checks: every .sh passes `bash -n`; every .py parses; tools.json and patches.json are JSON; every .toml parses; each patch file of tools.json exists and its
sha384 equals the one in tools.json (crate_patches too: one crate and one exact version per entry, cargo rows only); every file that patches.json names under wasmer-bugs/ or experiments/ exists; the cases of tools match tools.json
(gen_tool_cases.py --check); every row of a package of a third party ("publisher") is complete, names the file that its sha256 pins, and is past the 14-day floor
of the supply chain (or has an owner's entry in scripts/supply-chain/cooldown-approved.toml); every row name is unique; every `guards` id of a case is a patch of patches.json, a tool or patch of tools.json or a `learnings:` reference
(an id that is none of them is only listed: workarounds.toml is another file, kept by the app agent); the CA file is the one of its row and holds no
authority that was dropped (ca-bundle/dropped.json); every switch-off of a recipe (NO_PERL=1, --disable-nls) stands in `left_out` of its row with a reason
that is not over (left_out.py). Exit 1 when a check fails."""
import ast, datetime, hashlib, importlib.util, json, pathlib, re, subprocess, sys
try:
    import tomllib
except ModuleNotFoundError:  # Python 3.10 (ubuntu-22.04-arm): the same parser under its older name, package python3-tomli
    import tomli as tomllib

here = pathlib.Path(__file__).resolve().parent
repo = here.parent.parent
bad = 0


def fail(msg):
    global bad
    bad += 1
    print("FAIL", msg)


files = [p for p in here.rglob("*") if p.is_file() and "__pycache__" not in p.parts]
for f in (p for p in files if p.suffix == ".sh"):
    r = subprocess.run(["bash", "-n", str(f)], capture_output=True, text=True)
    if r.returncode:
        fail(f"bash -n {f.relative_to(here)}: {r.stderr.strip()[:160]}")
for f in (p for p in files if p.suffix == ".py"):
    try:
        ast.parse(f.read_text())
    except SyntaxError as e:
        fail(f"python {f.relative_to(here)}: {e}")
for f in (p for p in files if p.suffix == ".json"):
    try:
        json.loads(f.read_text())
    except ValueError as e:
        fail(f"json {f.relative_to(here)}: {e}")
for f in (p for p in files if p.suffix == ".toml" and p.name != "Cargo.toml"):
    try:
        tomllib.loads(f.read_text())
    except tomllib.TOMLDecodeError as e:
        fail(f"toml {f.relative_to(here)}: {e}")
print(f"syntax: {sum(p.suffix == '.sh' for p in files)} shell scripts, {sum(p.suffix == '.py' for p in files)} Python files, "
      f"{sum(p.suffix == '.json' for p in files)} JSON, {sum(p.suffix == '.toml' and p.name != 'Cargo.toml' for p in files)} TOML")

tools = json.loads((here / "tools.json").read_text())
patches = json.loads((here / "patches.json").read_text())
names = {t["name"] for t in tools["tools"]}
n = 0
patch_paths = []
for t in tools["tools"]:
    for p in t.get("patches", []) + t.get("build_patches", []):
        f = repo / p["file"]
        if not f.exists():
            fail(f"tools.json {t['name']}: patch file {p['file']} is missing")
            continue
        n += 1
        patch_paths.append(p["file"])
        names.add(p.get("name") or f.stem)
        if p.get("sha384") and hashlib.sha384(f.read_bytes()).hexdigest() != p["sha384"]:
            fail(f"tools.json {t['name']}: sha384 of {p['file']} differs")
# A record without a patch says that the tool is the original. Every patch in the folder of the build script of a row is one that some row names:
# in "patches" (ingest.sh applies them), "build_patches" (the build script does, ingest.sh records them), or those of its crates and modules.
named = {p["file"] for t in tools["tools"] for key in ("patches", "build_patches", "crate_patches", "module_patches") for p in t.get(key, [])}
for t in tools["tools"]:
    for folder in sorted(set(re.findall(r"\$AZCI_TOOLS_DIR/([A-Za-z0-9._-]+)/", json.dumps(t.get("build", ""))))) if t["get"] == "build" else []:
        for f in sorted((here / folder).rglob("*.patch")):
            if str(f.relative_to(repo)) not in named:
                fail(f"tools.json {t['name']}: {f.relative_to(repo)} changes the tool and no row names it (build_patches, when the build script applies it)")
# cargo.rustflags (optional): codegen flags appended to the WASIX rustflags of build_cargo, as pairs "-C", "<key>=<value>" with a key of the list
# below; a link-arg names one library of the sysroot (-l<name>). Nothing that changes where code or sources come from (--config, --extern, -L,
# --sysroot, -Z, a linker path) is allowed.
RUSTFLAG_KEYS = ("link-arg", "target-feature", "opt-level", "debuginfo", "strip")
for t in tools["tools"]:
    rf = t.get("cargo", {}).get("rustflags")
    if rf is None:
        continue
    pairs = list(zip(rf[0::2], rf[1::2])) if isinstance(rf, list) and len(rf) % 2 == 0 else None
    if not rf or pairs is None or not all(a == "-C" and isinstance(b, str) and " " not in b and b.split("=", 1)[0] in RUSTFLAG_KEYS and "=" in b
                                          and (not b.startswith("link-arg=") or re.fullmatch(r"link-arg=-l[A-Za-z0-9_+-]+", b))
                                          for a, b in pairs):
        fail(f"tools.json {t['name']}: cargo.rustflags holds only pairs \"-C\", \"<key>=<value>\" with a key of {', '.join(RUSTFLAG_KEYS)} (link-arg=-l<name> only)")
# crate_patches (a cargo row): one crates.io crate per entry, at the version of the program's Cargo.lock (ingest checks the lock and the .crate
# checksum), changed by a patch file known by its sha384.
for t in tools["tools"]:
    cp = t.get("crate_patches")
    if cp is None:
        continue
    if "cargo" not in t or not isinstance(cp, list) or not cp:
        fail(f"tools.json {t['name']}: crate_patches is a non-empty list, and only a row with cargo has it")
        continue
    seen = set()
    for c in cp:
        if not isinstance(c, dict) or not {"crate", "version", "file", "sha384", "upstream"} <= set(c) <= {"crate", "version", "file", "sha384", "upstream", "why"}:
            fail(f"tools.json {t['name']}: each crate_patches entry has crate, version, file, sha384, upstream and may have why: {c!r}")
            continue
        if not re.fullmatch(r"[A-Za-z0-9_-]+", str(c["crate"])) or not re.fullmatch(r"\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?", str(c["version"])):
            fail(f"tools.json {t['name']}: crate_patches {c['crate']!r} {c['version']!r}: one crate name and one exact version")
        if c["crate"] in seen:
            fail(f"tools.json {t['name']}: crate_patches has {c['crate']} twice (one entry per crate)")
        seen.add(c["crate"])
        f = repo / c["file"]
        if not f.exists():
            fail(f"tools.json {t['name']}: crate patch file {c['file']} is missing")
            continue
        n += 1
        patch_paths.append(c["file"])
        names.add(f.stem)
        if hashlib.sha384(f.read_bytes()).hexdigest() != c["sha384"]:
            fail(f"tools.json {t['name']}: sha384 of {c['file']} differs")
# go (a program written in Go): the pinned commit is built with the Go of "go_build". Its flags are build tags, and a link line that strips the program
# (-s -w) and sets variables of it (-X <name>=<value>): nothing that starts another program or changes where code comes from (-toolexec, -overlay, -modfile).
# The official archives of Go come from go.dev, each with a sha256, for the three machines of pins.sh. The patches of "go_build" change its standard library.
go_rows = [t for t in tools["tools"] if "go" in t]
go_pins = tools.get("go_build", {})
if go_rows and not go_pins:
    fail("tools.json go_build is missing: the rows with go need it")
if go_pins:
    for key, name in (("linux_amd64", "linux-amd64"), ("linux_aarch64", "linux-arm64"), ("darwin_arm64", "darwin-arm64"), ("source", "src")):
        if go_pins.get(key + "_url") != f"https://go.dev/dl/go{go_pins.get('version')}.{name}.tar.gz":
            fail(f"tools.json go_build: {key}_url must be https://go.dev/dl/go<version>.{name}.tar.gz")
        if not re.fullmatch(r"[0-9a-f]{64}", go_pins.get(key + "_sha256", "")):
            fail(f"tools.json go_build: {key}_sha256 is not 64 lower-case hex characters")
    for p in go_pins.get("patches", []):
        f = repo / p["file"]
        n += 1
        patch_paths.append(p["file"])
        names.add(f.stem)
        if set(p) != {"file", "sha384", "upstream", "why"}:
            fail(f"tools.json go_build: a patch has file, sha384, upstream and why: {sorted(p)}")
        if not f.exists() or hashlib.sha384(f.read_bytes()).hexdigest() != p["sha384"]:
            fail(f"tools.json go_build: {p['file']} is missing or its sha384 differs")
for t in tools["tools"]:
    if "module_patches" in t and "go" not in t:
        fail(f"tools.json {t['name']}: only a row with go has module_patches")
for t in go_rows:
    g = t["go"]
    if t.get("get") != "build" or not re.fullmatch(r"[0-9a-f]{40}", t.get("base", {}).get("commit") or ""):
        fail(f"tools.json {t['name']}: a row with go has get build and a base with a full commit")
    if not isinstance(g, dict) or not {"package"} <= set(g) <= {"package", "flags", "dir"} or not re.fullmatch(r"\.(/[A-Za-z0-9_.-]+)*", str(g.get("package"))) or ".." in str(g.get("package")) \
            or not re.fullmatch(r"[A-Za-z0-9_-]+(/[A-Za-z0-9_-]+)*", str(g.get("dir", "x"))):
        fail(f"tools.json {t['name']}: go has package (. or ./folder) and may have flags and dir (a folder of the source)")
        continue
    for m in t.get("module_patches", []):
        if set(m) != {"module", "version", "file", "sha384", "upstream", "why"} or not re.fullmatch(r"v\d+\.\d+\.\d+[0-9A-Za-z.+-]*", str(m["version"])):
            fail(f"tools.json {t['name']}: each module_patches entry has module, version (v1.2.3), file, sha384, upstream and why: {sorted(m)}")
            continue
        f = repo / m["file"]
        n += 1
        patch_paths.append(m["file"])
        names.add(f.stem)
        if not f.exists() or hashlib.sha384(f.read_bytes()).hexdigest() != m["sha384"]:
            fail(f"tools.json {t['name']}: module patch {m['file']} is missing or its sha384 differs")
    for flag in g.get("flags", []):
        if not re.fullmatch(r"-tags=[A-Za-z0-9_,]+|-ldflags=(-s|-w|-X [A-Za-z0-9_./-]+=[A-Za-z0-9_.+:-]*)( (-s|-w|-X [A-Za-z0-9_./-]+=[A-Za-z0-9_.+:-]*))*", str(flag)):
            fail(f"tools.json {t['name']}: go.flags allows -tags=<names> and -ldflags= with -s, -w and -X <name>=<value>, not {flag!r}")
for t in tools["tools"]:
    for a in t.get("added", []):
        f = repo / a["file"]
        if not f.exists():
            fail(f"tools.json {t['name']}: added file {a['file']} is missing")
            continue
        n += 1
        patch_paths.append(a["file"])
        if hashlib.sha384(f.read_bytes()).hexdigest() != a.get("sha384"):
            fail(f"tools.json {t['name']}: sha384 of {a['file']} differs")
print(f"tools.json: {n} patch and added files exist with the sha384 they carry")
# A patch file is known by its sha384, so no checkout may change its line ends. A Windows checkout did (run 49324470522: all nine had CRLF), unless .gitattributes says `-text`.
patch_paths += [t["ca"]["file"] for t in tools["tools"] if "ca" in t]
attrs = subprocess.run(["git", "check-attr", "text", "--", *patch_paths], cwd=repo, capture_output=True, text=True)
if attrs.returncode:
    print(f"patch files: line ends not checked ({attrs.stderr.strip()[:100]})")
else:
    kept = [l.split(":")[0] for l in attrs.stdout.splitlines() if l.rstrip().endswith("text: unset")]
    for path in sorted(set(patch_paths) - set(kept)):
        fail(f"{path}: .gitattributes must say `-text` for it (a checkout on Windows would give it CRLF line ends and its sha384 would differ)")
    print(f"patch files: {len(kept)} of {len(patch_paths)} are `-text` (no checkout changes their line ends)")
# the downloads of wasmer and wasixcc per machine (pins.sh reads them): every <key>_url has a <key>_sha256 of 64 hex characters, and the three keys
# of pins.sh are there for both (Wasmer 7.6.0 has no macOS x86_64 build, so there is no darwin_amd64 key: the known gap)
for section in ("wasmer", "wasixcc"):
    pins = tools[section]
    for key in ("linux_amd64", "linux_aarch64", "darwin_arm64"):
        url, sha = pins.get(key + "_url"), pins.get(key + "_sha256", "")
        if not url or not url.startswith("https://github.com/"):
            fail(f"tools.json {section}: {key}_url is missing")
        elif len(sha) != 64 or any(c not in "0123456789abcdef" for c in sha):
            fail(f"tools.json {section}: {key}_sha256 is not 64 lower-case hex characters")
    for k in pins:
        if k.endswith("_url") and k[:-4] + "_sha256" not in pins:
            fail(f"tools.json {section}: {k} has no sha256")
print("tools.json: wasmer and wasixcc have a pin with a sha256 for linux_amd64, linux_aarch64 and darwin_arm64")
# the archive of Node 22 (azci unpacks it into the folder node22 of a node): a nodejs.org address that ends in the file name, and a sha256
node22 = tools["node22"]
for key in ("linux_amd64",):
    file, url, sha = node22.get(key + "_file", ""), node22.get(key + "_url", ""), node22.get(key + "_sha256", "")
    if not file.endswith(".tar.xz") or "/" in file:
        fail(f"tools.json node22: {key}_file is a file name that ends in .tar.xz")
    if not url.startswith("https://nodejs.org/dist/") or not url.endswith("/" + file):
        fail(f"tools.json node22: {key}_url is an address of https://nodejs.org/dist/ that ends in the file name")
    if len(sha) != 64 or any(c not in "0123456789abcdef" for c in sha):
        fail(f"tools.json node22: {key}_sha256 needs 64 lower-case hex characters")
if not isinstance(node22.get("floor"), int):
    fail("tools.json node22: floor is the lowest major version, a number")
print("tools.json: node22 has an archive of nodejs.org with a sha256 for linux_amd64")
wasmer = next(t for t in tools["tools"] if t["name"] == "wasmer")
for t in tools["tools"]:
    need = re.fullmatch(r"7\.6\.0-p(\d+)", str(t.get("needs_engine", "7.6.0-p0")))
    if not need or int(need[1]) > len(wasmer["patches"]) or ("needs_engine" in t and t.get("get") != "build"):
        fail(f"tools.json {t['name']}: needs_engine is the store version of the engine that a built row was proven with (7.6.0-p{len(wasmer['patches'])} is the newest)")
    if t.get("wasixcc_pin") in ("azlin9", "azlin10") and "needs_engine" not in t:
        fail(f"tools.json {t['name']}: a program with the libc {t['wasixcc_pin']} does not start in an engine of before: say which one it needs (needs_engine)")
    if "revision" in t and not (isinstance(t["revision"], int) and t["revision"] >= 2 and t.get("get") == "build"):
        fail(f"tools.json {t['name']}: revision counts the builds of one version, from 2 on, and only of a row that is built")
# the engines: the sha384 of the patched Wasmer of each target that the store holds (upload.py refuses other bytes). The regress run is a run id, or says where and when it ran.
hexdigits = "0123456789abcdef"
wasmer = next(t for t in tools["tools"] if t["name"] == "wasmer")
engines = wasmer.get("engines", {})
if not engines:
    fail("tools.json wasmer: engines is missing (the sha384 of the patched engine of each target)")
# The patch set of the wasmer row: sha384 of the sha384 of each patch, one per line, in order (the key of the artifacts, store-join.py and upload.py use the same).
patch_set_now = "sha384:" + hashlib.sha384("".join(p["sha384"] + "\n" for p in wasmer["patches"]).encode()).hexdigest()
stale_targets = []
for target, e in engines.items():
    if not {"size", "sha384", "patch_set"} <= set(e) or not set(e) <= {"size", "sha384", "patch_set", "store_version", "stale", "built_in_run", "regress_run", "untried", "note"} or ("built_in_run" in e) != ("regress_run" in e):
        fail(f"tools.json wasmer engines {target}: needs size, sha384 and patch_set (null when the patch files of that build are not known), the two run ids together, and may have stale, untried and a note")
        continue
    if e["patch_set"] is not None and (not isinstance(e["patch_set"], str) or not e["patch_set"].startswith("sha384:") or len(e["patch_set"]) != 103
                                       or any(c not in hexdigits for c in e["patch_set"][7:])):
        fail(f"tools.json wasmer engines {target}: patch_set is not sha384: and 96 lower-case hex characters")
    if e["patch_set"] != patch_set_now and e.get("stale") is not True:
        fail(f"tools.json wasmer engines {target}: the pin is for the patch set {str(e['patch_set'])[:19]}..., the patches of the row give {patch_set_now[:19]}... now. "
             "Pin the engine that is built from the current patch files, or mark this pin \"stale\": true until it is")
    if e["patch_set"] == patch_set_now and e.get("stale"):
        fail(f"tools.json wasmer engines {target}: the pin is for the current patch set and must not be marked stale")
    if e["patch_set"] != patch_set_now:
        stale_targets.append(target)
    if len(e["sha384"]) != 96 or any(c not in hexdigits for c in e["sha384"]):
        fail(f"tools.json wasmer engines {target}: sha384 is not 96 lower-case hex characters")
    if not isinstance(e["size"], int) or e["size"] < 1_000_000:
        fail(f"tools.json wasmer engines {target}: size is not a byte count")
    if "untried" in e and not (isinstance(e["untried"], str) and len(e["untried"]) > 20):
        fail(f"tools.json wasmer engines {target}: untried says why nobody could run the suite on this engine")
    for k in ("built_in_run", "regress_run"):
        if k in e and not (isinstance(e[k], int) and e[k] >= 1_000_000_000 or isinstance(e[k], str) and len(e[k]) > 20):
            fail(f"tools.json wasmer engines {target}: {k} is not a run id, and no text that says where and when it ran")
    # the store keeps the engine of 15 December as 7.6.0 for the azcis that pin it: a build with other patches has a version of its own
    if e["patch_set"] == patch_set_now and e.get("store_version") != f"{wasmer['version']}-p{len(wasmer['patches'])}":
        fail(f"tools.json wasmer engines {target}: store_version of the engine with the current patches is {wasmer['version']}-p{len(wasmer['patches'])}")
print(f"tools.json: the patched wasmer has a pinned sha384 for {len(engines)} targets ({', '.join(sorted(engines))})")
if stale_targets:
    print(f"tools.json: STALE engine pins for {', '.join(sorted(stale_targets))} (patch set {patch_set_now[:19]}... is current): upload.py refuses these engines until a build of the current patch files is pinned")
ids = {p["id"] for p in patches["patches"]}
for p in patches["patches"]:
    for key in ("engine_patch", "repro"):
        for v in re.findall(r"(?:wasmer-bugs|experiments)/[\w./-]*\w", p.get("change", {}).get(key, "")):
            if not (here / v).exists():
                fail(f"patches.json {p['id']}: {key} {v} is missing")
print(f"patches.json: {len(ids)} entries")

# every row name is there once (the store keys a tool by its name)
seen = set()
for t in tools["tools"]:
    for one in (n.strip() for n in t["name"].split(",")):
        if one in seen:
            fail(f"tools.json: the row {one} is there twice")
        seen.add(one)
# ca-bundle: the file of certificate authorities is the one of the row, and it holds no authority of ca-bundle/dropped.json
spec_ca = importlib.util.spec_from_file_location("ca_bundle_make", here / "ca-bundle" / "make.py")
ca_make = importlib.util.module_from_spec(spec_ca)
spec_ca.loader.exec_module(ca_make)
for t in (t for t in tools["tools"] if "ca" in t):
    ca, data = t["ca"], (repo / t["ca"]["file"]).read_bytes()
    if set(ca) != {"url", "sha256", "without", "file", "sha384", "note"} or ca["url"] != f"https://curl.se/ca/cacert-{t['version']}.pem" or not re.fullmatch(r"[0-9a-f]{64}", ca["sha256"]):
        fail(f"tools.json {t['name']}: ca has url (the dated file of curl.se, with the date that is the version), sha256, without, file, sha384 and note")
    if hashlib.sha384(data).hexdigest() != ca["sha384"]:
        fail(f"{ca['file']}: its sha384 differs from the one in tools.json")
    if not ca["without"] and hashlib.sha256(data).hexdigest() != ca["sha256"]:
        fail(f"{ca['file']}: the row takes nothing out, and the file is not the source")
    never = ca_make.dropped()
    if not all(re.fullmatch(r"[0-9a-f]{64}", d) for d in never) or len(never) < 4:
        fail("ca-bundle/dropped.json: each entry has the sha256 of a certificate, 64 lower-case hex characters")
    for one in ca["without"]:
        if set(one) != {"sha256", "name", "why"} or one["sha256"] not in never:
            fail(f"tools.json {t['name']}: an entry of ca.without has sha256, name and why, and stands in ca-bundle/dropped.json: {one.get('name')}")
    for why in ca_make.faults(data, never):
        fail(f"{ca['file']}: {why}")
    age = (datetime.date.today() - datetime.date.fromisoformat(t["version"])).days
    print(f"{t['name']} {t['version']}: {len(ca_make.authorities(data.decode('utf-8')))} authorities, none of the {len(never)} of dropped.json; the list is {age} days old")
# the lines of patched sysroots: a row takes one (pin_wasixcc.sh, rows wasix-sysroot-<line>) with "wasixcc_pin": "<line>"; each line has a row
# and its pin in pin_wasixcc.sh
lines = sorted(t["name"][len("wasix-sysroot-"):] for t in tools["tools"] if isinstance(t.get("sysroot"), dict))
pinned = (here / "pin_wasixcc.sh").read_text()
for line in lines:
    if f"AZCI_WASIXCC_{line.upper()}_SHA256=" not in pinned:
        fail(f"tools.json wasix-sysroot-{line}: pin_wasixcc.sh has no AZCI_WASIXCC_{line.upper()}_SHA256")
for t in tools["tools"]:
    if "wasixcc_pin" in t and t["wasixcc_pin"] not in lines:
        fail(f"tools.json {t['name']}: wasixcc_pin is {t['wasixcc_pin']!r}; the lines are {', '.join(lines)}")
# the rows of the programs that this repository builds from its own crates name the license of the crate, as its Cargo.toml has it
own = [t for t in tools["tools"] if "program" in t or "wasix_program" in t]
for t in own:
    crate = (t.get("program") or t["wasix_program"])["crate"]
    cargo = tomllib.loads((repo / crate / "Cargo.toml").read_text())
    if t.get("license") != cargo["package"].get("license"):
        fail(f"tools.json {t['name']}: license is {t.get('license')!r}, and {crate}/Cargo.toml has {cargo['package'].get('license')!r}")
print(f"tools.json: {len(own)} programs of own crates: the license of the row is the license of the crate")
# The packages of third parties. A row with "publisher" says who published the package and where, which license it has, and which upstream it comes from. upload.py
# holds the rules of the block (publisher_refusal) and the store applies them again: they are read from there. The rest needs no network: the URL is the file that the
# sha256 pins, the registry address is the one of the package and its version, the release is older than the floor of scripts/supply-chain (a younger one needs
# the owner's entry in cooldown-approved.toml for name, version and checksum), and the programs of the package are listed, with the smoke test on one of them.
spec_upload = importlib.util.spec_from_file_location("azci_upload", here / "upload.py")
upload = importlib.util.module_from_spec(spec_upload)
spec_upload.loader.exec_module(upload)
FLOOR_DAYS = 14
approvals = tomllib.loads((repo / "scripts" / "supply-chain" / "cooldown-approved.toml").read_text()).get("approved", [])
today = datetime.date.today()
third = [t for t in tools["tools"] if "publisher" in t]
for t in third:
    label, pub = f"tools.json {t['name']}", t["publisher"]
    problem = upload.publisher_refusal(pub)
    if problem:
        fail(f"{label}: publisher: {problem}")
        continue
    sha, package = t.get("sha256", ""), t.get("package", "")
    if t.get("get") != "package" or not re.fullmatch(r"[0-9a-f]{64}", sha):
        fail(f"{label}: a package of a third party needs get package and the sha256 of its file")
        continue
    if t.get("url") != f"https://cdn.wasmer.io/webcimages/{sha}.webc":
        fail(f"{label}: url must be https://cdn.wasmer.io/webcimages/<sha256>.webc, the file that the pin names")
    if pub["name"] != package.split("/")[0]:
        fail(f"{label}: publisher.name {pub['name']} is not the namespace of the package {package}")
    if pub["registry"] != f"https://wasmer.io/{package}@{t['version']}":
        fail(f"{label}: publisher.registry must be https://wasmer.io/<package>@<version>")
    try:
        age = (today - datetime.date.fromisoformat(pub["released"])).days
    except ValueError:
        fail(f"{label}: released {pub['released']} is not a date")
        continue
    if age < FLOOR_DAYS and not any(a.get("name") == package and a.get("version") == t["version"] and a.get("checksum") == sha for a in approvals):
        fail(f"{label}: released {pub['released']}, {age} days ago: younger than {FLOOR_DAYS} days, and cooldown-approved.toml has no entry for {package} {t['version']} {sha[:12]}")
    commands = t.get("commands")
    if not (isinstance(commands, list) and commands and all(isinstance(c, str) and c for c in commands)) or t["smoke"].get("entrypoint") not in commands:
        fail(f"{label}: commands must list the programs of the package, and the smoke test must run one of them")
print(f"tools.json: {len(third)} packages of third parties: publisher block, the file of the sha256 in the URL, a release past the {FLOOR_DAYS}-day floor, their programs")
# The archives of tools.json (a row with "archive" and no publisher): the release date is `archive.released`, or the date that the URL carries (the tag of a
# GitHub release). A release younger than the floor needs the owner's entry in cooldown-approved.toml for name, version and checksum. A row whose URL and
# fields hold no date is named, so that its age is read by hand.
archived, undated = [t for t in tools["tools"] if "archive" in t and "publisher" not in t], []
for t in archived:
    label, archive = f"tools.json {t['name']}", t["archive"]
    found = archive.get("released") or (re.search(r"/(\d{4}-\d{2}-\d{2})[^/]*/", archive.get("url", "")) or [None, None])[1]
    if not found:
        undated.append(t["name"])
        continue
    try:
        age = (today - datetime.date.fromisoformat(found)).days
    except ValueError:
        fail(f"{label}: the release date {found} is not a date")
        continue
    sha = archive.get("sha256", "")
    if age < FLOOR_DAYS and not any(a.get("name") == t["name"] and a.get("version") == t.get("version") and a.get("checksum") == sha for a in approvals):
        fail(f"{label}: released {found}, {age} days ago: younger than {FLOOR_DAYS} days, and cooldown-approved.toml has no entry for {t['name']} {t.get('version')} {sha[:12]}")
print(f"tools.json: {len(archived) - len(undated)} archives with a release date past the {FLOOR_DAYS}-day floor or approved; {len(undated)} without a date in the row: {', '.join(undated) or 'none'}")

if go_pins:  # the Go release that builds the go rows keeps the same floor
    try:
        go_age = (today - datetime.date.fromisoformat(go_pins.get("released", ""))).days
        if go_age < FLOOR_DAYS:
            fail(f"tools.json go_build: Go {go_pins.get('version')} was released {go_age} days ago: younger than {FLOOR_DAYS} days")
    except ValueError:
        fail(f"tools.json go_build: released {go_pins.get('released')!r} is not a date")

r = subprocess.run([sys.executable, str(here / "regress" / "gen_tool_cases.py"), "--check"], capture_output=True, text=True)
if r.returncode:
    fail("gen_tool_cases.py --check: " + r.stdout.strip().replace("\n", "; "))
else:
    print("tool cases: match tools.json")
unknown = {}
cases = sorted((here / "regress" / "cases").glob("*/case.toml"))
for f in cases:
    c = tomllib.loads(f.read_text())
    if c.get("id") != f.parent.name:
        fail(f"case {f.parent.name}: id is {c.get('id')}")
    for g in c.get("guards", []):
        if not (g.startswith("learnings:") or g in ids or g in names):
            unknown.setdefault(g, []).append(c["id"])
print(f"cases: {len(cases)}; guards that are not in tools.json or patches.json (workarounds.toml?): "
      + (", ".join(f"{g} ({'/'.join(v)})" for g, v in sorted(unknown.items())) or "none"))
# regress/COVERAGE.md: section 1 has one row for each entry of patches.json, and its heading says how many entries there are
cov = (here / "regress" / "COVERAGE.md").read_text()
head = re.search(r"^## 1\. The (\d+) entries of patches\.json$", cov, re.M)
if not head:
    fail("regress/COVERAGE.md: the heading of section 1 is not `## 1. The <n> entries of patches.json`")
else:
    table = re.split(r"^## ", cov[head.end():], maxsplit=1, flags=re.M)[0]
    rows = set(re.findall(r"^\| ([\w-]+) \|", table, re.M)) - {"Entry"}
    if int(head.group(1)) != len(ids):
        fail(f"regress/COVERAGE.md: the heading of section 1 says {head.group(1)} entries, patches.json has {len(ids)}")
    for one in sorted(ids - rows):
        fail(f"regress/COVERAGE.md: section 1 has no row for the entry {one} of patches.json")
    for one in sorted(rows - ids):
        fail(f"regress/COVERAGE.md: section 1 has a row for {one}, which is not an entry of patches.json")
    print(f"regress/COVERAGE.md: section 1 has a row for {len(ids & rows)} of the {len(ids)} entries of patches.json")
# store-encoding.json: the encodings upload.py may write, per kind of object. A kind that is packed needs the run that measured it.
kinds = {"webc", "wasm", "engine", "archive", "artifact"}  # the kinds upload.py kind_of gives, and "artifact" for the compiled modules
policy = json.loads((here / "store-encoding.json").read_text())
for choice in [policy.get("default"), *policy.get("kinds", {}).values()]:
    if choice not in ("identity", "azc1", "zstd"):
        fail(f"store-encoding.json: {choice!r} is not identity, azc1 or zstd")
for kind, choice in policy.get("kinds", {}).items():
    if kind not in kinds:
        fail(f"store-encoding.json: {kind!r} is not a kind of upload.py ({', '.join(sorted(kinds))})")
if any(choice != "identity" for choice in policy.get("kinds", {}).values()):
    measured = policy.get("measured", {})
    if not isinstance(measured.get("run"), int) or len(measured.get("text", "")) < 40:
        fail("store-encoding.json: a packed kind needs measured.run (a run id) and measured.text")
print("store-encoding.json: " + ", ".join(f"{k} {v}" for k, v in sorted(policy.get("kinds", {}).items())) + f"; default {policy.get('default')}")
# upload.py takes a patch only with an upstream (a URL, or null when nobody there has it) and one line that says why it is there
for t in tools["tools"]:
    for p in (t.get("patches") or []) + (t.get("crate_patches") or []):
        if "upstream" not in p or not (p["upstream"] is None or str(p["upstream"]).startswith("https://")) or not p.get("why"):
            fail(f"tools.json {t['name']}: the patch {p.get('file')} needs upstream (a URL or null) and why: upload.py refuses the row without them")

# The base packages that tool_use.rs pins (BASE) must be real: a digest that is sha384 and not
# all zeros, and the engine target that the row of the package gives it (a stale -eNN or a placeholder
# digest would stop every job, or let one run from an unpinned registry build). -eNN is the engine the
# package was proven with and the oldest that runs it: a newer engine asks for no new package.
base_rs = (here / ".." / "azci" / "src" / "tool_use.rs").resolve()
if base_rs.exists():
    text = base_rs.read_text()
    block = re.search(r"pub static BASE:.*?\n\];", text, re.S)
    rows = {t["name"]: t for t in tools["tools"]}
    if not block:
        fail("tool_use.rs: the BASE array was not found to check its pins")
    else:
        entries = re.findall(r"tool:\s*\"([^\"]+)\".*?target:\s*\"([^\"]+)\".*?digest:\s*\"sha384:([0-9a-f]*)\"", block.group(0), re.S)
        if len(entries) != 4:
            fail(f"tool_use.rs BASE: found {len(entries)} packages, expected 4")
        for tool, target, hexd in entries:
            if len(hexd) != 96 or set(hexd) <= {"0"}:
                fail(f"tool_use.rs BASE {tool}: digest is not a real sha384 (96 hex, not all zeros) — build the base row and set it")
            if tool not in rows:
                fail(f"tool_use.rs BASE {tool}: tools.json has no such row")
                continue
            needs = rows[tool].get("needs_engine")
            wanted = f"wasm32-wasix-e{needs.rsplit('-p', 1)[1]}" if needs else "wasm32-wasix"
            if target != wanted:
                fail(f"tool_use.rs BASE {tool}: target {target}, but its row in tools.json says {wanted}")
        print("tool_use.rs BASE: 4 packages, digests real, engine targets as in tools.json")

sys.path.insert(0, str(here))
import left_out  # noqa: E402  (a file beside this one)

faults, switches, entries = left_out.check(tools)
for fault in faults:
    fail(fault)
print(f"left_out.py: {switches} switches of recipes and {entries} entries of left_out compared")

print("check.py:", "FAILED" if bad else "ok")
sys.exit(1 if bad else 0)
