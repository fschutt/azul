#!/usr/bin/env python3
"""run.py --sysroots <dir> --wasmer <program> --out <new folder> [--control <dir>] [--wrap "<command>"] [--expect <dir>] [test ...]

The proofs of the libc patches from 0035 on. Each <test>.c is built with cc and run on this machine, built with wasixcc against the sysroots (a folder
with sysroot/ and sysroot-eh/, WASIXCC_SYSROOT_PREFIX) and run by the engine, and both texts must be the same. A program that does not fork is also built
with exceptions, and with --fork-with-exceptions (the lines from azlin10 on) one that forks too. "in memory too" in its first line: once more in /tmp of the guest, which is a memory file system. "with the network" there: with --net.
--control: the sysroots of the line before; there each test must fail in the way its first line names ("red: differs": it runs and the text is another
one; "red: compile": a call is not there), or it proves nothing. "fix: engine" there: the engine before (--control-wasmer) with
the new sysroots instead. --expect: a folder with <test>.txt in place of a native run (--write-expected makes it
on Linux). Needs python3, cc, wasixcc on PATH and Linux. Every program runs in a new folder that holds itself as ./prog, stdin is a file, stdout a pipe."""
import argparse, os, pathlib, re, shlex, shutil, signal, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
p = argparse.ArgumentParser()
p.add_argument("--sysroots", required=True)
p.add_argument("--wasmer", required=True)
p.add_argument("--out", required=True)
p.add_argument("--control")
p.add_argument("--control-wasmer")
p.add_argument("--fork-with-exceptions", action="store_true")
p.add_argument("--wrap", default="")
p.add_argument("--expect")
p.add_argument("--write-expected", action="store_true")
p.add_argument("tests", nargs="*")
a = p.parse_args()
out = pathlib.Path(a.out).resolve()
out.mkdir(parents=True)  # a new folder, so nothing of an earlier run is left in it
wrap = shlex.split(a.wrap)


def default_signals():
    # nohup and some shells hand on an ignored SIGHUP or SIGINT, and an ignored signal stays ignored in every program below
    for s in (signal.SIGHUP, signal.SIGINT, signal.SIGQUIT, signal.SIGTERM, signal.SIGUSR1, signal.SIGUSR2, signal.SIGALRM, signal.SIGCHLD):
        signal.signal(s, signal.SIG_DFL)


def run(cmd, cwd, env=None, limit=90):
    with open(cwd / "stdin.txt", "w") as f:
        f.write("a file\n")
    with open(cwd / "stdin.txt") as f:
        try:
            r = subprocess.run(cmd, cwd=cwd, env=env, stdin=f, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=limit,
                               preexec_fn=default_signals, start_new_session=True)  # sessions.c sends a signal to its whole group
            return r.returncode, r.stdout.decode("utf-8", "replace"), r.stderr.decode("utf-8", "replace")
        except subprocess.TimeoutExpired as e:
            return 124, (e.stdout or b"").decode("utf-8", "replace") + "TIMEOUT\n", ""


def folder(*name):
    d = out.joinpath(*name)
    d.mkdir(parents=True)
    return d


def native(test):
    if a.expect and not a.write_expected:
        return (pathlib.Path(a.expect) / f"{test}.txt").read_text()
    d = folder(test, "native")
    subprocess.run(["cc", "-w", "-O1", "-D_GNU_SOURCE", "-o", str(d / "prog"), str(here / f"{test}.c"), "-lpthread"], check=True)
    code, text, _ = run([str(d / "prog")], d)
    if code:
        sys.exit(f"{test}: the native program ends with {code}:\n{text}")
    if a.write_expected:
        pathlib.Path(a.expect).mkdir(exist_ok=True)
        (pathlib.Path(a.expect) / f"{test}.txt").write_text(text)
    return text


def guest(test, line, sysroots, exceptions, memory, engine=None):
    """(built, text) of one build and run in the guest"""
    d = folder(test, line + ("-eh" if exceptions else "") + ("-memory" if memory else ""))
    env = dict(os.environ, WASIXCC_SYSROOT_PREFIX=str(pathlib.Path(sysroots).resolve()), WASIXCC_WASM_EXCEPTIONS="yes" if exceptions else "no")
    c = subprocess.run(["wasixcc", "-w", "-O1", "-D_GNU_SOURCE", "-Werror=implicit-function-declaration", "-o", str(d / "prog.wasm"), str(here / f"{test}.c")],
                       env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True)
    (d / "compile.txt").write_text(c.stdout + c.stderr)
    if c.returncode:
        return False, c.stdout + c.stderr
    if exceptions and forks(test):
        # no asyncify: the engine copies the stack at a fork, for programs with this custom section
        with open(d / "prog.wasm", "ab") as f:
            f.write(b"\x00\x12\x11wasix.engine_fork")
    w = folder(test, d.name, "work")
    net = ["--net"] if "with the network" in line_of(test) else []
    shutil.copy(d / "prog.wasm", w / "prog")
    (w / "prog").chmod(0o755)
    code, text, errors = run(wrap + [engine or a.wasmer, "run", *net, "--volume", f"{w}:/work", "--cwd", "/tmp" if memory else "/work", str(d / "prog.wasm")], w)
    (d / "output.txt").write_text(text)
    (d / "errors.txt").write_text(errors)
    if code:
        text += f"the program ended with {code}: {errors.strip()[-300:]}\n"
    return True, text


def forks(test):
    text = (here / f"{test}.c").read_text()
    return "fork(" in text or "CHILD(" in text


def line_of(test):
    return (here / f"{test}.c").read_text().split("\n", 1)[0]


def difference(want, got):
    want, got = want.splitlines(), got.splitlines()
    lines = [f"    line {i + 1}: want {w!r}\n            got  {g!r}" for i, (w, g) in enumerate(zip(want, got)) if w != g]
    if len(want) != len(got):
        lines.append(f"    {len(got)} lines, want {len(want)}; the last: {got[-1] if got else ''!r}")
    return "\n".join(lines[:40])


bad = 0
# the others belong to a script of their own (apart.sh, synced.sh)
for test in a.tests or sorted(f.stem for f in here.glob("*.c") if "red: " in line_of(f.stem)):
    first = line_of(test)
    red = re.search(r"red: (\w+)", first).group(1)
    want = native(test)
    ways = [(False, False)]
    if "in memory too" in first:
        ways.append((False, True))
    if a.fork_with_exceptions or not forks(test):
        ways.append((True, False))
    for exceptions, memory in ways:
        name = test + (", exceptions" if exceptions else "") + (", in memory" if memory else "")
        built, got = guest(test, "new", a.sysroots, exceptions, memory)
        if built and got == want:
            print(f"green {name}", flush=True)
        else:
            bad += 1
            print(f"RED   {name}\n{difference(want, got) if built else got[-1500:]}", flush=True)
    of_engine = line_of(test).startswith("/* fix: engine")
    if a.control_wasmer if of_engine else a.control:
        built, got = guest(test, "control", a.sysroots, False, False, a.control_wasmer) if of_engine else guest(test, "control", a.control, False, False)
        seen = "differs" if built and got != want else "compile" if not built else "nothing"
        n = len([1 for w, g in zip(want.splitlines(), got.splitlines()) if w != g])
        if seen == red:
            print(f"      {test}: the line before is red ({red}" + (f", {n} lines" if built else "") + ")", flush=True)
        else:
            bad += 1
            print(f"NO CONTROL {test}: the line before should be red ({red}), seen: {seen}", flush=True)
print("all proofs hold" if not bad else f"{bad} do not hold")
sys.exit(1 if bad else 0)
