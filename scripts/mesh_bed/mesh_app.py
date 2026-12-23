#!/usr/bin/env python3
"""An app on three azproxy servers: requests passed on, balanced, not lost and not run twice; uploads, a secret and timed jobs.
`mesh_app.py [TEST...]`; `clean` takes it away. The app (app.py) writes down each request it runs, on the server where it runs, so the
numbers of lost and doubled requests are counted from those files. azrun runs as the user, without its sandbox: a test bed.
Needs a build with the way between servers (libs/azproxy/src/peers)."""
import asyncio
import json
import os
import random
import ssl
import time

import mesh_proxy as proxy
from common import BED, HTTPS, LO, NODES, OWNER, announced, cut, faults, main, must, on, sh, ssh_args, until, visitor_tls

HOST = "app.mesh-bed.test"
RUNNER = "mesh-bed-azrun"
RUNS = "~/mesh-bed/runs.log"


def put(node, source, target):
    code, _, err = sh(["bash", "-c", f"cat '{source}' | " + " ".join(f"'{a}'" for a in ssh_args(node)) + f" 'cat > {target}.new && chmod 755 {target}.new && mv {target}.new {target}'"])
    assert code == 0, err


def runner(node, verb="start"):
    if verb != "start":
        # the apps are children of the runner: the whole unit goes
        on(node, f"systemctl --user {'kill -s KILL' if verb == 'kill' else 'stop'} {RUNNER}")
        return
    must(node, f"systemctl --user is-active -q {RUNNER} || {{ systemctl --user reset-failed {RUNNER} 2>/dev/null; mkdir -p ~/mesh-bed/run; systemd-run --user --quiet --collect --unit={RUNNER} -p RuntimeMaxSec=12h -p StandardOutput=append:$HOME/mesh-bed/azrun.log -p StandardError=append:$HOME/mesh-bed/azrun.log "
               f"$HOME/mesh-bed/azrun serve --home $HOME/mesh-bed/run --socket $HOME/{proxy.ROOT}/azrun.sock --set port-first=28500 --set port-last=28519 --no-sandbox-for-tests; }}")


def site(version):
    d = os.path.join(OWNER, "sites", HOST)
    os.makedirs(os.path.join(d, "tree", "static"), exist_ok=True)
    bed = "/home/" + os.environ.get("USER", "azbuild") + "/mesh-bed"
    with open(os.path.join(d, "tree", "app.py"), "w") as f:
        f.write(open(os.path.join(BED, "app.py")).read())
    with open(os.path.join(d, "tree", "static", "version.txt"), "w") as f:
        f.write(f"mesh v{version}\n")
    app = {
        "format": 3,
        "site": {"name": "Bed app", "hosts": [HOST], "kind": "wasix"},
        "package": {"root": "tree"},
        "run": {
            "module": "files/app.py",
            "command": ["python3", f"{bed}/app.py"],
            "workdir": "/app",
            "secrets": ["BED_SECRET"],
            "limits": {"concurrency": 4, "memory_mb": 1024, "queue": 64, "request_seconds": 30},
            "env": {"PORT": "${PORT}", "BED_SECRET": "${secret:BED_SECRET}"},
            "mounts": [{"guest": "/app", "from": "tree"}, {"guest": "/data/uploads", "persist": "uploads", "quota_mb": 512}],
            "jobs": [{"name": "tick", "command": ["python3", f"{bed}/app.py", "job"], "every": "15s", "timeout_seconds": 10}],
        },
        "routes": {"static": [{"prefix": "/static/", "from": "tree"}]},
        "app_cache": {"ttl": "60s", "bypass": ["/work", "/do", "/file/*", "/up/*", "/secret"]},
        "health": {"path": "/ok", "expect": [200], "interval_seconds": 5, "fail_after": 2},
    }
    with open(os.path.join(d, "azproxy.json"), "w") as f:
        json.dump(app, f, indent=2)
    return d


