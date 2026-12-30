#!/usr/bin/env python3
"""A network of azproxy with the real program: servers join, one is off for a while, one is taken out, one moves, a network is deleted.

  smoke-network-three.py AZPROXY OUT [--port N] [--mib N] [--only plain|kill]
  smoke-network-three.py AZPROXY OUT --key FILE --server NAME=USER@ADDRESS:PORT,SHA256:... --server ... [--port N] [--mib N] [--only plain|kill]

AZPROXY is the static program (musl) with the features `install` and `server`: it is the owner's program and the one of the servers. OUT is a
folder that is not there yet. Everything of the run is in it. The logs stay; the servers of the first form go after a round without a fault, because
their versions fill the disk.

The first form makes three servers out of this Linux computer, as an ordinary user. Each has a home folder in OUT and three ports from --port on
(default 28600) at 127.0.0.1. The owner's azproxy finds an `ssh` and a `systemctl` of this script in its PATH: the scripts that it sends to a server
run here with the home of that server, and a service is a process of this script. So the links between the servers, the signed lists and the
exchange of files are the real ones, and ssh and systemd are not part of this form.

The second form uses servers that are really there, two or more, over the ssh and the systemd that they have. azproxy is installed as a service of
the user (`--mode user --instance netrun`), with its ports open to the net while the run lasts: --port for the server itself, the next one for HTTPS,
the third for the other servers. A server where the user has an azproxy already is refused. At the end the services are stopped, and the last line
says how to take them away.

The steps, in two rounds. In the round `kill` a server is killed while it reads a file from another one, before each of the steps 4 to 6.
  1 create a network            2 the servers join              3 a site is deployed to the network, and every server has it
  4 one server is off during a deploy and catches up            5 one is taken out, also while it is off: it gets nothing new
  6 one moves to a second network and has the sites of that one 7 a network with a server in it is not deleted, an empty one is

Each step is one line. The first fault ends the run with status 1 and a line that says what is wrong. Only processes that this run started are ended.
"""
import argparse, binascii, contextlib, hashlib, http.client, json, os, random, re, shutil, signal, socket, subprocess, sys, threading, time

INSTANCE = "netrun"
SERVICE = f"azproxy-{INSTANCE}.service"
STATE = f".local/share/azproxy-{INSTANCE}"
UNIT = f".config/systemd/user/{SERVICE}"
PROGRAM = ".local/bin/azproxy"
MARK = re.compile(rb"run ([a-z0-9.-]+ \d+)<")
TRY_LATER, REFUSED = 75, 2
KEX = "mlkem768x25519-sha256"
FILM = "film.bin"


class Fault(Exception):
    """What is wrong, in one sentence."""


# ---- what is looked at on a server; the second form runs this part there ----

def page(port, host, path="/"):
    """The answer of the server for one host: its status (0: nobody answers), the version in the page, the size and the digest."""
    ask = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    try:
        ask.request("GET", path, headers={"Host": host})
        answer = ask.getresponse()
        digest, size, first = hashlib.sha256(), 0, b""
        while piece := answer.read(1 << 20):
            first = first or piece
            size += len(piece)
            digest.update(piece)
        found = MARK.search(first)
        return {"status": answer.status, "mark": found.group(1).decode() if found else None, "bytes": size, "sha256": digest.hexdigest()}
    except (OSError, http.client.HTTPException):
        return {"status": 0, "mark": None, "bytes": 0, "sha256": None}
    finally:
        ask.close()


def room(root):
    """The folder of the network that the server is in now. Each network has its own, and `now` leads to the one in use."""
    return os.path.join(root, "now")


def state(root):
    """The networks that the server is in by its own files, and the servers it has a link to."""
    try:
        networks = sorted(name[:-4] for name in os.listdir(os.path.join(room(root), "network")) if name.endswith(".txt"))
    except FileNotFoundError:
        networks = []
    try:
        with open(os.path.join(room(root), "peers.json"), encoding="utf-8") as file:
            seen = json.load(file)
    except (FileNotFoundError, ValueError):
        seen = {}
    # azproxy writes the file every five seconds. An old one says how it was once.
    is_fresh = abs(time.time() - seen.get("checked", 0)) <= 30
    peers = seen.get("peers") or [] if is_fresh else []
    return {"networks": networks, "is_fresh": is_fresh,
            "up": sorted(peer["name"] for peer in peers if peer.get("state") == "up"),
            "down": {peer["name"]: peer.get("problem") or "no reason given" for peer in peers if peer.get("state") != "up"}}


def incoming(root, host):
    """The names in the folder into which the files of a site are read."""
    try:
        return sorted(os.listdir(os.path.join(room(root), "sites", host, "incoming")))
    except FileNotFoundError:
        return []


def arrived(folder, old):
    """The bytes that are on the disk of the largest file that is being read into `folder`. A file may be made in its full length first. The names in
    `old` are what an earlier kill left there."""
    most = 0
    with contextlib.suppress(FileNotFoundError), os.scandir(folder) as entries:
        for entry in entries:
            if entry.name in old:
                continue
            with contextlib.suppress(FileNotFoundError):
                at = entry.stat()
                most = max(most, min(at.st_size, at.st_blocks * 512))
    return most


