"""What the suites of the mesh bed share: the three servers, a look at a site on each, a visitor under load, the result rows.
Runs on n3, the computer that plays the one of the owner. Standard library only."""
import asyncio
import collections
import enum
import hashlib
import json
import os
import random
import ssl
import subprocess
import sys
import time

BED = os.path.join(os.path.expanduser("~"), "mesh-bed")
LO = {"n1": "127.0.1.1", "n2": "127.0.1.2", "n3": "127.0.1.3"}
NODES = list(LO)
PEER, HTTPS, SSH, SSH_HOME = 28080, 28444, 28022, 28023
OWNER = os.path.join(BED, "owner")
RESULTS = os.path.join(BED, "results")
MUX = os.path.join(BED, "owner", "mux")


def say(*words):
    print(time.strftime("%H:%M:%S"), *words, flush=True)


def sh(args, timeout=300, env=None, stdin=None):
    """Runs a program; (exit code, stdout, stderr)."""
    try:
        r = subprocess.run(args, capture_output=True, text=True, timeout=timeout, env=env, input=stdin if stdin is not None else "")
        return r.returncode, r.stdout, r.stderr
    except subprocess.TimeoutExpired as e:
        return 124, (e.stdout or b"").decode(errors="replace") if isinstance(e.stdout, bytes) else (e.stdout or ""), "timed out"


def ssh_args(node, port=SSH):
    os.makedirs(MUX, mode=0o700, exist_ok=True)
    return ["ssh", "-F", "none", "-i", os.path.join(OWNER, "ssh_key"), "-o", "IdentitiesOnly=yes", "-o", "UserKnownHostsFile=" + os.path.join(OWNER, "known_hosts"), "-o", "BatchMode=yes",
            "-o", "ConnectTimeout=15", "-o", "ControlMaster=auto", "-o", "ControlPersist=600", "-o", f"ControlPath={MUX}/{node}-{port}", "-p", str(port), LO[node]]


PUT = 'IFS= read -r at && at=$HOME/$at && mkdir -p "$(dirname "$at")" && cat > "$at.new" && chmod 755 "$at.new" && mv "$at.new" "$at"'


def put(node, source, target, timeout=300):
    """The file `source` as a program on a server. `target` is its name below the home folder there: it is the first line of the input, and never in the text of the shell."""
    with open(source, "rb") as f:
        body = f.read()
    r = subprocess.run(ssh_args(node) + [PUT], input=target.encode() + b"\n" + body, capture_output=True, timeout=timeout)
    assert r.returncode == 0, r.stderr.decode(errors="replace")


def on(node, script, timeout=300, port=SSH):
    """A bash script on a server, over the wire of the bed (its ssh port takes no fault). (exit code, stdout, stderr)."""
    return sh(ssh_args(node, port) + ["export XDG_RUNTIME_DIR=/run/user/$(id -u); cd ~/mesh-bed; " + script], timeout)


def must(node, script, timeout=300, port=SSH):
    code, out, err = on(node, script, timeout, port)
    if code != 0:
        raise RuntimeError(f"{node}: exit {code}: {script[:120]}: {err.strip()[-400:]}")
    return out


def is_built(node, path, name):
    """Whether the program at `path` on a server is the file `name` of the build. A server that an earlier run set up can still have the
    program of that run, and a result would then be about the wrong one."""
    with open(os.path.join(BED, "bin", name), "rb") as f:
        want = hashlib.sha256(f.read()).hexdigest()
    return on(node, f"sha256sum {path}")[1].startswith(want)


def faults(**by_node):
    """faults(n1={"stall": ["n3"]}, ...): a server that is not named has none."""
    for node in NODES:
        text = json.dumps(by_node.get(node, {}))
        must(node, f"printf '%s' '{text}' > faults.part && mv faults.part faults.json")
    time.sleep(0.2)


def cut(*pairs, ssh=False, how="stall"):
    """No packet passes between the servers of each pair, both ways. `ssh`: the owner on n3 does not reach them either. `how="refuse"`: the
    connection is refused at once instead (the machine answers, the program is not there)."""
    by = {}
    for a, b in pairs:
        by.setdefault(a, {how: [], "ssh": ssh})[how].append(b)
        by.setdefault(b, {how: [], "ssh": ssh})[how].append(a)
    faults(**by)


