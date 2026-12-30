#!/usr/bin/env python3
"""upload.py [OUT_DIR]: put the tools that ingest.sh proved into the Turso tools store.
upload.py --migrate: only bring the store's tables up to date, and fill the column env.

OUT_DIR is ingest.sh's output (default <repo>/azci-out). Only tools with "ok": true are sent.
A tool is a row in `tools`. Its bytes are rows in `chunks`, keyed by the digest of the file
("sha384:<hex>"). The tool row is written last, so a tool that is listed is complete.

A package file that is not in OUT_DIR is fetched from its URL in tools.json into memory. So
ingest.json and the built .tar.gz files of a run are enough. Either way the bytes must have
the sha256 that ingest.sh tested. A program of ours that was built for tests or for a trial
carries a mark (scripts/check_no_test_hooks.py) and stops the upload.

Every tool needs a provenance, which goes into the JSON column of that name:
  {"base": {"repo": .., "ref": .., "commit": ..},
   "patches": [{"file": .., "sha384": .., "upstream": <URL or null>, "why": <one line>}]}
An empty list of patches means the tool is the original. NULL in the store means it was not
recorded. Each patch file must be in this repository with that sha384.
A package that a third party published carries a third key, "publisher":
  {"name": .., "registry": <https URL of the version>, "released": <YYYY-MM-DD>, "license": .., "upstream_version": ..,
   "upstream_version_from": "package description" | "program output", "source_url": .., "source_sha256": .., "note": ..}
The first six are required. source_url and source_sha256 go together, and a license that is copyleft (GPL, LGPL, AGPL, MPL, EPL, CDDL, EUPL)
needs them. The package must also have passed its smoke test without network: ingest.json says "offline": true.

The column `env` lists the variables a tool takes a secret from, as a JSON list of names:
  ["GH_TOKEN", "GITHUB_TOKEN"]
AzCI may fill these, and no others, from the secret store attached to a run. An empty list
means the tool takes none. NULL means not recorded. The lists come from "env" in tools.json.

The bytes of a row are stored as they are (encoding "identity") or packed ("zstd": one zstd
frame with a window of at most 2^27; "azc1": the AZC1 container of libs/compress). The digest
of a row is always the sha384 of the PLAIN bytes, whatever the encoding. The chunks hold the
stored bytes. The chunk key of an identity row is its digest. The chunk key of a packed row is
"<encoding>:<digest>". So a row is repacked by writing the new chunks first and then updating
the row, in one statement: a reader never sees half of each form. store-encoding.json says
which encoding each kind of object gets (the numbers behind it: the learnings note, 25.8).
An object whose bytes another row holds already is written as a row only: an artifact that gets
the key of a new patch set keeps its chunks, and nothing is sent again or packed again. A row that
other bytes replace takes its chunks with it, when no other row has them: the order is the new
chunks, then the row, then the old chunks, so a reader never misses a chunk of the row it reads.

An artifact (the output of `wasmer compile`) is a row in `artifacts`. Its key is the module
(sha384 of the plain wasm), the Wasmer version, the patch set, the compiler, its settings, the
target and the CPU baseline. A node uses it only when every part matches. OUT_DIR/artifacts.json
lists the artifacts of a run (see artifact-llvm.sh).

  upload.py --list FILE [OUT_DIR]  send what ingest.sh proved (and the artifacts of artifacts.json), and only what the list names: FILE is the list that
                               `--dry-run --list FILE` wrote and the owner read. Every digest and size is compared with it before the first byte goes, and again
                               when each object is sent. An object that is not in the list, one that is missing, and one with another digest or size stop the upload.
                               Without --list an upload is refused.
  upload.py --check-list FILE [OUT_DIR]  the same comparison and nothing else: no store, no secrets
  upload.py --migrate          bring the tables up to date
  upload.py --recompress       pack the rows that are stored as they are, as store-encoding.json says
  upload.py --dry-run [--list FILE] [OUT_DIR]  list what would go into the store and the totals; sends nothing. --list writes the list as a file: for
                               every object its key, plain size, sha384 of the plain bytes, stored size and encoding
  upload.py --folder DIR [OUT_DIR]  write the store as a folder instead: DIR/index.json and DIR/blobs/sha384-<hex>, with the same
                               objects, encodings and checks as an upload. AZCI_TOOLS=DIR makes AzCI use it. No database, no network

The encoder is `azci tool pack <file> --encoding azc1|zstd --out <file>` (AZCI_PACK=<path>
names the binary). For "zstd" the program `zstd` is the fallback when there is no azci.

Environment: AZCI_TURSO_URL (libsql:// or https://), AZCI_TURSO_TOKEN. The token is never
printed. AZCI_SQLITE=<file> writes to a local database instead (for tests).
"""
import base64
import hashlib
import json
import os
import pathlib
import re
import shutil
import sqlite3
import subprocess
import sys
import time
import urllib.error
import urllib.request

CHUNK = 512 * 1024
TARGET = "wasm32-wasix"
REPO = pathlib.Path(__file__).resolve().parents[2]
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(REPO / "scripts"))
import check_no_test_hooks  # noqa: E402