def fresh():
    proxy.fresh()
    for i, n in enumerate(NODES):
        put(n, os.path.join(BED, "app.py"), "~/mesh-bed/app.py")
        must(n, f"echo {n} > ~/mesh-bed/me; test -e {RUNS} || : > {RUNS}")
        if on(n, "test -x ~/mesh-bed/azrun")[0] != 0:
            put(n, os.path.join(BED, "bin", "azrun"), "~/mesh-bed/azrun")
        runner(n)
    if any(ask(n, "/work?id=0&n=1")[0] != 200 for n in NODES):
        v = proxy.next_version(HOST)
        code, out = proxy.az("deploy", site(v), "--site", HOST, "--version", str(v), "--percent", "100", "--network", "bed", may_fail=True)
        assert code == 0, out[-500:]
        crt, key = proxy.certificate(HOST)
        proxy.cert_all(HOST, crt, key)
    took = until(lambda: all(ask(n, "/work?id=0&n=1")[0] == 200 for n in NODES), 90, 1)
    assert took is not None, str({n: ask(n, "/work?id=0&n=1") for n in NODES})


TLS = None


def tls():
    global TLS
    TLS = TLS or visitor_tls(proxy.CA + ".crt")
    return TLS


async def call(node, method, path, body=b"", timeout=10.0):
    async def go():
        reader, writer = await asyncio.open_connection(LO[node], HTTPS, ssl=tls(), server_hostname=HOST)
        try:
            writer.write(f"{method} {path} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\nContent-Length: {len(body)}\r\n\r\n".encode() + body)
            await writer.drain()
            data = await reader.read(-1)
        finally:
            writer.close()
        head, _, rest = data.partition(b"\r\n\r\n")
        if not head.startswith(b"HTTP/1.1 "):
            raise ConnectionError("no answer")
        return int(head[9:12]), rest.decode(errors="replace")
    return await asyncio.wait_for(go(), timeout)


def ask(node, path, method="GET", body=b"", timeout=10.0):
    try:
        return asyncio.run(call(node, method, path, body, timeout))
    except (OSError, asyncio.TimeoutError, ssl.SSLError, ConnectionError, ValueError) as e:
        return 0, type(e).__name__


def visitors(seconds, rate, nodes, steps=(), rounds=60000, posts=0.3, retry=True):
    """Visitors at a steady rate, a share of them with a POST. A GET takes the next address when one does not answer; a POST never does
    (a browser asks the person first), so each POST is sent once. Returns the numbers, with what the servers wrote down."""
    hosts = announced(rate, seconds)
    mark = f"{int(time.time() * 1000)}"
    sent = []

    async def one(i):
        post = random.random() < posts
        ident, t0 = f"{mark}-{i}", time.monotonic()
        order = random.sample(nodes, len(nodes)) if retry and not post else [random.choice(nodes)]
        status, who = 0, ""
        for n in order:
            try:
                status, who = await call(n, "POST" if post else "GET", f"/do?id={ident}" if post else f"/work?id={ident}&n={rounds}", b"", 12)
                if status and status < 500:
                    break
            except (OSError, asyncio.TimeoutError, ssl.SSLError, ConnectionError, ValueError):
                pass
        sent.append((ident, post, status, who.strip(), time.monotonic() - t0, t0))

    async def go():
        t0, i, tasks = time.monotonic(), 0, set()
        loop = asyncio.get_running_loop()
        for at, fn in steps:
            loop.call_later(at, lambda fn=fn: loop.run_in_executor(None, fn))
        while time.monotonic() - t0 < seconds:
            await asyncio.sleep(max(0, t0 + i / rate - time.monotonic()))
            task = asyncio.create_task(one(i))
            tasks.add(task)
            task.add_done_callback(tasks.discard)
            i += 1
        if tasks:
            await asyncio.wait(tasks)
    asyncio.run(go())
    time.sleep(2)
    ran = {}
    for n in NODES:
        for line in must(n, f"grep -F ' {mark}-' {RUNS} || true").splitlines():
            ran.setdefault(line.split()[1], []).append(n)
    good = sorted(s[4] for s in sent if s[2] == 200)
    begun = min((x[5] for x in sent), default=0.0)
    bad = [x[5] - begun for x in sent if x[2] != 200]
    slow = [x[5] - begun for x in sent if x[2] == 200 and x[4] > 2.0]
    p = (lambda q: round(1000 * good[min(len(good) - 1, int(len(good) * q))])) if good else (lambda q: None)
    out = {"requests": len(sent), "lost_get": sum(1 for s in sent if s[2] != 200 and not s[1]), "lost_post": sum(1 for s in sent if s[2] != 200 and s[1]),
           "post_twice": sum(1 for s in sent if s[1] and len(ran.get(s[0], [])) > 1), "get_twice": sum(1 for s in sent if not s[1] and len(ran.get(s[0], [])) > 1),
           "ok_never_ran": sum(1 for s in sent if s[2] == 200 and s[0] not in ran), "error_but_ran": sum(1 for s in sent if s[1] and s[2] != 200 and s[0] in ran),
           "p50": p(0.5), "p99": p(0.99), "failed_from": round(min(bad), 1) if bad else None, "failed_to": round(max(bad), 1) if bad else None, "slow_to": round(max(slow), 1) if slow else None, "hosts": hosts, "ran_on": {n: sum(1 for v in ran.values() for x in v if x == n) for n in NODES}}
    return out