class Verdict(enum.Enum):
    """What a row says. A word that is not here is an error, not a new kind of result."""
    PASS = "PASS"
    FAIL = "FAIL"
    BROKEN = "BROKEN"           # the test itself did not run to its end
    NOT_RUN = "NOT RUN"
    NOT_BUILT = "NOT BUILT"     # there is no code for it yet
    NOTE = "NOTE"               # a number to know, nothing is promised


class NotNow(Exception):
    """A test with load may not start now."""


MOST_RATE, MOST_SECONDS = 10, 25


def announced(rate, seconds):
    """A test with visitors: announced less than an hour ago (`bed.sh announce`), at most 10 visitors a second for 25 seconds, at the proxies
    of the bed and never at a live site. More than that only after asking. Returns the load of the hosts, for the result."""
    if rate > MOST_RATE or seconds > MOST_SECONDS:
        raise NotNow(f"{rate} visitors a second for {seconds} s is over the {MOST_RATE} for {MOST_SECONDS} s that are allowed")
    path = os.path.join(BED, "announced")
    if not os.path.exists(path) or time.time() - float(open(path).read()) > 3600:
        raise NotNow("not announced: bed.sh announce MESH.md \"WHAT\"")
    return "load of the hosts: " + ", ".join("{} {} on {} cores".format(n, *must(n, "cut -d' ' -f1 /proc/loadavg; nproc").split()) for n in NODES)


class Rows:
    """The result rows of a suite: one JSON line each, in results/SUITE.jsonl. A test that runs again replaces its rows."""

    def __init__(self, suite):
        os.makedirs(RESULTS, exist_ok=True)
        self.path = os.path.join(RESULTS, suite + ".jsonl")
        self.suite, self.test = suite, "?"
        self.said = collections.Counter()       # the verdicts of this run
        self.commit = open(os.path.join(BED, "bin", "COMMIT")).read().strip() if os.path.exists(os.path.join(BED, "bin", "COMMIT")) else "?"

    def begin(self, test):
        self.test = test
        if os.path.exists(self.path):
            with open(self.path) as f:
                kept = [line for line in f if json.loads(line)["test"] != test]
            with open(self.path, "w") as f:
                f.writelines(kept)

    def add(self, promise, expected, measured, ok):
        """ok: whether it holds, or a word of Verdict (NOT RUN, NOT BUILT, NOTE)."""
        verdict = Verdict(ok) if isinstance(ok, str) else Verdict.PASS if ok else Verdict.FAIL
        self.said[verdict] += 1
        row = {"suite": self.suite, "test": self.test, "promise": promise, "expected": expected, "measured": measured, "verdict": verdict.value, "commit": self.commit, "at": time.strftime("%F %T")}
        with open(self.path, "a") as f:
            f.write(json.dumps(row) + "\n")
        say(f"{verdict.value:9} {self.test}: {promise} | expected: {expected} | measured: {measured}")
        return verdict is Verdict.PASS

    def end(self):
        """The last line of a run and its exit code: 1 when a row is red, 2 when a test did not run or nothing was measured, else 0."""
        red = self.said[Verdict.FAIL] + self.said[Verdict.BROKEN]
        word, code = ("red", 1) if red else ("partly", 2) if self.said[Verdict.NOT_RUN] or not self.said[Verdict.PASS] else ("green", 0)
        print(f"VERDICT {word} mesh {self.suite}: " + ", ".join(f"{self.said[verdict]} {verdict.value}" for verdict in Verdict if self.said[verdict]), flush=True)
        return code


def main(suite, tests, clean):
    names = sys.argv[1:]
    if names == ["clean"]:
        clean()
        return
    rows = Rows(suite)
    for name in names or list(tests):
        if name not in tests:
            sys.exit(f"no test {name!r}; the tests are {' '.join(tests)}")
        rows.begin(name)
        say("==", name)
        try:
            tests[name](rows)
        except NotNow as e:
            rows.add("a test with visitors", "announced and small", str(e), "NOT RUN")
        except Exception as e:  # a test that breaks is a row, and the next one still runs
            rows.add("the test ran to its end", "yes", f"{type(e).__name__}: {str(e)[:500]}", "BROKEN")
        finally:
            faults()
    sys.exit(rows.end())


# ---------------------------------------------------------------------------------------------------------- a visitor

def visitor_tls(ca):
    t = ssl.create_default_context(cafile=ca)
    t.minimum_version = ssl.TLSVersion.TLSv1_3
    return t


