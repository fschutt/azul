#!/usr/bin/env python3
"""run.py: does a failure stay a failure? The conformance suite of the tools that start or judge other programs.

  run.py --engine WASMER --files DIR [--index INDEX_JSON] [--base DIR] [--tool NAME]... [--case ID]... [--out FILE] [--jobs N] [--strict] [--online]

A case of cases.json is a script that runs in the guest the way azci runs a step: the pinned bash and coreutils as the base, the tools of the case by
name, the files of the case in /work. Its exit code has to be the documented one.
  ok           the documented code
  FALSE PASS   a failure that ended with 0, or a wrong output with 0: the tool is not to be used and not to be uploaded
  WRONG CODE   a failure with another code than the documented one
  KNOWN GAP    the case names the gap and the code that it gives today (today_code, and in today what it prints); it is counted and printed at every run. A gap that
               ends with 0 needs "accepted" as well: who decided it, and when
  GAP CLOSED   the case passes now: take the gap out of it. It fails the run until that is done
  GAP CHANGED  another failure than the known one. It fails the run
  NOT RUN      the guest did not start, or a program of the case is not in it. It fails the run: a case that wants 1 or 127 would count this as ok
  SKIP         a tool of the case is not among the files; never silent
DIR holds the tools as NAME.webc or NAME.wasm. --base holds bash.webc, coreutils.webc, wasix-coreutils.webc and wasix-dash.webc, the base of a job of azci (default: DIR). --strict: a WRONG CODE fails the run too.
FILE gets one record for each tool: its sha384, the cases and whether it is proven, and one for the engine: its sha384, whether the run was complete
and how it ended. upload.py takes no tool and no engine without it: put FILE as conformance.json beside ingest.json.
A case with "ca" is about the certificate authorities of the guest. It has the network and two https servers of this program, $TLS_IN and $TLS_OUT, each under
a root made for this run; /work/ca-out.pem is the root of $TLS_OUT. The guest gets the folder and the variables that azci gives a job (ca-bundle/guest.json), with
  "ca": "bundle"  the file ca-bundle.pem of DIR and the root of $TLS_IN behind it
  "ca": "test"    the root of $TLS_IN alone: a tool that still trusts others has a list of its own
A case with "online" asks a real site. It runs with --online only, and a run without it says how many it left out.
Before the script of a case, the guest prints a mark and looks for every program that the case needs ("programs").
A case with a "door" runs with --net-via: the door is an HTTP proxy of this program that knows the addresses of the case. $BAIT is the port of a
listener on this machine, TCP and UDP, that the guest must not reach; "asked" is what the door has to be asked for, and nothing else.
A case with "git" has a git server of its own under the root of $TLS_IN (a "ca" case): $FORGE holds public.git, private.git (a login: x-access-token and
t0ken), guarded.git (a hook refuses the branch protected) and super.git (public.git as a submodule); $FORGE_OUT is the same one with a certificate of
$TLS_OUT. A door leads to it with {"git": true} as the answer for an address; then "asked" says whom the door is asked for, and not how often.
Exit codes: 0 good, 1 a false pass, a case that did not run or a gap that is not the known one (or, with --strict, a wrong code), 2 usage.
"""
import argparse
import base64
import concurrent.futures
import hashlib
import http.server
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
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
CA = HERE.parent / "ca-bundle"
# An engine without join-exit-code.patch gives a parent 79 for every exit code of a child from 80 to 255.
ENGINE_GAP = "the engine gives a parent 79 for the exit codes of a child above 79 (join-exit-code.patch)"
# What azci gives a job (GUEST_PATH in libs/azci/src/runner.rs).
PATH = "PATH=/usr/local/bin:/usr/local/sbin:/usr/bin:/usr/sbin:/bin:/sbin"
STARTED = "azci-conformance: the guest runs"
ABSENT = "azci-conformance: not in the guest: "
MANIFEST = '[package]\nname = "azci/tool"\nversion = "0.1.0"\ndescription = "a tool"\n\n[[module]]\nname = "program"\nsource = "program.wasm"\n\n[[command]]\nname = "%s"\nmodule = "program"\nrunner = "wasi"\n'


