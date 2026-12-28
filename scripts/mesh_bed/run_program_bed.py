#!/usr/bin/env python3
"""`azci run-program` between two azci on one Linux machine: each has folders of its own (AZCI_HOME, AZCI_NODE_HOME) and a listener of its own on
127.0.0.1. One builds a program, the other runs it. `run_program_bed.py AZCI FOLDER` prints one line for each case and ends with 1 when one is red.

It needs a C compiler and the systemd of the user, no root. FOLDER must not exist: the bed makes it and leaves it. What it starts it stops by its own
process numbers. The same file runs on x86-64 and on ARM64."""
import json
import os
import platform
import re
import signal
import subprocess
import sys
import time

AZCI = os.path.abspath(sys.argv[1])
BED = os.path.abspath(sys.argv[2])
HERE = os.path.dirname(os.path.abspath(__file__))
PORT = {"maker": 28577, "runner": 28578}
started, red = [], 0


def env(who):
    keep = {k: v for k, v in os.environ.items() if k in ("HOME", "USER", "LANG", "XDG_RUNTIME_DIR")}
    return {**keep, "PATH": "/usr/bin:/bin", "AZCI_HOME": f"{BED}/{who}/store", "AZCI_NODE_HOME": f"{BED}/{who}/node", "AZCI_SERVICE": "off", "AZ_KEYRING": "file", "AZCI_LAN": "off",
            "MY_TOKEN": "not-for-anybody"}


def azci(who, *args, timeout=120):
    done = subprocess.run([AZCI, *args], env=env(who), cwd=f"{BED}/src", stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=timeout)
    return done.returncode, done.stdout


def background(who, name, *args):
    log = open(f"{BED}/{name}.log", "w")
    child = subprocess.Popen([AZCI, *args], env=env(who), cwd=f"{BED}/src", stdin=subprocess.DEVNULL, stdout=log, stderr=log)
    started.append(child)
    return child


def until(what, seconds=60):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        got = what()
        if got:
            return got
        time.sleep(0.2)
    return None


def row(name, good, seen=""):
    global red
    red += not good
    print(f"{'ok  ' if good else 'RED '} {name}" + ("" if good else f"\n     {seen.strip()[-700:]}"), flush=True)


def text(name):
    with open(f"{BED}/{name}.log") as f:
        return f.read()


def run(*words, flags=(), timeout=120, program="probe"):
    return azci("maker", "run-program", "--node", "runner", *flags, "--", f"{BED}/src/{program}", *words, timeout=timeout)


def sleeping(seconds):
    """The processes `sleep SECONDS` of this user."""
    found = []
    for pid in filter(str.isdigit, os.listdir("/proc")):
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as f:
                if f.read() == f"sleep\0{seconds}\0".encode():
                    found.append(int(pid))
        except OSError:
            pass
    return found


def network():
    for who in PORT:
        os.makedirs(f"{BED}/{who}/store", mode=0o700)
        os.makedirs(f"{BED}/{who}/node", mode=0o700)
        code, out = azci(who, "set", "port", str(PORT[who]))
        assert code == 0, out
    code, out = azci("maker", "network", "create", "bed", "--name", "maker", "--firewall", "no")
    # it ends with 1 because no service is installed here (AZCI_SERVICE=off)
    assert "created the network bed" in out, out
    background("maker", "maker", "__serve", "--port", str(PORT["maker"]))
    me = json.JSONDecoder().raw_decode(azci("maker", "network", "--json")[1].lstrip())[0]
    at = f"{me['this_machine']['dial']}@127.0.0.1:{PORT['maker']}"
    time.sleep(2)
    joining = background("runner", "join", "join", "bed", "--at", at, "--id", str(me["network"]["id"]), "--name", "runner", "--firewall", "no")
    code = until(lambda: re.search(r"code:\s*([0-9 ]{6,8})", text("join")))
    assert code, text("join")
    assert until(lambda: '"runner"' in azci("maker", "node", "requests")[1], 30), "no request came"
    done, out = azci("maker", "node", "accept", "runner", code.group(1).replace(" ", ""))
    assert done == 0, out
    joining.wait(60)
    background("runner", "runner", "__serve", "--port", str(PORT["runner"]))
    assert until(lambda: os.path.exists(f"{BED}/runner/node/listening"), 30), text("runner")