PROVENANCE = "provenance TEXT CHECK (provenance IS NULL OR json_valid(provenance))"
ENV = "env TEXT CHECK (env IS NULL OR json_valid(env))"
ENCODING = "encoding TEXT NOT NULL DEFAULT 'identity' CHECK (encoding IN ('identity', 'azc1', 'zstd'))"
STORED_SIZE = "stored_size INTEGER"  # NULL only in a row from before this column; migrate() fills it
ENCODINGS = ("identity", "azc1", "zstd")
VARIABLE = re.compile(r"[A-Za-z_][A-Za-z0-9_]{0,127}")
MOST_VARIABLES = 32  # of one tool
PUBLISHER_REQUIRED = ("name", "registry", "released", "license", "upstream_version", "upstream_version_from")
PUBLISHER_OPTIONAL = ("source_url", "source_sha256", "note")
VERSION_FROM = ("package description", "program output")
COPYLEFT = re.compile(r"(?i)gpl|mpl|epl|cddl|eupl")
LONGEST_LINE = 400  # of one field of the publisher
NOT_UPLOADED = "Nothing is uploaded before the owner's go (open question T2). This is a dry run: no store is contacted."
LIST_FORMAT = 1
SCHEMA = (
    """CREATE TABLE IF NOT EXISTS tools (
        name TEXT NOT NULL, version TEXT NOT NULL, target TEXT NOT NULL DEFAULT 'wasm32-wasix',
        digest TEXT NOT NULL, size INTEGER NOT NULL, chunks INTEGER NOT NULL, file TEXT NOT NULL,
        source TEXT NOT NULL, smoke TEXT NOT NULL, uploaded_at TEXT DEFAULT (datetime('now')),
        """ + PROVENANCE + """,
        """ + ENV + """,
        """ + ENCODING + """,
        """ + STORED_SIZE + """,
        PRIMARY KEY (name, version, target))""",
    """CREATE TABLE IF NOT EXISTS chunks (
        digest TEXT NOT NULL, seq INTEGER NOT NULL, data BLOB NOT NULL,
        PRIMARY KEY (digest, seq))""",
    # The output of `wasmer compile`. The first seven columns are the key: a node takes the
    # row only when all seven are what it runs. digest is the sha384 of the plain artifact.
    """CREATE TABLE IF NOT EXISTS artifacts (
        module TEXT NOT NULL, engine TEXT NOT NULL, patch_set TEXT NOT NULL, compiler TEXT NOT NULL,
        settings TEXT NOT NULL, target TEXT NOT NULL, cpu TEXT NOT NULL,
        digest TEXT NOT NULL, size INTEGER NOT NULL, stored_size INTEGER NOT NULL,
        encoding TEXT NOT NULL DEFAULT 'identity' CHECK (encoding IN ('identity', 'azc1', 'zstd')),
        chunks INTEGER NOT NULL, uploaded_at TEXT DEFAULT (datetime('now')),
        PRIMARY KEY (module, engine, patch_set, compiler, settings, target, cpu))""",
)
ARTIFACT_KEY = ("module", "engine", "patch_set", "compiler", "settings", "target", "cpu")


def canonical_settings(text):
    """The settings of an artifact as the store keeps them: "key=value;key=value", the keys sorted. A list with commas is accepted."""
    pairs = [p.strip() for p in text.replace(",", ";").split(";") if p.strip()]
    for p in pairs:
        if "=" not in p:
            sys.exit(f"artifacts.json: the settings {text!r} hold {p!r}, which is not key=value")
    return ";".join(sorted(pairs))


class Local:
    def __init__(self, path):
        self.db = sqlite3.connect(path)

    def run(self, sql, args=()):
        with self.db:
            return [list(row) for row in self.db.execute(sql, args)]


class Turso:
    """Turso's HTTP API: one statement per POST to /v2/pipeline."""

    def __init__(self, url, token):
        url = url.replace("libsql://", "https://", 1).rstrip("/")
        local = url.startswith(("http://127.0.0.1", "http://localhost"))
        if not (url.startswith("https://") or local):
            sys.exit("AZCI_TURSO_URL must start with libsql:// or https://")
        self.url, self.token = url + "/v2/pipeline", token

    @staticmethod
    def encode(v):
        if v is None:
            return {"type": "null"}
        if isinstance(v, int):
            return {"type": "integer", "value": str(v)}
        if isinstance(v, bytes):
            return {"type": "blob", "base64": base64.b64encode(v).decode()}
        return {"type": "text", "value": str(v)}

    @staticmethod
    def decode(cell):
        if cell["type"] == "null":
            return None
        if cell["type"] == "integer":
            return int(cell["value"])
        if cell["type"] == "blob":
            return base64.b64decode(cell["base64"] + "=" * (-len(cell["base64"]) % 4))
        return cell["value"]

    def run(self, sql, args=()):
        stmt = {"sql": sql, "args": [self.encode(a) for a in args]}
        body = {"requests": [{"type": "execute", "stmt": stmt}, {"type": "close"}]}
        req = urllib.request.Request(
            self.url,
            data=json.dumps(body).encode(),
            headers={"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"},
        )
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                first = json.load(r)["results"][0]
        except urllib.error.HTTPError as e:
            sys.exit(f"Turso answered HTTP {e.code}")
        except urllib.error.URLError as e:
            # the reason can carry the host name: say only what kind of failure it was
            sys.exit(f"Turso is not reachable ({type(e.reason).__name__})")
        if first["type"] != "ok":
            sys.exit(f"Turso refused a statement: {first['error']['message'][:200]}")
        return [[self.decode(c) for c in row] for row in first["response"]["result"]["rows"]]


def contents(t, out):
    """The bytes of a tool: the file in OUT_DIR, else the package at its pinned URL."""
    path = out / t["file"]
    if path.is_file():
        return path.read_bytes()
    spec = tools_spec()
    url = next((p.get("url") for p in spec["tools"] if p["name"] == t["name"]), None)
    if t["source"] != "package" or not url:
        sys.exit(f"{path} is missing")
    request = urllib.request.Request(url, headers={"User-Agent": "azci-upload"})
    with urllib.request.urlopen(request, timeout=300) as r:
        return r.read()


def variables(name):
    """What tools.json says the tool takes secrets from, as JSON text for the column env.
    None when tools.json does not know the tool."""
    spec = tools_spec()
    tool = next((t for t in spec["tools"] if t["name"] == name), None)
    if tool is None:
        return None
    names = tool.get("env", [])
    good = isinstance(names, list) and len(names) <= MOST_VARIABLES
    if not good or not all(isinstance(n, str) and VARIABLE.fullmatch(n) for n in names):
        sys.exit(f"{name}: env in tools.json must be a list of at most {MOST_VARIABLES} variable names")
    return json.dumps(names, separators=(",", ":"))


def migrate(db):
    """Creates the tables, adds the columns that a store from before lacks, and brings the
    column env of every row in line with tools.json."""
    for statement in SCHEMA:
        db.run(statement)
    have = [row[0] for row in db.run("SELECT name FROM pragma_table_info('tools')")]
    for column, definition in (("provenance", PROVENANCE), ("env", ENV), ("encoding", ENCODING), ("stored_size", STORED_SIZE)):
        if column not in have:
            db.run("ALTER TABLE tools ADD COLUMN " + definition)
            rows = db.run("SELECT COUNT(*) FROM tools")[0][0]
            print(f"migrated: added tools.{column}; {rows} rows kept")
    db.run("UPDATE tools SET stored_size = size WHERE stored_size IS NULL")
    for name, env in db.run("SELECT DISTINCT name, env FROM tools ORDER BY name"):
        wanted = variables(name)
        if wanted is not None and wanted != env:
            db.run("UPDATE tools SET env = ? WHERE name = ?", (wanted, name))
            print(f"env of {name}: {wanted}")
    print("the store is up to date")