def sha384(path):
    h = hashlib.sha384()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return "sha384:" + h.hexdigest()


def aslist(value):
    return value if isinstance(value, list) else [value]


def load(path):
    """The cases, and those of a tool once more for each tool that takes its place (same_as)."""
    data = json.loads(path.read_text())
    cases = list(data["cases"])
    for new, old in data["same_as"].items():
        swap = lambda names: [new if n == old else n for n in names]
        cases += [{**c, "id": f"{new}:{c['id']}", "judged": [new], "tools": swap(c["tools"])} for c in data["cases"] if old in c["judged"] and new not in c["judged"]]
    return cases


class Https(http.server.ThreadingHTTPServer):
    """An https server on a free port of 127.0.0.1 that serves a folder. A client that refuses its certificate is no error here."""

    daemon_threads = True

    def __init__(self, certificate, folder, handler=None):
        self.context, self.folder, self.handler = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER), folder, handler or Quiet
        self.context.load_cert_chain(certificate)
        super().__init__(("127.0.0.1", 0), self.handler)
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def finish_request(self, request, client_address):
        request.settimeout(30)
        try:  # in the thread of the request: a client that says nothing must not hold up the others
            with self.context.wrap_socket(request, server_side=True) as tls:
                self.handler(tls, client_address, self, directory=self.folder)
                tls.unwrap()  # a client that reads to the end has to see a proper one
        except OSError:
            pass


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


