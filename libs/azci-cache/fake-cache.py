#!/usr/bin/env python3
"""fake-cache.py DB [--port N] [--read-token T] [--write-token W]: the pipeline API of Turso (/v2/pipeline, execute and close) over a
local SQLite file, for the tests of cache.azlin.io. The first line it prints is its URL.

  - the write token may run any statement; the read token only SELECT, WITH and EXPLAIN (it answers an error for the rest, as a
    read-only token of Turso does); any other token is refused with status 401
  - it counts what the tests measure: GET /__stats gives the requests, the statements, the rows read and written, and the
    statements whose plan scans a whole table; POST /__reset zeroes the counters
  - rows read: the rows that came back, plus every row of a table that the plan scans (a statement that scans is listed)
"""
import base64
import json
import re
import sqlite3
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def option(name, default):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else default


DB = sqlite3.connect(sys.argv[1], check_same_thread=False, isolation_level=None)
# The fake keeps test data for one run, so a commit returns when its statement ran (synchronous off, journal in memory). Autocommit with a
# wait for the disk took 124 ms per commit on a quiet build box and 918 ms on a loaded one (measured on the box, 17 Dec 2026): a store of
# 272 statements then waited for minutes.
DB.execute("PRAGMA synchronous=OFF")
DB.execute("PRAGMA journal_mode=MEMORY")
READ = option("--read-token", "read-token")
WRITE = option("--write-token", "write-token")
LOCK = threading.Lock()
STATS = {"requests": 0, "statements": 0, "rows_read": 0, "rows_written": 0, "scans": []}


def cell(v):
    if v is None:
        return {"type": "null"}
    if isinstance(v, int):
        return {"type": "integer", "value": str(v)}
    if isinstance(v, bytes):
        return {"type": "blob", "base64": base64.b64encode(v).decode()}
    return {"type": "text", "value": str(v)}


def arg(a):
    kind = a["type"]
    if kind == "integer":
        return int(a["value"])
    if kind == "blob":
        return base64.b64decode(a["base64"] + "=" * (-len(a["base64"]) % 4))
    if kind == "null":
        return None
    return a.get("value")


def reads_only(sql):
    first = sql.strip().split(None, 1)[0].upper() if sql.strip() else ""
    return first in ("SELECT", "WITH", "EXPLAIN")


def is_table(name):
    return DB.execute("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?", (name,)).fetchone() is not None


def scanned_tables(sql, args):
    """The tables a plan scans without an index; the plan is asked for, the statement is not run."""
    try:
        plan = DB.execute("EXPLAIN QUERY PLAN " + sql, args).fetchall()
    except sqlite3.Error:
        return []
    found = []
    for row in plan:
        match = re.match(r"SCAN (?:TABLE )?(\w+)", row[3])
        if match and (" USING " not in row[3] or "COVERING INDEX" in row[3]) and is_table(match.group(1)):
            found.append(match.group(1))
    return found


class Handler(BaseHTTPRequestHandler):
    def reply(self, status, body, kind="application/json"):
        out = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def do_GET(self):
        if self.path == "/__stats":
            with LOCK:
                self.reply(200, STATS)
        else:
            self.reply(404, {})

    def do_POST(self):
        length = int(self.headers.get("content-length", "0"))
        raw = self.rfile.read(length)
        if self.path == "/__reset":
            with LOCK:
                STATS.update({"requests": 0, "statements": 0, "rows_read": 0, "rows_written": 0, "scans": []})
            return self.reply(200, {})
        token = (self.headers.get("authorization") or "").removeprefix("Bearer ").strip()
        if token not in (READ, WRITE):
            return self.reply(401, {"error": "bad token"})
        body = json.loads(raw)
        results = []
        with LOCK:
            STATS["requests"] += 1
            for r in body["requests"]:
                if r["type"] != "execute":
                    results.append({"type": "ok", "response": {"type": r["type"]}})
                    continue
                sql, args = r["stmt"]["sql"], [arg(a) for a in r["stmt"].get("args", [])]
                STATS["statements"] += 1
                if token == READ and not reads_only(sql):
                    results.append({"type": "error", "error": {"message": "SQLITE_READONLY: attempt to write a readonly database", "code": "SQLITE_READONLY"}})
                    continue
                try:
                    scans = scanned_tables(sql, args) if reads_only(sql) else []
                    cur = DB.execute(sql, args)
                    cols = [{"name": d[0]} for d in cur.description or []]
                    rows = [[cell(v) for v in row] for row in cur.fetchall()]
                    read = len(rows)
                    for table in scans:
                        read += DB.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0]
                    if scans:
                        STATS["scans"].append(" ".join(sql.split())[:100])
                    written = max(cur.rowcount, 0) if not reads_only(sql) else 0
                    STATS["rows_read"] += read
                    STATS["rows_written"] += written
                    result = {"cols": cols, "rows": rows, "affected_row_count": written, "rows_read": read, "rows_written": written}
                    results.append({"type": "ok", "response": {"type": "execute", "result": result}})
                except sqlite3.Error as e:
                    results.append({"type": "error", "error": {"message": str(e)}})
        self.reply(200, {"results": results})

    def log_message(self, *a):
        pass


server = ThreadingHTTPServer(("127.0.0.1", int(option("--port", "0"))), Handler)
print(f"http://127.0.0.1:{server.server_port}", flush=True)
server.serve_forever()
