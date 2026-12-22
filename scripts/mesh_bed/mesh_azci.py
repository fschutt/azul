#!/usr/bin/env python3
"""The azci mesh on three servers: what the design promises, measured. `mesh_azci.py [TEST...]`; `clean` takes it away.

Each server has an azci of its own in the home of the bed (AZCI_HOME, AZCI_MESH_HOME, AZCI_SERVICE=off: no unit is written, so the
azci-listener of the server stays as it is). The listener is the hidden `azci __serve`, as the unit runs it, on UDP 28477 of the public
address: iroh connects only to keys it was told, and a stranger can do one thing, ask to join. `split` goes over ssh, on the wire."""
import json
import os
import re
import time

from common import BED, LO, NODES, OWNER, SSH_HOME, cut, faults, is_built, main, must, on, say, sh, ssh_args, until

IPS = {n: json.load(open(os.path.join(BED, "link.json")))["nodes"][n]["ip"] for n in NODES} if os.path.exists(os.path.join(BED, "link.json")) else {}
UDP = 28477
UNIT = "mesh-bed-azci"
ENV = "export HOME=$HOME/mesh-bed/home AZCI_SERVICE=off; export AZCI_HOME=$HOME/azci AZCI_MESH_HOME=$HOME/azci-mesh PATH=$HOME/.local/bin:$PATH; "
REPO = "mkdir -p ~/repo && cd ~/repo && { test -d .git || { git init -q . && echo tracked > input.txt && git add input.txt; }; } && "


# What the bed starts, it stops by the name of its unit, never by looking for processes. A job of the listener runs in the unit of the
# listener, a step that came over ssh in the unit of the sshd: both units killed is a machine that is gone.
SSHD = "mesh-bed-sshd-home"
GONE = f"systemctl --user kill -s KILL {UNIT} {SSHD} 2>/dev/null; true"


def azci(node, args, timeout=300):
    """azci on a node, in a small checkout. (exit code, both outputs)"""
    code, out, err = on(node, ENV + REPO + f"timeout {timeout} azci {args} < /dev/null 2>&1", timeout + 20)
    return code, out + err


def own_port(node):
    """The port that a machine tells the others when it joins comes from its settings, not from `__serve --port`. Without this line the bed
    would tell 7477, and its machines would knock at the azci-listener of the server, which is somebody's live service."""
    code, out = azci(node, f"set port {UDP}", 30)
    assert code == 0 and str(UDP) in out, out[-300:]


def only_the_bed(node):
    """No machine of the bed knows another port than the one of the bed. Raises, and stops the listeners, when one does."""
    known = on(node, ENV + "cat ~/azci-mesh/hints.json 2>/dev/null")[1]
    wrong = [a for a in re.findall(r'"([0-9.]+:[0-9]+)"', known) if not a.endswith(f":{UDP}")]
    if wrong:
        for n in NODES:
            on(n, f"systemctl --user stop {UNIT}")
        raise RuntimeError(f"{node} knows {wrong}: not a port of the bed; everything stopped")


def put(node, binary):
    code, _, err = sh(["bash", "-c", "cat '" + os.path.join(BED, "bin", binary) + "' | " + " ".join(f"'{a}'" for a in ssh_args(node)) + " 'mkdir -p ~/mesh-bed/home/.local/bin; cat > ~/mesh-bed/home/.local/bin/azci.new; chmod 755 ~/mesh-bed/home/.local/bin/azci.new; mv ~/mesh-bed/home/.local/bin/azci.new ~/mesh-bed/home/.local/bin/azci'"])
    assert code == 0, err
    own_port(node)


def listener(node, skew=None):
    only_the_bed(node)
    must(node, f"systemctl --user stop {UNIT} 2>/dev/null; true")
    clock = f"-E LD_PRELOAD=$HOME/mesh-bed/skew.so -E SKEW_SECONDS={skew} " if skew else ""
    must(node, f"systemd-run --user --quiet --collect --unit={UNIT} -p RuntimeMaxSec=12h -p StandardOutput=append:$HOME/mesh-bed/azci.log -p StandardError=append:$HOME/mesh-bed/azci.log {clock}-E HOME=$HOME/mesh-bed/home -E AZCI_SERVICE=off -E AZCI_HOME=$HOME/mesh-bed/home/azci -E AZCI_MESH_HOME=$HOME/mesh-bed/home/azci-mesh $HOME/mesh-bed/home/.local/bin/azci __serve --port {UDP}")


