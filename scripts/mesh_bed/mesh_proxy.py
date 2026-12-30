#!/usr/bin/env python3
"""The azproxy network on three servers: what the design promises, measured. `mesh_proxy.py [TEST...]`; `clean` takes the proxies away.

The proxies are services of the user (`install --mode user --instance bed`), installed, deployed to and removed with the azproxy of an
owner's computer over ssh, as a person does it. They listen on the loopback addresses of the wire (link.py)."""
import asyncio
import json
import os
import shutil
import threading
import time

from common import BED, HTTPS, LO, NODES, OWNER, PEER, SSH_HOME, Load, NotNow, ask, cut, faults, is_built, main, announced, must, on, put, say, sh, until, visitor_tls, words

AZ = os.path.join(BED, "bin", "azproxy-owner")
NEW = os.path.join(BED, "bin", "azproxy")
HOME = os.path.join(OWNER, "azproxy")
SITES = os.path.join(OWNER, "sites")
CA = os.path.join(OWNER, "site-ca")
UNIT = "azproxy-meshbed.service"
BEDHOME = "mesh-bed/home"  # the home that the proxies are installed into (see systemctl.shim)
ROOT = BEDHOME + "/.local/share/azproxy-meshbed"
PROGRAM = "~/" + BEDHOME + "/.local/bin/azproxy"
DROPIN = f"$XDG_RUNTIME_DIR/systemd/user/{UNIT}.d"
MAIN = "one.mesh-bed.test"
POLL = 5
# The server whose processes a test ends or stops. It is the one that has no live site beside it (the third host of bed.sh); the wire may be cut anywhere, since
# that only makes our own link.py hold bytes back.
VICTIM = "n3"
SSHD = "mesh-bed-sshd-home"
OTHERS = [n for n in NODES if n != VICTIM]


def az(*args, timeout=600, may_fail=False, home=None):
    env = {"AZPROXY_HOME": home or HOME, "HOME": OWNER, "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"}
    code, out, err = sh([AZ, *args], timeout, env)
    if code != 0 and not may_fail:
        raise RuntimeError(f"azproxy {' '.join(args)[:150]}: exit {code}: {(err or out).strip()[-600:]}")
    return code, out + err


# ------------------------------------------------------------------------------------------------- pages and certificates

def authority():
    """The test authority of the bed: it signs the certificates of the sites. Never trusted outside of the bed."""
    if os.path.exists(CA + ".crt"):
        return
    code, _, err = sh(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-keyout", CA + ".key", "-out", CA + ".crt", "-days", "90", "-subj", "/CN=mesh-bed sites"])
    assert code == 0, err


def certificate(host, days=80):
    authority()
    d = os.path.join(OWNER, "certs")
    os.makedirs(d, exist_ok=True)
    key, crt = os.path.join(d, host + ".key"), os.path.join(d, host + ".crt")
    ext = os.path.join(d, host + ".ext")
    with open(ext, "w") as f:
        f.write(f"subjectAltName=DNS:{host}\nextendedKeyUsage=serverAuth\n")
    for step in (["openssl", "req", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-keyout", key, "-out", crt + ".csr", "-subj", "/CN=" + host],
                 ["openssl", "x509", "-req", "-in", crt + ".csr", "-CA", CA + ".crt", "-CAkey", CA + ".key", "-CAcreateserial", "-days", str(days), "-extfile", ext, "-out", crt]):
        code, _, err = sh(step)
        assert code == 0, err
    os.chmod(key, 0o600)
    return crt, key


def page(host, version, extra=""):
    d = os.path.join(SITES, host)
    os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, "azproxy.json"), "w") as f:
        json.dump({"format": 3, "min_azproxy": "0.2.0", "site": {"name": host, "hosts": [host], "kind": "static"}}, f)
    with open(os.path.join(d, "index.html"), "w") as f:
        f.write(f"<!doctype html><title>bed</title><p>mesh v{version}{extra}</p>\n")
    return d


def deploy(host, version, *where, extra="", home=None):
    """Puts a version whose page says `mesh vN` on servers, live for everybody."""
    code, out = az("deploy", page(host, version, extra), "--site", host, "--version", str(version), "--percent", "100", *(where or ("--network", "bed")), may_fail=True, home=home)
    return code, out


def cert_all(host, crt, key):
    """The certificate on every server: one command, or one server after the other with an azproxy that cannot do that yet."""
    code, _ = az("cert", "--network", "bed", "--site", host, "--cert", crt, "--key", key, may_fail=True)
    if code != 0:
        for n in NODES:
            az("cert", "--proxy", n, "--site", host, "--cert", crt, "--key", key)


def tls():
    return visitor_tls(CA + ".crt")


def serves(host, version, nodes=NODES):
    t = tls()
    return all(ask(n, host, t) == f"mesh v{version}" for n in nodes)


def state(host, nodes=NODES):
    t = tls()
    return {n: ask(n, host, t) for n in nodes}


def when_each(host, want, nodes, seconds):
    """Seconds until each server serves `want`, and the pages seen that were neither the old one nor this one."""
    t, seen, odd, t0 = tls(), {}, set(), time.monotonic()
    before = {n: ask(n, host, t) for n in nodes}
    while len(seen) < len(nodes) and time.monotonic() - t0 < seconds:
        for n in nodes:
            if n not in seen:
                got = ask(n, host, t)
                if got == want:
                    seen[n] = round(time.monotonic() - t0, 1)
                elif got != before[n]:
                    odd.add(f"{n}:{got}")
        time.sleep(0.2)
    return {n: seen.get(n) for n in nodes}, sorted(odd)


