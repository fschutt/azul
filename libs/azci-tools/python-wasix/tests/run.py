#!/usr/bin/env python3
"""run.py <wasmer> <python.webc> <folder with azci-bash.webc> <new folder> [GROUP...]: the proofs of the row python, for the host.
It makes what inside.py needs (a test authority, a TLS server, a wheel, shared libraries of wasixcc) and runs each group in a guest of its own, set up as
azci sets up a job: /bin/sh of azci-bash, the authorities at /etc/ssl, SSL_CERT_FILE. Needs openssl, and wasixcc and WASIXCC_* for the group "loaded"."""
import http.server, os, pathlib, shutil, ssl, subprocess as sp, sys, threading, zipfile

HERE = pathlib.Path(__file__).resolve().parent
ALONE = ["children", "signals", "many", "multiprocess", "database", "files", "concurrency", "clocks", "loaded", "without_readline", "packages", "https", "versions"]


def tls(d):
    "ca.pem signs the certificate of localhost; other.pem is an authority that signed nothing"
    d.mkdir()
    ssl_ = lambda *a: sp.run(["openssl", *a], cwd=d, check=True, capture_output=True)
    for name in ("ca", "other"):
        ssl_("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "30", "-subj", f"/CN=test {name}", "-keyout", f"{name}.key", "-out", f"{name}.pem",
             "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    ssl_("req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost", "-keyout", "server.key", "-out", "server.csr")
    (d / "names").write_text("subjectAltName=DNS:localhost\nauthorityKeyIdentifier=keyid\n")
    ssl_("x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-days", "30", "-extfile", "names", "-out", "server.pem")


def serve(d):
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            body = b"over TLS\n"
            self.send_response(200), self.send_header("Content-Length", str(len(body))), self.end_headers(), self.wfile.write(body)

        def log_message(self, *a):
            pass
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(d / "server.pem", d / "server.key")
    server.socket = context.wrap_socket(server.socket, server_side=True)
    server.handle_error = lambda *a: None  # a client that refuses the certificate hangs up
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_address[1]


def wheel(d):
    d.mkdir()
    info = {"METADATA": "Metadata-Version: 2.1\nName: tiny\nVersion: 1.0\n", "WHEEL": "Wheel-Version: 1.0\nGenerator: hand\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
            "entry_points.txt": "[console_scripts]\ntiny = tiny:main\n"}
    files = {"tiny.py": "WORD = 'small'\n\n\ndef main():\n    print(WORD)\n", **{f"tiny-1.0.dist-info/{k}": v for k, v in info.items()}}
    record = "tiny-1.0.dist-info/RECORD"
    with zipfile.ZipFile(d / "tiny-1.0-py3-none-any.whl", "w") as z:
        for name, text in files.items():
            z.writestr(name, text)
        z.writestr(record, "".join(f"{n},,\n" for n in [*files, record]))


def libraries(d, include):
    d.mkdir()
    build = lambda cc, *a: sp.run([cc, "-O2", "-fPIC", "-shared", "-I", include, *a], check=True, env={**os.environ, "WASIXCC_WASM_EXCEPTIONS": "yes", "WASIXCC_PIC": "yes"})
    build("wasixcc", HERE / "so/plain.c", "-o", d / "libplain.so")
    build("wasix++", "-Wno-invalid-offsetof", HERE / "so/trial.cpp", "-o", d / "trial.cpython-313-wasm32-wasi.so")


def main():
    wasmer, python, tools, work = (pathlib.Path(a).resolve() for a in sys.argv[1:5])
    groups = sys.argv[5:] or ALONE
    work.mkdir()
    tls(work / "tls"), wheel(work / "wheels"), shutil.copy(HERE / "inside.py", work)
    if "loaded" in groups:
        libraries(work / "so", os.environ["PYTHON_INCLUDE"])
    (work / "etc-ssl/certs").mkdir(parents=True), shutil.copy(work / "tls/ca.pem", work / "etc-ssl/certs/ca-certificates.crt")
    port, bad = serve(work / "tls"), []
    for group in groups:
        out = work / f"{group}.txt"
        guest = [wasmer, "run", "--cranelift", "--stack-size", "33554432", "--net", python, "--entrypoint", "python3.13", "--use", tools / "azci-bash.webc",
                 "--env", "PATH=/usr/local/bin:/usr/bin:/bin", "--env", "HOME=/tmp", "--env", "SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt", "--env", f"HTTPS_URL=https://localhost:{port}/",
                 "--volume", f"{work}:/work", "--volume", f"{work}/etc-ssl:/etc/ssl", "--cwd", "/work", "--", "/work/inside.py", group]
        with open(out, "w") as f:
            try:
                code = sp.run(guest, stdout=f, stderr=sp.STDOUT, stdin=sp.DEVNULL, timeout=900).returncode
            except sp.TimeoutExpired:
                code = "no end in 900 s"
        text = out.read_text(errors="replace")
        good = code == 0 and text.rstrip().endswith("END 0 bad")
        print("green" if good else "RED  ", group, sum(l.startswith("ok ") for l in text.splitlines()), "ok", "" if good else f"exit {code}")
        if not good:
            bad.append(group)
            lines = text.splitlines()
            print(*(["   " + l for l in lines if l.startswith("BAD")] or ["   " + l for l in lines[-8:]]), sep="\n")
    print("all proofs hold" if not bad else f"not green: {' '.join(bad)}")
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
