"""The app of the mesh bed: it writes down every request it runs, so that a request that ran twice, or was answered and never ran, is
counted and not guessed. azrun starts it (python3, no sandbox: a test bed). RUNS is a file of its server, outside of the mounts."""
import hashlib
import os
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlparse

BED = os.path.dirname(os.path.abspath(__file__))
WHO = open(os.path.join(BED, "me")).read().strip()
RUNS = os.path.join(BED, "runs.log")
UP = ""
LOCK = threading.Lock()


def note(kind, what):
    with LOCK, open(RUNS, "a") as f:
        f.write(f"{kind} {what} {time.time():.3f}\n")


if len(sys.argv) > 1 and sys.argv[1] == "job":
    note("job", "tick")
    sys.exit(0)


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *a):
        pass

    def out(self, status, body, kind="text/plain"):
        self.send_response(status)
        self.send_header("X-Who", WHO)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        u = urlparse(self.path)
        q = parse_qs(u.query)
        if u.path == "/ok":
            return self.out(200, b"ok")
        if u.path == "/work":  # ?id=N&n=ROUNDS
            hashlib.pbkdf2_hmac("sha256", b"x", b"y", int(q.get("n", ["20000"])[0]))
            note("get", q.get("id", ["-"])[0])
            return self.out(200, WHO.encode())
        if u.path == "/secret":
            return self.out(200, hashlib.sha256(os.environ.get("BED_SECRET", "").encode()).hexdigest().encode())
        if u.path.startswith("/file/"):
            p = os.path.join(UP, unquote(u.path[6:]))
            if os.path.isfile(p):
                with open(p, "rb") as f:
                    return self.out(200, f.read())
            return self.out(404, b"none")
        self.out(200, f"mesh page {WHO} {time.time():.3f}".encode(), "text/html")

    def do_POST(self):
        u = urlparse(self.path)
        body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        if u.path == "/do":
            hashlib.pbkdf2_hmac("sha256", b"x", b"y", 20000)
            note("post", parse_qs(u.query).get("id", ["-"])[0])
        if u.path.startswith("/up/"):
            p = os.path.join(UP, unquote(u.path[4:]))
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "wb") as f:
                f.write(body)
        self.out(200, WHO.encode())


ThreadingHTTPServer.daemon_threads = True
ThreadingHTTPServer.request_queue_size = 128
if __name__ == "__main__":
    # a mount is a folder of the runner: its place on this server is found from TMPDIR (HOME/apps/SITE/vN/own/tmp)
    home = os.environ.get("TMPDIR", "/tmp").split("/apps/app.mesh-bed.test/")[0]
    UP = os.path.join(home, "mounts", "app.mesh-bed.test", "uploads")
    ThreadingHTTPServer(("127.0.0.1", int(os.environ["PORT"])), H).serve_forever()