def words(s):
    return (f"{s['requests']} requests; lost: {s['lost_get']} GET, {s['lost_post']} POST; run twice: {s['post_twice']} POST, {s['get_twice']} GET; answered 200 and never run: {s['ok_never_ran']}; "
            f"error to the visitor though it ran: {s['error_but_ran']} POST; p50 {s['p50']} ms, p99 {s['p99']} ms; {'failures from second ' + str(s['failed_from']) + ' to ' + str(s['failed_to']) if s['failed_to'] is not None else 'no failure'}{', answers over 2 s until second ' + str(s['slow_to']) if s['slow_to'] is not None else ''}; ran on {s['ran_on']}; {s['hosts']}")


def clean():
    for n in NODES:
        on(n, f"systemctl --user stop {RUNNER} 2>/dev/null; systemctl --user reset-failed {RUNNER} 2>/dev/null; bash wipe.sh app")
    proxy.clean()


def mesh_of(node):
    code, out, _ = on(node, f"{proxy.PROGRAM} status --root ~/{proxy.ROOT} --json")
    try:
        return json.loads(out)["proxies"][0].get("mesh") or {}
    except (ValueError, KeyError, IndexError):
        return {}


# ------------------------------------------------------------------------------------------------- the tests

def t_balance(rows):
    """All visitors come to one server; the others have free places."""
    fresh()
    for n in ("n2", "n3"):
        runner(n, "stop")
    time.sleep(12)
    alone = visitors(15, 10, ["n1"])
    for n in ("n2", "n3"):
        runner(n)
    until(lambda: all(ask(n, "/work?id=0&n=1")[0] == 200 for n in NODES), 60, 1)
    time.sleep(12)
    three = visitors(15, 10, ["n1"])
    rows.add("10 requests a second to n1 alone, n1 the only one with a runner", "the measure to compare with", words(alone), "NOTE")
    others = three["ran_on"]["n2"] + three["ran_on"]["n3"]
    rows.add("the same with three runners: n1 passes a part on", "n2 and n3 run a part, p99 not worse, none lost, none twice", words(three), others > 0 and three["lost_get"] + three["lost_post"] + three["post_twice"] == 0)
    s = visitors(15, 10, list(NODES))
    rows.add("visitors at all three", "none lost, none twice", words(s), s["lost_get"] + s["lost_post"] + s["post_twice"] == 0)