def back(node):
    """The machine is there again: its sshd and its listener."""
    must(node, f"systemctl --user is-active -q {SSHD} || {{ systemctl --user reset-failed {SSHD} 2>/dev/null; systemd-run --user --quiet --collect --unit={SSHD} -p RuntimeMaxSec=11h -p StandardOutput=append:$HOME/mesh-bed/{SSHD}.log -p StandardError=append:$HOME/mesh-bed/{SSHD}.log /usr/sbin/sshd -D -e -f $HOME/mesh-bed/sshd_28023.conf; }}")
    listener(node)


def network(node):
    code, out = azci(node, "network --json", 60)
    try:
        return json.loads(out.strip().splitlines()[-1])
    except (ValueError, IndexError):
        return {"error": out.strip()[-300:]}


def members(node):
    d = network(node).get("network") or {}
    return (d.get("epoch"), tuple(sorted(m["name"] for m in d.get("machine_list", []))))


def join(node, through, accept=True, wrong=False):
    """`node` asks `through`; the request is accepted with the code that the joining machine shows. (seconds, text)"""
    me = network(through)
    ident = me["this_machine"]["id"]
    t0 = time.monotonic()
    must(node, ENV + REPO + f": > ~/join.log; (azci join bed --at {ident}@{IPS[through]}:{UDP} --id {me['network']['id']} --name {node} < /dev/null > ~/join.log 2>&1; echo EXIT $? >> ~/join.log) > /dev/null 2>&1 &")
    code = None

    def shown():
        nonlocal code
        text = on(node, ENV + "cat ~/join.log")[1]
        found = re.search(r"code:\s*([0-9 ]{6,8})", text)
        code = found.group(1).replace(" ", "") if found else None
        return code is not None or "EXIT" in text
    until(shown, 60)
    said = []
    if code:
        until(lambda: f'"{node}"' in azci(through, "node requests", 60)[1], 30, 0.5)
        if wrong:
            c, out = azci(through, f"node accept {node} {(int(code) + 1) % 1000000:06}", 60)
            said.append(f"wrong code: exit {c}: {out.strip().splitlines()[0][:150] if out.strip() else ''}")
        verb = f"accept {node} {code}" if accept is True else f"ask {node} {code}" if accept == "ask" else f"refuse {node}"
        c, out = azci(through, "node " + verb, 60)
        if "usage" in out and "CODE" not in out:  # an azci of before 21 December takes no code
            c, out = azci(through, "node " + " ".join(verb.split()[:2]), 60)
        said.append(f"{verb.split()[0]}: exit {c}: {out.strip().splitlines()[0][:150] if out.strip() else ''}")
    if accept == "ask":
        founder = next(m["name"] for m in me["network"]["machine_list"] if m.get("role") == "founder")
        until(lambda: f'"{node}"' in azci(founder, "node requests", 60)[1], 30, 0.5)
        c, out = azci(founder, f"node accept {node} {code}", 60)
        if "usage" in out and "CODE" not in out:
            c, out = azci(founder, f"node accept {node}", 60)
        said.append(f"accept on {founder}: exit {c}")
    until(lambda: "EXIT" in on(node, ENV + "cat ~/join.log")[1], 60)
    for n in NODES:
        only_the_bed(n)
    text = on(node, ENV + "cat ~/join.log")[1]
    return round(time.monotonic() - t0, 1), "; ".join(said) + " | " + " / ".join(l.strip() for l in text.splitlines()[-4:])[:400]


def clean():
    faults()
    for n in NODES:
        must(n, f"systemctl --user stop {UNIT} 2>/dev/null; bash wipe.sh azci")
        sh(["ssh-keygen", "-R", f"[{LO[n]}]:{SSH_HOME}"])