class Forge:
    """A git server for one case: the program `git http-backend` of this machine behind two https addresses. What the case pushes is gone afterwards."""

    LOGIN = base64.b64encode(b"x-access-token:t0ken").decode()

    def __init__(self, folder, certificates):
        self.folder = folder
        self.env = {**{k: v for k, v in os.environ.items() if not k.startswith("GIT_")}, "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null", "HOME": str(folder), "LC_ALL": "C",
                    **{f"GIT_{who}_{what}": value for who in ("AUTHOR", "COMMITTER") for what, value in (("NAME", "azci"), ("EMAIL", "azci@example.org"), ("DATE", "1700000000 +0000"))}}
        work = folder / "work"
        self.git("init", "-q", "-b", "main", str(work))
        for n in range(1, 6):
            (work / "hello.txt").write_text(f"hello {n}\n")
            self.git("add", "-A", at=work)
            self.git("commit", "-q", "-m", f"commit {n}", at=work)
            if n == 3:
                self.git("tag", "-a", "v1", "-m", "the first", at=work)
        for name in ("public", "private", "guarded"):
            self.bare(work, name)
        hook = folder / "guarded.git" / "hooks" / "pre-receive"
        hook.parent.mkdir(exist_ok=True)
        hook.write_text("#!/bin/sh\nwhile read -r old new ref; do [ \"$ref\" != refs/heads/protected ] || { echo 'the branch is protected'; exit 1; }; done\n")
        hook.chmod(0o755)
        self.git("-c", "protocol.file.allow=always", "submodule", "--quiet", "add", str(folder / "public.git"), "part", at=work)
        self.git("config", "-f", ".gitmodules", "submodule.part.url", "../public.git", at=work)
        self.git("commit", "-q", "-am", "with a part", at=work)
        self.bare(work, "super")
        self.servers = {name: Https(certificate, str(folder), self.handler()) for name, certificate in certificates.items()}

    def git(self, *args, at=None):
        subprocess.run(["git", *args], cwd=at, env=self.env, check=True, capture_output=True)

    def bare(self, work, name):
        self.git("clone", "-q", "--bare", "--no-local", str(work), str(self.folder / f"{name}.git"))
        self.git("config", "http.receivepack", "true", at=self.folder / f"{name}.git")

    def handler(self):
        forge = self

        class Backend(Quiet):
            protocol_version = "HTTP/1.1"

            def body(self):
                if "chunked" in self.headers.get("Transfer-Encoding", ""):
                    parts = []
                    while size := int(self.rfile.readline().split(b";")[0], 16):
                        parts.append(self.rfile.read(size))
                        self.rfile.readline()
                    self.rfile.readline()
                    return b"".join(parts)
                return self.rfile.read(int(self.headers.get("Content-Length") or 0))

            def do_GET(self):
                path, _, query = self.path.partition("?")
                body = self.body()
                if path.startswith("/private.git/") and self.headers.get("Authorization", "").partition(" ")[::2] not in ((scheme, Forge.LOGIN) for scheme in ("Basic", "basic")):
                    self.answer(401, [("WWW-Authenticate", 'Basic realm="azci"')], b"who are you?\n")
                    return
                env = {**forge.env, "GIT_PROJECT_ROOT": str(forge.folder), "GIT_HTTP_EXPORT_ALL": "1", "PATH_INFO": path, "QUERY_STRING": query, "REQUEST_METHOD": self.command,
                       "CONTENT_TYPE": self.headers.get("Content-Type", ""), "CONTENT_LENGTH": str(len(body)), "HTTP_CONTENT_ENCODING": self.headers.get("Content-Encoding", ""),
                       "GIT_PROTOCOL": self.headers.get("Git-Protocol", ""), "REMOTE_ADDR": "127.0.0.1", "SERVER_PROTOCOL": "HTTP/1.1"}
                ran = subprocess.run(["git", "http-backend"], env=env, input=body, capture_output=True)
                head, _, rest = ran.stdout.partition(b"\r\n\r\n")
                pairs = [tuple(part.strip() for part in line.split(":", 1)) for line in head.decode("latin-1").split("\r\n") if ":" in line]
                status = next((int(value.split()[0]) for name, value in pairs if name.lower() == "status"), 200 if pairs else 500)
                self.answer(status, [(name, value) for name, value in pairs if name.lower() not in ("status", "content-length")], rest)

            do_POST = do_GET

            def answer(self, status, pairs, body):
                self.send_response(status)
                for name, value in [*pairs, ("Content-Length", str(len(body)))]:
                    self.send_header(name, value)
                self.end_headers()
                self.wfile.write(body)

        return Backend

    def port(self, name):
        return self.servers[name].server_address[1]

    def words(self):
        return [w for variable, name in (("FORGE", "in"), ("FORGE_OUT", "out")) for w in ("--env", f"{variable}=https://127.0.0.1:{self.port(name)}")]

    def close(self):
        for server in self.servers.values():
            server.shutdown()
            server.server_close()
        shutil.rmtree(self.folder, ignore_errors=True)