# ------------------------------------------------------------------------------------------------- the three proxies

def install(node, binary=NEW, network="bed"):
    fp = sh(["ssh-keygen", "-lf", os.path.join(BED, "pki", node, "host_key.pub")])[1].split()[1]
    t0 = time.monotonic()
    args = ["install", "--ssh", f"{os.environ.get('USER', 'azbuild')}@{LO[node]}:{SSH_HOME}", "--key", os.path.join(OWNER, "ssh_key"), "--host-key", fp, "--name", node, "--instance", "meshbed", "--mode", "user", "--port", "28079",
            "--https-bind", LO[node], "--https-port", str(HTTPS), "--redirect-port", str(PEER), "--binary", binary]
    if network:
        args += ["--network", network]
    code, out = az(*args, may_fail=True)
    return round(time.monotonic() - t0, 1), code, out


def lists():
    """What each server holds of the signed list: serial and names. Its file has the newest list first, up to the line `sig`; older ones may stand behind it."""
    out = {}
    for n in NODES:
        code, text, _ = on(n, f"cat ~/{ROOT}/network/bed.txt")
        lines = text.partition("\nsig ")[0].splitlines() if code == 0 else []
        out[n] = (next((l.split()[1] for l in lines if l.startswith("serial ")), "none"), tuple(l.split()[1] for l in lines if l.startswith("server ")))
    return out


def settings(**values):
    """The settings of each proxy. The peers of the bed have loopback addresses, which azproxy asks only with link-private=1 (see t_private);
    the servers of a network on public addresses need no such setting."""
    values.setdefault("link_private", 1)
    for n in NODES:
        az("set", *[f"{k.replace('_', '-')}={v}" for k, v in values.items()], "--proxy", n)


def service(node, verb):
    must(node, f"systemctl --user {verb} {UNIT}")


def unreachable(how):
    """The victim is off for the owner too: its sshd (the one that azproxy uses) is silent (`STOP`), refuses (`stop`), or is there (`CONT`)."""
    if how == "stop":
        must(VICTIM, f"systemctl --user kill --kill-whom=main -s CONT {SSHD} 2>/dev/null; systemctl --user stop {SSHD}; true")
    elif how == "STOP":
        must(VICTIM, f"systemctl --user kill --kill-whom=main -s STOP {SSHD}")
    else:
        must(VICTIM, "bash units.sh sshd")


def log(node, since, pattern):
    return on(node, f"journalctl --user -u {UNIT} --since '{since}' --no-pager -o cat | grep -E '{pattern}' | tail -n 5")[1].strip()


def mode(host, word):
    """`auto`: a new version is live when it arrives. `staged`, what a site has after its first deploy: a rollout of the owner makes it live."""
    for n in NODES:
        az("site", "mode", host, word, "--proxy", n)


def fresh(how="auto"):
    """Three proxies in the network bed with one site at some version, no fault. What most tests start from. The mode auto is not the one a
    site has by itself: with `staged` a version from a peer waits for a rollout (t_push, t_return), and nothing else could be measured."""
    on(VICTIM, f"systemctl --user kill --kill-whom=main -s CONT {SSHD} 2>/dev/null; systemctl --user is-active -q {SSHD} || bash units.sh sshd")
    if not all(lists()[n][1] == ("n1", "n2", "n3") and is_built(n, PROGRAM, "azproxy") for n in NODES):
        clean()
        for n in NODES:
            seconds, code, out = install(n)
            assert code == 0, f"install {n}: {out[-500:]}"
    settings(sites=256, memory_mb=4096, poll_seconds=POLL)
    v = next_version(MAIN)
    code, out = deploy(MAIN, v)
    assert code == 0, out[-500:]
    mode(MAIN, how)
    crt, key = certificate(MAIN)
    cert_all(MAIN, crt, key)
    assert until(lambda: serves(MAIN, v), 60) is not None, f"after the setup: {state(MAIN)}"
    return v


def next_version(host):
    path = os.path.join(OWNER, "versions.json")
    held = json.load(open(path)) if os.path.exists(path) else {}
    held[host] = held.get(host, 0) + 1
    with open(path, "w") as f:
        json.dump(held, f)
    return held[host]


def clean():
    faults()
    for n in NODES:
        if os.path.exists(os.path.join(HOME, "proxies", n)):
            say(az("remove", n, "--yes", may_fail=True)[1].strip()[-200:])
        must(n, f"systemctl --user stop {UNIT} 2>/dev/null; systemctl --user reset-failed {UNIT} 2>/dev/null; bash wipe.sh proxy")
    must("n3", "bash wipe.sh owner")


# ------------------------------------------------------------------------------------------------- the tests

