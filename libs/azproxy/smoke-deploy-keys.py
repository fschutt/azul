#!/usr/bin/env python3
"""Deploy keys with the real program: two servers of a network, the computer of the owner, a job that has a key, and a stranger.

  smoke-deploy-keys.py AZPROXY SERVER OUT [--keep]

AZPROXY is the program for this computer, SERVER the static one for a server. Everything runs as this user on the loopback: an sshd of its own on
a high port and two proxies in the mode user under instance names of their own, each with the listener that the servers ask each other on. All of
it is taken away at the end. OUT gets the logs.

The owner deploys a page and makes three keys. The job makes a preview, goes live, is refused when it asks for more, and sends that version for a
yes. Then a key is stopped while one server is off, and the old key is tried there from the first moment that it answers again. A stranger tries the
address, and slow strangers take nobody's place.
"""
import json, os, shutil, signal, socket, subprocess, sys, tempfile, threading, time

HOST = "docs.example.org"
SSH_PORT = 22624
# plain, https and the listener that the servers ask each other on
PORTS = {"one": (18631, 18632, 18633), "two": (18634, 18635, 18636)}
PATH = "/.well-known/azproxy-deploy"
CLOSED = "default-src 'self'; form-action 'self'"
WIDER = CLOSED + "; connect-src 'self' https://api.example.net"


