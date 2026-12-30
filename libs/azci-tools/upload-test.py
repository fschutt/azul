#!/usr/bin/env python3
"""upload-test.py <work folder>: tests upload.py against a local SQLite store (AZCI_SQLITE). No network, no Turso.

  - --migrate on a store from before: the columns and the table appear, the rows stay, stored_size = size, a second run changes nothing
  - upload with every kind identity, then --recompress with zstd for webc, wasm and artifact: the compressible rows are packed under the key
    "zstd:<digest>", a row of random bytes stays identity, the old chunks are gone, the packed chunks decode to the plain digest
  - upload again: every row is "have", nothing changes
  - an object whose bytes the store holds already (an artifact of a second patch set, a second tool with the same bytes) is written as a row only and no chunk is
    sent again; a row that other bytes replace takes its chunks with it unless another row has them, and the store never keeps a chunk that no row names
  - --dry-run: the first and the last line are the same sentence (nothing is uploaded before the owner's go, question T2), it contacts no store
    (the Turso address is a name that does not exist) and writes nothing
  - an object of encoding azc1 without an encoder stops with a message
  - --folder: the same objects as a folder (index.json and blobs/sha384-<hex>), each blob decodes to its digest, the artifacts are { schema, rows }
  - the patched Wasmer: bytes with the sha384 that tools.json pins for the target pass; other bytes, a target without a pin and a pin of another
    patch set (or without one) stop with a message
  - the list: `--dry-run --list FILE` writes every object with its digest and size; an upload without --list is refused; an upload obeys the list and sends nothing
    when one digest is wrong, one size is wrong, one object is missing from the list or from the files, or the files are another ingest of the same tools
  - the publisher of a package of a third party: a complete block is listed; a missing or false "offline", a copyleft license without its source, a bad
    date, a URL without TLS, an unknown key and a field of two lines are refused; a tool without a publisher is as it was
  - a program that was built for tests or for a trial (it carries a mark) stops the dry run, and with it the list that an upload needs
  - the base: an overlay of repo, ref and commit (perl with perl-cross) is listed; an overlay without them and another key are refused
Leaves <work folder>/store.sqlite (the packed store) for the Worker test. Needs the program zstd."""
import hashlib, json, os, pathlib, shutil, sqlite3, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
UPLOAD = str(HERE / "upload.py")
WORK = pathlib.Path(sys.argv[1]).resolve()
OUT = WORK / "out"
(OUT / "files").mkdir(parents=True, exist_ok=True)
SENTENCE = "Nothing is uploaded before the owner's go (open question T2). This is a dry run: no store is contacted."


def prove(args):
    """conformance.json for the files of the folder that upload.py gets, as conformance/run.py writes it after a green run. A folder with the file
    `unproven` keeps the one it has."""
    for folder in (pathlib.Path(a) for a in args):
        if not (folder / "ingest.json").is_file() or (folder / "unproven").exists():
            continue
        digest = lambda t: "sha384:" + hashlib.sha384((folder / t["file"]).read_bytes()).hexdigest()
        tools = [t for t in json.loads((folder / "ingest.json").read_text())["tools"] if t["ok"] and (folder / t["file"]).is_file()]
        engine = [digest(t) for t in tools if t["name"] == "wasmer"]
        (folder / "conformance.json").write_text(json.dumps({"engine_sha384": engine[0] if engine else "sha384:aa", "complete": True, "all_cases_of_a_tool": True, "counts": {"ok": 9},
                                                             "tools": {t["name"]: {"sha384": digest(t), "proven": True, "cases": {"ok": ["a"]}} for t in tools}}))


def run(*args, env=None, expect=0):
    prove(args)
    e = {k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}
    e.update(env or {})
    r = subprocess.run([sys.executable, UPLOAD, *args], capture_output=True, text=True, env=e)
    assert r.returncode == expect, f"upload.py {args}: exit {r.returncode}\n{r.stdout}\n{r.stderr}"
    return r.stdout


def result(*args, env=None):
    """(exit code, output) of upload.py, without asserting."""
    prove(args)
    e = {k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}
    e.update(env or {})
    r = subprocess.run([sys.executable, UPLOAD, *args], capture_output=True, text=True, env=e)
    return r.returncode, r.stdout + r.stderr


def rows(db, sql):
    return [list(r) for r in sqlite3.connect(db).execute(sql)]


def check(cond, what):
    assert cond, what
    print("ok:", what, flush=True)


# the files of a run of ingest.sh: text-like (compresses), random (does not), an artifact
text = b"a module that compresses well " * 30000
noise = os.urandom(700_000)
art = b"compiled code of a function " * 40000
files = {"grep.webc": text, "sed.wasm": noise, "rustc.wasmu": art}
for name, data in files.items():
    (OUT / "files" / name).write_bytes(data)
tools = [
    {"name": n, "version": v, "target": "wasm32-wasix", "ok": True, "file": f"files/{f}", "source": "package", "smoke": "{}",
     "sha256": hashlib.sha256(files[f]).hexdigest(), "provenance": {"base": {"repo": "x", "ref": "y", "commit": None}, "patches": []}}
    for n, v, f in (("grep", "3.12.0", "grep.webc"), ("sed", "4.9.0", "sed.wasm"))
]
(OUT / "ingest.json").write_text(json.dumps({"tools": tools}))
key = {"module": "sha384:" + "ab" * 48, "engine": "7.6.0", "patch_set": "sha384:" + "cd" * 48, "compiler": "llvm-23.1",
       "settings": "opt=aggressive,nonvolatile-memops=on,m0-param=on,nan-canon=off", "target": "x86_64-unknown-linux-gnu", "cpu": "x86-64-v3", "file": "files/rustc.wasmu"}
(OUT / "artifacts.json").write_text(json.dumps({"artifacts": [key]}))
identity = WORK / "policy-identity.json"
identity.write_text(json.dumps({"default": "identity", "kinds": {}}))
packed = WORK / "policy-zstd.json"
packed.write_text(json.dumps({"default": "identity", "kinds": {"webc": "zstd", "wasm": "zstd", "artifact": "zstd"}}))