def policy():
    """store-encoding.json: the encoding of each kind of object. A kind that is not named gets
    "identity" (the bytes as they are)."""
    path = pathlib.Path(os.environ.get("AZCI_POLICY") or HERE / "store-encoding.json")
    if not path.is_file() and not os.environ.get("AZCI_POLICY"):
        return {"default": "identity", "kinds": {}}
    if not path.is_file():
        sys.exit(f"AZCI_POLICY: {path} is missing")
    spec = json.loads(path.read_text())
    for choice in [spec.get("default", "identity"), *spec.get("kinds", {}).values()]:
        if choice not in ENCODINGS:
            sys.exit(f"store-encoding.json: {choice!r} is not one of {ENCODINGS}")
    return spec


def kind_of(name, source, file):
    """The kind of a tool for the policy: 'webc' (a Wasmer package), 'wasm' (a module),
    'engine' (the Wasmer binary), 'archive' (anything else, e.g. a tar)."""
    if name == "wasmer":
        return "engine"
    f = str(file)
    for kind, ends in (("webc", (".webc",)), ("wasm", (".wasm",)), ("archive", (".tar", ".tar.gz", ".tgz", ".zip"))):
        if f.endswith(ends):
            return kind
    return "wasm" if source in ("package", "built") else "archive"


def chunk_key(encoding, digest):
    """The key of the chunk rows of a blob: the digest of its plain bytes for identity, else
    '<encoding>:<digest>'. One digest therefore never has two meanings, and a repack is one UPDATE."""
    return digest if encoding == "identity" else f"{encoding}:{digest}"


def pack(data, encoding, work):
    """The stored bytes of data. The encoder is `azci tool pack` (AZCI_PACK names the binary);
    for zstd the program zstd is the fallback. work is a folder for the two files it needs."""
    if encoding == "identity":
        return data
    work.mkdir(parents=True, exist_ok=True)
    plain, stored = work / "plain.bin", work / "stored.bin"
    plain.write_bytes(data)
    stored.unlink(missing_ok=True)
    pack_cmd = os.environ.get("AZCI_PACK") or shutil.which("azci")
    if pack_cmd:
        run = subprocess.run([pack_cmd, "tool", "pack", str(plain), "--encoding", encoding, "--out", str(stored)],
                             capture_output=True, text=True)
        if run.returncode != 0:
            sys.exit(f"azci tool pack failed: {run.stderr.strip()[:300]}")
        said = run.stdout.strip().split()
        if "sha384:" + hashlib.sha384(data).hexdigest() not in said:
            sys.exit("azci tool pack printed another plain sha384 than the one of the bytes sent")
    elif encoding == "zstd" and shutil.which("zstd"):
        # one frame, window 2^27 (the client's decoder takes that without a flag)
        run = subprocess.run(["zstd", "-q", "-19", "-T0", "--long=27", "-f", "-o", str(stored), str(plain)],
                             capture_output=True, text=True)
        if run.returncode != 0:
            sys.exit(f"zstd failed: {run.stderr.strip()[:300]}")
    else:
        sys.exit(f"no encoder for {encoding}: set AZCI_PACK to the azci binary (azci tool pack)")
    out = stored.read_bytes()
    plain.unlink()
    stored.unlink()
    return out


def put(db, key, data):
    """Writes data as chunk rows under key, then checks what the store holds."""
    parts = [data[i : i + CHUNK] for i in range(0, len(data), CHUNK)]
    for seq, part in enumerate(parts):
        db.run("INSERT OR REPLACE INTO chunks (digest, seq, data) VALUES (?, ?, ?)", (key, seq, part))
    # an upload that stopped, packed by another encoder, may have left more parts than these
    db.run("DELETE FROM chunks WHERE digest = ? AND seq >= ?", (key, len(parts)))
    count, size = db.run("SELECT COUNT(*), SUM(LENGTH(data)) FROM chunks WHERE digest = ?", (key,))[0]
    if (count, size) != (len(parts), len(data)):
        sys.exit(f"{key[:40]}: the store holds {count} chunks / {size} bytes, sent {len(parts)} / {len(data)}")
    return len(parts)


def fits(wanted, stored):
    """Whether chunks of this encoding serve an object of that policy. One that is to stay as it is (a file of the install source, which the
    Worker sends as it is stored) takes no packed chunks. One that is to be packed takes both: less than 5 percent gain is stored plain."""
    return wanted != "identity" or stored == "identity"


def stored_already(db, digest, wanted):
    """(encoding, stored size, chunk count) of a row that holds these plain bytes already, when all its chunk rows are there and its encoding
    fits the wanted one; else None."""
    for table in ("tools", "artifacts"):
        for encoding, stored_size, chunks in db.run(f"SELECT encoding, stored_size, chunks FROM {table} WHERE digest = ?", (digest,)):
            if not fits(wanted, encoding):
                continue
            count, size = db.run("SELECT COUNT(*), COALESCE(SUM(LENGTH(data)), 0) FROM chunks WHERE digest = ?", (chunk_key(encoding, digest),))[0]
            if (count, size) == (chunks, stored_size):
                return encoding, stored_size, chunks
    return None


def drop_if_unused(db, digest, encoding):
    """Deletes the chunk rows of these bytes in this encoding when no row of tools or artifacts holds them any more. Returns how many chunk rows went."""
    used = db.run("SELECT (SELECT COUNT(*) FROM tools WHERE digest = ?1 AND encoding = ?2)"
                  " + (SELECT COUNT(*) FROM artifacts WHERE digest = ?1 AND encoding = ?2)", (digest, encoding))[0][0]
    if used:
        return 0
    key = chunk_key(encoding, digest)
    count = db.run("SELECT COUNT(*) FROM chunks WHERE digest = ?", (key,))[0][0]
    db.run("DELETE FROM chunks WHERE digest = ?", (key,))
    return count