class Bed:
    def __init__(self, azproxy, server, out):
        self.program, self.server, self.out = os.path.abspath(azproxy), os.path.abspath(server), os.path.abspath(out)
        self.tmp = tempfile.mkdtemp(prefix="deploy-keys-")
        self.sshd, self.failed, self.installed = None, [], []
        for name in ("owner", "job", "ssh", "page"):
            os.makedirs(self.path(name), mode=0o700)
        os.makedirs(self.out, exist_ok=True)
        self.log = open(f"{self.out}/commands.log", "w")

    def path(self, name):
        return os.path.join(self.tmp, name)

    def note(self, what, ok, more=""):
        print(f"{'ok  ' if ok else 'FAIL'} {what}{'  ' + str(more)[:600] if more and not ok else ''}", flush=True)
        if not ok:
            self.failed.append(what)
        return ok

    def run(self, home, *args, env=None):
        base = {"PATH": os.environ["PATH"], "HOME": self.path(home), "AZPROXY_HOME": self.path(f"{home}/azproxy"), "LANG": "C.UTF-8",
                "XDG_RUNTIME_DIR": os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")}
        done = subprocess.run([self.program, *args], env={**base, **(env or {})}, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, errors="replace", timeout=400)
        self.log.write(f"$ [{home}] azproxy {' '.join(args)}\nexit {done.returncode}\n{done.stdout}{done.stderr}\n")
        self.log.flush()
        return done

    def owner(self, *args):
        return self.run("owner", *args)

    def job(self, key, *args, servers=("one",)):
        at = [word for name in servers for word in ("--at", f"http://127.0.0.1:{PORTS[name][0]}")]
        return self.run("job", "deploy", self.path("page"), "--key-env", "AZPAGES_KEY", "--json", *at, *args, env={"AZPAGES_KEY": key, "GITHUB_SHA": "1f2e3d4c5b6a"})

    def action(self, key):
        """The step of action/action.yml as a forge runs it, without a pull request: its exit status, what it said, and its outputs."""
        tools, out = self.path("tools"), self.path("step-output")
        os.makedirs(tools, exist_ok=True)
        if not os.path.exists(f"{tools}/azproxy"):
            os.symlink(self.program, f"{tools}/azproxy")
        env = {"PATH": f"{tools}:{os.environ['PATH']}", "HOME": self.path("job"), "AZPROXY_HOME": self.path("job/azproxy"), "GITHUB_OUTPUT": out, "GITHUB_WORKSPACE": self.tmp, "GITHUB_REPOSITORY": "me/docs",
               "AZPAGES_KEY": key, "DEPLOY_FOLDER": "page", "DEPLOY_MODE": "preview", "DEPLOY_COMMIT": "1f2e3d4c5b6a", "DEPLOY_AT": " ".join(f"http://127.0.0.1:{ports[0]}" for ports in PORTS.values())}
        done = subprocess.run(["node", os.path.join(os.path.dirname(os.path.abspath(__file__)), "action", "deploy.mjs")], env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=400)
        self.log.write(f"$ [job] node action/deploy.mjs\nexit {done.returncode}\n{done.stdout}{done.stderr}\n")
        outputs = dict(line.split("=", 1) for line in open(out).read().splitlines()) if os.path.exists(out) else {}
        return done.returncode, done.stdout + done.stderr, outputs

    def page(self, text, policy=CLOSED):
        with open(self.path("page/index.html"), "w") as f:
            f.write(f"<!doctype html><title>t</title><h1>{text}</h1>\n")
        with open(self.path("page/azproxy.json"), "w") as f:
            json.dump({"format": 3, "site": {"name": "Docs", "hosts": [HOST], "kind": "static"}, "headers": [{"match": "/*", "set": {"Content-Security-Policy": policy}}]}, f)

    # ---- the servers ----

    def start(self):
        ssh = self.path("ssh")
        for name in ("host", "owner"):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", f"{ssh}/{name}"], check=True)
        shutil.copy(f"{ssh}/owner.pub", f"{ssh}/authorized")
        with open(f"{ssh}/config", "w") as f:
            f.write(f"Port {SSH_PORT}\nListenAddress 127.0.0.1\nHostKey {ssh}/host\nAuthorizedKeysFile {ssh}/authorized\nPidFile {ssh}/pid\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nSubsystem sftp internal-sftp\n")
        self.sshd = subprocess.Popen(["/usr/sbin/sshd", "-D", "-e", "-f", f"{ssh}/config"], stdout=open(f"{self.out}/sshd.log", "w"), stderr=subprocess.STDOUT)
        time.sleep(1)
        print_ = subprocess.run(["ssh-keygen", "-lf", f"{ssh}/host.pub"], capture_output=True, text=True).stdout.split()[1]
        login = subprocess.run(["id", "-un"], capture_output=True, text=True).stdout.strip() + f"@127.0.0.1:{SSH_PORT}"
        for name, (plain, https, peers) in PORTS.items():
            made = self.owner("install", "--ssh", login, "--key", f"{ssh}/owner", "--host-key", print_, "--name", name, "--mode", "user", "--instance", f"deploykeys-{name}", "--port", str(plain),
                              "--https-bind", "127.0.0.1", "--https-port", str(https), "--redirect-port", str(peers), "--network", "main", "--binary", self.server)
            self.installed.append(name)
            if not self.note(f"the server {name} is installed", made.returncode == 0, made.stdout[-300:] + made.stderr[-600:]):
                return False
        # The servers ask each other every five seconds instead of every minute.
        quick = self.owner("set", "poll-seconds=5", "--network", "main")
        return self.note("the servers look every five seconds", quick.returncode == 0, quick.stdout + quick.stderr)

    def out_of_reach(self, name, off):
        """The computer of the owner finds nobody at the ssh port of the server, as when the server is off."""
        record = self.path(f"owner/azproxy/proxies/{name}")
        text = open(record).read()
        ports = (f"ssh-port {SSH_PORT}", "ssh-port 1")
        changed = text.replace(ports[0], ports[1]) if off else text.replace(ports[1], ports[0])
        self.note(f"the ssh port of {name} is {'closed' if off else 'open'}", changed != text, text[:300])
        with open(record, "w") as f:
            f.write(changed)

    def service(self, word, name):
        return subprocess.run(["systemctl", "--user", word, f"azproxy-deploykeys-{name}.service"], capture_output=True, text=True, timeout=60)

    def stop(self, keep):
        for name in self.installed:
            journal = subprocess.run(["journalctl", "--user", "-u", f"azproxy-deploykeys-{name}.service", "--no-pager", "-n", "400"], capture_output=True, text=True)
            with open(f"{self.out}/{name}.log", "w") as f:
                f.write(journal.stdout)
            self.service("start", name)
            self.owner("remove", name, "--uninstall", "--yes")
        if self.sshd:
            self.sshd.send_signal(signal.SIGTERM)
        self.log.close()
        if keep:
            print("kept", self.tmp)
        else:
            shutil.rmtree(self.tmp, ignore_errors=True)

    # ---- what the servers answer ----

    def raw(self, name, data, timeout=20):
        """The answer of the server without its date, and the seconds it took."""
        started = time.monotonic()
        try:
            with socket.create_connection(("127.0.0.1", PORTS[name][0]), timeout=timeout) as s:
                try:
                    s.sendall(data)
                except OSError:
                    pass
                out = b""
                while True:
                    try:
                        piece = s.recv(65536)
                    except OSError:
                        break
                    if not piece:
                        break
                    out += piece
        except OSError as error:
            return f"no answer: {error}", time.monotonic() - started
        text = "\n".join(line for line in out.decode(errors="replace").splitlines() if not line.startswith("Date:"))
        return text, time.monotonic() - started

    def get(self, name, cookie=""):
        cookie = f"Cookie: azp-preview={cookie}\r\n" if cookie else ""
        return self.raw(name, f"GET / HTTP/1.1\r\nHost: {HOST}\r\n{cookie}Connection: close\r\n\r\n".encode())[0]

    def wait(self, what, look, seconds=40):
        started = time.monotonic()
        while time.monotonic() - started < seconds:
            if look():
                print(f"ok   {what} (after {time.monotonic() - started:.1f} s)", flush=True)
                return True
            time.sleep(0.2)
        return self.note(what, False, "not within the time")


def said(done):
    try:
        return json.loads(done.stdout.strip().splitlines()[-1])
    except (ValueError, IndexError):
        return {}


def words(done):
    return f"exit {done.returncode}: {done.stdout[-500:]}{done.stderr[-700:]}"


def everything(bed):
    if not bed.start():
        return
    net = ("--site", HOST, "--network", "main")
    bed.page("owner one")
    nobody = bed.owner("deploy-key", "create", "early", "--may", "live", *net)
    bed.note("no key for a site that is on no server", nobody.returncode == 2 and "azlin-deploy-1" not in nobody.stdout, words(nobody))
    first = bed.owner("deploy", bed.path("page"), "--network", "main")
    bed.note("the owner deploys the first version", first.returncode == 0, words(first))
    for name in PORTS:
        bed.wait(f"{name} serves the version of the owner", lambda: "owner one" in bed.get(name))
    keys = {}
    for may in ("preview", "ask", "live"):
        made = bed.owner("deploy-key", "create", f"job {may}", "--may", may, "--json", *net)
        keys[may] = said(made).get("key") or ""
        bed.note(f"a key that may {may} is on both servers", made.returncode == 0 and {one["server"]: one["state"] for one in said(made).get("servers", [])} == {"one": "done", "two": "done"} and keys[may].startswith("azlin-deploy-1:"), words(made))

    print("== the job", flush=True)
    bed.page("only a look")
    look = bed.job(keys["preview"], "--preview")
    link = said(look).get("link") or ""
    token = link.rpartition("azp-preview=")[2]
    bed.note("a preview is made and has a link", look.returncode == 0 and link.startswith(f"https://{HOST}/?azp-preview=") and len(token) == 32, words(look))
    bed.wait("one shows it to who has the link", lambda: "only a look" in bed.get("one", token))
    bed.wait("two has it from one", lambda: "only a look" in bed.get("two", token))
    bed.note("nobody else sees it", all("owner one" in bed.get(name) and "owner one" in bed.get(name, "0" * 32) for name in PORTS))
    more = bed.job(keys["preview"])
    bed.note("without a word the key does what it may: a preview", said(more).get("did") == "preview", words(more))
    if shutil.which("node"):
        bed.page("from the action")
        status, text, outputs = bed.action(keys["preview"])
        token = outputs.get("link", "").rpartition("azp-preview=")[2]
        bed.note("the action for GitHub and Forgejo makes a preview and hands on its link", status == 0 and outputs.get("did") == "preview" and len(token) == 32 and keys["preview"] not in text, text)
        for name in PORTS:
            bed.wait(f"{name} shows it", lambda: "from the action" in bed.get(name, token), 10)
    refused = bed.job(keys["ask"], "--ask", "--site", "other.example.org")
    bed.note("a key for another site is refused at once", refused.returncode == 2 and said(refused).get("error") == "deploy-other-site", words(refused))
    bed.page("job two")
    live = bed.job(keys["live"], servers=("one", "two"))
    bed.note("a version goes live on both servers", live.returncode == 0 and [one.get("did") for one in said(live).get("servers", [])] == ["live", "live"], words(live))
    for name in PORTS:
        bed.wait(f"{name} serves it", lambda: "job two" in bed.get(name), 10)

    print("== a key opens nothing new", flush=True)
    bed.page("job three wants more", WIDER)
    wants = bed.job(keys["live"])
    bed.note("a version that asks for a new host is refused with its name", wants.returncode == 2 and "api.example.net" in wants.stderr, words(wants))
    asks = bed.job(keys["ask"], "--ask")
    number = str(said(asks).get("version"))
    bed.note("with ask it waits", said(asks).get("did") == "waits", words(asks))
    bed.note("nobody sees it", all("job two" in bed.get(name) for name in PORTS))
    shown = bed.owner("deploy-key", "list", *net)
    bed.note("the owner sees what waits, what is new, and who used which key", all(word in shown.stdout for word in (f"version {number} waits for you", "api.example.net", "1f2e3d4c5b6a", "127.0.0.1", "job preview")), words(shown))
    without = bed.owner("deploy-key", "approve", number, *net)
    bed.note("approve names what is new and asks for --yes", without.returncode == 2 and "api.example.net" in without.stdout and all("job two" in bed.get(name) for name in PORTS), words(without))
    yes = bed.owner("deploy-key", "approve", number, "--yes", *net)
    bed.note("the yes is taken", yes.returncode == 0, words(yes))
    for name in PORTS:
        bed.wait(f"{name} serves what the owner let", lambda: "job three wants more" in bed.get(name))
    bed.page("job four", WIDER)
    goes = bed.job(keys["live"])
    bed.note("the next version with the same wishes is live", said(goes).get("did") == "live", words(goes))
    bed.wait("two has it from one", lambda: "job four" in bed.get("two"))

    print("== the owner goes on", flush=True)
    bed.page("owner five")
    own = bed.owner("deploy", bed.path("page"), "--network", "main")
    bed.note("the owner deploys the next version", own.returncode == 0, words(own))
    for name in PORTS:
        bed.wait(f"{name} serves it", lambda: "owner five" in bed.get(name))
    bed.page("job six wants more", WIDER)
    narrow = bed.job(keys["live"])
    bed.note("what the owner took back is not the key's to give", narrow.returncode == 2 and "api.example.net" in narrow.stderr, words(narrow))
    bed.page("job six")
    six = bed.job(keys["live"])
    bed.note("the key goes on from the version of the owner", said(six).get("did") == "live", words(six))
    for name in PORTS:
        bed.wait(f"{name} serves it", lambda: "job six" in bed.get(name))
    back = bed.owner("rollback", *net)
    bed.note("rollback goes to the version before", back.returncode == 0, words(back))
    for name in PORTS:
        bed.wait(f"{name} serves the one of the owner again", lambda: "owner five" in bed.get(name))

    print("== a disk that is too full", flush=True)
    # More has to stay free than the disk has. A record holds all settings: the seconds are said again.
    kept = bed.owner("set", "poll-seconds=5", "free-disk-mb=1048576", "--network", "main")
    bed.note("the owner sets how much stays free", kept.returncode == 0, words(kept))
    bed.wait("both servers answer again", lambda: all("owner five" in bed.get(name) for name in PORTS))
    bed.page("job seven")
    full = bed.job(keys["live"], servers=("one", "two"))
    bed.note("no server takes a version of a key", full.returncode == 2 and said(full).get("error") == "deploy-no-room", words(full))
    status = bed.owner("status", "--network", "main")
    bed.note("the status names both servers", status.stdout.count("deploy keys take nothing until there is room") == 2 and "PROBLEM" in status.stdout, words(status))
    bed.page("owner eight")
    own = bed.owner("deploy", bed.path("page"), "--network", "main")
    bed.note("the owner's own version goes in", own.returncode == 0, words(own))
    for name in PORTS:
        bed.wait(f"{name} serves it", lambda: "owner eight" in bed.get(name))
    bed.owner("set", "poll-seconds=5", "free-disk-mb=1024", "--network", "main")
    bed.wait("both servers answer again", lambda: all("owner eight" in bed.get(name) for name in PORTS))
    bed.page("job nine")
    nine = bed.job(keys["live"], servers=("one", "two"))
    bed.note("with room the key goes on", said(nine).get("did") == "live", words(nine))

    print("== a stranger", flush=True)
    heads = [f"{method} {PATH} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n" for method in ("GET", "POST", "PUT")]
    answers = [bed.raw("one", (head + "\r\n").encode())[0] for head in heads]
    answers += [bed.raw("one", (heads[1] + f"Content-Length: {length}\r\n\r\n" + body).encode())[0] for length, body in ((6, "hello\n"), (7, "hello\n\n"), (10**12, "hello\n\n"))]
    bed.note("every request hears the same 404", len(set(answers)) == 1 and answers[0].startswith("HTTP/1.1 404 "), set(answers))
    slow = []
    for _ in range(40):
        s = socket.create_connection(("127.0.0.1", PORTS["one"][0]), timeout=30)
        s.sendall((heads[1] + "Content-Length: 9000\r\n\r\nazproxy-deploy 1\n").encode())
        slow.append(s)
    times = sorted(bed.raw("one", f"GET / HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n".encode())[1] for _ in range(20))
    bed.note(f"visitors do not notice 40 slow strangers (the slowest answer took {times[-1] * 1000:.0f} ms)", times[-1] < 1.0, times)
    for s in slow:
        s.close()

    print("== a stop while a server is off", flush=True)
    bed.page("look again")
    again = bed.job(keys["live"], "--preview")
    token = (said(again).get("link") or "").rpartition("azp-preview=")[2]
    bed.wait("two shows a preview of the key", lambda: bool(token) and "look again" in bed.get("two", token))
    bed.service("stop", "two")
    bed.out_of_reach("two", True)
    stopped = bed.owner("deploy-key", "revoke", "job live", *net)
    bed.note("the stop reaches one, and names two", stopped.returncode == 75 and "is stopped on one, and NOT on two" in stopped.stdout and "previews are closed" not in stopped.stdout, words(stopped))
    bed.wait("the preview is closed on one", lambda: "look again" not in bed.get("one", token), 10)
    bed.page("job with a stopped key")
    old = bed.job(keys["live"])
    bed.note("one does not take the key", old.returncode == 2 and "does not take this deploy key" in old.stderr, words(old))
    # The old key is tried on two from its first answer on, by four at once.
    took, tries, over = [], [], threading.Event()

    def attack():
        while not over.is_set():
            done = bed.job(keys["live"], servers=("two",))
            tries.append(done.returncode)
            if done.returncode == 0:
                took.append(done.stdout)

    many = [threading.Thread(target=attack) for _ in range(4)]
    for one in many:
        one.start()
    bed.service("start", "two")
    bed.wait("two answers again", lambda: "owner five" in bed.get("two") or "job" in bed.get("two"))
    time.sleep(20)
    over.set()
    for one in many:
        one.join()
    bed.note(f"two never took the stopped key ({len(tries)} tries)", not took and "stopped key" not in bed.get("two"), took)
    bed.wait("the preview is closed on two", lambda: "look again" not in bed.get("two", token), 20)
    bed.out_of_reach("two", False)
    left = bed.owner("deploy-key", "list", "--json", *net)
    bed.note("both servers have the same two keys", sorted(key["name"] for key in said_all(left).get("keys", [])) == ["job ask", "job preview"], words(left))
    leaked = [word for word in keys.values() if word and word in open(f"{bed.out}/commands.log").read().replace(json.dumps(word), "")]
    bed.note("no key is in a line of a command but in the answer that shows it once", not leaked)


def said_all(done):
    try:
        return json.loads(done.stdout)
    except ValueError:
        return {}


def main():
    keep = "--keep" in sys.argv
    args = [arg for arg in sys.argv[1:] if arg != "--keep"]
    if len(args) != 3:
        sys.exit(__doc__)
    bed = Bed(*args)
    try:
        everything(bed)
    except Exception as error:  # the servers are taken away whatever happened
        bed.note("the run came to its end", False, repr(error))
    finally:
        bed.stop(keep)
    print(f"{'FAILED: ' + '; '.join(bed.failed) if bed.failed else 'all ok'}")
    sys.exit(1 if bed.failed else 0)


if __name__ == "__main__":
    main()