class Authorities:
    """The two servers of the cases with "ca", and the folders of a guest."""

    def __init__(self, work, bundle):
        self.work, self.bundle = work, bundle
        self.guest = json.loads((CA / "guest.json").read_text())
        site = work / "site"
        (site / "simple" / "azcitest").mkdir(parents=True)
        (site / "hello.txt").write_text("hello\n")
        (site / "simple" / "azcitest" / "index.html").write_text('<!DOCTYPE html><html><body><a href="azcitest-1.0-py3-none-any.whl">azcitest-1.0-py3-none-any.whl</a></body></html>\n')
        with zipfile.ZipFile(site / "simple" / "azcitest" / "azcitest-1.0-py3-none-any.whl", "w") as wheel:
            wheel.writestr("azcitest-1.0.dist-info/METADATA", "Metadata-Version: 2.1\nName: azcitest\nVersion: 1.0\n")
            wheel.writestr("azcitest-1.0.dist-info/WHEEL", "Wheel-Version: 1.0\nGenerator: azci\nRoot-Is-Purelib: true\nTag: py3-none-any\n")
            wheel.writestr("azcitest-1.0.dist-info/RECORD", "")
        self.certificates = {name: self.certificate(name) for name in ("in", "out")}
        self.servers = {name: Https(certificate, str(site)) for name, certificate in self.certificates.items()}
        self.folders = {"test": self.folder("test", self.root("in")), "bundle": bundle and self.folder("bundle", bundle.read_bytes() + self.root("in"))}

    def root(self, name):
        return (self.work / f"{name}-root.pem").read_bytes()

    def certificate(self, name):
        """A root, and a file with a certificate for 127.0.0.1 under it and its key."""
        at = lambda suffix: str(self.work / (name + suffix))
        key = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes"]
        def openssl(*args):
            subprocess.run(["openssl", *args], check=True, capture_output=True)
        openssl("req", "-x509", *key, "-keyout", at("-root.key"), "-out", at("-root.pem"), "-days", "30", "-subj", f"/O=azci/CN=azci test root {name}",
                "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign,cRLSign")
        openssl("req", *key, "-keyout", at(".key"), "-out", at(".csr"), "-subj", "/O=azci/CN=localhost")
        pathlib.Path(at(".ext")).write_text("subjectAltName=DNS:localhost,DNS:forge.test,IP:127.0.0.1\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\n"
                                            "extendedKeyUsage=serverAuth\nauthorityKeyIdentifier=keyid\nsubjectKeyIdentifier=hash\n")
        openssl("x509", "-req", "-in", at(".csr"), "-CA", at("-root.pem"), "-CAkey", at("-root.key"), "-CAcreateserial", "-days", "20", "-extfile", at(".ext"), "-out", at(".pem"))
        both = pathlib.Path(at("-server.pem"))
        both.write_text(pathlib.Path(at(".pem")).read_text() + pathlib.Path(at(".key")).read_text())
        return both

    def folder(self, name, authorities):
        folder = self.work / f"trust-{name}"
        for file, data in [*((n, authorities) for n in self.guest["names"]), *((n, (CA / own).read_bytes()) for n, own in self.guest["files"].items())]:
            (folder / file).parent.mkdir(parents=True, exist_ok=True)
            (folder / file).write_bytes(data)
        return folder

    def words(self, which, tools, open_net=True):
        """The arguments of the engine, as wasmer_args of azci makes them. With a door the network of the guest is the door."""
        of_tools = lambda key: [self.guest[key][t] for t in tools if t in self.guest[key]]
        out = ["--net"] if open_net else []
        for part, place in [*self.guest["mounts"], *(m for mounts in of_tools("mounts_of") for m in mounts)]:
            out += ["--volume-ro", f"{self.folders[which] / part}:{place}"]
        variables = dict(self.guest["variables"])
        for more in of_tools("variables_of"):
            variables.update(more)
        variables.update({f"TLS_{name.upper()}": f"https://127.0.0.1:{server.server_address[1]}" for name, server in self.servers.items()})
        return out + [w for k, v in variables.items() for w in ("--env", f"{k}={v}")]