def t_join(rows):
    """Servers join in any order; the site of the network comes to the one that joins."""
    ends = []
    for order in (("n2", "n3", "n1"), ("n3", "n1", "n2")):
        clean()
        took = []
        for i, n in enumerate(order):
            seconds, code, out = install(n)
            took.append(f"{n} {seconds} s")
            if code != 0:
                rows.add(f"join in the order {' '.join(order)}", "each install ends well", f"{n}: exit {code}: {out.strip()[-300:]}", False)
                return
            if i == 0:
                v = next_version(MAIN)
                code, out = deploy(MAIN, v)
                assert code == 0, out[-400:]
                crt, key = certificate(MAIN)
                az("cert", "--proxy", n, "--site", MAIN, "--cert", crt, "--key", key)
        about = [l.strip() for l in out.splitlines() if "cert" in l.lower()]
        hint = " / ".join(about) or "install says nothing about it"
        same = until(lambda: len(set(lists().values())) == 1, 90)
        held = lists()
        ends.append(held["n1"][1])
        rows.add(f"join in the order {' '.join(order)}", "three servers hold one signed list of three", f"{', '.join(took)}; lists {'equal' if same is not None else 'differ'}: serial {held['n1'][0]}, {' '.join(held['n1'][1])}", same is not None and held["n1"][1] == ("n1", "n2", "n3"))
        got = {n: on(n, f"cat ~/{ROOT}/sites/{MAIN}/state/status.txt ~/{ROOT}/sites/{MAIN}/state/status 2>/dev/null | grep ^version")[1].strip() for n in order}
        rows.add(f"the page of the network comes to a server that joins ({' '.join(order)})", f"version {v} on all", json.dumps(got), all(g == f"version {v}" for g in got.values()))
        t = tls()
        first = {n: ask(n, MAIN, t) for n in order}
        said = az("status", "--network", "bed", may_fail=True)[1]
        warned = next((l.strip() for l in said.splitlines() if "no certificate" in l), "All 3 servers are ok" if "are ok" in said else "nothing about it")
        rows.add(f"status names the servers that joined without the certificate ({' '.join(order)})", "a sentence, and the command that brings it", f"{warned[-260:]} / {said.strip().splitlines()[-1][:160]}", "no certificate" in said and "azproxy cert" in said)
        rows.add(f"a server that joins answers HTTPS for the site ({' '.join(order)})", "the page, or a line that names the command for the certificate", json.dumps(first) + f"; install says: {hint[:250]}", all(v.startswith("mesh v") for v in first.values()) or "azproxy cert" in hint)
    rows.add("the order does not matter", "the same members at the end", " / ".join(" ".join(e) for e in ends), len(set(ends)) == 1)


def t_private(rows):
    """Servers whose addresses in the signed list are private ones, with the settings as they come."""
    fresh()
    settings(sites=256, memory_mb=4096, poll_seconds=POLL, link_private=0)
    v = next_version(MAIN)
    code, out = deploy(MAIN, v, "--proxy", "n1")
    assert code == 0, out[-400:]
    when, _ = when_each(MAIN, f"mesh v{v}", NODES, 45)
    said = [l for n in ("n2", "n3") for l in log(n, "-60 sec", "list:|private|refused").splitlines()]
    status = az("status", "--network", "bed", may_fail=True)[1]
    rows.add("a network on private addresses (10.x, 192.168.x, here 127.0.1.x) with the default settings", "versions come from the peers, or a line says why not",
             f"{when} in 45 s; log of n2 and n3: {said or 'nothing'}; status: {next((l.strip() for l in status.splitlines() if 'PROBLEM' in l), 'no problem named')[:200]}", all(w is not None for w in when.values()))


def t_push(rows):
    """A version that reaches one server comes to the others by itself; a deploy to the network reaches all."""
    for how, poll in (("auto", 60), ("auto", POLL), ("staged", POLL)):
        fresh(how)
        settings(sites=256, memory_mb=4096, poll_seconds=poll)
        time.sleep(3)
        since = must("n2", "date '+%F %T'").strip()
        v = next_version(MAIN)
        code, out = deploy(MAIN, v, "--proxy", "n1")
        assert code == 0, out[-400:]
        when, odd = when_each(MAIN, f"mesh v{v}", NODES, 2 * poll + 20)
        took = log("n2", since, "taken from|did not come")
        if how == "staged":
            # deploy --proxy n1 on a staged site is a trial on one server: the others fetch the version and show nothing of it
            rows.add("a version tried on one server (--proxy, mode staged) stays there", "n1 shows it, the others do not", f"{when}{'; n2: ' + took.splitlines()[-1][:200] if took else ''}", when["n1"] is not None and when["n2"] is None and when["n3"] is None)
            continue
        rows.add(f"a version given to n1 alone is live on all (mode {how}, poll-seconds {poll})", f"all three within {poll * 1.2 + 5:.0f} s",
                 f"{when}{'; other pages seen: ' + ', '.join(odd) if odd else ''}", all(w is not None and w <= poll * 1.2 + 5 for w in when.values()) and not odd)
    v = next_version(MAIN)
    t0 = time.monotonic()
    box = {}
    th = threading.Thread(target=lambda: box.update(r=deploy(MAIN, v)))
    th.start()
    when, odd = when_each(MAIN, f"mesh v{v}", NODES, 60)
    th.join()
    took = round(time.monotonic() - t0, 1)
    done = [w for w in when.values() if w is not None]
    rows.add("a deploy to the network is on all three", "all, no page in between", f"{when}, first to last {max(done) - min(done) if done else '-'} s, the command {took} s, exit {box['r'][0]}{' odd ' + str(odd) if odd else ''}", len(done) == 3 and not odd)
    host = "two.mesh-bed.test"
    v = next_version(host)
    code, out = deploy(host, v, "--proxy", "n1")
    crt, key = certificate(host)
    az("cert", "--proxy", "n1", "--site", host, "--cert", crt, "--key", key)
    when, _ = when_each(host, f"mesh v{v}", NODES, 40)
    rows.add("a NEW site given to one server appears on all", "all three", f"{when}: exit of the deploy {code}", all(w is not None for w in when.values()))
    code, said = az("status", "--network", "bed", may_fail=True)
    say("status:\n" + said)
    about = [l.strip() for l in said.splitlines() if "two.mesh-bed" in l and "agree" in l]
    rows.add("status says that a site is on one server only", "a sentence that names the site", " / ".join(about)[-300:] or "no such sentence", any("do not agree about two.mesh-bed.test" in l for l in about))
    code, out = az("site", "remove", host, "--proxy", "n1", "--yes", may_fail=True)
    time.sleep(3)
    left = [n for n in NODES if host in must(n, f"ls ~/{ROOT}/sites").split()]
    rows.add("the site is taken away again", "on no server, and status has nothing to say about it", f"exit {code}: {out.strip().splitlines()[0][:200] if out.strip() else ''}; on: {left or 'none'}; status: {'names it' if host in az('status', '--network', 'bed', may_fail=True)[1] else 'silent'}", code == 0 and not left)


