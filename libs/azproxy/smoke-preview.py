#!/usr/bin/env python3
"""`azproxy preview FOLDER` from its start to Ctrl-C, as an ordinary user: the real program, a real folder, real requests. Nothing is installed, only a free port of
127.0.0.1 is used, and all files are in a folder of its own that is removed at the end.

    python3 libs/azproxy/smoke-preview.py <azproxy>

A tab asks `/_azl/preview` twice a second, each time on a new connection, and loads the page again when the answer has another number. This script does the same: it
reads the number in the page, changes a file, and asks until the other number comes. No browser runs here, so whether a browser lets the script of the page run is checked by
what the policy says: it has to name the hash of exactly the text that stands in the page. `PREVIEW-OK` is the last line of a good run; every other run ends with 1.
"""
import base64, contextlib, hashlib, http.client, json, os, pathlib, re, signal, socket, subprocess, sys, tempfile, time

SITE = {"format": 3, "site": {"name": "Smoke", "hosts": ["smoke.test"], "kind": "static"}}
POLICY = "default-src 'none'; script-src 'self'"
STRICT = SITE | {"headers": [{"match": "/*", "set": {"Content-Security-Policy": POLICY}}]}
# How long one thing may take before the run is red.
MOST_SECONDS = 60
# How many ports are tried, and what azproxy says when another program has the port.
MOST_PORTS = 10
PORT_IS_TAKEN = "another program listens there"


def check(is_so, what):
    if not is_so:
        raise AssertionError(what)


class Preview:
    """One running preview, and what a tab asks it."""

    def __init__(self, azproxy, folder, base):
        self.log = base / f"{folder.name}.log"
        self.temporary = base / f"{folder.name}-tmp"
        self.temporary.mkdir(mode=0o700)
        environment = os.environ | {"TMPDIR": str(self.temporary), "AZPROXY_HOME": str(base / "home")}
        for _ in range(MOST_PORTS):
            # The port is free now. Another program can take it before the preview does: then the next one is tried.
            with socket.socket() as free:
                free.bind(("127.0.0.1", 0))
                self.port = free.getsockname()[1]
            with open(self.log, "wb") as log:
                self.program = subprocess.Popen([azproxy, "preview", str(folder), "--port", str(self.port)], stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, env=environment)
            try:
                if self.listens():
                    check(f"Preview of {folder}: http://127.0.0.1:{self.port}/" in self.said(), f"the address is not said: {self.said()}")
                    return
            except BaseException:
                self.program.kill()
                self.program.wait()
                raise
        raise AssertionError(f"another program was faster on each of {MOST_PORTS} ports")

    def listens(self):
        """Waits until the preview has started. `False` when it ended because the port is taken; every other end is red, with what it said."""
        end = time.monotonic() + MOST_SECONDS
        while "Stop it with Ctrl-C." not in self.said():
            code = self.program.poll()
            if code is not None:
                said = self.said()
                check(PORT_IS_TAKEN in said, f"the preview ended with {code} at its start: {said}")
                return False
            check(time.monotonic() < end, f"the preview did not start in {MOST_SECONDS} seconds: {self.said()}")
            time.sleep(0.1)
        return True

    def said(self):
        return self.log.read_text(errors="replace")

    def until(self, what, look):
        end = time.monotonic() + MOST_SECONDS
        while not (found := look()):
            check(self.program.poll() is None, f"{what}: the preview has ended with {self.program.returncode}")
            check(time.monotonic() < end, f"{what} did not come in {MOST_SECONDS} seconds")
            time.sleep(0.5)
        return found

    def get(self, path, **headers):
        """One request: the status, the headers and the text."""
        with contextlib.closing(http.client.HTTPConnection("127.0.0.1", self.port, timeout=MOST_SECONDS)) as connection:
            connection.request("GET", path, headers=headers)
            answer = connection.getresponse()
            return answer.status, answer.headers, answer.read().decode()

    def page(self):
        """The page as a tab gets it: its headers, its text without the script, the number in the script, and the text of the script."""
        status, headers, text = self.get("/", Accept="text/html")
        check(status == 200, f"the page answers {status}: {text}")
        found = re.fullmatch(r'(.*)<script data-turn="(\d+)">(.*?)</script>', text, re.S)
        check(found, f"the page has no reload script at its end: {text[-300:]}")
        return headers, found[1], int(found[2]), found[3]

    def news(self):
        status, _, text = self.get("/_azl/preview")
        check(status == 200, f"/_azl/preview answers {status}: {text}")
        return json.loads(text)

    def end(self):
        """Ctrl-C: the program ends with 0 and leaves no folder of its own."""
        self.program.send_signal(signal.SIGINT)
        code = self.program.wait(MOST_SECONDS)
        check(code == 0, f"after Ctrl-C the preview ended with {code}")
        left = [str(path) for path in self.temporary.rglob("*.sdt")] + [str(path) for path in self.temporary.rglob("index.html")]
        check(not left, f"left behind: {left}")


