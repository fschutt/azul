#!/usr/bin/env python3
"""mock_github.py PORT TOKEN LOG: the parts of the GitHub REST API that gh.sh and scripts/ci/release_upload.py use, in memory.
Every request is written to LOG as one line: METHOD PATH STATUS. A request without the token gets 401."""
import hashlib
import http.server
import json
import re
import sys
import threading
import urllib.parse

PORT, TOKEN, LOG = int(sys.argv[1]), sys.argv[2], sys.argv[3]
LOCK = threading.Lock()
STATE = {"releases": {}, "next": 1}
BASE = f"http://127.0.0.1:{PORT}"


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def send(self, status, body=b"", ctype="application/json", headers=None):
        if isinstance(body, (dict, list)):
            body = json.dumps(body).encode()
        with LOCK, open(LOG, "a") as log:
            log.write(f"{self.command} {self.path} {status}\n")
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n) if n else b""

    def authed(self):
        if self.headers.get("Authorization") != f"Bearer {TOKEN}":
            self.body()
            self.send(401, {"message": "Bad credentials"})
            return False
        return True

    def release_of(self, rid):
        return next((r for r in STATE["releases"].values() if r["id"] == rid), None)

    def public(self, r):
        out = {k: v for k, v in r.items() if k != "blobs"}
        out["upload_url"] = f"{BASE}/uploads/repos/o/r/releases/{r['id']}/assets{{?name,label}}"
        out["html_url"] = f"{BASE}/o/r/releases/tag/{r['tag_name']}"
        out["assets"] = [{k: v for k, v in a.items() if k != "blob"} for a in r["assets"]]
        return out

    def do_GET(self):
        if not self.authed():
            return
        p = self.path
        m = re.match(r"^/repos/o/r/actions/runs/(\d+)/jobs\?per_page=(\d+)(?:&page=(\d+))?$", p)
        if m:
            page = int(m.group(3) or 1)
            names = ["Build", "Test", "Deploy to GitHub Pages", "Lint"]
            per = 2
            chunk = names[(page - 1) * per: page * per]
            link = {}
            if page * per < len(names):
                link["Link"] = f'<{BASE}/repos/o/r/actions/runs/{m.group(1)}/jobs?per_page={m.group(2)}&page={page + 1}>; rel="next"'
            return self.send(200, {"total_count": len(names), "jobs": [{"name": n, "conclusion": "success", "status": "completed"} for n in chunk]}, headers=link)
        m = re.match(r"^/repos/o/r/releases/tags/(.+)$", p)
        if m:
            r = STATE["releases"].get(m.group(1))
            return self.send(200, self.public(r)) if r else self.send(404, {"message": "Not Found"})
        m = re.match(r"^/repos/o/r/releases/(\d+)/assets\?per_page=\d+$", p)
        if m:
            r = self.release_of(int(m.group(1)))
            return self.send(200, self.public(r)["assets"]) if r else self.send(404, {"message": "Not Found"})
        m = re.match(r"^/repos/o/r/releases/assets/(\d+)$", p)
        if m:
            for r in STATE["releases"].values():
                for a in r["assets"]:
                    if a["id"] == int(m.group(1)):
                        return self.send(302, b"", headers={"Location": f"{BASE}/blob/{a['id']}"})
            return self.send(404, {"message": "Not Found"})
        m = re.match(r"^/blob/(\d+)$", p)
        if m:
            for r in STATE["releases"].values():
                for a in r["assets"]:
                    if a["id"] == int(m.group(1)):
                        return self.send(200, a["blob"], ctype="application/octet-stream")
        return self.send(404, {"message": "Not Found"})

    def do_POST(self):
        if not self.authed():
            return
        data = self.body()
        if self.path == "/repos/o/r/releases":
            req = json.loads(data)
            with LOCK:
                exists = req["tag_name"] in STATE["releases"]
                if not exists:
                    rid = STATE["next"]
                    STATE["next"] += 1
                    STATE["releases"][req["tag_name"]] = {"id": rid, "tag_name": req["tag_name"], "name": req.get("name"), "body": req.get("body"),
                                                          "prerelease": req.get("prerelease"), "make_latest": req.get("make_latest"), "assets": []}
            if exists:
                return self.send(422, {"message": "Validation Failed"})
            return self.send(201, self.public(STATE["releases"][req["tag_name"]]))
        m = re.match(r"^/uploads/repos/o/r/releases/(\d+)/assets\?name=(.+)$", self.path)
        if m:
            r = self.release_of(int(m.group(1)))
            if not r:
                return self.send(404, {"message": "Not Found"})
            with LOCK:
                aid = STATE["next"]
                STATE["next"] += 1
                a = {"id": aid, "name": urllib.parse.unquote(m.group(2)), "size": len(data), "state": "uploaded", "blob": data, "digest": "sha256:" + hashlib.sha256(data).hexdigest()}
                r["assets"].append(a)
            return self.send(201, {k: v for k, v in a.items() if k != "blob"})
        return self.send(404, {"message": "Not Found"})

    def do_DELETE(self):
        if not self.authed():
            return
        m = re.match(r"^/repos/o/r/releases/assets/(\d+)$", self.path)
        if m:
            with LOCK:
                for r in STATE["releases"].values():
                    r["assets"] = [a for a in r["assets"] if a["id"] != int(m.group(1))]
            return self.send(204)
        return self.send(404, {"message": "Not Found"})

    def do_PATCH(self):
        if not self.authed():
            return
        data = json.loads(self.body() or b"{}")
        m = re.match(r"^/repos/o/r/releases/assets/(\d+)$", self.path)
        if m:
            found = None
            with LOCK:
                for r in STATE["releases"].values():
                    for a in r["assets"]:
                        if a["id"] == int(m.group(1)):
                            a.update({k: v for k, v in data.items() if k == "name"})
                            found = {k: v for k, v in a.items() if k != "blob"}
            if found:
                return self.send(200, found)
        return self.send(404, {"message": "Not Found"})


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True


if __name__ == "__main__":
    open(LOG, "w").close()
    Server(("127.0.0.1", PORT), Handler).serve_forever()
