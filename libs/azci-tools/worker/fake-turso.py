#!/usr/bin/env python3
"""fake-turso.py <store.sqlite> [port]: the read path of Turso's HTTP API (/v2/pipeline, execute and close) over a local
SQLite file, for test.mjs. Make the file with upload.py (AZCI_SQLITE=<file>). Prints the URL on the first line."""
import base64
import json
import sqlite3
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

DB = sqlite3.connect(sys.argv[1], check_same_thread=False)


def cell(v):
    if v is None:
        return {"type": "null"}
    if isinstance(v, int):
        return {"type": "integer", "value": str(v)}
    if isinstance(v, bytes):
        return {"type": "blob", "base64": base64.b64encode(v).decode()}
    return {"type": "text", "value": str(v)}


def arg(a):
    return int(a["value"]) if a["type"] == "integer" else a.get("value")


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        results = []
        for r in body["requests"]:
            if r["type"] != "execute":
                results.append({"type": "ok", "response": {"type": r["type"]}})
                continue
            try:
                cur = DB.execute(r["stmt"]["sql"], [arg(a) for a in r["stmt"].get("args", [])])
                cols = [{"name": d[0]} for d in cur.description or []]
                rows = [[cell(v) for v in row] for row in cur.fetchall()]
                results.append({"type": "ok", "response": {"type": "execute", "result": {"cols": cols, "rows": rows}}})
            except sqlite3.Error as e:
                results.append({"type": "error", "error": {"message": str(e)}})
        out = json.dumps({"results": results}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def log_message(self, *a):
        pass


server = HTTPServer(("127.0.0.1", int(sys.argv[2]) if len(sys.argv) > 2 else 0), Handler)
print(f"http://127.0.0.1:{server.server_port}", flush=True)
server.serve_forever()