@contextlib.contextmanager
def preview(azproxy, folder, base):
    running = Preview(azproxy, folder, base)
    try:
        yield running
        running.end()
    except BaseException:
        print(f"---- what the preview of {folder.name} said\n{running.said()}", flush=True)
        raise
    finally:
        if running.program.poll() is None:
            running.program.kill()
            running.program.wait()


def make(base, name, site):
    folder = base / name
    folder.mkdir()
    (folder / "azproxy.json").write_text(json.dumps(site))
    (folder / "index.html").write_text("<h1>one</h1>")
    return folder


def change(running, folder, text):
    """Changes the page, and asks until the number comes that makes a tab load it again."""
    before = running.page()[2]
    check(running.news() == {"turn": before, "trouble": None}, "the page and the news have two numbers, so a tab would load again and again")
    (folder / "index.html").write_text(text)
    after = running.until("the number of the changed page", lambda: (turn := running.news()["turn"]) != before and turn)
    _, shown, turn, _ = running.page()
    check((shown, turn) == (text, after), f"after the reload the page is {shown!r} with {turn}, not {text!r} with {after}")
    print(f"ok   the number went from {before} to {after}, and the page shows the change")


def plain(azproxy, base):
    folder = make(base, "plain", SITE)
    with preview(azproxy, folder, base) as running:
        change(running, folder, "<h1>two</h1>")
        running.until("the line about the change", lambda: "changed: 1 file" in running.said())

        turn = running.news()["turn"]
        (folder / "azproxy.json").write_text('{ "format": 3,')
        trouble = running.until("the reason", lambda: running.news()["trouble"])
        check("azproxy.json" in trouble, f"the reason is {trouble!r}")
        running.until("the reason in the terminal", lambda: "not shown, the last good version stays: " in running.said())
        check(running.page()[1:3] == ("<h1>two</h1>", turn), "the last good version did not stay")
        (folder / "azproxy.json").write_text(json.dumps(SITE))
        running.until("the end of the trouble", lambda: running.news()["trouble"] is None)
        print("ok   a broken azproxy.json is said in the tab, the last good version stays, and the repaired file is taken")

        status, _, _ = running.get("/", Host="evil.example")
        check(status == 421, f"a name that is not this computer got {status}")
        print("ok   a page of the internet that points its name here gets 421")


def strict(azproxy, base):
    folder = make(base, "strict", STRICT)
    with preview(azproxy, folder, base) as running:
        for text in ("<h1>two</h1>", "<h1>three</h1>"):
            change(running, folder, text)
        headers, _, _, script = running.page()
        digest = base64.b64encode(hashlib.sha256(script.encode()).digest()).decode()
        wanted = f"default-src 'none'; script-src 'self' 'sha256-{digest}'; connect-src 'self'"
        check(headers.get_all("Content-Security-Policy") == [wanted], f"the policy is {headers.get_all('Content-Security-Policy')}, not {wanted}")
        sentence = "The Content-Security-Policy of a page would stop the reload."
        running.until("the sentence about the policy", lambda: sentence in running.said())
        check(running.said().count(sentence) == 1, "the sentence about the policy is said more than once")
        check(running.get("/")[1].get_all("Content-Security-Policy") == [POLICY], "a program that is no tab does not get the policy of the site")
        print("ok   the strict policy names the script of the page and lets it ask, and the terminal says so once")


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: smoke-preview.py <azproxy>")
    # A shell that starts this with & has Ctrl-C switched off for it, and for the programs that it starts.
    signal.signal(signal.SIGINT, signal.default_int_handler)
    azproxy = str(pathlib.Path(sys.argv[1]).resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix="azproxy-smoke-preview-") as made:
        base = pathlib.Path(made).resolve()
        for run in (plain, strict):
            print(f"== {run.__name__}", flush=True)
            try:
                run(azproxy, base)
            except (AssertionError, OSError, http.client.HTTPException, subprocess.TimeoutExpired) as error:
                sys.exit(f"PREVIEW-RED: {run.__name__}: {type(error).__name__}: {error}")
    print("PREVIEW-OK")


main()