def t_runner(rows):
    """A server whose runner is off passes the requests of its visitors on."""
    fresh()
    runner("n1", "stop")
    took = until(lambda: ask("n1", "/work?id=0&n=1")[0] == 200, 30)
    s = visitors(12, 8, ["n1"])
    static = ask("n1", "/static/version.txt")
    runner("n1")
    rows.add("n1 has no runner: app requests are passed on, files are its own", "none lost", f"answers again after {took} s; {words(s)}; static {static}", took is not None and s["lost_get"] + s["lost_post"] + s["post_twice"] == 0 and static[0] == 200)


def t_kill(rows):
    """One of three servers is switched off while visitors come: how many requests fail, and how long until the others carry it."""
    fresh()
    victim = proxy.VICTIM
    off = [(10, lambda: on(victim, f"systemctl --user kill --kill-whom=all -s KILL {RUNNER}; systemctl --user stop {proxy.UNIT}"))]

    def back():
        runner(victim)
        must(victim, f"systemctl --user start {proxy.UNIT}")
        until(lambda: ask(victim, "/work?id=0&n=1")[0] == 200, 60)
        time.sleep(20)
    s = visitors(25, 10, list(NODES), off)
    back()
    rows.add("one of three servers is switched off at second 10, visitors at all three addresses", "no GET lost, no POST twice; a POST that was under way may fail", words(s), s["lost_get"] == 0 and s["post_twice"] == 0)
    s = visitors(25, 10, ["n1"], off)
    back()
    rows.add("the same, all visitors at n1, which passes requests on", "the visitors of n1 lose no GET, no POST runs twice", words(s), s["lost_get"] == 0 and s["post_twice"] == 0)


def t_stall(rows):
    """The network of a server stops while requests are passed to it."""
    fresh()
    s = visitors(25, 8, ["n1"], [(5, lambda: cut(("n1", "n2"), ("n2", "n3"))), (15, lambda: faults())])
    rows.add("no packet passes to n2 for 10 s, visitors at n1", "no GET lost, no POST twice", words(s), s["lost_get"] == 0 and s["post_twice"] == 0)


def t_files(rows):
    """Uploads: read at once anywhere, copied, and two versions of one file after a split."""
    fresh()
    name = f"{int(time.time())}/a b.txt".replace(" ", "%20")
    status, who = ask("n1", "/up/" + name, "POST", b"picture one")
    first = {n: ask(n, "/file/" + name) for n in NODES}
    rows.add("a file uploaded through n1 is read at once through the others", "the same bytes, no 404", f"upload {status} ran on {who}; {first}", all(v == (200, "picture one") for v in first.values()))
    big = os.urandom(3_000_000).hex().encode()
    t0 = time.monotonic()
    ask("n1", "/up/big.bin", "POST", big, 60)
    took = until(lambda: all(ask(n, "/file/big.bin", timeout=30)[1] == big.decode() for n in NODES), 60)
    rows.add("a file of 6 MB", "on all", f"readable on all after {took} s (upload included {time.monotonic() - t0:.1f} s)", took is not None)
    must("n1", "echo -n; true")
    cut(("n1", "n3"), ("n2", "n3"))
    time.sleep(8)
    a = ask("n1", "/up/both.txt", "POST", b"side one")
    time.sleep(2)
    # n3 is asked on its own server
    b = ask("n3", "/up/both.txt", "POST", b"side two, later")
    ask("n1", "/up/one.txt", "POST", b"only one")
    ask("n3", "/up/two.txt", "POST", b"only two")
    faults()
    want = {"both.txt": "side two, later", "one.txt": "only one", "two.txt": "only two"}
    took = until(lambda: all(ask(n, "/file/" + f) == (200, w) for n in NODES for f, w in want.items()), 90, 1)
    rows.add("files written on both sides of a split", "after it all servers have all files, the later change of one file wins", f"uploads {a}, {b}; equal after {took} s" if took is not None else str({n: {f: ask(n, '/file/' + f)[1][:20] for f in want} for n in NODES}), took is not None)