def publisher_refusal(pub):
    """Why the publisher block of a provenance is not good, or None."""
    if not isinstance(pub, dict):
        return "it must be an object"
    missing = [k for k in PUBLISHER_REQUIRED if k not in pub]
    if missing:
        return f"it lacks {', '.join(missing)}"
    unknown = sorted(set(pub) - set(PUBLISHER_REQUIRED) - set(PUBLISHER_OPTIONAL))
    if unknown:
        return f"it has a key that is not known: {', '.join(unknown)}"
    for key, value in pub.items():
        if not isinstance(value, str) or not value or "\n" in value or len(value) > LONGEST_LINE:
            return f"{key} must be one line of text, at most {LONGEST_LINE} characters"
    if not pub["registry"].startswith("https://"):
        return "registry must be an https URL"
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", pub["released"]):
        return "released must be a date, YYYY-MM-DD"
    if pub["upstream_version_from"] not in VERSION_FROM:
        return f"upstream_version_from must be one of: {', '.join(VERSION_FROM)}"
    if ("source_url" in pub) != ("source_sha256" in pub):
        return "source_url and source_sha256 go together"
    if "source_url" in pub:
        if not pub["source_url"].startswith("https://"):
            return "source_url must be an https URL"
        if not re.fullmatch(r"[0-9a-f]{64}", pub["source_sha256"]):
            return "source_sha256 must be 64 lower-case hex characters"
    elif COPYLEFT.search(pub["license"]):
        return f"the license {pub['license']} is copyleft, so the row needs source_url and source_sha256"
    return None


def provenance(t, label):
    """The tool's provenance as JSON text. Stops the upload when it is missing or not true."""

    def refuse(why):
        sys.exit(f"{label}: {why}. Nothing was uploaded.")

    p = t.get("provenance")
    if not isinstance(p, dict) or not {"base", "patches"} <= set(p) <= {"base", "patches", "publisher", "crate_patches", "added"}:
        refuse("no provenance with base and patches (make ingest.json with the current ingest.sh)")
    if "publisher" in p:
        publisher_problem = publisher_refusal(p["publisher"])
        if publisher_problem:
            refuse(f"provenance.publisher: {publisher_problem}")
        if t.get("offline") is not True:
            refuse("a package of a third party must pass its smoke test without network, and ingest.json does not say \"offline\": true "
                   "(ingest.sh needs `sudo -n unshare -n`, which a runner of GitHub has)")
    base = p["base"]
    # perl_tree: ingest.sh records the perl-cross release unpacked over the perl release as base.overlay, with the same three keys
    plain = lambda b: isinstance(b, dict) and set(b) == {"repo", "ref", "commit"} and bool(b["repo"] and b["ref"])
    if not isinstance(base, dict) or not plain({k: v for k, v in base.items() if k != "overlay"}) or ("overlay" in base and not plain(base["overlay"])):
        refuse("provenance.base needs repo, ref and commit (commit may be null), and an overlay the same three")
    if not isinstance(p["patches"], list):
        refuse("provenance.patches must be a list; an empty one means the original")
    crates = p.get("crate_patches", [])  # a cargo row: crates.io crates of its Cargo.lock that ingest.sh patched (one crate and version each)
    if not isinstance(crates, list) or "crate_patches" in p and not crates:
        refuse("provenance.crate_patches must be a non-empty list when it is there")
    for patch in crates:
        if not isinstance(patch, dict) or set(patch) != {"crate", "version", "file", "sha384", "upstream", "why"} or not patch["crate"] or not patch["version"]:
            refuse("a crate patch needs crate, version, file, sha384, upstream and why")
    for patch in p["patches"] + [{k: v for k, v in c.items() if k not in ("crate", "version")} for c in crates]:
        if not isinstance(patch, dict) or set(patch) != {"file", "sha384", "upstream", "why"}:
            refuse("a patch needs file, sha384, upstream and why")
        if patch["upstream"] is not None and not (isinstance(patch["upstream"], str) and patch["upstream"] != ""):
            refuse(f"{patch['file']}: upstream must be a non-empty URL or null")
        if not patch["why"] or "\n" in patch["why"]:
            refuse(f"{patch['file']}: why must be one line")
        file = REPO / patch["file"]
        if not file.resolve().is_relative_to(REPO.resolve()) or not file.is_file():
            refuse(f"{patch['file']} is not in this repository")
        if hashlib.sha384(file.read_bytes()).hexdigest() != patch["sha384"]:
            refuse(f"{patch['file']} is not the patch that was applied (its sha384 differs)")
    added = p.get("added", [])  # files of this repository that ingest.sh put into a package made from an archive
    if not isinstance(added, list) or "added" in p and not added:
        refuse("provenance.added must be a non-empty list when it is there")
    for entry in added:
        if not isinstance(entry, dict) or set(entry) != {"file", "sha384", "to", "why"} or not all(isinstance(v, str) for v in entry.values()):
            refuse("an added file needs file, sha384, to and why")
        if any(not entry[k] or "\n" in entry[k] for k in ("to", "why")):
            refuse(f"{entry['file']}: to and why must be one line")
        file = REPO / entry["file"]
        if not file.resolve().is_relative_to(REPO.resolve()) or not file.is_file():
            refuse(f"{entry['file']} is not in this repository")
        if hashlib.sha384(file.read_bytes()).hexdigest() != entry["sha384"]:
            refuse(f"{entry['file']} is not the file that was added (its sha384 differs)")
    return json.dumps(p, sort_keys=True, separators=(",", ":"))