def fresh(binaries=None):
    if all(members(n)[1] == ("n1", "n2", "n3") and is_built(n, "~/mesh-bed/home/.local/bin/azci", "azci") for n in NODES) and not binaries:
        return
    clean()
    for n in NODES:
        put(n, (binaries or {}).get(n, "azci"))
        on(n, ENV + "azci set disk-max 20G")
    code, out = azci("n1", "network create bed --name n1")
    assert code == 0, out[-400:]
    listener("n1")
    time.sleep(3)
    for n in ("n2", "n3"):
        _, said = join(n, "n1")
        assert "n1" in str(members(n)), said
        listener(n)
    until(lambda: len({members(n) for n in NODES}) == 1, 60)


def run(node, on_node, command, extra="", timeout=300):
    """A job of `node` on `on_node`: azci run gives its code at once, wait gives its end. (exit code of the end, its log, seconds)"""
    t0 = time.monotonic()
    code, out = azci(node, f"run --node {on_node} {extra} -- '{command}'", timeout)
    found = codes(out)
    if code != 0:
        return code, out, round(time.monotonic() - t0, 1)
    if not found:
        raise RuntimeError("azci run gave no code of a job: " + out.strip()[-300:])
    end, said = azci(node, f"wait {found[-1]}", timeout)
    took = round(time.monotonic() - t0, 1)
    return end, azci(node, f"logs {found[-1]}", 60)[1] + "\n" + said, took


def codes(text):
    return re.findall(r"^([a-z0-9]{3}-[a-z0-9]{4}-[a-z0-9]{3})$", text, re.M)


# ------------------------------------------------------------------------------------------------- the tests

def t_join(rows):
    clean()
    for n in NODES:
        put(n, "azci")
    code, out = azci("n1", "network create bed --name n1")
    listener("n1")
    time.sleep(3)
    rows.add("the first machine makes the network", "exit 0", f"exit {code}: {out.strip().splitlines()[0][:200]}", code == 0)
    took, said = join("n2", "n1", accept=False)
    rows.add("a request that is refused", "n2 is in no network", f"{took} s; {said[:300]}", members("n1")[1] == ("n1",))
    took, said = join("n2", "n1", wrong=True)
    listener("n2")
    rows.add("a request is accepted with the code of the other screen, not with a wrong one", "wrong code refused, right code joins", f"{took} s; {said[:400]}", "wrong code: exit" in said and "wrong code: exit 0" not in said and "code differs" in said and members("n1")[1] == ("n1", "n2"))
    time.sleep(3)
    took, said = join("n3", "n2", accept="ask")
    listener("n3")
    rows.add("a machine joins through a member that did not make the network", "a uniform node accepts it", f"{took} s; {said[:400]}", "NOTE")
    when = until(lambda: len({members(n) for n in NODES}) == 1 and len(members("n1")[1]) == 3, 60, 1)
    rows.add("all three hold one list", "n1 n2 n3 with one epoch", f"after {when} s: " + ", ".join(f"{n} {members(n)}" for n in NODES), when is not None)
    time.sleep(10)
    for n in NODES:
        code, out = azci(n, "mesh ls")
        say(n + " mesh ls:\n" + out)
        rows.add(f"{n} sees the others, 10 s after the last one joined", "two online", " / ".join(re.sub(" +", " ", l.strip())[:150] for l in out.splitlines()[1:4]), out.count(" online ") == 2)
    code, out = azci("n3", "node discover", 30)
    rows.add("machines find each other without an address", "on one local network (mDNS); these three share none", f"join by --at ID@IP:PORT or --ssh; `azci join bed --lan` is for a local network", "NOTE")


def t_jobs(rows):
    fresh()
    for a, b in (("n3", "n1"), ("n1", "n2"), ("n2", "n3")):
        code, out, took = run(a, b, "cat input.txt; echo made > out.txt; echo from-$(cat input.txt)")
        file = on(a, ENV + f"cat ~/azci/jobs/*/work/out.txt | tail -1")[1].strip()
        rows.add(f"a job of {a} on {b}: its files go, the log, the exit code and the files come", "exit 0, the log, out.txt", f"exit {code} in {took} s; log {'came' if 'from-tracked' in out else 'missing: ' + out.strip()[-300:]}; out.txt {file!r}", code == 0 and "from-tracked" in out and file == "made")
    code, out, took = run("n3", "n1", "echo no; exit 7")
    rows.add("a job that fails on another node", "exit 7 or 1, never 0; its log came", f"exit {code} in {took} s; log {'came' if re.search('^no$', out, re.M) else 'missing: ' + out.strip()[-200:]}", code in (1, 7) and re.search("^no$", out, re.M) is not None)
    took = [run("n3", "n1", "true")[2] for _ in range(5)]
    rows.add("the time a job on another node costs", "a few seconds", f"`true`, five runs: {took} s", "NOTE")


