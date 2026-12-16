#!/usr/bin/env python3
"""fake-turso.py <store.sqlite|:memory:> [port]: the pipeline API of Turso (/v2/pipeline, execute and close) over a local
SQLite file or a database in memory, for the tests of the Worker. Make a file with upload.py (AZCI_SQLITE=<file>), or start with
:memory: and write the rows through the same API (edge-test.mjs does). Prints the URL on the first line.

GET /__stats gives what the Worker asked: the requests (one pipeline request each) and the statements (one execute each).
POST /__reset sets both to zero."""
import base64
import json
import sqlite3
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

DB = sqlite3.connect(sys.argv[1], check_same_thread=False, isolation_level=None)
STATS = {"requests": 0, "statements": 0}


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


class Handler(BaseHTTPRequestHandler):
    def reply(self, body):
        out = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def do_GET(self):
        if self.path == "/__stats":
            return self.reply(STATS)
        self.send_response(404)
        self.send_header("content-length", "0")
        self.end_headers()

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        if self.path == "/__reset":
            STATS.update({"requests": 0, "statements": 0})
            return self.reply({})
        STATS["requests"] += 1
        results = []
        for r in body["requests"]:
            if r["type"] != "execute":
                results.append({"type": "ok", "response": {"type": r["type"]}})
                continue
            STATS["statements"] += 1
            try:
                cur = DB.execute(r["stmt"]["sql"], [arg(a) for a in r["stmt"].get("args", [])])
                cols = [{"name": d[0]} for d in cur.description or []]
                rows = [[cell(v) for v in row] for row in cur.fetchall()]
                results.append({"type": "ok", "response": {"type": "execute", "result": {"cols": cols, "rows": rows}}})
            except sqlite3.Error as e:
                results.append({"type": "error", "error": {"message": str(e)}})
        self.reply({"results": results})

    def log_message(self, *a):
        pass


server = HTTPServer(("127.0.0.1", int(sys.argv[2]) if len(sys.argv) > 2 else 0), Handler)
print(f"http://127.0.0.1:{server.server_port}", flush=True)
server.serve_forever()
