#!/usr/bin/env python3
"""upload.py [OUT_DIR]: put the tools that ingest.sh proved into the Turso tools store.
upload.py --migrate: only bring the store's tables up to date, and fill the column env.

OUT_DIR is ingest.sh's output (default <repo>/azci-out). Only tools with "ok": true are sent.
A tool is a row in `tools`. Its bytes are rows in `chunks`, keyed by the digest of the file
("sha384:<hex>"). The tool row is written last, so a tool that is listed is complete.

A package file that is not in OUT_DIR is fetched from its URL in tools.json into memory. So
ingest.json and the built .tar.gz files of a run are enough. Either way the bytes must have
the sha256 that ingest.sh tested.

Every tool needs a provenance, which goes into the JSON column of that name:
  {"base": {"repo": .., "ref": .., "commit": ..},
   "patches": [{"file": .., "sha384": .., "upstream": <URL or null>, "why": <one line>}]}
An empty list of patches means the tool is the original. NULL in the store means it was not
recorded. Each patch file must be in this repository with that sha384.

The column `env` lists the variables a tool takes a secret from, as a JSON list of names:
  ["GH_TOKEN", "GITHUB_TOKEN"]
AzCI may fill these, and no others, from the secret store attached to a run. An empty list
means the tool takes none. NULL means not recorded. The lists come from "env" in tools.json.

Environment: AZCI_TURSO_URL (libsql:// or https://), AZCI_TURSO_TOKEN. The token is never
printed. AZCI_SQLITE=<file> writes to a local database instead (for tests).
"""
import base64
import hashlib
import json
import os
import pathlib
import re
import sqlite3
import sys
import urllib.error
import urllib.request

CHUNK = 512 * 1024
TARGET = "wasm32-wasix"
REPO = pathlib.Path(__file__).resolve().parents[2]
PROVENANCE = "provenance TEXT CHECK (provenance IS NULL OR json_valid(provenance))"
ENV = "env TEXT CHECK (env IS NULL OR json_valid(env))"
VARIABLE = re.compile(r"[A-Za-z_][A-Za-z0-9_]{0,127}")
MOST_VARIABLES = 32  # of one tool
SCHEMA = (
    """CREATE TABLE IF NOT EXISTS tools (
        name TEXT NOT NULL, version TEXT NOT NULL, target TEXT NOT NULL DEFAULT 'wasm32-wasix',
        digest TEXT NOT NULL, size INTEGER NOT NULL, chunks INTEGER NOT NULL, file TEXT NOT NULL,
        source TEXT NOT NULL, smoke TEXT NOT NULL, uploaded_at TEXT DEFAULT (datetime('now')),
        """ + PROVENANCE + """,
        """ + ENV + """,
        PRIMARY KEY (name, version, target))""",
    """CREATE TABLE IF NOT EXISTS chunks (
        digest TEXT NOT NULL, seq INTEGER NOT NULL, data BLOB NOT NULL,
        PRIMARY KEY (digest, seq))""",
)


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
            sys.exit(f"Turso is not reachable: {e.reason}")
        if first["type"] != "ok":
            sys.exit(f"Turso refused a statement: {first['error']['message']}")
        return [[self.decode(c) for c in row] for row in first["response"]["result"]["rows"]]


def contents(t, out):
    """The bytes of a tool: the file in OUT_DIR, else the package at its pinned URL."""
    path = out / t["file"]
    if path.is_file():
        return path.read_bytes()
    spec = json.loads((pathlib.Path(__file__).parent / "tools.json").read_text())
    url = next((p.get("url") for p in spec["tools"] if p["name"] == t["name"]), None)
    if t["source"] != "package" or not url:
        sys.exit(f"{path} is missing")
    request = urllib.request.Request(url, headers={"User-Agent": "azci-upload"})
    with urllib.request.urlopen(request, timeout=300) as r:
        return r.read()


def variables(name):
    """What tools.json says the tool takes secrets from, as JSON text for the column env.
    None when tools.json does not know the tool."""
    spec = json.loads((pathlib.Path(__file__).parent / "tools.json").read_text())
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
    for column, definition in (("provenance", PROVENANCE), ("env", ENV)):
        if column not in have:
            db.run("ALTER TABLE tools ADD COLUMN " + definition)
            rows = db.run("SELECT COUNT(*) FROM tools")[0][0]
            print(f"migrated: added tools.{column}; {rows} rows kept")
    for name, env in db.run("SELECT DISTINCT name, env FROM tools ORDER BY name"):
        wanted = variables(name)
        if wanted is not None and wanted != env:
            db.run("UPDATE tools SET env = ? WHERE name = ?", (wanted, name))
            print(f"env of {name}: {wanted}")
    print("the store is up to date")