def t_spread(rows):
    fresh()
    must("n3", ENV + REPO + "for i in 1 2 3 4 5 6; do echo \"sleep 8; echo $i > out-$i.txt\"; done > steps.txt; git add steps.txt")
    code, out = azci("n3", "split steps.txt --node n1 --node n2 --node n3", 60)
    rows.add("steps spread over the machines of the network", "a free machine takes the next step", f"exit {code}: {out.strip()[-250:]}", code == 0)
    ssh_nodes("n3")
    t0 = time.monotonic()
    code, out = azci("n3", "split steps.txt --node s1 --node s2", 400)
    by = {n: len(re.findall(rf"on {n}: ", out)) for n in ("s1", "s2")}
    rows.add("steps spread over two ssh nodes", "each takes a part", f"exit {code}, {time.monotonic() - t0:.1f} s for 6 steps of 8 s; mentions {by}: {out.strip().splitlines()[-1][:200] if out.strip() else ''}", code == 0 and min(by.values()) > 0)


def ssh_nodes(node):
    """The three servers as the ssh nodes s1, s2 and s3 of `node` (the files that `node add` writes; the program is there already)."""
    must(node, ENV + "mkdir -p ~/azci/nodes; umask 077; cat > ~/bed_key; " .replace("cat > ~/bed_key; ", "") + "".join(f"printf 'login=%s@{LO[n]}\\nport={SSH_HOME}\\nkey=%s/bed_key\\n' $(id -un) $HOME > ~/azci/nodes/{name}; " for n, name in (("n1", "s1"), ("n2", "s2"), ("n3", "s3"))))
    assert node == "n3"
    sh(["bash", "-c", f"umask 077; cp {OWNER}/ssh_key {BED}/home/bed_key"])


