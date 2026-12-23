# The app of the bench: three pages whose packed form has about 1 KB, 12 KB and 200 KB, and one that costs some work, as a page without a cache does.
import base64, hashlib, os, random
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def page(size):
    # Letters of random bytes: br makes three quarters of them, which is the size that is asked for.
    text = base64.b64encode(random.Random(size).randbytes(size - 60)).decode()
    return ("<!doctype html><html><body><p>" + text + "</p></body></html>").encode()


PAGES = {"/1k": page(1000), "/12k": page(12000), "/200k": page(200000), "/": b"<!doctype html><html><body>front</body></html>"}


class App(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        path = self.path.split("?")[0]
        body = PAGES.get(path)
        if path == "/ok":
            body = b"ok"
        elif path == "/work":
            hashlib.pbkdf2_hmac("sha256", b"x", b"y", 20000)
            body = PAGES["/12k"]
        self.send_response(200 if body else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body or b"none")))
        self.end_headers()
        self.wfile.write(body or b"none")


ThreadingHTTPServer.daemon_threads = True
ThreadingHTTPServer(("127.0.0.1", int(os.environ["PORT"])), App).serve_forever()