# 1. a store from before
old = WORK / "old.sqlite"
old.unlink(missing_ok=True)
d = sqlite3.connect(old)
d.executescript("""CREATE TABLE tools (name TEXT NOT NULL, version TEXT NOT NULL, target TEXT NOT NULL DEFAULT 'wasm32-wasix', digest TEXT NOT NULL,
size INTEGER NOT NULL, chunks INTEGER NOT NULL, file TEXT NOT NULL, source TEXT NOT NULL, smoke TEXT NOT NULL, uploaded_at TEXT DEFAULT (datetime('now')),
PRIMARY KEY (name, version, target));
CREATE TABLE chunks (digest TEXT NOT NULL, seq INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (digest, seq));
INSERT INTO tools (name, version, digest, size, chunks, file, source, smoke) VALUES ('grep', '3.12.0', 'sha384:aa', 100, 1, 'g', 'package', '{}');
INSERT INTO chunks VALUES ('sha384:aa', 0, x'00');""")
d.commit()
d.close()
run("--migrate", env={"AZCI_SQLITE": str(old)})
columns = [r[1] for r in rows(old, "PRAGMA table_info(tools)")]
check({"encoding", "stored_size", "provenance", "env"} <= set(columns), "migrate adds encoding and stored_size")
check(rows(old, "SELECT name, size, stored_size, encoding FROM tools") == [["grep", 100, 100, "identity"]], "the old row is kept, stored_size = size")
check(rows(old, "SELECT COUNT(*) FROM chunks") == [[1]], "the old chunks are kept")
check(rows(old, "SELECT COUNT(*) FROM sqlite_master WHERE name = 'artifacts'") == [[1]], "migrate creates artifacts")
before = rows(old, "SELECT * FROM tools")
out2 = run("--migrate", env={"AZCI_SQLITE": str(old)})
check(rows(old, "SELECT * FROM tools") == before and "added" not in out2, "a second migrate changes nothing")

# 2. upload, then recompress
store = WORK / "store.sqlite"
store.unlink(missing_ok=True)
env = {"AZCI_SQLITE": str(store)}
LIST = WORK / "list.json"
run("--dry-run", "--list", str(LIST), str(OUT), env={"AZCI_POLICY": str(identity)})
run("--list", str(LIST), str(OUT), env={**env, "AZCI_POLICY": str(identity)})
check(rows(store, "SELECT COUNT(*) FROM tools WHERE encoding = 'identity'") == [[2]]
      and rows(store, "SELECT encoding FROM artifacts") == [["identity"]], "upload with the identity policy stores the bytes as they are")