def t_cert(rows):
    """A certificate for the network, and a renewed one that reaches one server."""
    fresh()

    def shown(n):
        shows = sh(["openssl", "s_client", "-connect", f"{LO[n]}:{HTTPS}", "-servername", MAIN], 20)[1]
        return sh(["openssl", "x509", "-noout", "-serial"], stdin=shows)[1].strip()
    crt, key = certificate(MAIN)
    want = sh(["openssl", "x509", "-noout", "-serial", "-in", crt])[1].strip()
    t0 = time.monotonic()
    code, out = az("cert", "--network", "bed", "--site", MAIN, "--cert", crt, "--key", key, may_fail=True)
    rows.add("one command gives a certificate file to the network", "exit 0", f"exit {code}: {out.strip()[:200]}", code == 0)
    if code != 0:
        cert_all(MAIN, crt, key)
    when = until(lambda: all(shown(n) == want for n in NODES), 60)
    rows.add("a certificate given to the network is served by all", "all, without a restart", f"all after {when} s (from the command: {time.monotonic() - t0:.1f} s)", when is not None)
    crt, key = certificate(MAIN)
    want = sh(["openssl", "x509", "-noout", "-serial", "-in", crt])[1].strip()
    az("cert", "--proxy", "n1", "--site", MAIN, "--cert", crt, "--key", key)
    when = until(lambda: all(shown(n) == want for n in NODES), 45)
    rows.add("a renewed certificate FILE on one server reaches the others", "the README says it does not: a file is given to each server; with ACME each server asks by itself", {True: f"all after {when} s", False: "after 45 s: " + ", ".join(f"{n} {'new' if shown(n) == want else 'old'}" for n in NODES)}[when is not None], "NOT BUILT" if when is None else True)
    rows.add("certificates by ACME across three servers", "one server orders, any answers", "not run: the proof needs port 80, and a user without root has none here (smoke-acme.sh does it with two addresses of one runner)", "NOT RUN")


def loaded(steps, rate=10, seconds=25, patience=2.0, nodes=NODES):
    hosts = announced(rate, seconds)
    load = Load(MAIN, tls(), rate, patience, nodes)
    asyncio.run(load.run(seconds, steps))
    return load, hosts


def t_kill(rows):
    """A proxy is ended with kill -9 while visitors come."""
    fresh()
    load, hosts = loaded([(8, lambda: on(VICTIM, f"systemctl --user kill --kill-whom=main -s KILL {UNIT}"))])
    before, after = load.sum(0, 7.5), load.sum(8)
    rows.add("three servers, no fault, 10 visitors a second", "none lost", f"{words(before)}, by server {before['by']}; {hosts}", before["lost"] == 0)
    back = [d for d in load.done if d[3] == VICTIM and d[0] - load.t0 > 8.5]
    rows.add("one server is ended with kill -9: visitors with three addresses", "none lost", f"{words(after)}; it serves visitors again {f'{back[0][0] - load.t0 - 8:.1f} s after the kill' if back else 'not in 17 s'}; {hosts}", after["lost"] == 0)


def t_stall(rows):
    """The network of a server stops while visitors come: its packets are dropped, connections stay open."""
    fresh()
    load, hosts = loaded([(5, lambda: cut(("n1", "n2"), ("n1", "n3"))), (15, lambda: faults())])
    before, broken, after = load.sum(0, 4.5), load.sum(6, 14.5), load.sum(17)
    rows.add("n1 gets no packet for 10 s: visitors at n3 with three addresses", "none lost, the wait is one timeout of the visitor (2 s)", f"before {words(before)}; during {words(broken)}; after {words(after)}; {hosts}", broken["lost"] == 0 and after["lost"] == 0)