def t_secret(rows):
    fresh()
    got = {n: ask(n, "/secret")[1] for n in NODES}
    rows.add("the secret that the app made is one", "equal on all", f"{len(set(got.values()))} kinds", len(set(got.values())) == 1)


def t_jobs(rows):
    """A timed job runs on one server; it moves when that one dies; both sides run it in a split."""
    fresh()

    def ran(since, to):
        out = {}
        for n in NODES:
            out[n] = [float(l.split()[2]) for l in must(n, f"grep ^job {RUNS} || true").splitlines()]
            out[n] = [t for t in out[n] if since <= t < to]
        return out
    t0 = time.time()
    time.sleep(95)
    r = ran(t0, time.time())
    total = sum(len(v) for v in r.values())
    rows.add("a job every 15 s, three servers, 95 s", "6 runs in all, on one server", str({n: len(v) for n, v in r.items()}), 5 <= total <= 7 and sum(1 for v in r.values() if v) == 1)
    owner = max(r, key=lambda n: len(r[n]))
    runner(owner, "kill")
    on(owner, f"systemctl --user stop {proxy.UNIT}")
    t1 = time.time()
    others = [n for n in NODES if n != owner]
    took = until(lambda: any(ran(t1, time.time())[n] for n in others), 150, 2)
    rows.add(f"{owner}, which ran it, dies", "another server takes over within 90 s", f"after {took} s", took is not None and took <= 95)
    on(owner, f"systemctl --user start {proxy.UNIT}")
    runner(owner)


def t_pause(rows):
    """The owner pauses the site: every server says so, the timed job waits, and a server that was off hears of the end from the others."""
    fresh()

    def seen(path="/work?id=0&n=1"):
        return {n: ask(n, path)[0] for n in NODES}

    def jobs():
        return sum(len(must(n, f"grep ^job {RUNS} || true").splitlines()) for n in NODES)
    code, out = proxy.az("site", "pause", HOST, "--network", "bed", may_fail=True)
    took = until(lambda: set(seen().values()) == {503}, 60, 1)
    files = seen("/static/version.txt")
    rows.add("the site is paused with one command", "503 for the app and for its files on all three servers", f"exit {code}, after {took} s {seen()}, files {files}", code == 0 and took is not None and set(files.values()) == {503})
    time.sleep(20)
    before = jobs()
    time.sleep(50)
    rows.add("the job of every 15 s while the site is paused, 50 s", "none runs", f"{jobs() - before} runs", jobs() == before)
    on("n2", f"systemctl --user stop {proxy.UNIT}")
    code, out = proxy.az("site", "go-on", HOST, "--network", "bed", may_fail=True)
    took = until(lambda: ask("n1", "/work?id=0&n=1")[0] == 200 and ask("n3", "/work?id=0&n=1")[0] == 200, 60, 1)
    rows.add("the site goes on while n2 is off", "n1 and n3 answer 200, and the command says that a server was missed", f"exit {code}, after {took} s", code != 0 and took is not None)
    must("n2", f"systemctl --user start {proxy.UNIT}")
    took = until(lambda: ask("n2", "/work?id=0&n=1")[0] == 200, 120, 1)
    rows.add("n2 comes back", "it hears from the others that the site goes on", f"after {took} s {seen()}", took is not None)
    after = jobs()
    took = until(lambda: jobs() > after, 60, 2)
    rows.add("the job after that", "it runs again", f"after {took} s", took is not None)


TESTS = {"balance": t_balance, "runner": t_runner, "kill": t_kill, "stall": t_stall, "files": t_files, "secret": t_secret, "jobs": t_jobs, "pause": t_pause}

if __name__ == "__main__":
    os.makedirs(proxy.SITES, exist_ok=True)
    proxy.authority()
    main("app", TESTS, clean)