code, said = result("--list", str(LIST), str(OUT), env={"AZCI_POLICY": str(identity)})
check(code != 0 and "Nothing was uploaded" in said, "an upload without a store or its token is no green end")
said = run("--recompress", str(OUT), env={**env, "AZCI_POLICY": str(packed)})
print(said, end="")
t = {r[0]: r for r in rows(store, "SELECT name, digest, size, stored_size, encoding, chunks FROM tools")}
check(t["grep"][4] == "zstd" and t["grep"][3] < t["grep"][2] // 10, "grep.webc is packed with zstd and is under a tenth of its size")
check(t["sed"][4] == "identity" and t["sed"][3] == t["sed"][2], "random bytes stay identity")
a = rows(store, "SELECT digest, size, stored_size, encoding, chunks FROM artifacts")[0]
check(a[3] == "zstd" and a[2] < a[1] // 10, "the artifact is packed with zstd")
check(rows(store, "SELECT settings FROM artifacts") == [["m0-param=on;nan-canon=off;nonvolatile-memops=on;opt=aggressive"]],
      "the settings of an artifact are stored as key=value;key=value with the keys sorted, whatever the writer used")
keys = {r[0] for r in rows(store, "SELECT DISTINCT digest FROM chunks")}
check(t["grep"][1] not in keys and "zstd:" + t["grep"][1] in keys, "the chunks of a packed row sit under <encoding>:<digest>, the old ones are gone")
check(t["sed"][1] in keys, "the chunks of an identity row sit under the digest")
for digest, encoding, chunks, size in ((t["grep"][1], "zstd", t["grep"][5], t["grep"][2]), (a[0], "zstd", a[4], a[1])):
    data = b"".join(r[0] for r in rows(store, f"SELECT data FROM chunks WHERE digest = '{encoding}:{digest}' ORDER BY seq"))
    plain = subprocess.run(["zstd", "-d", "-c"], input=data, capture_output=True, check=True).stdout
    check(len(plain) == size and "sha384:" + hashlib.sha384(plain).hexdigest() == digest, f"{digest[:19]} decodes to its plain digest")
snapshot = rows(store, "SELECT * FROM tools") + rows(store, "SELECT * FROM artifacts") + rows(store, "SELECT digest, seq, length(data) FROM chunks")

# 3. upload again
again = run("--list", str(LIST), str(OUT), env={**env, "AZCI_POLICY": str(packed)})
check(again.count("have ") == 3 and "sent " not in again, "a second upload finds all three rows (have)")
check(snapshot == rows(store, "SELECT * FROM tools") + rows(store, "SELECT * FROM artifacts") + rows(store, "SELECT digest, seq, length(data) FROM chunks"),
      "and changes nothing")

# 3b. an object whose bytes are stored already is written as a row only; a row that other bytes replace takes its chunks with it, unless another row has them
RK = WORK / "out-rekey"
(RK / "files").mkdir(parents=True, exist_ok=True)
rk_store = WORK / "rekey.sqlite"
rk_store.unlink(missing_ok=True)
rk_env = {"AZCI_SQLITE": str(rk_store), "AZCI_POLICY": str(identity)}
rk_module = b"compiled code of a module of the first set " * 20000
rk_tool_one = b"the first bytes of a tool " * 30000
rk_tool_two = b"the second bytes of a tool " * 30000
rk_tool_three = b"the third bytes of a tool " * 30000


def rk_chunks(digest_of):
    """The chunk rows of one plain digest (identity: the key is the digest): (seq, length) in order."""
    return rows(rk_store, f"SELECT seq, length(data) FROM chunks WHERE digest = 'sha384:{hashlib.sha384(digest_of).hexdigest()}' ORDER BY seq")


def rk_upload(tools, artifacts):
    """Writes ingest.json and artifacts.json of the folder RK, makes the list and uploads with it. tools: (name, version, bytes); artifacts: (patch_set, bytes)."""
    entries = []
    for name, version, data in tools:
        (RK / "files" / f"{name}-{version}.wasm").write_bytes(data)
        entries.append({"name": name, "version": version, "target": "wasm32-wasix", "ok": True, "file": f"files/{name}-{version}.wasm", "source": "package", "smoke": "{}",
                        "sha256": hashlib.sha256(data).hexdigest(), "provenance": {"base": {"repo": "x", "ref": "y", "commit": None}, "patches": []}})
    (RK / "ingest.json").write_text(json.dumps({"tools": entries}))
    listed = []
    for number, (patch_set, data) in enumerate(artifacts):
        (RK / "files" / f"module-{number}.wasmu").write_bytes(data)
        listed.append({**key, "module": "sha384:" + "ef" * 48, "patch_set": patch_set, "file": f"files/module-{number}.wasmu"})
    (RK / "artifacts.json").write_text(json.dumps({"artifacts": listed}))
    run("--dry-run", "--list", str(RK / "list.json"), str(RK), env={"AZCI_POLICY": str(identity)})
    return run("--list", str(RK / "list.json"), str(RK), env=rk_env)


said = rk_upload([("t", "1", rk_tool_one)], [("sha384:" + "01" * 48, rk_module)])
check(said.count("sent ") == 2 and "row " not in said, "the first upload sends a tool and a module")
before = rows(rk_store, "SELECT digest, seq, length(data) FROM chunks ORDER BY digest, seq")
said = rk_upload([("t", "1", rk_tool_one)], [("sha384:" + "01" * 48, rk_module), ("sha384:" + "02" * 48, rk_module)])
check("row artifact" in said and "row only, the " in said and said.count("sent ") == 0, "the same module with the key of a second patch set is written as a row only")
check(rows(rk_store, "SELECT digest, seq, length(data) FROM chunks ORDER BY digest, seq") == before, "and no chunk was sent again")
two = rows(rk_store, "SELECT patch_set, digest, size, stored_size, encoding, chunks FROM artifacts ORDER BY patch_set")
check(len(two) == 2 and two[0][1:] == two[1][1:] and two[0][0] != two[1][0], "the two rows hold the same bytes under two patch sets")
said = rk_upload([("t", "1", rk_tool_two)], [("sha384:" + "01" * 48, rk_module), ("sha384:" + "02" * 48, rk_module)])
check("sent t 1" in said and "chunks of the replaced bytes are deleted" in said, "a tool that other bytes replace is sent, and its old chunks are deleted")
check(rk_chunks(rk_tool_one) == [] and len(rk_chunks(rk_tool_two)) > 0, "the old chunks are gone and the new ones are there")
said = rk_upload([("t", "1", rk_tool_two), ("u", "1", rk_tool_two)], [("sha384:" + "01" * 48, rk_module), ("sha384:" + "02" * 48, rk_module)])
check("row u 1" in said and "sent " not in said, "a second tool with the same bytes is a row only")
said = rk_upload([("t", "1", rk_tool_three), ("u", "1", rk_tool_two)], [("sha384:" + "01" * 48, rk_module), ("sha384:" + "02" * 48, rk_module)])
check("sent t 1" in said and "deleted" not in said and len(rk_chunks(rk_tool_two)) > 0, "bytes that another row still has stay when one row is replaced")
said = rk_upload([("t", "1", rk_tool_three), ("u", "1", rk_tool_three)], [("sha384:" + "01" * 48, rk_module), ("sha384:" + "02" * 48, rk_module)])
check("row u 1" in said and "deleted" in said and rk_chunks(rk_tool_two) == [], "when the last row that held the bytes is replaced, they are deleted")
said = rk_upload([("t", "1", rk_tool_three), ("u", "1", rk_tool_three)], [("sha384:" + "01" * 48, rk_module + b"x"), ("sha384:" + "02" * 48, rk_module)])
check("sent artifact" in said and "deleted" not in said and len(rk_chunks(rk_module)) > 0, "a module replaced under one key keeps its bytes while the other key holds them")
said = rk_upload([("t", "1", rk_tool_three), ("u", "1", rk_tool_three)], [("sha384:" + "01" * 48, rk_module + b"x"), ("sha384:" + "02" * 48, rk_module + b"x")])
check("row artifact" in said and "deleted" in said and rk_chunks(rk_module) == [], "and loses them when the second key is replaced too")
# an object that is to be stored as it is takes no packed chunks: the Worker sends a file of the install source as it is stored
rk_packed = b"the bytes of a file for a server " * 30000
rk_digest = "sha384:" + hashlib.sha384(rk_packed).hexdigest()
with sqlite3.connect(rk_store) as forged:
    forged.execute("INSERT INTO tools (name, version, target, digest, size, chunks, file, source, smoke, provenance, encoding, stored_size)"
                   " SELECT 'p', '1', target, ?, ?, 1, 'p-1.wasm', source, smoke, provenance, 'zstd', 6 FROM tools WHERE name = 't'", (rk_digest, len(rk_packed)))
    forged.execute("INSERT INTO chunks (digest, seq, data) VALUES (?, 0, ?)", ("zstd:" + rk_digest, b"packed"))
rk_rest = [("sha384:" + "01" * 48, rk_module + b"x"), ("sha384:" + "02" * 48, rk_module + b"x")]
said = rk_upload([("w", "1", rk_packed)], rk_rest)
check("sent w 1" in said and "(identity)" in said and len(rk_chunks(rk_packed)) > 0, "packed chunks of another row do not serve a file that is stored as it is")
said = rk_upload([("p", "1", rk_packed)], rk_rest)
check("row p 1" in said and "deleted" in said and rows(rk_store, "SELECT encoding FROM tools WHERE name = 'p'") == [["identity"]], "and a row that has them gets the plain ones")
used = {r[0] for r in rows(rk_store, "SELECT digest FROM tools UNION SELECT digest FROM artifacts")}
held = {r[0] for r in rows(rk_store, "SELECT DISTINCT digest FROM chunks")}
check(held == used, "at the end the store holds the chunks of the rows and no other chunks")
said = rk_upload([("t", "1", rk_tool_three), ("u", "1", rk_tool_three)], [("sha384:" + "01" * 48, rk_module + b"x"), ("sha384:" + "02" * 48, rk_module + b"x")])
check(said.count("have ") == 4 and "sent " not in said and "row " not in said, "an upload of what the store has changes nothing")

# 4. the dry run
size_before = store.stat().st_size
dry = run("--dry-run", str(OUT), env={"AZCI_POLICY": str(packed), "AZCI_TURSO_URL": "https://does-not-exist.invalid", "AZCI_TURSO_TOKEN": "x"})
print(dry, end="")
lines = dry.strip().splitlines()
check(lines[0] == SENTENCE and lines[-1] == SENTENCE, "the dry run says in its first and in its last line that nothing is uploaded before the owner's go (T2)")
check("3 objects" in dry and any(line.startswith("tools") and "zstd" in line for line in lines), "the dry run lists the objects with their stored size and the totals")
check(store.stat().st_size == size_before, "the dry run writes nothing")

# 5. no encoder for azc1
azc = WORK / "policy-azc1.json"
azc.write_text(json.dumps({"default": "identity", "kinds": {"webc": "azc1"}}))
prove([str(OUT)])
r = subprocess.run([sys.executable, UPLOAD, "--dry-run", str(OUT)], capture_output=True, text=True,
                   env={**{k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}, "AZCI_POLICY": str(azc), "PATH": "/usr/bin:/bin"})
check(r.returncode != 0 and "no encoder for azc1" in r.stderr, "azc1 without the azci encoder stops with a message")
# 6. the store as a folder (AZCI_TOOLS=<folder>)
folder = WORK / "folder-store"
run("--folder", str(folder), str(OUT), env={"AZCI_POLICY": str(packed)})
index = json.loads((folder / "index.json").read_text())
check(index["format"] == 1 and [t["name"] for t in index["tools"]] == ["grep", "sed"], "the folder has an index with the two tools, sorted")
check(isinstance(index["tables"]["artifacts"], dict) and len(index["tables"]["artifacts"]["rows"]) == 1, "the artifacts are { schema, rows }, as the client reads them")
check({t["encoding"] for t in index["tools"]} == {"zstd", "identity"}, "the compressible tool is zstd, random bytes stay identity")
for row in [*index["tools"], *index["tables"]["artifacts"]["rows"]]:
    blob = (folder / "blobs" / ("sha384-" + row["digest"][7:])).read_bytes()
    check(len(blob) == row["stored_size"] and row["chunks"] == -(-len(blob) // (512 * 1024)), f"{row['digest'][:19]}: stored_size and chunks say what the file is")
    plain = subprocess.run(["zstd", "-d", "-c"], input=blob, capture_output=True, check=True).stdout if row["encoding"] == "zstd" else blob
    check("sha384:" + hashlib.sha384(plain).hexdigest() == row["digest"] and len(plain) == row["size"], f"{row['digest'][:19]} decodes to its digest")
check(not (folder / "index.json.part").exists(), "no half-written index is left")

# 8. the list: what the owner read is what is sent
listing = json.loads(LIST.read_text())
check(listing["format"] == 1 and len(listing["objects"]) == 3, "the dry run writes a list with the three objects")
by = {o["label"]: o for o in listing["objects"]}
check(by["grep 3.12.0"]["digest"] == "sha384:" + hashlib.sha384(text).hexdigest() and by["grep 3.12.0"]["size"] == len(text)
      and by["grep 3.12.0"]["key"] == ["tools", "grep", "3.12.0", "wasm32-wasix"], "an object in the list has its key, the sha384 of its plain bytes and its size")
listed = run("--dry-run", "--list", str(WORK / "list2.json"), str(OUT), env={"AZCI_POLICY": str(packed)})
lines = listed.strip().splitlines()
check(lines[0] == SENTENCE and lines[-1] == SENTENCE and any(l.startswith("list file ") and "3 objects" in l and hashlib.sha256((WORK / "list2.json").read_bytes()).hexdigest() in l for l in lines),
      "the dry run with --list still starts and ends with the sentence, and prints the sha256 of the list file")


def fresh(name):
    path = WORK / (name + ".sqlite")
    path.unlink(missing_ok=True)
    return path


def nothing_sent(path):
    """No table, so no row, no chunk: the upload stopped before it touched the store."""
    return not path.exists() or rows(path, "SELECT name FROM sqlite_master") == []


code, said = result(str(OUT), env={"AZCI_SQLITE": str(fresh("nolist"))})
check(code != 0 and "needs --list" in said and nothing_sent(WORK / "nolist.sqlite"), "an upload without --list is refused and sends nothing")
code, said = result("--list", str(LIST), str(OUT), env={"AZCI_SQLITE": str(fresh("good"))})
check(code == 0 and said.count("sent ") == 3, "an upload with the list that matches sends the three objects")


def with_list(name, edit):
    """A copy of the list, changed by edit(objects), and the upload that obeys it: (exit code, output, the store)."""
    spec = json.loads(LIST.read_text())
    edit(spec["objects"])
    path = WORK / (name + "-list.json")
    path.write_text(json.dumps(spec))
    store_path = fresh(name)
    code, said = result("--list", str(path), str(OUT), env={"AZCI_SQLITE": str(store_path), "AZCI_TURSO_URL": "https://does-not-exist.invalid"})
    return code, said, store_path


def wrong_digest(objects):
    objects[0]["digest"] = "sha384:" + "00" * 48


def wrong_size(objects):
    objects[1]["size"] += 1


code, said, path = with_list("bad-digest", wrong_digest)
check(code != 0 and "the list has sha384:0000" in said and "1 difference." in said and "Nothing was uploaded" in said and nothing_sent(path), "one wrong digest in the list: refused, named, nothing sent")
code, said, path = with_list("bad-size", wrong_size)
check(code != 0 and "bytes, the list has" in said and "1 difference." in said and nothing_sent(path), "one wrong size in the list: refused, named, nothing sent")
code, said, path = with_list("bad-both", lambda o: (wrong_digest(o), wrong_size(o)))
check(code != 0 and "2 differences" in said and "the list has sha384:0000" in said and "bytes, the list has" in said and nothing_sent(path), "a wrong digest and a wrong size: both are named")
code, said, path = with_list("short", lambda o: o.pop())
check(code != 0 and "this object is not in the list" in said and nothing_sent(path), "an object that the list does not name is refused")
code, said, path = with_list("extra", lambda o: o.append({**o[0], "key": ["tools", "gone", "1", "wasm32-wasix"], "label": "gone 1"}))
check(code != 0 and "gone 1: it is in the list and not in the files" in said and nothing_sent(path), "an object of the list that the files do not have is refused")
code, said, path = with_list("twice", lambda o: o.append(dict(o[0])))
check(code != 0 and "is in the list twice" in said and nothing_sent(path), "an object named twice in the list is refused")

# the same tool, ingested again: other bytes, and ingest.json says so (as the package of rustc did between two runs)
again = WORK / "out-again"
shutil.copytree(OUT, again, dirs_exist_ok=True)
(again / "files" / "grep.webc").write_bytes(text + b"another ingest")
spec = json.loads((again / "ingest.json").read_text())
spec["tools"][0]["sha256"] = hashlib.sha256(text + b"another ingest").hexdigest()
(again / "ingest.json").write_text(json.dumps(spec))
path = fresh("reingest")
code, said = result("--list", str(LIST), str(again), env={"AZCI_SQLITE": str(path)})
check(code != 0 and "grep 3.12.0: its sha384 is" in said and "bytes, the list has" in said and nothing_sent(path), "the same tool ingested again with other bytes is not the list: refused, nothing sent")
code, said = result("--check-list", str(LIST), str(OUT))
check(code == 0 and "the list is the files: 3 objects" in said, "--check-list says that the files are the list, with no store and no secrets")
code, said = result("--check-list", str(LIST), str(again))
check(code != 0 and "Nothing was uploaded" in said, "--check-list fails on the files of another ingest")
code, said = result("--check-list", str(WORK / "no-such-list.json"), str(OUT))
check(code != 0 and "cannot be read" in said, "--check-list without a file for the list is an error")
junk = WORK / "junk-list.json"
junk.write_text('{"format": 2, "objects": []}')
code, said = result("--check-list", str(junk), str(OUT))
check(code != 0 and "is not a list of format 1" in said, "a list of another format is refused")

# 7. the engine: tools.json pins the sha384 of the patched Wasmer of each target
engine = b"a native program " * 5000
(OUT / "files" / "wasmer-7.6.0-x86_64-unknown-linux-gnu").write_bytes(engine)
pin = WORK / "tools-pin.json"
PATCHES = [{"sha384": "aa" * 48}, {"sha384": "bb" * 48}]
PATCH_SET = "sha384:" + hashlib.sha384("".join(p["sha384"] + "\n" for p in PATCHES).encode()).hexdigest()
ENGINE_PIN = {"size": len(engine), "sha384": hashlib.sha384(engine).hexdigest(), "built_in_run": 1111111111, "regress_run": 2222222222}
pin.write_text(json.dumps({"tools": [{"name": "wasmer", "patches": PATCHES, "engines": {"x86_64-unknown-linux-gnu": {**ENGINE_PIN, "patch_set": PATCH_SET}}}]}))
row = {"name": "wasmer", "version": "7.6.0", "target": "x86_64-unknown-linux-gnu", "ok": True, "file": "files/wasmer-7.6.0-x86_64-unknown-linux-gnu",
       "source": "build", "smoke": "{}", "sha256": hashlib.sha256(engine).hexdigest(), "provenance": {"base": {"repo": "x", "ref": "y", "commit": None}, "patches": []}}
eng = WORK / "out-engine"
(eng / "files").mkdir(parents=True, exist_ok=True)
(eng / "files" / row["file"].split("/")[1]).write_bytes(engine)
(eng / "ingest.json").write_text(json.dumps({"tools": [row]}))
pinned = {"AZCI_TOOLS_JSON": str(pin), "AZCI_POLICY": str(identity)}
check("wasmer 7.6.0" in run("--dry-run", str(eng), env=pinned), "the engine with the pinned sha384 is listed")
(eng / "files" / row["file"].split("/")[1]).write_bytes(engine + b"x")
(eng / "ingest.json").write_text(json.dumps({"tools": [{**row, "sha256": hashlib.sha256(engine + b"x").hexdigest()}]}))
prove([str(eng)])
r = subprocess.run([sys.executable, UPLOAD, "--dry-run", str(eng)], capture_output=True, text=True,
                   env={**{k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}, **pinned})
check(r.returncode != 0 and "This is not the engine that was tested" in r.stderr and "1111111111" in r.stderr, "another build of the engine is refused and names the runs")
(eng / "ingest.json").write_text(json.dumps({"tools": [{**row, "target": "aarch64-unknown-linux-gnu", "sha256": hashlib.sha256(engine + b"x").hexdigest()}]}))
prove([str(eng)])
r = subprocess.run([sys.executable, UPLOAD, "--dry-run", str(eng)], capture_output=True, text=True,
                   env={**{k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}, **pinned})
check(r.returncode != 0 and "pins no engine for this target" in r.stderr, "an engine for a target without a pin is refused")

# 7a. an engine for another platform: the suite ran on it, or its pin says why nobody could
arm = {**row, "target": "aarch64-unknown-linux-gnu", "sha256": hashlib.sha256(engine).hexdigest()}
(eng / "files" / row["file"].split("/")[1]).write_bytes(engine)
(eng / "ingest.json").write_text(json.dumps({"tools": [arm]}))
arm_pin = WORK / "tools-pin-arm.json"
for untried, stops in ((None, True), ("there is no machine with this processor", False)):
    entry = {**ENGINE_PIN, "patch_set": PATCH_SET, **({"untried": untried} if untried else {})}
    arm_pin.write_text(json.dumps({"tools": [{"name": "wasmer", "patches": PATCHES, "engines": {"aarch64-unknown-linux-gnu": entry}}]}))
    code, said = result("--dry-run", str(eng), env={"AZCI_TOOLS_JSON": str(arm_pin), "AZCI_POLICY": str(identity)})
    check((code != 0) == stops and ("does not say why" if stops else "NOT TRIED: wasmer") in said,
          f"an engine for ARM that the suite did not run on is {'refused' if stops else 'listed with the reason of its pin'}")

# 7b. a pin of another patch set (a patch file was added after the engine was built) stops the upload of bytes that match its sha384
(eng / "files" / row["file"].split("/")[1]).write_bytes(engine)
(eng / "ingest.json").write_text(json.dumps({"tools": [row]}))
for what, pin_set in (("another patch set", "sha384:" + "cc" * 48), ("no patch set", None)):
    stale_pin = WORK / "tools-pin-stale.json"
    stale_pin.write_text(json.dumps({"tools": [{"name": "wasmer", "patches": PATCHES, "engines": {"x86_64-unknown-linux-gnu": {**ENGINE_PIN, "patch_set": pin_set, "stale": True}}}]}))
    prove([str(eng)])
    r = subprocess.run([sys.executable, UPLOAD, "--dry-run", str(eng)], capture_output=True, text=True,
                       env={**{k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}, "AZCI_TOOLS_JSON": str(stale_pin), "AZCI_POLICY": str(identity)})
    check(r.returncode != 0 and "the pin is for the patch set" in r.stderr and PATCH_SET[:19] in r.stderr and "Nothing was uploaded" in r.stderr,
          f"an engine whose pin has {what} is refused and says which patch set tools.json gives")

# 8. the publisher of a package: who published it, the license, the upstream source; a copyleft license needs the source; the smoke test ran without network
pub_dir = WORK / "out-publisher"
(pub_dir / "files").mkdir(parents=True, exist_ok=True)
pub_bytes = b"a package of a third party " * 2000
(pub_dir / "files" / "make-4.4.2.webc").write_bytes(pub_bytes)
GOOD = {"name": "icedcoffee", "registry": "https://wasmer.io/icedcoffee/make@4.4.2", "released": "2026-11-04", "license": "GPL-3.0-or-later",
        "upstream_version": "4.4.1", "upstream_version_from": "package description", "source_url": "https://ftp.gnu.org/gnu/make/make-4.4.1.tar.gz",
        "source_sha256": "dd16fb1d67bfab79a72f5e8390735c49e3e8e70b4945a15ab1f81ddb78658fb3", "note": "The registry version is 4.4.2; the program reports 4.4.1."}


def publisher_run(change=None, offline=True, drop=(), extra=None):
    """upload.py --dry-run over one package with this publisher block. change edits a copy of the good block; drop names keys that go; extra is merged into the provenance."""
    block = {k: v for k, v in GOOD.items() if k not in drop}
    if change:
        block.update(change)
    tool = {"name": "make", "version": "4.4.2", "target": "wasm32-wasix", "ok": True, "file": "files/make-4.4.2.webc", "source": "package", "smoke": "{}",
            "sha256": hashlib.sha256(pub_bytes).hexdigest(), "provenance": {"base": {"repo": "x", "ref": "y", "commit": None}, "patches": [], "publisher": block, **(extra or {})}}
    if offline is not None:
        tool["offline"] = offline
    (pub_dir / "ingest.json").write_text(json.dumps({"tools": [tool]}))
    return result("--dry-run", str(pub_dir), env={"AZCI_POLICY": str(identity)})


code, said = publisher_run()
check(code == 0 and "make 4.4.2" in said and "1 objects" in said, "a package with a complete publisher block and an offline smoke test is listed")
code, said = publisher_run(offline=None)
check(code != 0 and "without network" in said and "Nothing was uploaded" in said, "a package of a third party whose ingest says nothing about the network is refused")
code, said = publisher_run(offline=False)
check(code != 0 and "without network" in said and "make 4.4.2" in said, "a package that ran with the network is refused, and the message names it")
code, said = publisher_run(drop=("source_url", "source_sha256"))
check(code != 0 and "copyleft" in said and "source_url" in said, "a GPL package without its source is refused")
code, said = publisher_run(change={"license": "MIT"}, drop=("source_url", "source_sha256", "note"))
check(code == 0, "a package under a license that is not copyleft needs no source")
code, said = publisher_run(change={"license": "BSD-3-Clause OR GPL-2.0-or-later"}, drop=("source_url", "source_sha256"))
check(code != 0 and "copyleft" in said, "a dual license that names the GPL needs the source")
code, said = publisher_run(drop=("source_sha256",))
check(code != 0 and "go together" in said, "source_url without source_sha256 is refused")
code, said = publisher_run(change={"source_sha256": "DD16FB1D" + "0" * 56})
check(code != 0 and "64 lower-case hex" in said, "a source_sha256 in capitals is refused")
code, said = publisher_run(change={"source_url": "http://ftp.gnu.org/gnu/make/make-4.4.1.tar.gz"})
check(code != 0 and "source_url must be an https URL" in said, "a source_url without TLS is refused")
code, said = publisher_run(change={"registry": "http://wasmer.io/icedcoffee/make@4.4.2"})
check(code != 0 and "registry must be an https URL" in said, "a registry URL without TLS is refused")
code, said = publisher_run(change={"released": "4 Nov 2026"})
check(code != 0 and "YYYY-MM-DD" in said, "a release date that is not YYYY-MM-DD is refused")
code, said = publisher_run(change={"upstream_version_from": "a guess"})
check(code != 0 and "upstream_version_from must be one of" in said, "upstream_version_from takes the two known values only")
code, said = publisher_run(drop=("upstream_version",))
check(code != 0 and "lacks upstream_version" in said, "a missing required key is named")
code, said = publisher_run(change={"homepage": "https://example.org"})
check(code != 0 and "not known: homepage" in said, "a key that is not known is refused")
code, said = publisher_run(change={"note": "one line\nand another"})
check(code != 0 and "one line of text" in said, "a field of two lines is refused")
code, said = publisher_run(change={"note": "x" * 401})
check(code != 0 and "at most 400 characters" in said, "a field over 400 characters is refused")
code, said = publisher_run(extra={"offer": {}})
check(code != 0 and "no provenance with base and patches" in said, "another key in the provenance is still refused")
tool = {"name": "make", "version": "4.4.2", "target": "wasm32-wasix", "ok": True, "file": "files/make-4.4.2.webc", "source": "package", "smoke": "{}",
        "sha256": hashlib.sha256(pub_bytes).hexdigest(), "provenance": {"base": {"repo": "x", "ref": "y", "commit": None}, "patches": []}}
(pub_dir / "ingest.json").write_text(json.dumps({"tools": [tool]}))
code, said = result("--dry-run", str(pub_dir), env={"AZCI_POLICY": str(identity)})
check(code == 0, "a tool without a publisher block needs no offline result: the rows from before are as they were")
# perl_tree: ingest.sh records the perl-cross release unpacked over perl as base.overlay
def base_run(base):
    t = {**tool, "provenance": {"base": base, "patches": []}}
    (pub_dir / "ingest.json").write_text(json.dumps({"tools": [t]}))
    return result("--dry-run", str(pub_dir), env={"AZCI_POLICY": str(identity)})
code, said = base_run({"repo": "x", "ref": "y", "commit": None, "overlay": {"repo": "o", "ref": "1.6.5", "commit": "c"}})
check(code == 0, "a base with an overlay of repo, ref and commit (perl with perl-cross) is listed")
code, said = base_run({"repo": "x", "ref": "y", "commit": None, "overlay": {"repo": "o"}})
check(code != 0 and "an overlay the same three" in said, "an overlay without ref and commit is refused")
code, said = base_run({"repo": "x", "ref": "y", "commit": None, "mirror": "z"})
check(code != 0 and "needs repo, ref and commit" in said, "another key in the base is still refused")

# added: files of this repository that ingest.sh put into a package (go)
own = "libs/azci-tools/go-wasip1/go.env"
good_added = {"file": own, "sha384": hashlib.sha384((HERE.parent.parent / own).read_bytes()).hexdigest(), "to": "go.env", "why": "one line"}
def added_run(entries):
    t = {**tool, "provenance": {"base": {"repo": "x", "ref": "y", "commit": None}, "patches": [], "added": entries}}
    (pub_dir / "ingest.json").write_text(json.dumps({"tools": [t]}))
    return result("--dry-run", str(pub_dir), env={"AZCI_POLICY": str(identity)})
code, said = added_run([good_added])
check(code == 0, "a tool with an added file of this repository is listed")
code, said = added_run([{**good_added, "sha384": "ab" * 48}])
check(code != 0 and "is not the file that was added" in said, "an added file with another sha384 is refused")
code, said = added_run([{**good_added, "file": "/etc/hosts", "sha384": hashlib.sha384(pathlib.Path("/etc/hosts").read_bytes()).hexdigest()}])
check(code != 0 and "is not in this repository" in said, "an added file outside the repository is refused")
code, said = added_run([])
check(code != 0 and "non-empty list" in said, "an empty list of added files is refused")

# a tool that is built again from the same source has a revision in its version
(WORK / "tools-revision.json").write_text(json.dumps({"tools": [{"name": "make", "version": tool["version"], "get": "build", "revision": 3}]}))
(pub_dir / "ingest.json").write_text(json.dumps({"tools": [tool]}))
check(f"make {tool['version']}-r3" in run("--dry-run", str(pub_dir), env={"AZCI_POLICY": str(identity), "AZCI_TOOLS_JSON": str(WORK / "tools-revision.json")}), "a second build of a version is stored as a revision")

# a tool that needs an engine: its target says so, and it is proven with the pinned one
def with_engine(pin):
    (WORK / "tools-engine.json").write_text(json.dumps({"tools": [
        {"name": "make", "version": tool["version"], "get": "build", "revision": 2, "needs_engine": "7.6.0-p64"},
        {"name": "wasmer", "version": "7.6.0", "patches": [], "engines": {"x86_64-unknown-linux-gnu": {"sha384": pin}}}]}))
    (pub_dir / "ingest.json").write_text(json.dumps({"tools": [tool]}))
    return result("--dry-run", str(pub_dir), env={"AZCI_POLICY": str(identity), "AZCI_TOOLS_JSON": str(WORK / "tools-engine.json")})
code, said = with_engine("aa")
check(code == 0 and "4.4.2-r2" in said and "wasm32-wasix-e64" in said, "a tool that needs an engine is stored for that engine")
code, said = with_engine("bb")
check(code != 0 and "another engine than the pinned one" in said, "a tool that was proven with another engine is refused")

# the conformance record: without it, for other bytes, for a tool without a case and after a false pass nothing is listed or sent
(pub_dir / "ingest.json").write_text(json.dumps({"tools": [tool]}))
prove([str(pub_dir)])
good = json.loads((pub_dir / "conformance.json").read_text())
(pub_dir / "unproven").write_text("")
def proven(change):
    record = json.loads(json.dumps(good))
    change(record)
    (pub_dir / "conformance.json").write_text(json.dumps(record))
    return result("--dry-run", str(pub_dir), env={"AZCI_POLICY": str(identity)})
check(proven(lambda r: None)[0] == 0, "a tool with a green conformance record is listed")
for what, change, text in (("a run of single cases", lambda r: r.update(all_cases_of_a_tool=False), "single cases only"),
                           ("a false pass", lambda r: r["tools"]["make"].update(proven=False, cases={"FALSE PASS": ["make-recipe"]}), "make-recipe"),
                           ("another file", lambda r: r["tools"]["make"].update(sha384="sha384:bb"), "another file"),
                           ("no case", lambda r: r["tools"].pop("make"), "no case for it")):
    code, said = proven(change)
    check(code != 0 and text in said and "Nothing was uploaded" in said, f"a tool with {what} in its conformance record is refused")
(pub_dir / "conformance.json").unlink()
code, said = result("--dry-run", str(pub_dir), env={"AZCI_POLICY": str(identity)})
check(code != 0 and "run libs/azci-tools/conformance/run.py" in said, "a tool without a conformance record is refused")
(pub_dir / "ingest.json").write_text(json.dumps({"tools": [], "skipped": [{"name": "make", "version": "4.4.2", "why": "it is built on Linux"}]}))
code, said = result("--dry-run", str(pub_dir), env={"AZCI_POLICY": str(identity)})
check(code == 0 and "skip make 4.4.2: it is built on Linux" in said, "a tool that ingest.sh skipped is named")
(pub_dir / "ingest.json").write_text(json.dumps({"tools": [tool]}))
unproven_folder = WORK / "folder-unproven"
code, said = result("--folder", str(unproven_folder), str(pub_dir), env={"AZCI_POLICY": str(identity)})
check(code != 0 and "run libs/azci-tools/conformance/run.py" in said and not (unproven_folder / "index.json").exists(), "a folder of a store takes no tool without a conformance record either")
(pub_dir / "unproven").unlink()

# put(): a retry with fewer parts takes the parts of the upload that stopped away
sys.path.insert(0, str(HERE))
import upload as up
put_store = WORK / "put.sqlite"
put_store.unlink(missing_ok=True)
put_db = up.Local(str(put_store))
up.migrate(put_db)
up.put(put_db, "azc1:sha384:aa", b"a" * (2 * up.CHUNK + 10))
check(up.put(put_db, "azc1:sha384:aa", b"b" * (up.CHUNK + 5)) == 2, "a second upload with fewer parts succeeds")

# a tool that the signed list of the store names keeps its bytes
sl_store = WORK / "signed.sqlite"
sl_store.unlink(missing_ok=True)
rk_store, rk_env = sl_store, {"AZCI_SQLITE": str(sl_store), "AZCI_POLICY": str(identity)}
rk_upload([("t", "1", rk_tool_one)], [])
def put_list(serial, digest_of, signed=True):
    text = f"azlin-tools-list 1\nserial {serial}\ntool t 1 wasm32-wasix sha384:{hashlib.sha384(digest_of).hexdigest()} -\n".encode()
    digest = "sha384:" + hashlib.sha384(text).hexdigest()
    db = sqlite3.connect(sl_store)
    db.execute("INSERT INTO tools (name, version, target, digest, size, chunks, file, source, smoke, provenance, env, encoding, stored_size)"
               " VALUES ('azlin-tools-list', ?, 'list', ?, ?, 1, 'l', '', '', '{}', NULL, 'identity', ?)", (str(serial), digest, len(text), len(text)))
    db.execute("INSERT INTO chunks VALUES (?, 0, ?)", (digest, text))
    if signed:
        db.execute("INSERT INTO tools (name, version, target, digest, size, chunks, file, source, smoke, provenance, env, encoding, stored_size)"
                   " VALUES ('azlin-tools-list', ?, 'list.sig', 'sha384:00', 1, 1, 'l', '', '', '{}', NULL, 'identity', 1)", (str(serial),))
    db.commit()
    db.close()
put_list(9, rk_tool_two)
put_list(10, rk_tool_one)  # the newest by number, not by text
put_list(11, rk_tool_two, signed=False)  # an upload that stopped before the signature: no node is served this list
(RK / "files" / "t-1.wasm").write_bytes(rk_tool_two)
(RK / "ingest.json").write_text(json.dumps({"tools": [{**tool, "name": "t", "version": "1", "file": "files/t-1.wasm", "sha256": hashlib.sha256(rk_tool_two).hexdigest()}]}))
run("--dry-run", "--list", str(RK / "list.json"), str(RK), env={"AZCI_POLICY": str(identity)})
code, said = result("--list", str(RK / "list.json"), str(RK), env=rk_env)
check(code != 0 and "names other bytes for: t 1" in said and len(rk_chunks(rk_tool_one)) > 0 and rk_chunks(rk_tool_two) == [], "other bytes for a signed tool are refused and nothing is sent")
check("have t 1" in rk_upload([("t", "1", rk_tool_one)], []), "the same bytes as the signed ones go through")
check("sent t 2" in rk_upload([("t", "2", rk_tool_two)], []), "a new version goes through")

# a build for tests carries a mark
marked = b"\x7fELF" + b"x" * 1000 + b"AZLIN-BUILD-MARKER:trial:why" + b"\0" * 9
(RK / "files" / "t-1.wasm").write_bytes(marked)
(RK / "ingest.json").write_text(json.dumps({"tools": [{**tool, "name": "t", "version": "1", "file": "files/t-1.wasm", "sha256": hashlib.sha256(marked).hexdigest()}]}))
code, said = result("--dry-run", "--list", str(RK / "marked.json"), str(RK), env={"AZCI_POLICY": str(identity)})
check(code != 0 and "t 1: this is a test build (build marker trial)" in said and not (RK / "marked.json").exists(), "a test build comes into no list, so it is never uploaded")
print("upload-test: all passed")