def conformance_refusal(t, out):
    """Why the exit status of this tool is not proven, or None. The record is conformance.json beside ingest.json, written by conformance/run.py: a tool
    that turns a failure into a success must not reach a node, and a smoke test cannot see it (the Go and the bash of the first store passed theirs)."""
    wasm, engine = target_of(t).startswith(TARGET), t["name"] == "wasmer"
    if (not wasm and not engine) or t["name"].startswith("wasix-sysroot-"):
        return None  # a program of a release, a signed text, a sysroot
    target = target_of(t)
    other = engine and target != "x86_64-unknown-linux-gnu"  # the platform of the suite; an engine for another one has a record of its own
    file = out / (f"conformance-{target}.json" if other else "conformance.json")
    if other and not file.is_file():
        pin = engine_pin(target)
        if pin is None:
            return None  # check_engine refuses it
        if pin.get("untried"):
            print(f"NOT TRIED: {t['name']} {t['version']} ({target}): {pin['untried']}")
            return None
        return f"there is no {file}, and its pin in tools.json does not say why nobody could run the suite (untried)"
    if not file.is_file():
        return f"there is no {file}: run libs/azci-tools/conformance/run.py --files DIR --out {file}"
    record = json.loads(file.read_text())
    digest = "sha384:" + hashlib.sha384((out / t["file"]).read_bytes()).hexdigest()
    if engine:
        counts = record.get("counts", {})
        if record.get("engine_sha384") != digest or not record.get("complete") or {"FALSE PASS", "NOT RUN", "GAP CHANGED"} & set(counts) or not counts.get("ok"):
            return "the conformance suite has no complete run without a false pass on this engine file"
        return None
    if not record.get("all_cases_of_a_tool"):
        return "the conformance suite ran single cases only: run every case of the tool (--tool, not --case)"
    row = record["tools"].get(t["name"])
    if row is None:
        return f"the conformance suite has no case for it: add one to conformance/cases.json (what must fail, and with which code) and one that must succeed"
    if row["sha384"] != digest:
        return "the conformance suite ran with another file of this tool"
    pin = engine_pin("x86_64-unknown-linux-gnu") or {}
    if "-e" in target.removeprefix(TARGET) and record.get("engine_sha384") != f"sha384:{pin.get('sha384')}":
        return "the conformance suite ran with another engine than the pinned one, and the row says that it needs that"
    if not row["proven"]:
        return f"the conformance suite does not prove it: {json.dumps(row['cases'])[:300]}"
    return None


def check_conformance(items, out):
    """Stops before anything is sent when a tool or an engine is not proven to keep a failure a failure."""
    refused = [(label, why) for table, label, t, *_ in items if table == "tools" and (why := conformance_refusal(t, out))]
    if refused:
        sys.exit("\n".join(f"{label}: {why}" for label, why in refused) + "\nNothing was uploaded.")


def planned(out):
    """Every object of OUT_DIR as (label, row for tools or artifacts, plain bytes loader, kind, encoding).
    Stops before anything is sent when a tool has no true provenance."""
    spec = policy()
    items = []
    ingest = json.loads((out / "ingest.json").read_text())
    if (ingest.get("engine") or {}).get("engine") == "trial":  # engine_pin.py: AZCI_ENGINE_TRIAL=1 let another engine build and try these tools
        sys.exit("ingest.json: these tools were made and tried with a trial engine, not with the one that tools.json pins. Run ingest.sh without WASMER. Nothing was uploaded.")
    for s in ingest.get("skipped", []):
        print(f"skip {s['name']} {s['version']}: {s['why']}")
    for t in ingest["tools"]:
        t["version"] = store_version(t)
        label = f"{t['name']} {t['version']}"
        if not t["ok"]:
            print(f"skip {label}: its smoke test did not pass")
            continue
        kind = kind_of(t["name"], t["source"], t["file"])
        items.append(("tools", label, t, (provenance(t, label), variables(t["name"])), kind,
                      spec["kinds"].get(kind, spec["default"])))
    listing = out / "artifacts.json"
    if listing.is_file():
        for a in json.loads(listing.read_text())["artifacts"]:
            missing = [k for k in ARTIFACT_KEY if not a.get(k)]
            if missing:
                sys.exit(f"artifacts.json: an artifact lacks {missing}")
            a["settings"] = canonical_settings(a["settings"])
            label = f"artifact {a['module'][7:19]} {a['compiler']} {a['target']} {a['cpu']}"
            items.append(("artifacts", label, a, None, "artifact", spec["kinds"].get("artifact", spec["default"])))
    return items


def tools_spec():
    """tools.json (AZCI_TOOLS_JSON names another file, for the tests)."""
    return json.loads(pathlib.Path(os.environ.get("AZCI_TOOLS_JSON") or HERE / "tools.json").read_text())


def patch_set_of(spec):
    """The patch set of the wasmer row: sha384 of the sha384 of each patch, one per line, in order (the key that store-join.py gives the artifacts)."""
    row = next((p for p in spec["tools"] if p["name"] == "wasmer"), {})
    return "sha384:" + hashlib.sha384("".join(p["sha384"] + "\n" for p in row.get("patches", [])).encode()).hexdigest()


def target_of(t):
    """The target of a tool in the store: that of the machine for a native program, else the guest. A row that says "needs_engine" (7.6.0-p64) was proven
    with that engine and needs it: wasm32-wasix-e64. An azci with an older engine does not know such a target and goes on with the build it has."""
    if t.get("target", TARGET) != TARGET:
        return t["target"]
    same = lambda p: p["name"] == t["name"] and t.get("version") in (p.get("version"), f"{p.get('version')}-r{p.get('revision')}")
    row = next(filter(same, tools_spec()["tools"]), {})
    return f"{TARGET}-e{row['needs_engine'].rsplit('-p', 1)[1]}" if row.get("needs_engine") else TARGET


def engine_pin(target):
    """What tools.json pins for the engine of a target (engines), or None."""
    return next((p for p in tools_spec()["tools"] if p["name"] == "wasmer"), {}).get("engines", {}).get(target)


def store_version(t):
    """The version of a tool in the store. The engine has one for each set of patches (engines.<target>.store_version of tools.json), and says 7.6.0 of
    itself in all of them: an azci from before asks for the version it knows and still finds the file that it pins. Another tool that is built again
    from the same source (a new libc under it) has a "revision", and its version ends with -r<revision>: a signed version never gets other bytes."""
    if t["name"] != "wasmer":
        row = next((p for p in tools_spec()["tools"] if p["name"] == t["name"] and p.get("version") == t["version"]), {})
        return f"{t['version']}-r{row['revision']}" if "revision" in row else t["version"]
    if t.get("source") != "build":
        return t["version"]
    return (engine_pin(target_of(t)) or {}).get("store_version", t["version"])