def t_silent(rows):
    """A member that gets and gives no packet, and one that is killed, with no load."""
    fresh()
    v = next_version(MAIN)
    cut(("n1", "n2"), ("n1", "n3"))
    code, out = deploy(MAIN, v, "--proxy", "n2")
    when, _ = when_each(MAIN, f"mesh v{v}", ["n2", "n3"], 90)
    rows.add("a silent member does not hold the others back", "n3 takes the version of n2 as before", f"{when}", when["n3"] is not None and when["n3"] <= 40)
    faults()
    when, _ = when_each(MAIN, f"mesh v{v}", ["n1"], 60)
    rows.add("the server is reachable again", f"it has the new version within {POLL * 1.2 + 12:.0f} s", f"{when['n1']} s", when["n1"] is not None and when["n1"] <= POLL * 1.2 + 12)
    t0 = time.monotonic()
    must(VICTIM, f"systemctl --user kill --kill-whom=main -s KILL {UNIT}")
    t = tls()
    went = until(lambda: ask(VICTIM, MAIN, t) == "down", 5, 0.1)
    came = until(lambda: ask(VICTIM, MAIN, t) == f"mesh v{v}", 60, 0.1)
    rows.add("a proxy ended with kill -9 comes back by itself", "within 10 s, same version", f"down seen after {went} s, serves again {round(time.monotonic() - t0, 1)} s after the kill" if came is not None else "not in 60 s", came is not None and time.monotonic() - t0 <= 10)


def t_split(rows):
    """The network splits 2:1 and heals."""
    v0 = fresh()
    cut(("n1", "n3"), ("n2", "n3"))
    v = next_version(MAIN)
    deploy(MAIN, v, "--proxy", "n1")
    # n3 is asked on its own server, so the split does not hide its page
    when, _ = when_each(MAIN, f"mesh v{v}", ["n3"], 20)
    side = on("n2", f"grep ^version ~/{ROOT}/sites/{MAIN}/state/status*")[1].strip()
    rows.add("split 2:1, a version comes to the larger side", "n1 and n2 have it, n3 serves the old one", f"n2 {side}; n3 {ask('n3', MAIN, tls())}", when["n3"] is None and side.endswith(str(v)) and ask("n3", MAIN, tls()) == f"mesh v{v0}")
    w = next_version(MAIN)
    deploy(MAIN, w, "--proxy", "n3")
    faults()
    when, odd = when_each(MAIN, f"mesh v{w}", NODES, 60)
    rows.add("both sides got a version, the split heals", "all take the higher one, none goes back", f"{when} {odd or ''}", all(x is not None for x in when.values()) and not odd)
    # one number, two contents: two computers with the keys of the owner (a laptop and a CI runner) each build the next version
    other = HOME + "-second"
    must("n3", "bash wipe.sh second")
    shutil.copytree(HOME, other)
    cut(("n1", "n3"), ("n2", "n3"))
    c = next_version(MAIN)
    a = deploy(MAIN, c, "--proxy", "n1", extra=" side one")
    b = deploy(MAIN, c, "--proxy", "n3", extra=" side two", home=other)
    faults()
    time.sleep(3 * POLL)
    got = state(MAIN)
    said = az("status", "--network", "bed", may_fail=True)[1]
    line = next((l.strip() for l in said.splitlines() if "agree" in l), "nothing about it")
    made = a[0] == 0 and b[0] == 0 and any("side two" in str(v) for v in got.values())
    rows.add("one version number with two contents, one on each side", "the servers agree in the end, or status names the difference",
             f"exits {a[0]}, {b[0]}; pages {got}; status: {line[-200:]}{'' if made else '; the case did not come about: ' + b[1].strip()[-200:]}", (len({str(v) for v in got.values()}) == 1 or "do not agree" in line) if made else "NOTE")
    must("n3", "bash wipe.sh second")
    d = next_version(MAIN)
    deploy(MAIN, d, "--proxy", "n2")
    when, _ = when_each(MAIN, f"mesh v{d}", NODES, 60)
    rows.add("the next version ends the difference", "all three", f"{when}", all(x is not None for x in when.values()))