def t_dies(rows):
    """A machine is lost in the middle of a job. The one whose processes end is n3 (no live site beside it); for the network that stops the
    wire between n2 and n3 holds the bytes back, and nothing ends anywhere."""
    fresh()
    # a job of n1 on a member of the mesh, followed by its code
    code, out = azci("n1", "run --node n3 -- 'echo start; sleep 60; echo end > late.txt'")
    job = codes(out)[-1]
    if until(lambda: "start" in azci("n1", f"logs {job}", 30)[1], 180, 0.5) is None:
        raise RuntimeError("the job never said start: " + azci("n1", f"logs {job}", 30)[1][-300:])
    must("n3", GONE)
    t0 = time.monotonic()
    end, said = azci("n1", f"wait --timeout 150s {job}", 170)
    waited = round(time.monotonic() - t0)
    again = "sleep 60" in on("n2", ENV + "cat ~/azci/jobs/*/spec 2>/dev/null")[1]
    rows.add("a mesh member dies in the middle of a job", "the job runs once more, on another node", f"150 s after the kill: exit {end} after {waited} s: {' / '.join(l.strip() for l in said.strip().splitlines()[-3:])[:350]}; ran again on n2: {'yes' if again else 'no'}", end == 0)
    back("n3")
    end, said = azci("n1", f"wait --timeout 120s {job}", 140)
    rows.add("the member is there again: what the sender learns", "how the job ended, or that it was lost", f"exit {end}: {' / '.join(l.strip() for l in said.strip().splitlines()[-3:])[:350]}", end not in (0, 10, 124))
    # a step of a split over ssh; the split itself runs on n3, in the unit of the suite
    ssh_nodes("n3")
    must("n3", ENV + REPO + "for i in 1 2 3 4; do echo \"date +%s.%N > began-$i.txt; sleep 25; echo $i > out-$i.txt\"; done > steps.txt; git add steps.txt")
    for how, lost, other, hit, heal in (("the machine is gone", "n3", "n1", lambda: must("n3", GONE), lambda: back("n3")),
                                        ("its network stops", "n2", "n1", lambda: cut(("n2", "n3"), ssh=True), lambda: faults())):
        for n in (lost, other):
            must(n, "bash wipe.sh azci-jobs")
        must("n3", ENV + REPO + f": > ~/split.log; (azci split steps.txt --node s{other[1]} --node s{lost[1]} < /dev/null > ~/split.log 2>&1; echo EXIT $? >> ~/split.log) > /dev/null 2>&1 &")
        if until(lambda: on(lost, ENV + "ls ~/azci/jobs/*/work/began-*.txt")[0] == 0, 120, 0.5) is None or "EXIT" in on("n3", ENV + "cat ~/split.log")[1]:
            raise RuntimeError(f"no step ran on {lost} when the fault was due: " + on("n3", ENV + "tail -5 ~/split.log")[1])
        time.sleep(3)
        t0 = time.monotonic()
        hit()
        done = until(lambda: "[4/4]" in on("n3", ENV + "cat ~/split.log")[1], 400, 1)
        ended = until(lambda: "EXIT" in on("n3", ENV + "cat ~/split.log")[1], 300, 1)
        text = on("n3", ENV + "cat ~/split.log")[1].strip()
        heal()
        time.sleep(30)
        # what ran where, by the files each step wrote; the folder in which the split collects them (it runs on n3) is no run
        collector = next(iter(re.findall(r"job ([a-z0-9-]{12}) collects", text)), "none")
        runs = {}
        for n in (lost, other):
            for line in on(n, ENV + f"for f in $(ls ~/azci/jobs/*/work/began-*.txt | grep -v {collector}); do " + "j=${f%/work/*}; i=${f##*began-}; i=${i%.txt}; echo $i $(cat $f) $(test -f $j/work/out-$i.txt && stat -c %.Y $j/work/out-$i.txt || echo -); done")[1].splitlines():
                i, a, b = (line.split() + ["-", "-"])[:3]
                if a != "-" and a[0].isdigit():
                    runs.setdefault(i, []).append((n, a, b))
        twice = {i: r for i, r in runs.items() if len(r) > 1}
        both = sorted(i for i, r in twice.items() if all(x[2] != "-" for x in r))
        overlap = sorted(i for i, r in twice.items() if len(r) == 2 and r[0][2] != "-" and r[1][2] != "-" and max(float(r[0][1]), float(r[1][1])) < min(float(r[0][2]), float(r[1][2])))
        rows.add(f"split over ssh, a node is lost in a step ({how}): the step runs once more on the other", "all four steps pass", f"all passed {done} s after the fault; started on both nodes: {sorted(twice) or 'none'}; {' / '.join(l.strip()[:120] for l in text.splitlines() if 'lost' in l or 'is gone' in l)[:300]}", done is not None and len(twice) == 1)
        rows.add(f"the split ends when its steps have passed ({how})", "within a minute", f"{'exit line ' + str(ended) + ' s after the last step' if ended is not None else 'not ended 300 s after the last step'}", ended is not None and ended <= 60)
        rows.add(f"no step runs on two nodes at once ({how})", "none finished twice", f"finished on both: {both or 'none'}; at the same time: {overlap or 'none'}", not both)


def t_remove(rows):
    fresh()
    before = members("n1")
    code, out = azci("n1", "network remove n2")
    when = until(lambda: "n2" not in members("n3")[1], 60, 1)
    rows.add("a member is taken out", "the others hold a list without it", f"exit {code}: {out.strip().splitlines()[0][:150] if out.strip() else ''}; n3 after {when} s; {before} -> {members('n1')}", code == 0 and when is not None)
    code, out, took = run("n2", "n1", "echo inside", timeout=60)
    rows.add("the removed machine sends a job", "refused", f"exit {code} in {took} s: {' / '.join(out.strip().splitlines()[-2:])[:250]}", code != 0 and "inside\n" not in out.replace("echo inside", ""))
    code, out, took = run("n3", "n2", "echo inside", timeout=60)
    rows.add("a job for the removed machine", "refused here, nothing is sent", f"exit {code} in {took} s: {' / '.join(out.strip().splitlines()[-2:])[:250]}", code != 0)
    code, out = azci("n2", "mesh ls", 60)
    rows.add("what the removed machine says about itself", "that it was taken out", " / ".join(l.strip()[:90] for l in out.splitlines()[:4]), "NOTE")


