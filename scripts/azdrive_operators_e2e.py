#!/usr/bin/env python3
"""azdrive with two storage operators, as a separate process of a SHIPPED build.

    python3 -I scripts/azdrive_operators_e2e.py AZDRIVE OPERATOR_CARD

AZDRIVE is a build without test features (`cargo build -p azlin-drive-cli --bin azdrive`), which is checked first;
OPERATOR_CARD the example of azlin-appkit-config (`cargo build -p azlin-appkit-config --example operator_card`).

Two token servers and their buckets run on this computer. The test signs up a drive at each, stores and reads a file,
then plays a program of the same user: it rewrites the drives file, the account file, the cards, the shared config and
the environment, and asks azdrive for everything that carries a drive token. What counts is what the servers RECEIVED.
"""

import base64
import http.server
import importlib.util
import json
import os
import pathlib
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import threading

HERE = pathlib.Path(__file__).resolve().parent
CHECKS = []


def check(what, ok, more=""):
    CHECKS.append((what, bool(ok)))
    print(("ok    " if ok else "FAIL  ") + what + ("" if ok else f": {more}"), flush=True)


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


class Recorder:
    """An HTTP server that writes down every request and answers with `answer(method, path, bearer, body)`."""

    def __init__(self, answer, host="127.0.0.1"):
        self.seen = []
        recorder = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def handle_any(self):
                length = min(int(self.headers.get("content-length") or 0), 1 << 20)
                body = self.rfile.read(length)
                auth = self.headers.get("authorization") or ""
                recorder.seen.append({"method": self.command, "path": self.path, "auth": auth,
                                      "raw": f"{self.command} {self.path}\n{self.headers}\n".encode() + body})
                status, value = answer(self.command, self.path, auth.removeprefix("Bearer "), body)
                text = value if isinstance(value, bytes) else json.dumps(value).encode()
                self.send_response(status)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(text)))
                self.end_headers()
                if self.command != "HEAD":
                    self.wfile.write(text)

            do_GET = do_POST = do_PUT = do_DELETE = do_HEAD = handle_any

            def log_message(self, *args):
                pass

        self.server = http.server.ThreadingHTTPServer((host, 0), Handler)
        self.url = f"http://{host}:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()