class Door:
    """The one place that a guest with --net-via may reach, and a listener beside it that it must not reach."""

    def __init__(self, answers, forge=None):
        self.answers, self.forge, self.asked, self.leaked = answers, forge, [], []
        self.door, self.bait = (socket.create_server(("127.0.0.1", 0)) for _ in range(2))
        self.port, self.bait_port = self.door.getsockname()[1], self.bait.getsockname()[1]
        self.packets = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.packets.bind(("127.0.0.1", self.bait_port))
        for work in (self.serve, self.watch, self.listen):
            threading.Thread(target=work, daemon=True).start()

    @staticmethod
    def head(connection):
        text = b""
        while not text.endswith(b"\r\n\r\n") and len(text) < 65536:
            byte = connection.recv(1)
            if not byte:
                break
            text += byte
        return text.decode("latin-1")

    def serve(self):
        while True:
            try:
                connection = self.door.accept()[0]
            except OSError:
                return
            threading.Thread(target=self.answer, args=(connection,), daemon=True).start()

    def answer(self, connection):
        with connection:
            try:
                connection.settimeout(30)
                words = (self.head(connection).split("\r\n")[0] + "  ").split(" ")
                target = words[1] if words[0] == "CONNECT" else " ".join(words).strip()
                self.asked.append(target)
                if target not in self.answers:
                    connection.sendall(b"HTTP/1.1 403 Forbidden\r\n\r\n")
                    return
                connection.sendall(b"HTTP/1.1 200 OK\r\n\r\n")
                if isinstance(self.answers[target], dict):
                    self.lead(connection, socket.create_connection(("127.0.0.1", self.forge.port("in"))))
                    return
                self.head(connection)
                body = self.answers[target].encode()
                connection.sendall(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: %d\r\n\r\n" % len(body) + body)
            except OSError:
                pass

    @staticmethod
    def lead(guest, server):
        def one_way(a, b):
            try:
                while data := a.recv(65536):
                    b.sendall(data)
                b.shutdown(socket.SHUT_WR)
            except OSError:
                pass
        guest.settimeout(120)
        with server:
            back = threading.Thread(target=one_way, args=(server, guest), daemon=True)
            back.start()
            one_way(guest, server)
            back.join(120)

    def watch(self):
        while True:
            try:
                self.bait.accept()[0].close()
            except OSError:
                return
            self.leaked.append("a TCP connection")

    def listen(self):
        while True:
            try:
                self.packets.recvfrom(4096)
            except OSError:
                return
            self.leaked.append("a UDP packet")

    def close(self):
        for one in (self.door, self.bait, self.packets):
            try:
                one.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            one.close()


class Suite:
    def __init__(self, engine, files, base, work, timeout):
        self.engine, self.files, self.work, self.timeout = engine, files.resolve(), work.resolve(), timeout
        self.registry = work / "registry"
        for name, version in (("bash", "1.0.26"), ("coreutils", "1.0.27")):
            place = self.registry / "wasmer" / name
            place.mkdir(parents=True)
            shutil.copyfile(base / f"{name}.webc", place / f"{version}.webc")
        self.packages = {}
        # what azci gives a job besides the shell and its coreutils: dash as sh, and the GNU coreutils
        self.besides = [f for f in (base.resolve() / "wasix-dash.webc", base.resolve() / "wasix-coreutils.webc") if f.is_file()]
        self.authorities = None

    def file_of(self, tool):
        for suffix in (".webc", ".wasm", ".pem"):
            path = self.files / (tool + suffix)
            if path.is_file():
                return path
        return None

    def package(self, tool):
        """What --use takes: the package, or one made of a single program, as azci makes it (its command has the name of the tool)."""
        if tool not in self.packages:
            path = self.file_of(tool)
            if path is not None and path.suffix == ".wasm":
                source = self.work / "source" / tool
                source.mkdir(parents=True)
                shutil.copyfile(path, source / "program.wasm")
                (source / "wasmer.toml").write_text(MANIFEST % tool)
                made = self.work / f"{tool}.webc"
                subprocess.run([self.engine, "package", "build", "--out", str(made), str(source)], check=True, capture_output=True)
                path = made
            elif path is not None:
                # the engine writes NAME.webc.sha256 beside a package and trusts it for good: a file that was replaced under its name would
                # run as the old one. Here the name holds the digest, in a folder of this run.
                own = self.work / f"{tool}-{sha384(path)[7:39]}.webc"
                try:
                    os.link(path.resolve(), own)
                except OSError:
                    shutil.copyfile(path, own)
                path = own
            self.packages[tool] = path
        return self.packages[tool]

    def run(self, case):
        """(verdict, exit code, last line of output)"""
        if "git" in case and "forge" not in case:
            if shutil.which("git") is None:
                return "SKIP", None, "no git on this machine for the server"
            forge = Forge(pathlib.Path(tempfile.mkdtemp(prefix="forge-", dir=self.work)), self.authorities.certificates)
            try:
                return self.run({**case, "forge": forge})
            finally:
                forge.close()
        if "door" in case:
            door, leaked = Door(case["door"], case.get("forge")), []
            try:
                verdict, code, last = self.start({**case, "flags": [*case.get("flags", []), f"--net-via=127.0.0.1:{door.port}"], "env": [*case.get("env", []), f"BAIT={door.bait_port}"]})
                leaked = list(door.leaked)  # the end of the listeners wakes them once more
            finally:
                door.close()
            if verdict in ("ok", "GAP CLOSED") and (leaked or (set(door.asked) != set(case["asked"]) if "git" in case else sorted(door.asked) != sorted(case["asked"]))):
                return "FALSE PASS", code, f"the guest got out: {leaked}, and the door was asked for {door.asked}"
            return verdict, code, last
        return self.start(case)

    def start(self, case):
        tools = [t for t in case.get("tools", []) if t not in ("bash", "coreutils")]
        missing = [t for t in tools if self.package(t) is None] + (["ca-bundle"] if case.get("ca") == "bundle" and self.file_of("ca-bundle") is None else [])
        if missing:
            return "SKIP", None, "not there: " + ", ".join(missing)
        folder = pathlib.Path(tempfile.mkdtemp(prefix="case-", dir=self.work))
        for name, text in case.get("files", {}).items():
            path = folder / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
            path.chmod(0o755)
        command = [self.engine, "run", "--cranelift", "--stack-size", "33554432", *case.get("flags", []), "wasmer/bash", "--include-webc", str(self.registry), "--offline",
                   "--env", PATH, "--env", "HOME=/tmp", "--env", "PWD=/work", *[w for e in case.get("env", []) for w in ("--env", e)]]
        for tool in tools:
            command += ["--use", str(self.packages[tool])]
        if "entry" not in case:  # in front of the sh and the coreutils that the shell brings, as azci gives a job its base
            command += [word for file in self.besides for word in ("--use", str(file))]
        if "ca" in case:
            (folder / "ca-out.pem").write_bytes(self.authorities.root("out"))
            command += self.authorities.words(case["ca"], tools, open_net="door" not in case)
            if "forge" in case:
                command += case["forge"].words()
        if "entry" in case:  # the program itself, without a shell around it: a package whose programs the base has as well
            at = command.index("wasmer/bash")
            command = [*command[:at], str(self.packages[case["tools"][0]]), "--entrypoint", case["entry"], "--use", str(self.registry / "wasmer/bash/1.0.26.webc"),
                       "--volume", f"{folder}:/work", "--cwd", "/work", "--env", PATH, "--env", "HOME=/tmp", "--", *case["args"]]
            return self.judge(case, command, folder, marked=False)
        look = "".join(f"command -v {p} >/dev/null || {{ echo '{ABSENT}{p}' >&2; exit 113; }}\n" for p in case["programs"])
        command += ["--volume", f"{folder}:/work", "--cwd", "/work", "--", "-c", f"echo '{STARTED}' >&2\n{look}{case['script']}"]
        return self.judge(case, command, folder, marked=True)

    def judge(self, case, command, folder, marked):
        try:
            ran = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, timeout=case.get("timeout", self.timeout))
            code, out, said = ran.returncode, ran.stdout.decode("utf-8", "replace"), (ran.stdout + ran.stderr).decode("utf-8", "replace")
        except subprocess.TimeoutExpired:
            code, out, said = "timeout", "", ""
        finally:
            shutil.rmtree(folder, ignore_errors=True)
        last = next((line for line in reversed(said.splitlines()) if line.strip() and line != STARTED), "")[:200]
        if code != "timeout" and (ABSENT in said or (STARTED not in said if marked else "failed to query package" in said or "Unable to" in said)):
            return "NOT RUN", code, last
        want = aslist(case["want"])
        good = code in want and all(line in said for line in case.get("says", "").split("\n")) and case.get("stdout") in (None, out)
        if good:
            return ("GAP CLOSED" if "gap" in case else "ok"), code, last
        if code == 0 and 0 not in want and not ("gap" in case and "accepted" in case):  # whatever the case knows, unless somebody has decided it
            return "FALSE PASS", code, last
        if "gap" in case and code in aslist(case.get("today_code", code)) and all(line in said for line in case.get("today", "").split("\n")):
            return "KNOWN GAP", code, case["gap"]
        if "gap" in case:
            return "GAP CHANGED", code, last
        if code == 0:  # the job goes on with the wrong output
            return "FALSE PASS", code, last
        if code == 79 and any(isinstance(w, int) and w > 79 for w in want):
            return "WRONG CODE", code, ENGINE_GAP
        return "WRONG CODE", code, last