def t_second(rows):
    """A second computer of the owner has his key and a login for n1 alone: each command asks the servers who is in the
    network, before it signs a list. So neither of the two computers takes out, or brings back, a server that its command does not name."""
    fresh()
    other = HOME + "-second"
    must("n3", "bash wipe.sh second")

    def not_there(folder, names):
        if folder == HOME:
            return {"networks", "lists"} & set(names)
        return {"n2", "n3"} & set(names) if folder == os.path.join(HOME, "proxies") else set()
    shutil.copytree(HOME, other, ignore=not_there)

    def hold(nodes, members, seconds=60):
        """Seconds until the servers hold one list of these members, or None."""
        return until(lambda: len({lists()[n] for n in nodes}) == 1 and lists()[nodes[0]][1] == members, seconds, 1)

    def learned(out):
        return next((l.strip() for l in out.splitlines() if "holds a newer server list" in l), "says nothing of a newer list")
    code, out = az("network", "move", "n1", "bed", may_fail=True, home=other)
    time.sleep(2 * POLL)
    shown = az("network", may_fail=True, home=other)[1]
    rows.add("a computer that knows n1 alone runs `network move n1 bed`", "the three stay in, and it says which ones it learned of", f"exit {code}; lists {lists()}; {learned(out)[-260:]}",
             all(lists()[n][1] == ("n1", "n2", "n3") for n in NODES) and "n2" in learned(out) and "n3" in learned(out) and "n2" in shown and "n3" in shown)
    code, out = az("network", "remove", VICTIM, may_fail=True, home=other)
    took = hold(OTHERS, ("n1", "n2"))
    rows.add(f"it takes {VICTIM} out by name", "n1 and n2 hold one list without it, n2 has it from n1", f"exit {code}; {took} s; {[lists()[n] for n in OTHERS]}", took is not None)
    kept_out_rows(rows, f"{VICTIM} is taken out by a computer that has no login for it")
    code, out = az("network", "move", "n2", "bed", may_fail=True)
    time.sleep(2 * POLL)
    rows.add(f"the first computer, whose list still names {VICTIM}, runs `network move n2 bed`", f"{VICTIM} stays out, and it says so", f"exit {code}; {[lists()[n] for n in OTHERS]}; {learned(out)[-260:]}",
             all(lists()[n][1] == ("n1", "n2") for n in OTHERS) and "No longer in it: " + VICTIM in learned(out))
    code, out = az("network", "move", VICTIM, "bed", may_fail=True)
    took = hold(NODES, ("n1", "n2", "n3"))
    rows.add(f"it takes {VICTIM} in again by name", "three servers hold one list of three", f"exit {code}; {took} s; {lists()}", took is not None)
    # one that the owner does not reach now, and that the others do
    unreachable("stop")
    code, out = az("network", "remove", "n2", may_fail=True)
    named = next((l.strip() for l in out.splitlines() if l.startswith(f"azproxy: {VICTIM} did not say")), "no word about it")
    took = hold(["n1", VICTIM], ("n1", "n3"))
    unreachable("CONT")
    rows.add(f"{VICTIM} takes no ssh while n2 is taken out", f"the command names {VICTIM} and goes on, and {VICTIM} has the new list from n1", f"exit {code}; {took} s; {lists()}; {named[:200]}", took is not None and named != "no word about it")
    must("n3", "bash wipe.sh second")
    code, out = az("network", "move", "n2", "bed", may_fail=True)
    took = hold(NODES, ("n1", "n2", "n3"))
    rows.add("n2 is in again", "three servers hold one list of three", f"exit {code}; {took} s; {lists()}", took is not None)


def t_return(rows):
    """A member that was off comes back with an old version."""
    for how in ("auto", "staged"):
        come_back(rows, how)


def local(host, nodes):
    """The live version on servers that the wire does not reach now, read on them: the number in state/current."""
    out = {}
    for n in nodes:
        text = on(n, f"cat ~/{ROOT}/sites/{host}/state/status.txt")[1]
        out[n] = next((int(l.split()[1]) for l in text.splitlines() if l.startswith("version ")), 0)
    return out


def come_back(rows, how):
    v0 = fresh(how)
    default = ", the default" if how == "staged" else ""
    # the machine is off: its proxy does not run and nobody reaches it, the owner's ssh included. First silent, then refused.
    service(VICTIM, "stop")
    cut(("n1", VICTIM), ("n2", VICTIM))
    unreachable("STOP")
    v = next_version(MAIN)
    t0 = time.monotonic()
    code, out = deploy(MAIN, v)
    silent = time.monotonic() - t0
    unreachable("stop")
    for _ in range(3):
        v = next_version(MAIN)
        code, out = deploy(MAIN, v)
    there = local(MAIN, OTHERS)
    line = next((l.strip() for l in reversed(out.splitlines()) if VICTIM in l), out.strip()[-200:])
    rows.add(f"a deploy while a member is off (mode {how}{default})", "the others take it, the command names the one that did not and does not say 0",
             f"the others {there}; exit {code}: {line[:260]}; with a machine that is silent the command took {silent:.0f} s", all(x == v for x in there.values()) and code != 0 and VICTIM in line)
    held = must(VICTIM, f"ls ~/{ROOT}/sites/{MAIN}/versions")
    assert f"{v:020}" not in held, "it has the version already: it was not off"
    faults()
    unreachable("CONT")
    pages, t, stop = [], tls(), threading.Event()

    def look():
        while not stop.is_set():
            pages.append((time.monotonic(), ask(VICTIM, MAIN, t)))
            time.sleep(0.1)
    th = threading.Thread(target=look)
    th.start()
    t0 = time.monotonic()
    service(VICTIM, "start")
    took = until(lambda: pages and pages[-1][1] == f"mesh v{v}", 45)
    stop.set()
    th.join()
    old = [p for p in pages if p[0] >= t0 and p[1] not in ("down", f"mesh v{v}")]
    rows.add(f"a member returns four versions behind (mode {how}{default})", f"it serves v{v} within {POLL * 1.2 + 5:.0f} s",
             (f"v{v} after {took} s" if took is not None else f"never in 45 s: it serves {pages[-1][1]}") + (f"; the page v{v0} for {old[-1][0] - old[0][0]:.1f} s after its start" if old else "; no old page"), took is not None and took <= POLL * 1.2 + 5)


def others_seen(node):
    """How a server sees the others, {name: (state, problem)}, as its proxy writes it every five seconds. None when there is no such file."""
    code, text, _ = on(node, f"cat ~/{ROOT}/peers.json")
    try:
        return {p["name"]: (p["state"], p["problem"]) for p in json.loads(text)["peers"]} if code == 0 else None
    except ValueError:
        return None