def check_engine(t, data):
    """The patched Wasmer is the one engine that is built, tested by the regress suite and then stored. tools.json pins the sha384 of the engine of
    each target ("engines"). Bytes of another build are not stored: the store would hold an engine that no regress run has seen."""
    if t["name"] != "wasmer" or t["source"] != "build":
        return
    target = target_of(t)
    spec = tools_spec()
    pinned = engine_pin(target)
    if pinned is None:
        sys.exit(f"wasmer {t['version']} for {target}: tools.json pins no engine for this target (engines). Nothing was uploaded.")
    now = patch_set_of(spec)
    if pinned.get("patch_set") != now:
        sys.exit(f"wasmer {t['version']} for {target}: the pin is for the patch set {str(pinned.get('patch_set'))[:19]}..., the patches of tools.json give {now[:19]}... now. "
                 "Build the engine from the current patch files, run the regress suite on it and pin it. Nothing was uploaded.")
    got = hashlib.sha384(data).hexdigest()
    if got != pinned["sha384"]:
        sys.exit(f"wasmer {t['version']} for {target}: the engine has sha384 {got[:16]}..., tools.json pins {pinned['sha384'][:16]}... "
                 f"(built in run {pinned['built_in_run']}, regress run {pinned['regress_run']}). This is not the engine that was tested. Nothing was uploaded.")


def plain_bytes(kind_table, t, out):
    if kind_table == "tools":
        data = contents(t, out)
        if hashlib.sha256(data).hexdigest() != t["sha256"]:
            sys.exit(f"{t['name']} {t['version']}: these are not the bytes that were tested (sha256 differs)")
        marks = check_no_test_hooks.markers_of(data)
        if marks:
            sys.exit(f"{t['name']} {t['version']}: this is a test build ({check_no_test_hooks.named(marks)}). Nothing was uploaded.")
        check_engine(t, data)
        return data
    return (out / t["file"]).read_bytes()


def object_key(table, t):
    """The key of an object as the store has it, as a list of words: tools (name, version, target) or an artifact (the seven columns of its key)."""
    if table == "artifacts":
        return ["artifacts", *[t[k] for k in ARTIFACT_KEY]]
    return ["tools", t["name"], t["version"], target_of(t)]