def main(argv=None):
    parser = argparse.ArgumentParser(description="Does a failure stay a failure?")
    parser.add_argument("--engine", required=True)
    parser.add_argument("--files", required=True, type=pathlib.Path)
    parser.add_argument("--base", type=pathlib.Path)
    parser.add_argument("--tool", action="append", default=[])
    parser.add_argument("--case", action="append", default=[])
    parser.add_argument("--out", type=pathlib.Path)
    parser.add_argument("--jobs", type=int, default=2)
    parser.add_argument("--timeout", type=int, default=180)
    parser.add_argument("--strict", action="store_true")
    parser.add_argument("--online", action="store_true")
    args = parser.parse_args(argv)
    os.environ["TZ"] = "UTC"  # V8 takes the zone of the computer: a server in Berlin closed the gap of linux-tz-node
    cases = load(HERE / "cases.json")
    if len({c["id"] for c in cases}) != len(cases):
        print("cases.json has an id twice", file=sys.stderr)
        return 2
    cases = [c for c in cases if (not args.case or c["id"] in args.case) and (not args.tool or set(args.tool) & set(c["judged"]))]
    left_out = [c["id"] for c in cases if c.get("online") and not args.online]
    cases = [c for c in cases if c["id"] not in left_out]
    if not cases:
        print("no case fits: nothing was proven" + (" (--online runs those that ask a real site)" if left_out else ""), file=sys.stderr)
        return 2
    counts, records = {}, {}
    with tempfile.TemporaryDirectory(prefix="conformance-") as work:
        suite = Suite(args.engine, args.files, args.base or args.files, pathlib.Path(work), args.timeout)
        for case in cases:  # one after the other: two threads must not pack one tool at the same time
            for tool in case.get("tools", []):
                if tool not in ("bash", "coreutils"):
                    suite.package(tool)
        if any("ca" in c for c in cases):
            suite.authorities = Authorities(suite.work, suite.file_of("ca-bundle"))
        with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
            for case, (verdict, code, said) in zip(cases, pool.map(suite.run, cases)):
                counts[verdict] = counts.get(verdict, 0) + 1
                print(f"{verdict:10} | {case['id']} | want {case['want']} got {code} | {said if verdict != 'ok' else ''}", flush=True)
                for tool in case["judged"]:
                    records.setdefault(tool, {}).setdefault(verdict, []).append(case["id"])
        engine = subprocess.run([args.engine, "--version"], capture_output=True, text=True).stdout.strip()
        if args.out:
            out = {"engine": engine, "engine_sha384": sha384(shutil.which(args.engine) or args.engine), "complete": not args.case and not args.tool, "all_cases_of_a_tool": not args.case, "online": args.online, "counts": counts, "tools": {}}
            for tool, by in sorted(records.items()):
                # the base of a job is what ran, whatever the folder of the tools has under that name
                file = (args.base or args.files) / f"{tool}.webc" if tool in ("bash", "coreutils") else suite.file_of(tool)
                proven = "ok" in by and not {"FALSE PASS", "NOT RUN", "SKIP", "GAP CHANGED"} & set(by)
                # the shell under every case is the one of --base, which has this name in the store
                out["tools"]["azci-bash" if tool == "bash" else tool] = {"sha384": sha384(file) if file else None, "proven": proven, "cases": by}
            args.out.write_text(json.dumps(out, indent=1, sort_keys=True) + "\n")
    if left_out:
        print(f"LEFT OUT | {len(left_out)} cases ask a real site and run with --online only: {', '.join(left_out)}")
    print("SUMMARY | " + ", ".join(f"{k} {v}" for k, v in sorted(counts.items())))
    red = {"FALSE PASS", "NOT RUN", "GAP CLOSED", "GAP CHANGED"} | ({"WRONG CODE"} if args.strict else set())
    return 1 if red & set(counts) else 0


if __name__ == "__main__":
    sys.exit(main())