def cases():
    code, out = run("exit", "0")
    row("off by default: nobody allowed programs", code != 0 and "it runs no programs of other machines" in out, out)
    code, out = azci("maker", "native", "allow", "programs", "maker")
    row("a machine does not allow itself", code != 0 and "that is this machine" in out, out)
    code, out = azci("runner", "native", "allow", "programs", "maker")
    row("the person at the machine allows the other one", code == 0 and "maker" in out, out)
    code, out = azci("runner", "native", "list")
    row("the list names it", "programs of other machines: maker" in out, out)

    code, out = run("words", "a b", "", "q\"x", "$HOME", "--node")
    row("the program runs there, its words arrive as they are", code == 0 and "[a b]\n[]\n[q\"x]\n[$HOME]\n[--node]\n" in out, out)
    code, out = run("exit", "7")
    row("its exit code and its error output are here", code == 7 and "to the error output" in out, f"{code} {out}")
    code, out = run("abort")
    row("a crash is no pass", code == 134, f"{code} {out}")

    code, out = run("env", flags=("--var", "GREETING=hello"))
    row("the variables of --var arrive, those of this machine do not", "GREETING=hello" in out and "not-for-anybody" not in out and "AZCI_" not in out, out)
    for name in ("MY_TOKEN", "LD_PRELOAD", "PATH"):
        code, out = run("env", flags=("--var", f"{name}=x"))
        row(f"--var {name} is refused before anything is sent", code != 0 and name in out and "job " not in out, out)

    os.makedirs(f"{BED}/src/data", exist_ok=True)
    with open(f"{BED}/src/data/in.txt", "w") as f:
        f.write("from the maker")
    code, out = run("read", "data/in.txt", flags=("--with", "data"))
    row("a file goes along", code == 0 and "yes: from the maker" in out, out)
    code, out = run("write", "made.txt", flags=("--out", f"{BED}/back"))
    row("a file that it wrote comes back", code == 0 and os.path.isfile(f"{BED}/back/made.txt") and not os.path.exists(f"{BED}/back/probe"), f"{out} {os.listdir(f'{BED}/back') if os.path.isdir(f'{BED}/back') else 'no folder'}")

    home, store = os.environ["HOME"], f"{BED}/runner/store"
    victim = subprocess.Popen(["/usr/bin/sleep", "600"])
    started.append(victim)
    probe_file = f"{BED}/runner/mine"
    with open(probe_file, "w") as f:
        f.write("mine")
    os.chmod(probe_file, 0o600)
    closed = [("list", home), ("list", store), ("read", f"{store}/native-programs"), ("read", probe_file), ("write", f"{home}/azci-bed-must-not-exist"), ("write", "/tmp/azci-bed-must-not-exist"), ("cut", probe_file),
              ("mode", probe_file), ("link", probe_file), ("kill", str(victim.pid)), ("tgkill", str(victim.pid)), ("limit", str(victim.pid)), ("memory", str(victim.pid)), ("owner", str(victim.pid)),
              ("read", f"/proc/{victim.pid}/environ"), ("write", f"/proc/{victim.pid}/oom_score_adj"), ("inet", ""), ("unix", ""), ("datagram", "")]
    for what, arg in closed:
        code, out = run(what, arg)
        # the right error: another one would only say that the probe itself went wrong
        no = ["Permission denied", "Operation not permitted", "Address family not supported by protocol"] + (["Invalid cross-device link"] if what == "link" else [])
        row(f"closed: {what} {arg.replace(BED, 'BED').replace(home, '~')}", any(f"\nno: {why}\n" in "\n" + out for why in no) and "\nyes" not in "\n" + out, out)
    row("the process and the file are as they were", victim.poll() is None and open(probe_file).read() == "mine" and os.stat(probe_file).st_mode & 0o777 == 0o600)
    for what, arg in [("read", "/etc/os-release"), ("pair", ""), ("write", "new")]:
        code, out = run(what, arg)
        row(f"open: {what} {arg}", "\nyes" in "\n" + out, out)

    began = time.monotonic()
    code, out = run("hang", flags=("--timeout", "4s"))
    row("one that hangs is ended after its time", code == 124 and time.monotonic() - began < 40, f"{code} {out}")
    code, out = run("leave", "98701")
    row("a process that it left behind is ended with it", code == 0 and "left one" in out and not sleeping(98701), f"{code} {out} {sleeping(98701)}")
    code, out = run("eat")
    row("one that eats the memory is ended, and is no pass", code not in (0, 9), f"{code} {out}")
    code, out = run("talk")
    row("one that writes without end is ended", code == 124 and "log is over" in out, f"{code} {out[-300:]}")

    side = [background("maker", f"side{n}", "run-program", "--node", "runner", "--", f"{BED}/src/probe", "exit", str(n)) for n in range(5)]
    until(lambda: all(child.poll() is not None for child in side), 90)
    row("five at once wait for a place, and each has its own exit code", [child.returncode for child in side] == [0, 1, 2, 3, 4], str([child.returncode for child in side]) + text("side4"))

    going = background("maker", "cancel", "run-program", "--node", "runner", "--", f"{BED}/src/probe", "hang")
    until(lambda: "hanging" in text("cancel"))
    job = re.search(r"job (\S+) on runner", text("cancel")).group(1)
    azci("maker", "cancel", job)
    row("a cancelled one ends there and here", until(lambda: going.poll() is not None, 40) and going.returncode == 130, f"{going.returncode} {text('cancel')}")

    going = background("maker", "killed", "run-program", "--node", "runner", "--timeout", "3m", "--", f"{BED}/src/probe", "hang")
    until(lambda: "hanging" in text("killed"))
    watcher = [int(p) for p in filter(str.isdigit, os.listdir("/proc")) if watches(p)]
    row("one process watches the program", len(watcher) == 1, str(watcher))
    for pid in watcher:
        os.kill(pid, signal.SIGKILL)
    ended = until(lambda: going.poll() is not None, 120)
    row("the watcher is killed: the job is no pass", ended and going.returncode != 0, f"{going.returncode} {text('killed')}")
    row("and its program is ended", until(lambda: not hanging(), 30), str(hanging()))

    here = "aarch64" if platform.machine() == "aarch64" else "x86_64"
    with open(f"{BED}/src/probe", "rb") as f:
        other = bytearray(f.read())
    other[18:20] = (0x3E if here == "aarch64" else 0xB7).to_bytes(2, "little")
    with open(f"{BED}/src/other", "wb") as f:
        f.write(other)
    code, out = run(program="other")
    row("a program for another processor is refused by name", code != 0 and "the program is for Linux on" in out and "and the machine is Linux on" in out, out)
    if os.path.exists("/usr/bin/x86_64-w64-mingw32-gcc"):
        with open(f"{BED}/src/w.c", "w") as f:
            f.write("int main(void) { return 0; }\n")
        subprocess.run(["x86_64-w64-mingw32-gcc", "-o", f"{BED}/src/w.exe", f"{BED}/src/w.c"], check=True)
        code, out = run(program="w.exe")
        row("a Windows program is refused by name", code != 0 and "the program is for Windows on x86-64" in out, out)
    with open(f"{BED}/src/script", "w") as f:
        f.write("#!/bin/sh\necho hello\n")
    code, out = run(program="script")
    row("a script is refused here", code != 0 and "no program that a system starts" in out and "job " not in out, out)

    code, out = azci("runner", "native", "forbid", "programs", "maker")
    row("the person takes the machine off the list", code == 0, out)
    code, out = run("exit", "0")
    row("and the next program is refused", code != 0 and "it runs no programs of other machines" in out, out)


def hanging():
    found = []
    for pid in filter(str.isdigit, os.listdir("/proc")):
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as f:
                words = f.read().split(b"\0")
            if words[0].startswith(f"{BED}/runner/".encode()) and words[1:2] == [b"hang"]:
                found.append(int(pid))
        except OSError:
            pass
    return found


def watches(pid):
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            words = f.read().split(b"\0")
        with open(f"/proc/{pid}/environ", "rb") as f:
            return words[:1] == [AZCI.encode()] and words[1:2] == [b"__exe-job"] and f"AZCI_HOME={BED}/runner/store".encode() in f.read().split(b"\0")
    except OSError:
        return False


def main():
    os.makedirs(f"{BED}/src")
    subprocess.run(["cc", "-O1", "-o", f"{BED}/src/probe", f"{HERE}/run_program_probe.c"], check=True)
    try:
        network()
        cases()
    finally:
        for child in started:
            if child.poll() is None:
                child.terminate()
    print(f"{red} red")
    return 1 if red else 0


sys.exit(main())