async def get(node, host, path, tls, timeout=5.0):
    """One GET over a new connection. (status, body) or raises."""
    async def go():
        reader, writer = await asyncio.open_connection(LO[node], HTTPS, ssl=tls, server_hostname=host)
        try:
            writer.write(f"GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: mesh-bed\r\n\r\n".encode())
            await writer.drain()
            data = await reader.read(-1)
        finally:
            writer.close()
        head, _, body = data.partition(b"\r\n\r\n")
        if not head.startswith(b"HTTP/1.1 "):
            raise ConnectionError("no answer")
        length = [int(h.split(b":")[1]) for h in head.split(b"\r\n") if h.lower().startswith(b"content-length:")]
        if length and len(body) < length[0]:
            raise ConnectionError("cut answer")
        return int(head[9:12]), body
    return await asyncio.wait_for(go(), timeout)


def ask(node, host, tls, path="/", timeout=5.0):
    """The marker in the page (`mesh vN`), or `http NNN`, or `down`."""
    try:
        status, body = asyncio.run(get(node, host, path, tls, timeout))
    except (OSError, asyncio.TimeoutError, ssl.SSLError, ConnectionError, ValueError):
        return "down"
    if status != 200:
        return f"http {status}"
    text = body.decode(errors="replace")
    at = text.find("mesh v")
    return text[at:].split("<")[0].strip() if at >= 0 else "another page"


def until(what, seconds, every=0.25):
    """Seconds until what() is true, None when it never was in time."""
    t0 = time.monotonic()
    while time.monotonic() - t0 < seconds:
        if what():
            return round(time.monotonic() - t0, 1)
        time.sleep(every)
    return None


class Load:
    """Visitors at a steady rate. A visitor takes the addresses of the site in random order, as a browser does with a name that has
    three address records: when one gives no answer in `patience` seconds or refuses, it takes the next. Lost: no address answered."""

    def __init__(self, host, tls, rate, patience=2.0, nodes=NODES, path="/", method=None):
        self.host, self.tls, self.rate, self.patience, self.nodes, self.path = host, tls, rate, patience, list(nodes), path
        self.done, self.stop = [], False
        self.method = method

    async def one(self, n):
        t0 = time.monotonic()
        order = random.sample(self.nodes, len(self.nodes))
        for tried, node in enumerate(order):
            try:
                status, body = await get(node, self.host, self.path.replace("@N", str(n)), self.tls, self.patience)
                if status < 500:
                    text = body.decode(errors="replace")
                    at = text.find("mesh v")
                    self.done.append((t0, time.monotonic() - t0, status, node, tried, text[at:].split("<")[0].strip() if at >= 0 else ""))
                    return
            except (OSError, asyncio.TimeoutError, ssl.SSLError, ConnectionError, ValueError):
                pass
        self.done.append((t0, time.monotonic() - t0, 0, "-", len(order), ""))

    async def run(self, seconds, steps=()):
        """steps: (second, function) pairs, run in a thread at that second."""
        loop, t0, tasks, n = asyncio.get_running_loop(), time.monotonic(), set(), 0
        self.t0 = t0
        for at, fn in steps:
            loop.call_later(at, lambda fn=fn: loop.run_in_executor(None, fn))
        while time.monotonic() - t0 < seconds:
            due = t0 + n / self.rate
            if due > time.monotonic():
                await asyncio.sleep(due - time.monotonic())
            task = asyncio.create_task(self.one(n))
            tasks.add(task)
            task.add_done_callback(tasks.discard)
            n += 1
        if tasks:
            await asyncio.wait(tasks)
        return self

    def sum(self, since=0.0, to=1e9):
        """The numbers of the visitors that came between two seconds of the run."""
        part = [d for d in self.done if since <= d[0] - self.t0 < to]
        good = sorted(d[1] for d in part if d[2] == 200)
        p = (lambda q: round(1000 * good[min(len(good) - 1, int(len(good) * q))])) if good else (lambda q: None)
        by = {node: sum(1 for d in part if d[3] == node) for node in self.nodes}
        return {"requests": len(part), "lost": sum(1 for d in part if d[2] != 200), "retried": sum(1 for d in part if d[2] == 200 and d[4]), "p50_ms": p(0.5), "p99_ms": p(0.99), "by": by}


def words(s):
    return f"{s['requests']} requests, {s['lost']} lost, {s['retried']} took another address, p50 {s['p50_ms']} ms, p99 {s['p99_ms']} ms"