def t_leader(rows):
    fresh()
    must("n1", f"systemctl --user stop {UNIT}; true")
    code, out, took = run("n3", "n2", "echo still-here", timeout=120)
    rows.add("the machine that made the network is off: jobs between the others", "as before", f"exit {code} in {took} s", code == 0 and "still-here" in out)
    code, out = azci("n2", "network remove n3", 60)
    rows.add("a member takes another one out (no leader, uniform nodes)", "allowed for every member", f"exit {code}: {out.strip().splitlines()[-1][:250] if out.strip() else ''}", code == 0)
    # a network of two; its maker goes off; a third asks the other one
    clean()
    for n in NODES:
        put(n, "azci")
    assert azci("n1", "network create bed --name n1")[0] == 0
    listener("n1")
    time.sleep(3)
    join("n2", "n1")
    listener("n2")
    time.sleep(3)
    must("n1", f"systemctl --user stop {UNIT}; true")
    took, said = join("n3", "n2")
    rows.add("a machine joins while the maker of the network is off", "a member accepts it", f"{took} s; {said[:400]}", "n3" in members("n2")[1])
    clean()


def t_old(rows):
    clean()
    fresh({"n3": "azci-old"})
    versions = {n: on(n, ENV + "azci --version")[1].strip()[:60] for n in NODES}
    rows.add("two new azci and the one that runs live, in one network", "one list", f"{versions}; {len({members(n) for n in NODES})} kind of list", len({members(n) for n in NODES}) == 1)
    for a, b in (("n1", "n3"), ("n3", "n1")):
        code, out, took = run(a, b, "echo made > out.txt; cat input.txt")
        rows.add(f"a job of {a} on {b} ({'new to old' if a == 'n1' else 'old to new'})", "exit 0", f"exit {code} in {took} s{'' if code == 0 else ': ' + out.strip()[-250:]}", code == 0)
    code, out = azci("n1", "update", 60)
    rows.add("the versions of the machines are shown", "a line for each, the old one named", " / ".join(l.strip()[:80] for l in out.splitlines()[:5]), "NOTE")


def t_clock(rows):
    clean()
    fresh({"n1": "azci-glibc", "n3": "azci-glibc"})
    for n in ("n1", "n3"):
        with open(os.path.join(BED, "skew.c")) as f:
            must(n, "cat > skew.c <<'E'\n" + f.read() + "\nE\ncc -shared -fPIC -O1 -o skew.so skew.c -ldl")
    listener("n1", skew=-300)
    time.sleep(3)
    code, out, took = run("n3", "n1", "echo hello-from-far", timeout=60)
    rows.add("a job goes to a machine whose clock is five minutes behind", "it runs, or a sentence that names the clock", f"exit {code} in {took} s: {' / '.join(out.strip().splitlines()[-2:])[:300]}", code == 0 or "clock" in out)
    listener("n1", skew=300)
    time.sleep(3)
    code, out, took = run("n3", "n1", "echo hello-from-far", timeout=60)
    rows.add("a job goes to a machine whose clock is five minutes ahead", "it runs, or a sentence that names the clock", f"exit {code} in {took} s: {' / '.join(out.strip().splitlines()[-2:])[:300]}", code == 0 or "clock" in out)


def t_cache(rows):
    fresh()
    say("the compile cache has a server of its own (cache.azlin.io); between the members nothing is shared")
    d = must("n1", "grep -c . /dev/null; true")
    rows.add("the members share their caches", "a build on n1 makes the next one on n2 fast", "no code: a member sends the files of a job and its outputs, no cache entry (libs/azci/src/mesh/net has no message for it); the shared cache is cache.azlin.io or AZCI_CACHE_PEERS", "NOT BUILT")


def t_tools(rows):
    rows.add("members with different signed tool lists", "a withdrawn tool runs nowhere", "waits for lane T (ci-wip/ci-tools-2)", "NOT RUN")


TESTS = {"join": t_join, "jobs": t_jobs, "spread": t_spread, "dies": t_dies, "remove": t_remove, "leader": t_leader, "old": t_old, "clock": t_clock, "cache": t_cache, "tools": t_tools}

if __name__ == "__main__":
    main("azci", TESTS, clean)
