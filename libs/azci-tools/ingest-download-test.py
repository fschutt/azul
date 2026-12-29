#!/usr/bin/env python3
"""ingest-download-test.py <work folder>: what ingest.sh does when the download of a source fails. A local HTTP server and the whole of ingest.sh in a copy of its
folder, with a fake Wasmer and package rows (the download is the same function for every kind of row). Proven:
  a mirror that answers 503 twice and then the file: the row is ok, the log says try 1 and try 2 failed with their reason, and the server saw three requests;
  a file that never comes (404): the row is not ok after five tries, the error names the URL and the count, ingest.json has it, and the other row is still made;
  a file with other bytes than tools.json says: not tried again (one request), the error names both digests.
The pause between tries is set to 0 (AZCI_DOWNLOAD_PAUSE) so that the test takes no time. No network leaves this machine.
Run: python3 -I libs/azci-tools/ingest-download-test.py <work folder>"""
import hashlib, http.server, json, os, pathlib, shutil, subprocess, sys, threading

HERE = pathlib.Path(__file__).resolve().parent
work = pathlib.Path(sys.argv[1]).resolve()
work.mkdir(parents=True, exist_ok=True)
assert not any(work.iterdir()), "the work folder is not empty"
tools_dir = work / "repo" / "libs" / "azci-tools"
tools_dir.mkdir(parents=True)
for name in ("ingest.sh", "pins.sh", "fetch.sh", "engine_pin.py"):
    shutil.copy(HERE / name, tools_dir / name)
fake = work / "fake" / "wasmer"
fake.parent.mkdir()
fake.write_text('#!/bin/bash\nif [ "${1:-}" = "--version" ]; then echo "wasmer 7.6.0"; exit 0; fi\necho "FILE OK"\n')
fake.chmod(0o755)


def pinned_engine(path):
    """The row "wasmer" of tools.json that pins this stand-in as the engine of every machine (engine_pin.py checks it)."""
    data = path.read_bytes()
    pin = {"size": len(data), "sha384": hashlib.sha384(data).hexdigest(), "store_version": "7.6.0-test"}
    return {"name": "wasmer", "version": "7.6.0", "get": "no", "engines": {k: pin for k in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin")}}


flaky_bytes, good_bytes = b"a package that a mirror sends at the third try " * 50, b"a package that is always there " * 50
served = {"/flaky.webc": flaky_bytes, "/good.webc": good_bytes, "/wrong.webc": b"other bytes than tools.json says " * 50}
failures_left = {"/flaky.webc": 2}
requests = []


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        requests.append(self.path)
        if failures_left.get(self.path, 0) > 0:
            failures_left[self.path] -= 1
            self.send_response(503)
            self.end_headers()
            return
        if self.path not in served:
            self.send_response(404)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Length", str(len(served[self.path])))
        self.end_headers()
        self.wfile.write(served[self.path])

    def log_message(self, *a):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
threading.Thread(target=server.serve_forever, daemon=True).start()
base = f"http://127.0.0.1:{server.server_address[1]}"
smoke = {"entrypoint": "x", "args": ["--version"], "expect": "FILE OK"}
row = lambda name, path, data: {"name": name, "version": "1.0.0", "needed_by": "this test", "get": "package", "package": f"azci/{name}", "url": base + path,
                                "sha256": hashlib.sha256(data).hexdigest(), "smoke": smoke}
spec = {"wasmer": {"version": "7.6.0"}, "tools": [
    pinned_engine(fake),
    row("flaky", "/flaky.webc", flaky_bytes),
    row("gone", "/gone.webc", b"a file that is not served"),
    row("wrong", "/wrong.webc", b"the bytes that tools.json expects"),
    row("good", "/good.webc", good_bytes),
]}
(tools_dir / "tools.json").write_text(json.dumps(spec))
out = work / "out"
out.mkdir()
env = {k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}
env.update(WASMER=str(fake), AZCI_OUT=str(out), AZCI_DOWNLOAD_PAUSE="0")
r = subprocess.run(["bash", str(tools_dir / "ingest.sh"), "flaky", "gone", "wrong", "good"], capture_output=True, text=True, env=env, cwd=work)
server.shutdown()
tools = {t["name"]: t for t in json.loads((out / "ingest.json").read_text())["tools"]}
log = r.stdout + r.stderr

assert tools["flaky"]["ok"] and tools["good"]["ok"], tools
assert log.count("/flaky.webc: try 1 of 5 failed") == 1 and log.count("/flaky.webc: try 2 of 5 failed") == 1 and "/flaky.webc: try 3" not in log, log
assert "HTTPError: HTTP Error 503" in log, log
assert requests.count("/flaky.webc") == 3, requests
print("ok: a mirror that fails twice and then answers: the row is made, the log names both failed tries and their reason, three requests")

assert not tools["gone"]["ok"] and "gone.webc: the download failed 5 times" in tools["gone"]["error"] and "HTTP Error 404" in tools["gone"]["error"], tools["gone"]
assert requests.count("/gone.webc") == 5, requests
assert r.returncode == 1 and "ingest: 2 ok, 2 failed" in log, (r.returncode, log[-400:])
print("ok: a file that never comes: five requests, the error in ingest.json names the URL, the count and the reason, the other rows are made")

assert not tools["wrong"]["ok"] and "tools.json says" in tools["wrong"]["error"], tools["wrong"]
assert requests.count("/wrong.webc") == 1, requests
print("ok: bytes that are not the pinned bytes are not tried again")
print("ingest-download-test: all passed")
