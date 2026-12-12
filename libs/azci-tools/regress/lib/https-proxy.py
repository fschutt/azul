#!/usr/bin/env python3
"""A forward proxy on 127.0.0.1 that does the TLS: it takes `GET https://host/path` in plain
HTTP and fetches it. The wasm cargo has no TLS of its own and expects exactly this."""
import http.server
import sys
import urllib.error
import urllib.request

ALLOWED = ("https://index.crates.io/", "https://static.crates.io/", "https://crates.io/")


class Proxy(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        url = self.path.replace("http://", "https://", 1)
        if not url.startswith(ALLOWED):
            return self.reply(403, b"azci: this host is not allowed")
        try:
            request = urllib.request.Request(url, headers={"User-Agent": "azci-proxy"})
            with urllib.request.urlopen(request, timeout=60) as r:
                self.reply(r.status, r.read())
        except urllib.error.HTTPError as e:
            self.reply(e.code, e.read())

    def reply(self, status, body):
        sys.stderr.write(f"proxy {status} {self.path}\n")
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Proxy).serve_forever()