def dry_run(out, list_file=None):
    """What would go into the store: one line per object, the totals, and nothing sent. With list_file the same list is written as a file (see check_list)."""
    print(NOT_UPLOADED)
    items = planned(out)
    check_conformance(items, out)
    work = out / "pack-work"
    total_plain = total_stored = 0
    sizes = {}
    objects = []
    print(f"{'table':9} {'name / key':58} {'target':22} {'plain':>12} {'stored':>12} {'encoding':8} digest")
    for table, label, t, _extra, _kind, encoding in items:
        data = plain_bytes(table, t, out)
        digest = "sha384:" + hashlib.sha384(data).hexdigest()
        if digest in sizes:
            stored, encoding = sizes[digest]
        else:
            stored = len(pack(data, encoding, work))
            if encoding != "identity" and stored >= len(data) * 0.95:
                encoding, stored = "identity", len(data)  # does not compress: stored as it is
            sizes[digest] = (stored, encoding)
            total_plain += len(data)
            total_stored += stored
        target = target_of(t) if table == "tools" else t["target"]
        key = label if table == "tools" else "/".join(t[k][:19] if k in ("module", "patch_set") else t[k] for k in ARTIFACT_KEY)
        print(f"{table:9} {key[:58]:58} {target:22} {len(data):12d} {stored:12d} {encoding:8} {digest[:26]}")
        objects.append({"key": object_key(table, t), "label": label, "target": target, "size": len(data), "digest": digest, "stored": stored, "encoding": encoding})
    chunks = sum(-(-n // CHUNK) for n, _ in sizes.values())
    print(f"{len(items)} objects, {len(sizes)} different; plain {total_plain} bytes, stored {total_stored} bytes "
          f"({100 * total_stored / max(total_plain, 1):.1f} percent), {chunks} chunk rows of {CHUNK // 1024} KiB")
    if list_file:
        text = json.dumps({"format": LIST_FORMAT, "plain_bytes": total_plain, "stored_bytes": total_stored, "objects": objects}, indent=1, sort_keys=True) + "\n"
        pathlib.Path(list_file).write_text(text)
        print(f"list file {list_file}: {len(objects)} objects, sha256 {hashlib.sha256(text.encode()).hexdigest()}")
    print(NOT_UPLOADED)


def read_list(path):
    """The list of a dry run as {key: object}. A file that is not a list, or that names one object twice, stops."""
    try:
        spec = json.loads(pathlib.Path(path).read_text())
    except (OSError, ValueError) as e:
        sys.exit(f"{path}: the list of the dry run cannot be read ({e}). Nothing was uploaded.")
    if not isinstance(spec, dict) or spec.get("format") != LIST_FORMAT or not isinstance(spec.get("objects"), list):
        sys.exit(f"{path} is not a list of format {LIST_FORMAT}. Nothing was uploaded.")
    wanted = {}
    for o in spec["objects"]:
        if not isinstance(o, dict) or not isinstance(o.get("key"), list) or not isinstance(o.get("digest"), str) or not isinstance(o.get("size"), int):
            sys.exit(f"{path}: an object of the list has no key, digest and size. Nothing was uploaded.")
        key = tuple(o["key"])
        if key in wanted:
            sys.exit(f"{path}: {o.get('label', key)} is in the list twice. Nothing was uploaded.")
        wanted[key] = o
    return wanted


def check_list(items, out, list_file):
    """Compares the objects of OUT_DIR with the list that the owner read. Every difference is printed (the first 40), and any difference stops with
    nothing sent: an object that is not in the list, one that is in the list and not in OUT_DIR, one with another digest and one with another size.
    Returns {key: (digest, size)} of the objects, to check them again when each one is sent."""
    wanted = read_list(list_file)
    seen, problems = {}, []
    for table, label, t, _extra, _kind, _encoding in items:
        key = tuple(object_key(table, t))
        data = plain_bytes(table, t, out)
        digest = "sha384:" + hashlib.sha384(data).hexdigest()
        seen[key] = (digest, len(data))
        o = wanted.get(key)
        if o is None:
            problems.append(f"{label}: this object is not in the list")
            continue
        if o["digest"] != digest:
            problems.append(f"{label}: its sha384 is {digest[:26]}..., the list has {o['digest'][:26]}...")
        if o["size"] != len(data):
            problems.append(f"{label}: it has {len(data)} bytes, the list has {o['size']}")
    for key, o in wanted.items():
        if key not in seen:
            problems.append(f"{o.get('label', key)}: it is in the list and not in the files")
    if problems:
        print("\n".join("  " + line for line in problems[:40]) + (f"\n  ... and {len(problems) - 40} more" if len(problems) > 40 else ""))
        sys.exit(f"The files are not the list that was read: {len(problems)} difference{'s' if len(problems) != 1 else ''}. Nothing was uploaded.")
    return seen


def export_folder(out, folder):
    """The store as a folder of files: blobs/sha384-<hex> (the stored bytes of each object, named by the digest of the plain bytes) and index.json.
    The layout is the one AzCI reads as a store of its own (AZCI_TOOLS=<folder>) and `azci tool replicate` writes. The blobs come first, the index last,
    so a folder that has an index is complete."""
    items = planned(out)  # all are checked before one is written
    check_conformance(items, out)
    blobs = folder / "blobs"
    blobs.mkdir(parents=True, exist_ok=True)
    work = out / "pack-work"
    now = time.strftime("%Y-%m-%d %H:%M:%S", time.gmtime())
    tools, artifacts, written = [], [], {}
    for table, label, t, extra, kind, encoding in items:
        data = plain_bytes(table, t, out)
        digest = "sha384:" + hashlib.sha384(data).hexdigest()
        if digest not in written:
            stored = pack(data, encoding, work)
            if encoding != "identity" and len(stored) >= len(data) * 0.95:
                encoding, stored = "identity", data  # less than 5 percent gain: the bytes as they are
            (blobs / ("sha384-" + digest[7:])).write_bytes(stored)
            written[digest] = (encoding, len(stored), -(-len(stored) // CHUNK))
            print(f"wrote {label}: {len(data)} bytes as {len(stored)} ({encoding})", flush=True)
        encoding, stored_size, chunks = written[digest]
        if table == "artifacts":
            row = {k: t[k] for k in ARTIFACT_KEY}
            row.update(digest=digest, size=len(data), stored_size=stored_size, encoding=encoding, chunks=chunks, uploaded_at=now)
            artifacts.append(row)
        else:
            origin, env = extra
            row = {"name": t["name"], "version": t["version"], "target": target_of(t), "digest": digest, "size": len(data),
                                  "chunks": chunks, "file": pathlib.Path(t["file"]).name, "source": t["source"], "smoke": t["smoke"], "uploaded_at": now,
                                  "provenance": origin, "env": env, "encoding": encoding, "stored_size": stored_size}
            tools.append(row)
    tools.sort(key=lambda r: (r["name"], r["version"], r["target"]))
    artifacts.sort(key=lambda r: tuple(r[k] for k in ARTIFACT_KEY))
    index = {"format": 1, "tools": tools, "tables": {"artifacts": {"schema": None, "rows": artifacts}}}
    part = folder / "index.json.part"
    part.write_text(json.dumps(index, indent=1) + "\n")
    part.replace(folder / "index.json")
    total = sum(n for _, n, _ in written.values())
    ingest = json.loads((out / "ingest.json").read_text())
    left = [t["name"] for t in ingest.get("skipped", [])] + [t["name"] for t in ingest["tools"] if not t["ok"]]
    print(f"folder {folder}: {len(tools)} tools, {len(artifacts)} artifacts, {len(written)} blobs, {total} bytes stored" + (f". NOT in it: {', '.join(sorted(left))} (see `skip` above)" if left else ""))


def signed_digests(db):
    """{object key: digest} of the tools list that the Worker serves: the highest serial that has a text and a signature. Empty when there is none."""
    signatures = {r[0] for r in db.run("SELECT version FROM tools WHERE name = 'azlin-tools-list' AND target = 'list.sig'")}
    held = [r for r in db.run("SELECT version, digest, encoding, chunks FROM tools WHERE name = 'azlin-tools-list' AND target = 'list'") if r[0].isdigit() and r[0] in signatures]
    if not held:
        return {}
    _, digest, encoding, chunks = max(held, key=lambda r: int(r[0]))
    if encoding != "identity":
        sys.exit(f"the signed tools list of the store is packed ({encoding}), and this script reads it as it is. Nothing was uploaded.")
    signed = {}
    for line in stored_bytes(db, digest, encoding, chunks).decode().splitlines():
        words = line.split(" ")
        if words[0] == "tool" and len(words) >= 5:
            signed[("tools", *words[1:4])] = words[4]
        elif words[0] == "module" and len(words) == 2 + len(ARTIFACT_KEY):
            signed[("artifacts", *words[1:-1])] = words[-1]
    return signed


def upload(db, out, list_file):
    items = planned(out)  # all are checked before one is sent
    check_conformance(items, out)
    expected = check_list(items, out, list_file)  # every digest and size, before the first byte
    migrate(db)
    # A node takes only the bytes that the signed list names. Other bytes under the same key would stop that tool on every node until the next list.
    signed = signed_digests(db)
    changed = [label for table, label, t, *_ in items
               if signed.get(tuple(object_key(table, t)), expected[tuple(object_key(table, t))][0]) != expected[tuple(object_key(table, t))][0]]
    if changed:
        sys.exit(f"The signed tools list names other bytes for: {', '.join(changed)}. Give the new build a new version. Nothing was uploaded.")
    work = out / "pack-work"
    for table, label, t, extra, kind, encoding in items:
        data = plain_bytes(table, t, out)
        digest = "sha384:" + hashlib.sha384(data).hexdigest()
        if expected[tuple(object_key(table, t))] != (digest, len(data)):
            sys.exit(f"{label}: the bytes changed after the list was checked. Stopped.")
        if table == "artifacts":
            where = " WHERE " + " AND ".join(f"{k} = ?" for k in ARTIFACT_KEY)
            key = tuple(t[k] for k in ARTIFACT_KEY)
            if db.run("SELECT 1 FROM artifacts" + where + " AND digest = ?", (*key, digest)):
                print(f"have {label}")
                continue
        else:
            origin, env = extra
            key = (t["name"], t["version"], target_of(t))
            where = " WHERE name = ? AND version = ? AND target = ?"
            have = db.run("SELECT provenance, encoding FROM tools" + where + " AND digest = ?", (*key, digest))
            if have and fits(encoding, have[0][1]):
                if have[0][0] == origin:
                    print(f"have {label}")
                else:
                    db.run("UPDATE tools SET provenance = ?" + where, (origin, *key))
                    print(f"have {label}: recorded its provenance")
                continue
        replaced = db.run(f"SELECT digest, encoding FROM {table}" + where, key)  # the row that this one takes the place of, if any
        held = stored_already(db, digest, encoding)
        if held:  # another row has these bytes: the row alone is written (an artifact of a new patch set, the same module)
            encoding, stored_size, count = held
            note = f"row only, the {count} chunks are stored ({encoding})"
        else:
            stored = pack(data, encoding, work)
            if encoding != "identity" and len(stored) >= len(data) * 0.95:
                encoding, stored = "identity", data  # less than 5 percent gain: the bytes as they are
            count, stored_size = put(db, chunk_key(encoding, digest), stored), len(stored)
            note = f"{len(data)} bytes as {stored_size} ({encoding}) in {count} chunks"
        if table == "artifacts":
            db.run(
                "INSERT OR REPLACE INTO artifacts (module, engine, patch_set, compiler, settings, target, cpu,"
                " digest, size, stored_size, encoding, chunks) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                (*key, digest, len(data), stored_size, encoding, count),
            )
        else:
            db.run(
                "INSERT OR REPLACE INTO tools (name, version, target, digest, size, chunks, file, source, smoke,"
                " provenance, env, encoding, stored_size) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                (*key, digest, len(data), count, pathlib.Path(t["file"]).name, t["source"], t["smoke"], origin, env,
                 encoding, stored_size),
            )
        gone = sum(drop_if_unused(db, d, e) for d, e in replaced if (d, e) != (digest, encoding))  # the old bytes, after the row
        print(f"{'row' if held else 'sent'} {label}: {note}" + (f"; {gone} chunks of the replaced bytes are deleted" if gone else ""), flush=True)


def stored_bytes(db, digest, encoding, chunks):
    """The chunks of a row, joined."""
    rows = db.run("SELECT data FROM chunks WHERE digest = ? ORDER BY seq", (chunk_key(encoding, digest),))
    if len(rows) != chunks:
        sys.exit(f"{digest[:26]}: the store has {len(rows)} chunk rows, the row says {chunks}")
    return b"".join(r[0] for r in rows)


def recompress(db, out):
    """Packs the rows that hold their bytes as they are, as store-encoding.json says. Per row:
    the new chunks first, then one UPDATE of the row, then the old chunks (when no other row
    still uses them)."""
    migrate(db)
    spec = policy()
    work = out / "pack-work"
    for table in ("tools", "artifacts"):
        if table == "tools":
            sql = "SELECT name, version, target, digest, size, chunks, file, source FROM tools WHERE encoding = 'identity'"
        else:
            sql = "SELECT module, engine, patch_set, compiler, settings, target, cpu, digest, size, chunks FROM artifacts WHERE encoding = 'identity'"
        for row in db.run(sql):
            if table == "tools":
                name, version, target, digest, size, count, file, source = row
                label, kind = f"{name} {version}", kind_of(name, source, file)
                where, key = " WHERE name = ? AND version = ? AND target = ?", (name, version, target)
            else:
                key, (digest, size, count) = tuple(row[:7]), row[7:]
                label, kind = f"artifact {key[0][7:19]} {key[3]} {key[5]} {key[6]}", "artifact"
                where = " WHERE " + " AND ".join(f"{k} = ?" for k in ARTIFACT_KEY)
            encoding = spec["kinds"].get(kind, spec["default"])
            if encoding == "identity":
                continue
            data = stored_bytes(db, digest, "identity", count)
            if "sha384:" + hashlib.sha384(data).hexdigest() != digest:
                sys.exit(f"{label}: the chunks do not hold the bytes of its digest")
            stored = pack(data, encoding, work)
            if len(stored) >= len(data) * 0.95:
                print(f"keep {label}: {encoding} saves less than 5 percent")
                continue
            new = put(db, chunk_key(encoding, digest), stored)
            db.run(f"UPDATE {table} SET encoding = ?, stored_size = ?, chunks = ?" + where, (encoding, len(stored), new, *key))
            drop_if_unused(db, digest, "identity")
            print(f"packed {label}: {size} bytes as {len(stored)} ({encoding})", flush=True)
    print("recompressed")


def main():
    args = sys.argv[1:]
    list_file = None
    if "--list" in args:
        i = args.index("--list")
        if i + 1 >= len(args):
            sys.exit(__doc__)
        list_file = args[i + 1]
        del args[i : i + 2]
    if args[:1] == ["--folder"]:
        if list_file or not 2 <= len(args) <= 3:
            sys.exit(__doc__)
        out = pathlib.Path(args[2]) if len(args) == 3 else REPO / "azci-out"
        if not (out / "ingest.json").is_file():
            sys.exit(f"{out}/ingest.json is missing: run ingest.sh first")
        export_folder(out, pathlib.Path(args[1]))
        return
    mode = args.pop(0) if args and args[0] in ("--migrate", "--recompress", "--dry-run", "--check-list") else "upload"
    if mode == "--check-list":
        if not args or list_file:
            sys.exit(__doc__)
        list_file = args.pop(0)
    if len(args) > 1 or (list_file and mode not in ("--dry-run", "--check-list", "upload")):
        sys.exit(__doc__)
    out = pathlib.Path(args[0]) if args else REPO / "azci-out"
    if mode in ("--dry-run", "--check-list"):
        if not (out / "ingest.json").is_file():
            sys.exit(f"{out}/ingest.json is missing: run ingest.sh first")
        if mode == "--check-list":
            seen = check_list(planned(out), out, list_file)
            print(f"the list is the files: {len(seen)} objects, every digest and size is the one of the list")
            return
        dry_run(out, list_file)
        return
    if mode == "upload" and not list_file:
        sys.exit("An upload needs --list <file>: the list of the dry run that the owner read. Nothing was uploaded.")
    local = os.environ.get("AZCI_SQLITE")
    url, token = os.environ.get("AZCI_TURSO_URL"), os.environ.get("AZCI_TURSO_TOKEN")
    if not local and not (url and token):
        sys.exit("AZCI_TURSO_URL and AZCI_TURSO_TOKEN are not both set. Nothing was uploaded.")
    if mode == "upload" and not (out / "ingest.json").is_file():
        sys.exit(f"{out}/ingest.json is missing: run ingest.sh first")
    db = Local(local) if local else Turso(url, token)
    if mode == "--migrate":
        migrate(db)
    elif mode == "--recompress":
        recompress(db, out)
    else:
        upload(db, out, list_file)


if __name__ == "__main__":
    main()