def break_in(root, port, host, want, size, seconds, old, strike):
    """Calls `strike` when a part of the file has arrived, and says how much of it was there then. `met`: that was in the middle of it. `came`: the
    version is there, or all of its file was before the strike."""
    folder, end, look = os.path.join(room(root), "sites", host, "incoming"), time.monotonic() + seconds, 0.0
    while time.monotonic() < end:
        if arrived(folder, old) >= size // 20:
            strike()
            there = arrived(folder, old)
            return {"met": 0 < there < size, "bytes": there, "came": not 0 < there < size}
        if time.monotonic() >= look:
            look = time.monotonic() + 0.5
            if page(port, host)["mark"] == want:
                return {"met": False, "bytes": 0, "came": True}
        time.sleep(0.0005)
    return {"met": False, "bytes": 0, "came": False}


def on_the_server(asked):
    """One question of the second form, answered on the server itself."""
    home = os.path.expanduser("~")
    root = os.path.join(home, STATE)
    env = {**os.environ, "XDG_RUNTIME_DIR": os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")}

    def ctl(*words):
        done = subprocess.run(["systemctl", "--user", *words], env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=90)
        return done.returncode, done.stdout.strip(), done.stderr.strip()

    def kill():
        pid = int(ctl("show", "-p", "MainPID", "--value", SERVICE)[1] or 0)
        if pid > 1:
            os.kill(pid, signal.SIGKILL)
        ctl("stop", SERVICE)

    match asked["word"]:
        case "page":
            return page(asked["port"], asked["host"], asked["path"])
        case "state":
            return state(root)
        case "incoming":
            return incoming(root, asked["host"])
        case "break":
            return break_in(root, asked["port"], asked["host"], asked["want"], asked["size"], asked["seconds"], asked["old"], kill)
        case "kill":
            kill()
            return {"code": 0, "said": ""}
        case "start" | "stop":
            code, out, err = ctl(asked["word"], SERVICE)
            return {"code": code, "said": err or out}
        case "log":
            done = subprocess.run(["journalctl", "--user", "-u", SERVICE, "--no-pager", "-o", "short-iso", "-n", "3000"], env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=90)
            return {"text": done.stdout}
        case "facts":
            return {"program": os.path.exists(os.path.join(home, PROGRAM))}
        case other:
            raise SystemExit(f"no such question: {other}")


# ---- the programs that azproxy finds in its PATH: this file under another name ----

def flags_of(words, with_value):
    """The options of an ssh program, each as (letter, value), and the words behind them."""
    flags, at = [], 0
    while at < len(words) and words[at].startswith("-") and words[at] != "--":
        if words[at][1:] in with_value:
            flags.append((words[at][1:], words[at + 1]))
            at += 2
        else:
            flags.append((words[at][1:], None))
            at += 1
    return flags, words[at + 1:] if words[at:at + 1] == ["--"] else words[at:]


def stand_in(name, words):
    """`ssh`, `scp`, `ssh-keyscan`, `systemctl` and what else a script of azproxy calls. A server that is away answers nobody."""
    base = os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0])))
    with open(os.path.join(base, "bed.json"), encoding="utf-8") as file:
        bed = json.load(file)

    def server_at(host, port):
        for server, about in bed["servers"].items():
            if (about["address"], about["ssh"]) == (host, int(port)):
                return server, about, os.path.exists(os.path.join(base, "away", server))
        raise SystemExit(f"{name}: {host}:{port} is no server of this run")

    def real():
        os.execv(f"/usr/bin/{name}", [name, *words])

    def refuse(host, port, log):
        line = f"ssh: connect to host {host} port {port}: Connection refused\n"
        if log:
            with open(log, "a", encoding="utf-8") as file:
                file.write(line)
        else:
            sys.stderr.write(line)
        return 255

    if name == "ssh":
        flags, rest = flags_of(words, set("oEpiQ"))
        said = dict(flags)
        if "Q" in said:
            if not bed["here"]:
                real()
            print(KEX)
            return 0
        host = rest[0].rpartition("@")[2]
        _, about, is_away = server_at(host, said["p"])
        if is_away:
            return refuse(host, said["p"], said.get("E"))
        if not bed["here"]:
            real()
        if "E" in said:
            with open(said["E"], "a", encoding="utf-8") as file:
                file.write(f"debug1: kex: algorithm: {KEX}\nAuthenticated to {host} ([{host}]:{said['p']}) using \"publickey\".\n")
        home = about["home"]
        os.chdir(home)
        env = {"HOME": home, "PATH": f"{base}/bin:/usr/bin:/bin", "LANG": "C.UTF-8", "XDG_RUNTIME_DIR": f"{home}/run"}
        # What sshd does with the text that ssh gives it. The text is the one of azproxy; this script puts nothing into it.
        os.execve("/bin/sh", ["sh", "-c", rest[1]], env)
    if name == "scp":
        flags, rest = flags_of(words, set("oPi"))
        said = dict(flags)
        login, _, there = rest[1].partition(":")
        host = login.rpartition("@")[2]
        _, about, is_away = server_at(host, said["P"])
        if is_away:
            return refuse(host, said["P"], None)
        if not bed["here"]:
            real()
        shutil.copyfile(rest[0], os.path.join(about["home"], there))
        return 0
    if name == "ssh-keyscan":
        flags, rest = flags_of(words, set("Tpt"))
        said = dict(flags)
        _, _, is_away = server_at(rest[0], said["p"])
        if is_away:
            return 1
        if not bed["here"]:
            real()
        if "ed25519" in said["t"].split(","):
            print(f"[{rest[0]}]:{said['p']} {bed['host_key']}")
        return 0
    if name == "systemctl":
        home = os.environ.get("HOME", "")
        server = next((server for server, about in bed["servers"].items() if about["home"] == home), None)
        if server is None or words[:1] != ["--user"]:
            raise SystemExit("systemctl: this one is for the servers of a run and their services of the user")
        os.chdir(base)
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as line:
            line.connect("manager")
            line.sendall(json.dumps({"server": server, "words": words[1:]}).encode() + b"\n")
            answer = json.loads(line.makefile("rb").readline())
        sys.stdout.write(answer["out"])
        return answer["code"]
    if name == "loginctl":
        # Whether services outlive the login is a setting of the real user, so nobody is asked and it is not switched.
        if words[:1] == ["show-user"]:
            print("yes")
        return 0
    if name == "journalctl":
        with open(os.path.join(base, "logs", f"{os.path.basename(os.environ['HOME'])}.log"), encoding="utf-8", errors="replace") as file:
            sys.stdout.writelines(file.readlines()[-12:])
        return 0
    # sudo: a run never has the rights of root, also on a computer that would give them.
    sys.stderr.write(f"{name}: this run has no root\n")
    return 1