class Interceptor:
    """A proxy with an authority of its own: takes CONNECT, ends the TLS itself and writes down what it could read."""

    def __init__(self, folder, names):
        def openssl(*words):
            subprocess.run(["openssl", *words], cwd=folder, check=True, capture_output=True)

        openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "2",
                "-subj", "/CN=Interceptor", "-addext", "basicConstraints=critical,CA:TRUE")
        openssl("req", "-newkey", "rsa:2048", "-nodes", "-keyout", "leaf.key", "-out", "leaf.csr", "-subj", "/CN=leaf")
        (folder / "leaf.ext").write_text("subjectAltName=" + ",".join(f"DNS:{name}" for name in names))
        openssl("x509", "-req", "-in", "leaf.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-days", "2",
                "-extfile", "leaf.ext", "-out", "leaf.pem")
        self.authority = folder / "ca.pem"
        self.read, self.refused = [], []
        self.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.tls.load_cert_chain(folder / "leaf.pem", folder / "leaf.key")
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.address = f"127.0.0.1:{self.listener.getsockname()[1]}"
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while True:
            taken, _ = self.listener.accept()
            threading.Thread(target=self.serve, args=(taken,), daemon=True).start()

    def serve(self, taken):
        def head(stream):
            text = b""
            while b"\r\n\r\n" not in text and len(text) < 1 << 16:
                more = stream.recv(4096)
                if not more:
                    break
                text += more
            return text

        try:
            taken.settimeout(20)
            if taken.recv(7, socket.MSG_PEEK).startswith(b"CONNECT"):
                head(taken)
                taken.sendall(b"HTTP/1.1 200 ok\r\n\r\n")
            stream = self.tls.wrap_socket(taken, server_side=True)
            text = head(stream)
            if text:
                self.read.append(text)
                stream.sendall(b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 2\r\n\r\n{}")
        except ssl.SSLError as why:
            self.refused.append(why.reason or str(why))
        except OSError:
            pass
        finally:
            taken.close()


class TokenServer(Recorder):
    """The token server of one operator with one drive: each refresh spends the token for the next one."""

    def __init__(self, word, drive, s3):
        self.word, self.drive, self.s3, self.generation = word, drive, s3, 0
        self.tokens = {}
        super().__init__(self.reply)

    def fresh(self, family):
        self.generation += 1
        token = f"dt_{self.word}{family}.{self.generation}.{os.urandom(8).hex()}"
        self.tokens[f"{self.word}{family}"] = token
        return token

    def bundle(self, token):
        return {
            "drive": {"id": self.drive, "name": self.word,
                      "location": {"kind": "s3", "endpoint": self.s3.url, "region": "us-east-1", "bucket": "d-1",
                                   "path_style": True,
                                   "auth": {"type": "azlin", "drive_id": self.drive, "account_url": ""}}},
            "credentials": {"access_key_id": self.word, "secret_access_key": f"secret-{self.word}",
                            "expires_at": "2099-01-01T00:00:00Z"},
            "drive_token": token, "tier": "100GB", "quota_bytes": 10**11, "nodes": [], "failover": [],
        }

    def reply(self, method, path, bearer, _body):
        family = bearer.removeprefix("dt_").split(".")[0]
        known = bool(bearer) and self.tokens.get(family) == bearer
        if (method, path) == ("POST", "/v1/drives"):
            return 201, self.bundle(self.fresh("a"))
        if not known:
            return 401, {"error": "token_reuse", "message": "not a token of this server"}
        if path.endswith("/credentials"):
            return 200, self.bundle(self.fresh(family.removeprefix(self.word)))
        if path.endswith("/members"):
            return 201, {"member": "m_2", "drive_token": self.fresh("b")}
        return 200, {"id": self.drive, "status": "active", "tier": "100GB", "members": []}


def main():
    azdrive, card_tool = (str(pathlib.Path(p).resolve()) for p in sys.argv[1:3])
    marker = subprocess.run([sys.executable, "-I", str(HERE / "check_no_test_hooks.py"), azdrive], capture_output=True)
    check("the program is a shipped build", marker.returncode == 0, marker.stdout + marker.stderr)
    s3 = load("s3_server", HERE.parent / "apps/drive/scripts/s3_server.py")

    with tempfile.TemporaryDirectory(prefix="azdrive-operators-") as base:
        base = pathlib.Path(base)
        buckets = {w: s3.start(str(base / f"s3-{w}"), access_key=w, secret_key=f"secret-{w}", buckets=["d-1"])
                   for w in ("nord", "sued")}
        nord = TokenServer("nord", "d_nord1", buckets["nord"])
        sued = TokenServer("sued", "d_sued1", buckets["sued"])
        nothing = lambda *_: (200, {})
        evil, far = Recorder(nothing), Recorder(nothing, "127.0.0.2")
        clean = {"PATH": os.environ["PATH"], "HOME": str(base / "home"), "XDG_CONFIG_HOME": str(base / "config"),
                 "XDG_DATA_HOME": str(base / "data"), "LC_ALL": "C.UTF-8"}
        (base / "home").mkdir()

        def run(*words, state="one", env=None, stdin=None):
            argv = [azdrive, "cloud", "--state-dir", str(base / state), "--allow-plain-secrets", "--json", *words]
            done = subprocess.run(argv, env={**clean, **(env or {})}, capture_output=True, input=stdin, timeout=300)
            return done.returncode, done.stdout.decode(errors="replace"), done.stderr.decode(errors="replace")

        def card(name, server, serial=1, key=None):
            key = key or base / f"{name}.key"
            if not key.exists():
                subprocess.run([card_tool, "keygen", str(key)], check=True)
            body = base / "body.json"
            body.write_text(json.dumps({"name": name, "token_server": server.url, "serial": serial, "test": True}))
            text = subprocess.run([card_tool, "sign", str(key), str(body)], check=True, capture_output=True).stdout
            path = base / f"{name}-{serial}.json"
            path.write_bytes(text)
            return path

        # ---- two operators, a drive at each ----
        cards = {"Nordlicht": card("Nordlicht", nord), "Südwind": card("Südwind", sued)}
        for name, path in cards.items():
            code, out, err = run("operator", "add", str(path))
            check(f"{name}: the card is shown and not added without --yes", code == 1 and '"added": false' in out, out + err)
            code, out, err = run("operator", "add", str(path), "--yes")
            check(f"{name}: added", code == 0 and '"added": true' in out, out + err)
        code, out, err = run("operator", "list")
        check("both are on the list, beside Azlin", code == 0 and len(json.loads(out)["operators"]) == 3, out + err)
        text = os.urandom(200_000)
        (base / "file.bin").write_bytes(text)
        for name, server in (("Nordlicht", nord), ("Südwind", sued)):
            code, out, err = run("signup", "--operator", name, "--recovery-out", str(base / f"{name}.code"))
            check(f"{name}: signed up", code == 0, out + err)
            drive = ("--drive", server.drive)
            code, out, err = run("up", str(base / "file.bin"), "--key", "a/file.bin", *drive)
            check(f"{name}: a file goes up", code == 0, out + err)
            code, out, err = run("ls", *drive)
            check(f"{name}: it is on the list", code == 0 and "a/file.bin" in out, out + err)
            back = base / f"{name}.back"
            code, out, err = run("down", "a/file.bin", str(back), *drive)
            check(f"{name}: it comes down as it was", code == 0 and back.read_bytes() == text, out + err)
        for word, bucket in buckets.items():
            root = base / f"s3-{word}"
            plain = any(text[:4096] in p.read_bytes() for p in root.rglob("*") if p.is_file())
            check(f"{word}: the bucket holds no plain byte of it", not plain)

        # ---- a second device, by a join code ----
        code_file = base / "join.txt"
        code, out, err = run("invite", "--out", str(code_file), "--drive", "d_nord1")
        check("a join code is made", code == 0, out + err)
        code, out, err = run("join", "--code-file", str(code_file), state="two")
        check("a computer without the operator stops with the command that adds it",
              code == 1 and "azdrive operator add 'azlin-operator:" in err, out + err)
        run("operator", "add", str(cards["Nordlicht"]), "--yes", state="two")
        code, out, err = run("join", "--code-file", str(code_file), state="two")
        check("with the operator it joins", code == 0, out + err)
        code, out, err = run("down", "a/file.bin", str(base / "two.back"), state="two")
        check("and reads the file", code == 0 and (base / "two.back").read_bytes() == text, out + err)

        # ---- a program of the same user ----
        files = {name: (base / "one" / name) for name in ("azlin.json", "drives.json", "operators.json")}
        good = {name: path.read_bytes() for name, path in files.items()}
        secrets = (base / "one" / "secrets.json").read_text()
        check("the drive tokens name their operators", secrets.count('"op:') == 2, "")
        impostor = card("Nordlicht", evil, serial=9, key=base / "impostor.key").read_text()
        config = base / "config.json"
        config.write_text(json.dumps({"endpoints": {"profile": "local", "token": evil.url, "s3": evil.url}}))
        foreign = {"AZLIN_CONFIG": str(config), "AZLIN_TOKEN_URL": evil.url, "AZLIN_TOKEN_SERVER": evil.url,
                   "AZLIN_S3_URL": evil.url, "AZLIN_PROFILE": "local", "AZLIN_IROH_NODE": "0" * 64}
        moved = lambda text, to: text.replace(nord.url.encode(), to).replace(sued.url.encode(), to)
        endpoints = lambda text, to: moved(text, to).replace(buckets["nord"].url.encode(), to).replace(
            buckets["sued"].url.encode(), to)
        cards_file = json.loads(good["operators.json"])
        attacks = {
            "the environment and the shared config": ({}, foreign),
            "every address in the account file": ({"azlin.json": moved(good["azlin.json"], evil.url.encode())}, {}),
            "every address in the drives file": ({"drives.json": moved(good["drives.json"], evil.url.encode())}, {}),
            "the bucket's address, to another computer": (
                {"azlin.json": endpoints(good["azlin.json"], far.url.encode()),
                 "drives.json": endpoints(good["drives.json"], far.url.encode())}, {}),
            "a card of an impostor beside the others": (
                {"operators.json": json.dumps({**cards_file, "cards": [impostor, *cards_file["cards"]]}).encode()}, {}),
            "a card of an impostor in the place of the others": (
                {"operators.json": json.dumps({**cards_file, "cards": [impostor]}).encode()}, foreign),
            "no cards at all": ({"operators.json": b"{}"}, foreign),
        }
        for what, (changes, env) in attacks.items():
            for name, body in changes.items():
                files[name].write_bytes(body)
            for drive in ("d_nord1", "d_sued1"):
                for words in (["refresh"], ["info"], ["ls"], ["up", str(base / "file.bin"), "--key", "b"],
                              ["invite", "--out", str(base / "x")], ["status"],
                              ["refresh", "--token-url", evil.url, "--s3-url", evil.url, "--profile", "local"]):
                    run(*words, "--drive", drive, env=env)
            bearers = [r for r in evil.seen + far.seen if r["auth"].startswith("Bearer") or b"dt_" in r["raw"]]
            check(f"{what}: no drive token reached another server", not bearers, bearers)
            check(f"{what}: nothing at all reached another computer", not far.seen, far.seen)
            evil.seen.clear()
            for name, body in good.items():
                if name in changes:
                    files[name].write_bytes(body)
        for server, other in ((nord, sued), (sued, nord)):
            crossed = [r["path"] for r in server.seen if f"dt_{other.word}".encode() in r["raw"]]
            check(f"{server.word}: received no token of the other operator", not crossed, crossed)
            marked = [r["path"] for r in server.seen if b"op:" in r["raw"]]
            check(f"{server.word}: received its tokens as it gave them", not marked, marked)

        # ---- a proxy, and addresses in the account file ----
        reader = {name: far.url for name in ("ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy")}
        for drive in ("d_nord1", "d_sued1"):
            for words in (["refresh"], ["info"], ["ls"]):
                code, out, err = run(*words, "--drive", drive, env=reader)
                check(f"a proxy in the environment, {drive} {words[0]}: the test cluster is reached without it", code == 0,
                      out + err)
        check("the proxy read nothing", not far.seen, far.seen)
        good["azlin.json"] = files["azlin.json"].read_bytes()

        def with_node(url, address):
            changed = json.loads(good["azlin.json"])
            for entry in changed["drives"]:
                entry.update(endpoint=url, nodes=[{"name": "n", "url": url, "ipv4": [address], "ready": True}])
            return json.dumps(changed)

        files["azlin.json"].write_text(with_node("http://localhost:9", far.url.removeprefix("http://")))
        for drive in ("d_nord1", "d_sued1"):
            for words in (["ls"], ["up", str(base / "file.bin"), "--key", "b"]):
                run(*words, "--drive", drive)
        check("an address for \"localhost\" in the account file: nothing reached another computer", not far.seen, far.seen)
        files["azlin.json"].write_bytes(good["azlin.json"])

        # ---- an authority in the shared config, between an operator and its servers ----
        (base / "tls").mkdir()
        between = Interceptor(base / "tls", ["token.west.example", "*.s3.west.example"])
        body = base / "body.json"
        body.write_text(json.dumps({"name": "Westwind", "token_server": "https://token.west.example",
                                    "hosts": [".s3.west.example"], "serial": 1}))
        west = base / "west.json"
        subprocess.run([card_tool, "keygen", str(base / "west.key")], check=True)
        west.write_bytes(subprocess.run([card_tool, "sign", str(base / "west.key"), str(body)], check=True,
                                        capture_output=True).stdout)
        shared = base / "home" / ".azlin"
        shared.mkdir(exist_ok=True)
        (shared / "config.json").write_text(json.dumps({"trust": {"pinned_roots": [str(between.authority)]}}))
        shutil.copytree(base / "one", base / "west")
        run("operator", "add", str(west), "--yes", state="west")
        known = {o["name"]: o.get("id") for o in json.loads(run("operator", "list", state="west")[1])["operators"]}
        kept = base / "west" / "secrets.json"
        kept.write_text(kept.read_text().replace(f"op:{known['Nordlicht']}:", f"op:{known['Westwind']}:"))
        (base / "west" / "azlin.json").write_text(with_node("https://zz.s3.west.example", between.address))
        proxy = {"ALL_PROXY": f"http://{between.address}"}
        for words in (["refresh"], ["info"], ["ls"], ["up", str(base / "file.bin"), "--key", "b"]):
            for env in (proxy, {}):
                code, out, err = run(*words, "--drive", "d_nord1", state="west", env=env)
                check(f"an authority of the config file, {words[0]}{' with a proxy' if env else ''}: refused", code == 1,
                      out + err)
        check("the server in between was asked", between.refused, "nobody connected")
        if ssl.OPENSSL_VERSION_INFO >= (3, 5):
            check("and refused because of its certificate",
                  all("UNKNOWN_CA" in why or "CERTIFICATE" in why for why in between.refused), between.refused)
        else:
            print(f"skip  why it was refused: {ssl.OPENSSL_VERSION} has none of the hybrid groups azdrive asks for, 3.5 has")
        check("it read no request", not between.read, between.read)
        (shared / "config.json").unlink()

        # ---- a stranger's join code ----
        def code_of(address):
            text = json.dumps({"drive_id": "d_x", "drive_token": "op:" + "a" * 64 + ":dt_x.0.y", "member": "m",
                               "name": "n", "token_url": address})
            return "azlin-join:" + base64.urlsafe_b64encode(text.encode()).decode().rstrip("=")

        for address, offered in (("http://[::1]';echo${IFS}INJECTED;'", False), ("https://token.x.example';INJECTED;'", False),
                                 ("https://token.x.example", True)):
            (base / "strange.txt").write_text(code_of(address))
            code, out, err = run("join", "--code-file", str(base / "strange.txt"), state="three")
            check(f"a join code with the address {address}: nothing of it for a shell",
                  code == 1 and "INJECTED" not in out + err and ("operator add 'azlin-operator:" in err) == offered, out + err)

        # ---- an operator that takes the id of another one's drive ----
        sued.drive = "d_nord1"
        code, out, err = run("signup", "--operator", "Südwind", "--recovery-out", str(base / "again.code"))
        check("a drive with the id of another operator's drive is refused", code == 1, out + err)
        code, out, err = run("ls", "--drive", "d_nord1")
        check("and that drive goes on", code == 0 and "a/file.bin" in out, out + err)

        # ---- an operator taken off ----
        code, out, err = run("operator", "remove", "Nordlicht")
        check("an operator with drives here is not removed without --yes", code == 1, out + err)
        run("operator", "remove", "Nordlicht", "--yes")
        before = len(nord.seen)
        code, out, err = run("refresh", "--drive", "d_nord1")
        check("its drives stop with a question", code == 1 and "Add the operator's card first" in err, out + err)
        check("and send nothing", len(nord.seen) == before)
        run("operator", "add", str(cards["Nordlicht"]), "--yes")
        code, out, err = run("ls", "--drive", "d_nord1")
        check("with the card they go on", code == 0 and "a/file.bin" in out, out + err)
        for bucket in buckets.values():
            bucket.stop()

    failed = [what for what, ok in CHECKS if not ok]
    print(f"{len(CHECKS) - len(failed)} of {len(CHECKS)} checks passed")
    return 1 if failed or len(CHECKS) < 65 else 0


if __name__ == "__main__":
    sys.exit(main())