def provenance(t, label):
    """The tool's provenance as JSON text. Stops the upload when it is missing or not true."""

    def refuse(why):
        sys.exit(f"{label}: {why}. Nothing was uploaded.")

    p = t.get("provenance")
    if not isinstance(p, dict) or set(p) != {"base", "patches"}:
        refuse("no provenance with base and patches (make ingest.json with the current ingest.sh)")
    base = p["base"]
    if not isinstance(base, dict) or set(base) != {"repo", "ref", "commit"} or not (base["repo"] and base["ref"]):
        refuse("provenance.base needs repo, ref and commit (commit may be null)")
    if not isinstance(p["patches"], list):
        refuse("provenance.patches must be a list; an empty one means the original")
    for patch in p["patches"]:
        if not isinstance(patch, dict) or set(patch) != {"file", "sha384", "upstream", "why"}:
            refuse("a patch needs file, sha384, upstream and why")
        if not patch["why"] or "\n" in patch["why"]:
            refuse(f"{patch['file']}: why must be one line")
        file = REPO / patch["file"]
        if not file.is_file():
            refuse(f"{patch['file']} is not in this repository")
        if hashlib.sha384(file.read_bytes()).hexdigest() != patch["sha384"]:
            refuse(f"{patch['file']} is not the patch that was applied (its sha384 differs)")
    return json.dumps(p, sort_keys=True, separators=(",", ":"))


def upload(db, out):
    tools = []
    for t in json.loads((out / "ingest.json").read_text())["tools"]:
        label = f"{t['name']} {t['version']}"
        if t["ok"]:
            # all are checked before one is sent
            tools.append((t, label, provenance(t, label), variables(t["name"])))
        else:
            print(f"skip {label}: its smoke test did not pass")
    migrate(db)
    for t, label, origin, env in tools:
        data = contents(t, out)
        if hashlib.sha256(data).hexdigest() != t["sha256"]:
            sys.exit(f"{label}: these are not the bytes that were tested (sha256 differs)")
        digest = "sha384:" + hashlib.sha384(data).hexdigest()
        key = (t["name"], t["version"], t.get("target", TARGET))
        where = " WHERE name = ? AND version = ? AND target = ?"
        have = db.run("SELECT provenance FROM tools" + where + " AND digest = ?", (*key, digest))
        if have:
            if have[0][0] == origin:
                print(f"have {label}")
            else:
                db.run("UPDATE tools SET provenance = ?" + where, (origin, *key))
                print(f"have {label}: recorded its provenance")
            continue
        parts = [data[i : i + CHUNK] for i in range(0, len(data), CHUNK)]
        for seq, part in enumerate(parts):
            db.run("INSERT OR REPLACE INTO chunks (digest, seq, data) VALUES (?, ?, ?)", (digest, seq, part))
        count, size = db.run("SELECT COUNT(*), SUM(LENGTH(data)) FROM chunks WHERE digest = ?", (digest,))[0]
        if (count, size) != (len(parts), len(data)):
            sys.exit(f"{label}: the store holds {count} chunks / {size} bytes, sent {len(parts)} / {len(data)}")
        db.run(
            "INSERT OR REPLACE INTO tools (name, version, target, digest, size, chunks, file, source, smoke,"
            " provenance, env) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (*key, digest, len(data), len(parts), pathlib.Path(t["file"]).name, t["source"], t["smoke"], origin, env),
        )
        print(f"sent {label}: {len(data)} bytes in {len(parts)} chunks", flush=True)


def main():
    only_migrate = sys.argv[1:] == ["--migrate"]
    out = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 and not only_migrate else REPO / "azci-out"
    local = os.environ.get("AZCI_SQLITE")
    url, token = os.environ.get("AZCI_TURSO_URL"), os.environ.get("AZCI_TURSO_TOKEN")
    if not local and not (url and token):
        print("AZCI_TURSO_URL and AZCI_TURSO_TOKEN are not both set: nothing uploaded.")
        return
    if not only_migrate and not (out / "ingest.json").is_file():
        sys.exit(f"{out}/ingest.json is missing: run ingest.sh first")
    db = Local(local) if local else Turso(url, token)
    if only_migrate:
        migrate(db)
    else:
        upload(db, out)


if __name__ == "__main__":
    main()