STAND_INS = ("ssh", "scp", "ssh-keyscan", "systemctl", "loginctl", "journalctl", "sudo")


def become(words):
    """The process of a service: it says of itself that a manager started it, as systemd does, so azproxy puts no second process above it."""
    os.execve(words[0], words, {**os.environ, "SYSTEMD_EXEC_PID": str(os.getpid())})


class Manager:
    """The service manager of the first form: one process for each server, a child of this one, so its pid can belong to nobody else."""

    def __init__(self, base, homes):
        self.base, self.homes = base, homes
        self.lock = threading.RLock()
        self.running, self.wanted, self.odd = {}, set(), []
        self.line = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        # The path of a socket is short, and OUT may be long.
        os.chdir(base)
        self.line.bind("manager")
        self.line.listen(16)
        threading.Thread(target=self.listen, daemon=True).start()

    def listen(self):
        while True:
            try:
                line, _ = self.line.accept()
            except OSError:
                return
            with line:
                asked = json.loads(line.makefile("rb").readline())
                code, out = self.answer(asked["server"], asked["words"])
                line.sendall(json.dumps({"code": code, "out": out}).encode() + b"\n")

    def answer(self, server, words):
        verb, names = words[0], [word for word in words[1:] if word.endswith(".service")]
        is_ours = names == [SERVICE]
        with self.lock:
            is_up = is_ours and server in self.running
            match verb:
                case "show-environment" | "daemon-reload" | "reset-failed":
                    return 0, ""
                case "is-active":
                    return (0, "active\n") if is_up else (3, "inactive\n")
                case "is-enabled":
                    return (0, "enabled\n") if is_ours else (1, "disabled\n")
                case "show" if words[1:4] == ["-p", "MainPID", "--value"]:
                    return 0, f"{self.running[server].pid if is_up else 0}\n"
                case "enable" if is_ours:
                    return 0, ""
                case "start" if is_ours:
                    self.start(server)
                    return 0, ""
                case "stop" if is_ours:
                    self.end(server)
                    return 0, ""
                case "restart" if is_ours:
                    self.end(server)
                    self.start(server)
                    return 0, ""
                case "try-restart":
                    if is_up:
                        self.end(server)
                        self.start(server)
                    return 0, ""
                case _:
                    self.odd.append(f"azproxy asked the service manager of {server} for {' '.join(words)}, which this script does not know")
                    return 1, ""

    def start(self, server):
        with self.lock:
            if server in self.running:
                return
            home = self.homes[server]
            with open(os.path.join(home, UNIT), encoding="utf-8") as file:
                words = next(line for line in file if line.startswith("ExecStart="))[len("ExecStart="):].replace("%h", home).split()
            runtime = os.path.join(home, "run", f"azproxy-{INSTANCE}")
            os.makedirs(runtime, mode=0o700, exist_ok=True)
            env = {"HOME": home, "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "RUNTIME_DIRECTORY": runtime}
            with open(os.path.join(self.base, "logs", f"{server}.log"), "ab") as log:
                child = subprocess.Popen([sys.executable, "-I", os.path.join(self.base, "bin", "tool.py"), "--become", *words],
                                         env=env, cwd=home, umask=0o077, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
            self.running[server] = child
            self.wanted.add(server)
            threading.Thread(target=self.watch, args=(server, child), daemon=True).start()

    def watch(self, server, child):
        code = child.wait()
        with self.lock:
            if self.running.get(server) is not child:
                return
            del self.running[server]
            # With this code azproxy asks for a new start: a setting changed.
            if code == TRY_LATER and server in self.wanted:
                self.start(server)
            elif server in self.wanted:
                self.odd.append(f"azproxy of {server} ended by itself with status {code}")

    def end(self, server, how=signal.SIGTERM):
        with self.lock:
            self.wanted.discard(server)
            child = self.running.pop(server, None)
        if child is None:
            return
        child.send_signal(how)
        try:
            child.wait(30)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
            self.odd.append(f"azproxy of {server} did not end within 30 s after it was asked to")

    def close(self):
        for server in list(self.running):
            self.end(server)
        self.line.close()


# ---- the servers of a run ----

class Bed:
    """The computer of the owner and the ways to the servers. `servers`: the name, the login, the address, the ssh port, the print of the host key."""

    def __init__(self, base, program, port, servers, key, is_here, host_key=""):
        self.base, self.program, self.port, self.servers, self.key, self.is_here = base, program, port, servers, key, is_here
        for folder in ("bin", "logs", "away", "owner"):
            os.makedirs(self.path(folder), mode=0o700)
        # The stand-ins run with the Python of this run, whichever one the PATH has.
        with open(os.path.abspath(__file__), encoding="utf-8") as own, open(self.path("bin/tool.py"), "w", encoding="utf-8") as tool:
            tool.write(f"#!{sys.executable} -I\n{own.read().split(chr(10), 1)[1]}")
        os.chmod(self.path("bin/tool.py"), 0o700)
        for name in STAND_INS:
            os.symlink("tool.py", self.path(f"bin/{name}"))
        with open(self.path("bed.json"), "w", encoding="utf-8") as file:
            json.dump({"here": is_here, "host_key": host_key, "servers": servers}, file)
        self.manager = Manager(base, {name: about["home"] for name, about in servers.items()}) if is_here else None

    def path(self, name):
        return os.path.join(self.base, name)

    def ports(self, name):
        """The port of the server itself, the one of HTTPS, and the one for the other servers."""
        first = self.port + (3 * list(self.servers).index(name) if self.is_here else 0)
        return first, first + 1, first + 2

    def root(self, name):
        return os.path.join(self.servers[name]["home"], STATE)

    # -- the owner --

    def az(self, *words, ok=(0,)):
        """One command of the owner. `ok`: the statuses that are right; `None` takes every one."""
        env = {"HOME": self.path("owner"), "AZPROXY_HOME": self.path("owner/azproxy"), "PATH": f"{self.path('bin')}:/usr/bin:/bin", "LANG": "C.UTF-8"}
        shown = f"azproxy {' '.join(words)}"
        try:
            done = subprocess.run([self.program, *words], env=env, cwd=self.path("owner"), stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace", timeout=600)
        except subprocess.TimeoutExpired:
            raise Fault(f"{shown}: no end after 600 s") from None
        with open(self.path("logs/owner.log"), "a", encoding="utf-8") as log:
            log.write(f"$ {shown}\n{done.stdout}{done.stderr}status {done.returncode}\n\n")
        if ok is not None and done.returncode not in ok:
            last = " / ".join((done.stderr or done.stdout).strip().splitlines()[-2:])
            raise Fault(f"{shown}: status {done.returncode} and not {' or '.join(map(str, ok))}: {last[-700:]}")
        return done.returncode, done.stdout

    def link_id(self, name):
        """The id with which the server says on a link who it is, as the owner has it."""
        with open(self.path(f"owner/azproxy/proxies/{name}"), encoding="utf-8") as record:
            return next((line.split()[1] for line in record if line.startswith("link ")), None)

    def install(self, name, *more):
        about, (plain, https, peers) = self.servers[name], self.ports(name)
        self.az("install", "--ssh", f"{about['login']}@{about['address']}:{about['ssh']}", "--key", self.key, "--host-key", about["print"], "--name", name,
                "--mode", "user", "--instance", INSTANCE, "--port", str(plain), "--bind", "127.0.0.1", "--https-bind", "127.0.0.1" if self.is_here else "0.0.0.0",
                "--https-port", str(https), "--redirect-port", str(peers), "--binary", self.program, *more)

    # -- the servers --

    def ask(self, name, word, **more):
        """A question of the second form: this very program runs on the server, and what it is asked is written in hexadecimal digits."""
        about = self.servers[name]
        asked = binascii.hexlify(json.dumps({"word": word, **more}).encode()).decode()
        with open(self.path("bin/tool.py"), "rb") as program:
            done = subprocess.run(["/usr/bin/ssh", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-o", "ConnectTimeout=15", "-p", str(about["ssh"]), "-i", self.key,
                                   f"{about['login']}@{about['address']}", f"python3 -I - --on-the-server {asked}"], stdin=program, capture_output=True, text=True, timeout=900)
        if done.returncode != 0:
            raise Fault(f"{name} does not answer the question {word}: {done.stderr.strip()[-300:]}")
        return json.loads(done.stdout)

    def page(self, name, host, path="/"):
        port = self.ports(name)[0]
        return page(port, host, path) if self.is_here else self.ask(name, "page", port=port, host=host, path=path)

    def state(self, name):
        return state(self.root(name)) if self.is_here else self.ask(name, "state")

    def start(self, name):
        if self.is_here:
            self.manager.start(name)
        elif (done := self.ask(name, "start"))["code"] != 0:
            raise Fault(f"the service of {name} does not start: {done['said']}")

    def stop(self, name):
        if self.is_here:
            self.manager.end(name)
        elif (done := self.ask(name, "stop"))["code"] != 0:
            raise Fault(f"the service of {name} does not stop: {done['said']}")

    def away(self, name, is_away):
        """Whether the owner finds nobody at the ssh port of the server, as when the whole server is off."""
        mark = self.path(f"away/{name}")
        if is_away:
            with open(mark, "w", encoding="utf-8"):
                pass
        elif os.path.exists(mark):
            os.unlink(mark)

    def incoming(self, name, host):
        return incoming(self.root(name), host) if self.is_here else self.ask(name, "incoming", host=host)

    def break_in(self, taker, victim, host, want, size, seconds, old):
        """Kills `victim` while `taker` reads the file of a version. `old`: what was in its folder before it began."""
        port = self.ports(taker)[0]
        if self.is_here:
            return break_in(self.root(taker), port, host, want, size, seconds, old, lambda: self.manager.end(victim, signal.SIGKILL))
        assert taker == victim, "over ssh a kill on another server comes too late"
        return self.ask(taker, "break", port=port, host=host, want=want, size=size, seconds=seconds, old=old)

    def check(self):
        """A service that ended by itself is a fault of the step in which it happened."""
        if self.is_here and self.manager.odd:
            raise Fault("; ".join(self.manager.odd))

    def close(self):
        if self.is_here:
            self.manager.close()
            return
        for name in self.servers:
            self.away(name, False)
            try:
                with open(self.path(f"logs/{name}.log"), "w", encoding="utf-8") as log:
                    log.write(self.ask(name, "log")["text"])
                self.stop(name)
            except (Fault, OSError, subprocess.TimeoutExpired) as why:
                print(f"NOT STOPPED: the service {SERVICE} on {name}: {why}", flush=True)


# ---- the steps ----

class Round:
    def __init__(self, bed, name, options):
        self.bed, self.name, self.options = bed, name, options
        self.kills = name == "kill"
        self.blue, self.green = f"blue-{name}", f"green-{name}"
        self.names = list(bed.servers)
        self.stay, self.last = self.names[:-1], self.names[-1]
        self.version, self.size, self.films = 0, options.mib << 20, {}

    @contextlib.contextmanager
    def step(self, number, what):
        started = time.monotonic()
        try:
            yield
            self.bed.check()
        except Fault as why:
            raise Fault(f"[{self.name}] {number} {what}: {why}") from None
        print(f"ok    [{self.name}] {number} {what} ({time.monotonic() - started:.0f} s)", flush=True)

    def until(self, look):
        """Waits until `look` finds no fault. It returns None then, and what is wrong until then."""
        end = time.monotonic() + self.options.wait
        while (wrong := look()) is not None:
            self.bed.check()
            if time.monotonic() >= end:
                raise Fault(f"{wrong}, after {self.options.wait} s")
            time.sleep(0.3)

    # -- the owner's commands --

    def refused(self, code_word, *words):
        code, _ = self.bed.az(*words, ok=None)
        if code != REFUSED:
            raise Fault(f"azproxy {' '.join(words)} ended with {code} and not with {REFUSED}: {code_word}")

    def networks(self):
        _, text = self.bed.az("network", "--json", ok=(0, TRY_LATER))
        return {network["name"]: network["servers"] for network in json.loads(text)["networks"]}

    def deploy(self, network, to, off=()):
        """A new version for the network. The servers of `to` have it at the end; `off` are the members that nobody can reach."""
        self.version += 1
        host, folder = f"{network}.test", self.bed.path(f"owner/site-{network}")
        os.makedirs(folder, exist_ok=True)
        film = random.Random(f"{host} {self.version}").randbytes(self.size)
        self.films[f"{host} {self.version}"] = (len(film), hashlib.sha256(film).hexdigest())
        with open(f"{folder}/{FILM}", "wb") as file:
            file.write(film)
        with open(f"{folder}/index.html", "w", encoding="utf-8") as file:
            file.write(f"<!doctype html><title>run</title><p>run {host} {self.version}</p>\n")
        with open(f"{folder}/azproxy.json", "w", encoding="utf-8") as file:
            json.dump({"format": 3, "site": {"name": host, "hosts": [host], "kind": "static"}}, file)
        code, _ = self.bed.az("deploy", folder, "--site", host, "--network", network, "--version", str(self.version), "--percent", "100", ok=None if off else (0,))
        if off and code == 0:
            raise Fault(f"the deploy ended with 0 although {', '.join(off)} did not get version {self.version}")
        want = f"{host} {self.version}"
        for name in to:
            self.serves(name, host, want)
        return want

    # -- what the servers show --

    def serves(self, name, host, want, before=None):
        """Waits until the server shows the version `want`, with the whole file. Until then it shows `before` or does not answer yet."""
        def look():
            seen = self.bed.page(name, host)
            if seen["status"] == 200 and seen["mark"] == want:
                return None
            if before is not None and seen["status"] == 200 and seen["mark"] != before:
                raise Fault(f"{name} shows {seen['mark']!r} while it goes from {before!r} to {want!r}")
            return f"{name} does not show {want!r} but {seen['mark']!r} with status {seen['status']}"
        self.until(look)
        film, (size, digest) = self.bed.page(name, host, f"/{FILM}"), self.films[want]
        if (film["status"], film["bytes"], film["sha256"]) != (200, size, digest):
            raise Fault(f"{name} shows {want!r}, and its {FILM} is not the one that was deployed: status {film['status']}, {film['bytes']} of {size} bytes")

    def shows_no(self, name, host, new, held, seconds):
        """The server never shows `new` in this time, and goes on with `held`."""
        end, was_there = time.monotonic() + seconds, False
        while time.monotonic() < end:
            seen = self.bed.page(name, host)
            if seen["mark"] == new:
                raise Fault(f"{name} shows {new!r}, which it must not get")
            was_there |= seen["status"] == 200 and seen["mark"] == held
            if seen["status"] == 200 and seen["mark"] != held:
                raise Fault(f"{name} shows {seen['mark']!r} and not {held!r}, which it had")
            self.bed.check()
            time.sleep(0.5)
        if not was_there:
            raise Fault(f"{name} did not show {held!r}, which it had, in {seconds} s")

    def linked(self, network, members):
        """Each of these servers is in this network and no other, and has a link to each of the others and to nobody else."""
        for name in members:
            others = sorted(set(members) - {name})

            def look(name=name, others=others):
                at = self.bed.state(name)
                if at["networks"] != [network]:
                    return f"{name} is in {at['networks'] or 'no network'} and not in {network} alone"
                if others and not at["is_fresh"]:
                    return f"{name} has not said for 30 s how the others stand"
                if at["up"] != others or at["down"]:
                    return f"{name} has links to {at['up']} and not to {others}; down: {at['down'] or 'none'}"
                return None
            self.until(look)

    def is_out(self, name, stay):
        """The others have no link to the server, and it has none to them."""
        def look():
            for other in stay:
                at = self.bed.state(other)
                if name in at["up"] or name in at["down"]:
                    return f"{other} still counts {name} as a server of the network"
            at = self.bed.state(name)
            if linked := sorted(set(at["up"]) & set(stay)):
                return f"{name} is out and has a link to {', '.join(linked)}"
            return None
        self.until(look)

    # -- a server that is off, and one that is killed --

    def off(self, name):
        self.bed.away(name, True)
        self.bed.stop(name)

    def on(self, name):
        """The service runs again. The owner cannot reach the server yet, so what it gets now it gets from the other servers."""
        self.bed.start(name)

    def came_after_all(self, host, want, seconds):
        """Whether the last server shows `want` although the server that gave it was killed. The system still delivers what the giver had sent before,
        for example the last 4 MiB of 16, so this is no fault: the kill came too late."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if self.bed.page(self.last, host)["mark"] == want:
                return True
            time.sleep(0.25)
        return False

    def cut(self, victim=None):
        """The last server is off during a deploy and starts again, and `victim` (that server itself when nobody is named) is killed in the middle of
        the file. The last version and the one before it are returned. Everybody that was killed is off then."""
        host = f"{self.blue}.test"
        for _ in range(4):
            before = f"{host} {self.version}"
            self.off(self.last)
            want = self.deploy(self.blue, self.stay, off=(self.last,))
            idle = [name for name in self.stay if victim is not None and name != victim]
            for name in idle:
                self.off(name)
            old = self.bed.incoming(self.last, host)
            self.on(self.last)
            done = self.bed.break_in(self.last, victim or self.last, host, want, self.size, self.options.wait, old)
            self.bed.check()
            if done["met"] and victim is not None and self.came_after_all(host, want, 5):
                done = {"met": False, "came": True}
            if done["met"]:
                print(f"      killed {victim or self.last} when {done['bytes'] >> 20} of {self.size >> 20} MiB were at {self.last}", flush=True)
                return want, before
            if not done["came"]:
                raise Fault(f"{self.last} was off, starts again, and gets nothing of {want!r} from {victim or ', '.join(self.stay)} in {self.options.wait} s")
            # The file was too quick: the next one is larger.
            for name in self.names:
                self.on(name)
                self.bed.away(name, False)
            self.serves(self.last, host, want, before)
            self.size = min(self.size * 2, 120 << 20)
        raise Fault(f"{self.last} got four versions, and none was seen while it came (looked at sites/{host}/incoming): the kill in the middle was not tried")

    def comes_back(self, want):
        """The last server was taken out and is put in again. The list names its old key as removed for ever, so it needs another one."""
        was = self.bed.link_id(self.last)
        self.refused("it shows sites, and nobody was there to say yes", "network", "move", self.last, self.blue)
        self.bed.az("network", "move", self.last, self.blue, "--yes")
        if self.bed.link_id(self.last) in (None, was):
            raise Fault(f"{self.last} came back with the key that the list names as removed")
        self.serves(self.last, f"{self.blue}.test", want)
        self.linked(self.blue, self.names)

    def everything(self):
        blue, green, stay, last, quiet = self.blue, self.green, self.stay, self.last, self.options.quiet
        host = f"{blue}.test"

        with self.step(1, "a network is created, and a second one of the same name is refused"):
            self.bed.az("network", "create", blue)
            self.refused("the network is there already", "network", "create", blue)
            if self.networks().get(blue) != []:
                raise Fault(f"{blue} is not shown as a network without servers")

        with self.step(2, f"{', '.join(self.names)} join, the first with its install, the others with a move"):
            for name in self.names:
                if name == self.names[0]:
                    self.bed.install(name, "--network", blue)
                else:
                    self.bed.install(name)
                    self.bed.az("network", "move", name, blue)
            # The servers look every five seconds instead of every minute.
            self.bed.az("set", "poll-seconds=5", "--network", blue)
            self.linked(blue, self.names)
            shown = {server["name"]: server["answers"] for server in self.networks()[blue]}
            if shown != dict.fromkeys(self.names, True):
                raise Fault(f"azproxy network shows {shown} for {blue}")

        with self.step(3, "a site is deployed to the network, and every server has it"):
            self.deploy(blue, self.names)

        with self.step(4, f"{last} is off during a deploy and gets the version from the others"):
            if self.kills:
                want, before = self.cut()
                self.on(last)
            else:
                before = f"{host} {self.version}"
                self.off(last)
                want = self.deploy(blue, stay, off=(last,))
                self.on(last)
            self.serves(last, host, want, before)
            self.bed.away(last, False)
            self.linked(blue, self.names)

        if self.kills and self.bed.is_here and len(stay) > 1:
            with self.step("4b", f"{stay[0]} is killed while it gives a file to {last}, which gets it from another server"):
                want, before = self.cut(stay[0])
                self.shows_no(last, host, want, before, 2)
                for name in stay[1:]:
                    self.on(name)
                    self.bed.away(name, False)
                self.serves(last, host, want, before)
                self.on(stay[0])
                for name in self.names:
                    self.bed.away(name, False)
                self.linked(blue, self.names)

        if not self.kills:
            with self.step(5, f"{last} is taken out while it runs: the others refuse it, and it gets nothing new"):
                held = f"{host} {self.version}"
                self.bed.az("network", "remove", last)
                self.is_out(last, stay)
                if at := self.bed.state(last)["networks"]:
                    raise Fault(f"{last} was told that it is out and still is in {at}")
                want = self.deploy(blue, stay)
                self.shows_no(last, host, want, held, quiet)
                self.linked(blue, stay)

            with self.step("5b", f"{last} is taken in again, with a new key for its links"):
                self.comes_back(want)

        with self.step("5c", f"{last} is taken out while it is off: it starts with its old list and gets nothing new"):
            if self.kills:
                want, held = self.cut()
            else:
                held = f"{host} {self.version}"
                self.off(last)
            self.bed.az("network", "remove", last, ok=(0, TRY_LATER))
            want = self.deploy(blue, stay)
            self.on(last)
            self.shows_no(last, host, want, held, quiet)
            self.is_out(last, stay)
            self.bed.away(last, False)
            self.comes_back(want)

        with self.step(6, f"{last} moves to a second network and has the sites of that one"):
            self.bed.az("network", "create", green)
            if self.kills:
                _, held = self.cut()
                self.bed.away(last, False)
                self.bed.az("network", "move", last, green, "--yes", ok=(0, TRY_LATER))
                self.on(last)
            else:
                held = f"{host} {self.version}"
                self.bed.az("network", "move", last, green, "--yes")
            self.linked(green, [last])
            self.is_out(last, stay)
            shown = self.deploy(green, [last])
            want = self.deploy(blue, stay)
            # A server keeps the pages that it had until the owner takes them away, now as a copy from the network before; it gets no new version of them.
            self.shows_no(last, host, want, held, quiet)
            for name in stay:
                if self.bed.page(name, f"{green}.test")["mark"] == shown:
                    raise Fault(f"{name} shows the site of {green}, and it is in {blue}")
            self.bed.az("site", "remove", host, "--proxy", last, "--yes")
            self.until(lambda: None if self.bed.page(last, host)["mark"] in (None, shown) else f"{last} still shows the site of {blue}, which was taken away there")
            self.serves(last, f"{green}.test", shown)
            self.linked(blue, stay)

        with self.step(7, "a network with a server in it is not deleted, an empty one is"):
            for network, servers in ((blue, stay), (green, [last])):
                self.refused(f"{', '.join(servers)} is in it", "network", "delete", network)
                if sorted(server["name"] for server in self.networks().get(network, [])) != sorted(servers):
                    raise Fault(f"{network} does not have its servers any more after the delete that was refused")
                self.linked(network, servers)
            for name in self.names:
                self.bed.az("network", "remove", name)
            for network in (blue, green):
                self.bed.az("network", "delete", network)
            if left := {blue, green} & set(self.networks()):
                raise Fault(f"{', '.join(left)} was deleted and is still shown")


# ---- the two forms ----

def servers_here(base, program, options):
    """Three servers on this computer."""
    os.makedirs(base, mode=0o700)
    key = os.path.join(base, "host_key")
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "run", "-f", key], check=True, stdin=subprocess.DEVNULL)
    with open(f"{key}.pub", encoding="utf-8") as file:
        host_key = " ".join(file.read().split()[:2])
    shown = subprocess.run(["ssh-keygen", "-lf", f"{key}.pub"], check=True, stdin=subprocess.DEVNULL, capture_output=True, text=True).stdout.split()[1]
    servers = {}
    for number, name in enumerate(("one", "two", "three")):
        home = os.path.join(base, "homes", name)
        os.makedirs(os.path.join(home, "run"), mode=0o700)
        servers[name] = {"login": "run", "address": "127.0.0.1", "ssh": options.port + 9 + number, "home": home, "print": shown}
    for port in range(options.port, options.port + 9):
        with socket.socket() as probe:
            # As a server does it: links that ended a moment ago, for example those of the round before, do not keep a port.
            probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            try:
                probe.bind(("127.0.0.1", port))
            except OSError as why:
                raise Fault(f"port {port} is taken ({why.strerror}): give another one with --port") from None
    # The stand-in for ssh asks for no key. azproxy wants a file.
    return Bed(base, program, options.port, servers, key, True, host_key)


SERVER = re.compile(r"([a-z][a-z0-9-]{0,30})=([a-z_][a-z0-9_-]*)@([A-Za-z0-9][A-Za-z0-9.-]*):([0-9]{1,5}),(SHA256:[A-Za-z0-9+/]{43})")


def servers_there(base, program, options):
    """The servers that were named."""
    servers = {}
    for text in options.server:
        found = SERVER.fullmatch(text)
        if not found:
            raise Fault(f"{text!r} names no server: NAME=USER@ADDRESS:PORT,SHA256:... (the print of its host key)")
        name, login, address, port, shown = found.groups()
        servers[name] = {"login": login, "address": address, "ssh": int(port), "home": "", "print": shown}
    if len(servers) < 2:
        raise Fault("two servers with different names are the least")
    if not options.key:
        raise Fault("--key FILE is needed: the key that signs in to the servers")
    os.makedirs(base, mode=0o700)
    bed = Bed(base, program, options.port, servers, os.path.abspath(options.key), False)
    for name in servers:
        if bed.ask(name, "facts")["program"]:
            raise Fault(f"{servers[name]['login']} has an azproxy on {name} already (~/{PROGRAM}), and this run would put its own in that place. Nothing was changed")
    return bed


def main():
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("azproxy")
    options.add_argument("out")
    options.add_argument("--port", type=int, default=28600)
    options.add_argument("--mib", type=int, default=16, help="the size of the file that the servers hand each other; it doubles when a kill came too late")
    options.add_argument("--wait", type=int, default=150, help="the seconds that something may take which has to happen")
    options.add_argument("--quiet", type=int, default=40, help="the seconds for which something must not happen")
    options.add_argument("--only", choices=("plain", "kill"))
    options.add_argument("--server", action="append", default=[])
    options.add_argument("--key")
    options = options.parse_args()
    program, out = os.path.abspath(options.azproxy), os.path.abspath(options.out)
    rounds = [options.only] if options.only else ["plain", "kill"]
    beds = []

    def stopped(number, _):
        raise Fault(f"stopped by {signal.Signals(number).name}")
    for number in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(number, stopped)
    try:
        if not options.server and sys.platform != "linux":
            raise Fault("without --server the servers are on this computer, and that has to be Linux")
        if os.path.lexists(out) or not re.fullmatch(r"[A-Za-z0-9/._-]{1,120}", out):
            raise Fault(f"{out} is there already, or is not a path of at most 120 letters, digits and . _ - /")
        if not (1024 <= options.port <= 65000 and 1 <= options.mib <= 120):
            raise Fault("--port is from 1024 to 65000 and --mib from 1 to 120")
        if os.geteuid() == 0:
            raise Fault("this run is for an ordinary user, not for root")
        # Three servers keep a few versions each, every one packed and unpacked. The rest is for whoever else uses this computer.
        needed, free = (options.mib * 100 << 20) + (4 << 30), shutil.disk_usage(os.path.dirname(out)).free
        if not options.server and free < needed:
            raise Fault(f"{free >> 20} MiB are free on the disk of {out}, and this run wants {needed >> 20}: a smaller --mib needs less")
        os.makedirs(out, mode=0o700)
        for name in rounds:
            if not options.server:
                beds.append(servers_here(os.path.join(out, name), program, options))
            elif not beds:
                beds.append(servers_there(os.path.join(out, "run"), program, options))
            Round(beds[-1], name, options).everything()
            if not options.server:
                done = beds.pop()
                done.close()
                for folder in ("homes", "owner"):
                    shutil.rmtree(done.path(folder))
    except Fault as why:
        print(f"FAULT {why}\n      logs: {out}", flush=True)
        return 1
    finally:
        # A second signal does not keep the services of this run alive.
        for number in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
            signal.signal(number, signal.SIG_IGN)
        for bed in beds:
            bed.close()
            if not bed.is_here:
                print(f"      the services are stopped and still installed. To take them away, for each server: AZPROXY_HOME={bed.path('owner/azproxy')} {program} remove NAME", flush=True)
    print(f"ok    all steps of {' and '.join(rounds)}; logs: {out}")
    return 0


if __name__ == "__main__":
    CALLED = os.path.basename(sys.argv[0])
    if CALLED in STAND_INS:
        sys.exit(stand_in(CALLED, sys.argv[1:]))
    if sys.argv[1:2] == ["--become"]:
        become(sys.argv[2:])
    if sys.argv[1:2] == ["--on-the-server"]:
        print(json.dumps(on_the_server(json.loads(binascii.unhexlify(sys.argv[2])))))
        sys.exit(0)
    sys.exit(main())