def is_kept_out(node):
    """Whether the others refuse a server that was taken out. Until it hears of that, each of them is down for it, with a reason; after that it has no
    list and no others."""
    seen = others_seen(node)
    if seen is None:
        return False
    if not seen:
        return lists()[node][0] == "none"
    return all(state == "down" and problem for state, problem in seen.values())


def kept_out_rows(rows, word):
    """Both sides of a removal: what VICTIM sees of the others, and what they see."""
    took = until(lambda: is_kept_out(VICTIM), 30, 1)
    rows.add(f"{word}: the others refuse {VICTIM}", "the others are down for it with a reason, or it has no list and no others", f"{'after ' + str(took) + ' s' if took is not None else 'not in 30 s'}: {others_seen(VICTIM)}; its list {lists()[VICTIM]}", took is not None)
    took = until(lambda: all(seen is not None and VICTIM not in seen for seen in map(others_seen, OTHERS)), 30, 1)
    rows.add(f"{word}: the others ask {VICTIM} for nothing any more", "it is not among the servers that they see", f"{'after ' + str(took) + ' s' if took is not None else 'not in 30 s'}: {[others_seen(n) for n in OTHERS]}", took is not None)


def t_remove(rows):
    """A member is taken out, by each of the two commands."""
    for how in (("network", "remove", VICTIM), ("remove", VICTIM, "--forget", "--yes")):
        word = "azproxy " + " ".join(how)
        fresh()
        before = lists()["n1"][0]
        service(VICTIM, "stop")
        t0 = time.monotonic()
        code, out = az(*how, may_fail=True)
        have = until(lambda: all(VICTIM not in lists()[n][1] for n in OTHERS), 30)
        rows.add(f"{word}, the server is off: the others get a signed list without it", "the others hold a higher serial",
                 f"exit {code} in {time.monotonic() - t0:.0f} s; serial {before} -> {lists()['n1'][0]}, {'after ' + str(have) + ' s' if have is not None else 'not in 30 s'}: the others have {' / '.join(' '.join(lists()[n][1]) for n in OTHERS)}", have is not None)
        v = next_version(MAIN)
        deploy(MAIN, v, "--proxy", "n1")
        service(VICTIM, "start")
        time.sleep(4 * POLL)
        got = state(MAIN)
        rows.add(f"{word}: it is on again and gets nothing new", f"the others at v{v}, {VICTIM} not", f"{got}", all(got[n] == f"mesh v{v}" for n in OTHERS) and got[VICTIM] != f"mesh v{v}")
        kept_out_rows(rows, word)
        if how[0] == "network":
            code, out = az("network", "move", VICTIM, "bed", may_fail=True)
            when, _ = when_each(MAIN, f"mesh v{v}", [VICTIM], 60)
            rows.add("azproxy network move takes it in again", "it is in the list and catches up", f"exit {code}; lists {lists()['n1']}, {VICTIM} {lists()[VICTIM]}; v{v} there after {when[VICTIM]} s", when[VICTIM] is not None and VICTIM in lists()["n1"][1])


def t_rollback(rows):
    """A rollback that not every server takes."""
    fresh("staged")
    v = next_version(MAIN)
    deploy(MAIN, v)
    until(lambda: serves(MAIN, v), 20)
    unreachable("stop")
    code, out = az("rollback", "--site", MAIN, "--network", "bed", may_fail=True)
    time.sleep(3)
    unreachable("CONT")
    got = state(MAIN)
    last = next((l.strip() for l in out.splitlines() if l.startswith(MAIN)), "")
    rows.add("a rollback while one server is not reached", "the others go back; the command does not say that everybody is back", f"exit {code}; {got}; it says: {last[:200]}", "everybody is back" not in out and code != 0 and got["n1"] == got["n2"] != f"mesh v{v}")
    code, out = az("rollback", "--site", MAIN, "--proxy", VICTIM, may_fail=True)
    same = until(lambda: len(set(state(MAIN).values())) == 1, 20)
    rows.add("rollback --proxy for that server when it is there again", "all three on the old version", f"exit {code}: {state(MAIN)}", same is not None and set(state(MAIN).values()) != {f"mesh v{v}"})


