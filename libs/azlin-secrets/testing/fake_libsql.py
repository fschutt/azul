#!/usr/bin/env python3
"""A fake of the libsql server's HTTP API, POST /v2/pipeline, over Python's sqlite3.

From the public protocol description ("Hrana over HTTP"):
https://github.com/tursodatabase/libsql/blob/main/docs/HRANA_3_SPEC.md
Known deviations: no batons (every request is a stream of its own), no statement
arguments, and the tokens are two fixed strings instead of signed JWTs.

usage: fake_libsql.py <port> <database file> [<log of the request bodies>]
`rw-token` may read and write, `ro-token` may read only.
"""
import base64
import json
import sqlite3
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOKENS = {"rw-token": True, "ro-token": False}
# sqlite's authorizer codes: read a column, select, call a function
READING = {20, 21, 31}
LOCK = threading.Lock()


def value(v):
    if v is None:
        return {"type": "null"}
    if isinstance(v, int):
        return {"type": "integer", "value": str(v)}
    if isinstance(v, float):
        return {"type": "float", "value": v}
    if isinstance(v, bytes):
        return {"type": "blob", "base64": base64.b64encode(v).decode()}
    return {"type": "text", "value": v}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def answer(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self.answer(200 if self.path == "/health" else 404, {})

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.path != "/v2/pipeline":
            return self.answer(404, {"error": "not found"})
        token = self.headers.get("Authorization", "").removeprefix("Bearer ")
        if token not in TOKENS:
            return self.answer(401, {"error": "Unauthorized"})
        if self.server.log:
            with open(self.server.log, "ab") as log:
                log.write(body + b"\n")
        results = []
        with LOCK:
            db = sqlite3.connect(self.server.database, isolation_level=None)
            if not TOKENS[token]:
                db.set_authorizer(lambda action, *_: 0 if action in READING else 1)
            for request in json.loads(body)["requests"]:
                if request["type"] == "close":
                    results.append({"type": "ok", "response": {"type": "close"}})
                    continue
                try:
                    cursor = db.execute(request["stmt"]["sql"])
                    rows = cursor.fetchall()
                    result = {
                        "cols": [{"name": c[0]} for c in cursor.description or []],
                        "rows": [[value(v) for v in row] for row in rows],
                        "affected_row_count": max(cursor.rowcount, 0),
                        "last_insert_rowid": None,
                    }
                    results.append(
                        {"type": "ok", "response": {"type": "execute", "result": result}}
                    )
                except sqlite3.Error as error:
                    results.append(
                        {"type": "error", "error": {"message": str(error), "code": "SQLITE_ERROR"}}
                    )
            db.close()
        self.answer(200, {"baton": None, "base_url": None, "results": results})


server = ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler)
server.database = sys.argv[2]
server.log = sys.argv[3] if len(sys.argv) > 3 else None
server.serve_forever()