def t_clock(rows):
    """n1 five minutes behind, n3 five minutes ahead."""
    fresh()
    for n in ("n1", "n3"):
        with open(os.path.join(BED, "skew.c")) as f:
            must(n, "cat > skew.c <<'E'\n" + f.read() + "\nE\ncc -shared -fPIC -O1 -o skew.so skew.c -ldl")
    for n, by in (("n1", -300), ("n3", 300)):
        put(n, AZ, "mesh-bed/azproxy-glibc")
        must(n, f"mkdir -p {DROPIN}; printf '[Service]\\nEnvironment=LD_PRELOAD=%s/mesh-bed/skew.so SKEW_SECONDS={by}\\nExecStart=\\nExecStart=%s/mesh-bed/azproxy-glibc serve --config %s/{BEDHOME}/.config/azproxy/azproxy-meshbed.conf --root %s/{ROOT}\\n' $HOME $HOME $HOME $HOME > {DROPIN}/clock.conf; systemctl --user daemon-reload; systemctl --user restart {UNIT}")
    time.sleep(5)
    dates = {n: must(n, f"curl -sI http://{LO[n]}:{PEER}/ | grep -i ^date: || date -uR").strip()[-14:] for n in NODES}
    rows.add("the clocks are wrong as wanted", "n1 -300 s, n3 +300 s", json.dumps(dates), "NOTE")
    v = next_version(MAIN)
    deploy(MAIN, v, "--proxy", "n3")
    when, odd = when_each(MAIN, f"mesh v{v}", NODES, 60)
    rows.add("a version from the server whose clock is ahead", "all three", f"{when}", all(w is not None for w in when.values()))
    v = next_version(MAIN)
    deploy(MAIN, v, "--proxy", "n1")
    when, odd = when_each(MAIN, f"mesh v{v}", NODES, 60)
    rows.add("a version from the server whose clock is behind", "all three", f"{when}", all(w is not None for w in when.values()))
    before = lists()["n1"][0]
    az("network", "remove", "n2", may_fail=True)
    code, out = az("network", "move", "n2", "bed", may_fail=True)
    ok = until(lambda: len(set(lists().values())) == 1 and lists()["n1"][0] > before, 60)
    rows.add("a new signed list with clocks 10 minutes apart", "all take it", f"serial {before} -> {lists()['n1'][0]}, all after {ok} s", ok is not None)
    mode(MAIN, "staged")
    code, out = az("rollback", "--site", MAIN, "--network", "bed", may_fail=True)
    same = until(lambda: set(state(MAIN).values()) == {f"mesh v{v - 1}"}, 20)
    rows.add("a signed rollback with clocks 10 minutes apart", "all three go back", f"exit {code}: v{v - 1} on all after {same} s; {state(MAIN)}", same is not None and code == 0)
    for n in ("n1", "n3"):
        must(n, f"bash wipe.sh clock; systemctl --user restart {UNIT}")


def t_many(rows, count=200):
    """200 sites. Many connections of ssh to every server: only after asking."""
    if os.environ.get("MESH_BED_MANY") != "allowed":
        raise NotNow("200 sites on servers with live sites beside them: ask first (MESH_BED_MANY=allowed)")
    fresh()
    hosts = [f"s{i:03}.mesh-bed.test" for i in range(count)]
    t0 = time.monotonic()
    bad = []
    for h in hosts:
        code, out = deploy(h, next_version(h))
        if code != 0:
            bad.append((h, out.strip()[-200:]))
    took = time.monotonic() - t0
    rows.add(f"{count} sites deployed one after the other to three servers", "all taken", f"{count - len(bad)} taken in {took:.0f} s ({took / count:.1f} s a site){'; first refusal ' + str(bad[0]) if bad else ''}", not bad)
    held = {n: must(n, f"ls ~/{ROOT}/sites | wc -l").strip() for n in NODES}
    use = {n: must(n, f"p=$(systemctl --user show -p MainPID --value {UNIT}); echo $(awk '/VmRSS/ {{print int($2/1024)}}' /proc/$p/status) MiB, $(ls /proc/$p/task | wc -l) threads, $(ls /proc/$p/fd | wc -l) files").strip() for n in NODES}
    cpu0 = {n: float(must(n, f"awk '{{print ($14+$15)/100}}' /proc/$(systemctl --user show -p MainPID --value {UNIT})/stat")) for n in NODES}
    time.sleep(30)
    cpu = {n: f"{(float(must(n, f'awk {chr(39)}{{print ($14+$15)/100}}{chr(39)} /proc/$(systemctl --user show -p MainPID --value {UNIT})/stat')) - cpu0[n]) / 30 * 100:.1f} %" for n in NODES}
    rows.add(f"{count} sites at rest, poll-seconds {POLL}", "a small share of one core", f"sites {held}; {use}; processor {cpu}", "NOTE")
    # one is off while every site changes
    service(VICTIM, "stop")
    for h in hosts:
        deploy(h, next_version(h), "--proxy", "n1")
    v = {h: json.load(open(os.path.join(OWNER, "versions.json")))[h] for h in hosts}

    def behind(n):
        text = must(n, f"grep -H ^version ~/{ROOT}/sites/s*/state/status*")
        have = {l.split("/sites/")[1].split("/")[0]: int(l.split()[-1]) for l in text.splitlines()}
        return sum(1 for h in hosts if have.get(h) != v[h])
    stayed = until(lambda: behind("n2") == 0, 120, 1)
    t1 = time.monotonic()
    service(VICTIM, "start")
    back = until(lambda: behind(VICTIM) == 0, 300, 1)
    rows.add(f"a member returns with all {count} sites one version behind", "all sites new in one round", f"n2 (never off) had all {stayed} s after the last deploy; {VICTIM} had all {back} s after its start; behind now: {behind(VICTIM)} and {behind('n2')}", back is not None and stayed is not None)


TESTS = {"join": t_join, "private": t_private, "push": t_push, "cert": t_cert, "kill": t_kill, "silent": t_silent, "stall": t_stall, "split": t_split, "second": t_second, "return": t_return, "remove": t_remove, "rollback": t_rollback, "clock": t_clock, "many": t_many}

if __name__ == "__main__":
    os.makedirs(SITES, exist_ok=True)
    authority()
    main("proxy", TESTS, clean)
