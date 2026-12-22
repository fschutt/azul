#!/usr/bin/env python3
"""run.py: does a failure stay a failure? The conformance suite of the tools that start or judge other programs.

  run.py --engine WASMER --files DIR [--index INDEX_JSON] [--base DIR] [--tool NAME]... [--case ID]... [--out FILE] [--jobs N] [--strict]

A case of cases.json is a script that runs in the guest the way azci runs a step: the pinned bash and coreutils as the base, the tools of the case by
name, the files of the case in /work. Its exit code has to be the documented one.
  ok           the documented code
  FALSE PASS   a failure that ended with 0, or a wrong output with 0: the tool is not to be used and not to be uploaded
  WRONG CODE   a failure with another code than the documented one
  KNOWN GAP    the case names the gap and the code that it gives today (today_code, and in today what it prints); it is counted and printed at every run
  GAP CLOSED   the case passes now: take the gap out of it. It fails the run until that is done
  GAP CHANGED  another failure than the known one. It fails the run
  NOT RUN      the guest did not start, or a program of the case is not in it. It fails the run: a case that wants 1 or 127 would count this as ok
  SKIP         a tool of the case is not among the files; never silent
DIR holds the tools as NAME.webc or NAME.wasm. --base holds bash.webc and coreutils.webc (default: DIR). --strict: a WRONG CODE fails the run too.
FILE gets one record for each tool: its sha384, the cases and whether it is proven, and one for the engine: its sha384, whether the run was complete
and how it ended. upload.py takes no tool and no engine without it: put FILE as conformance.json beside ingest.json.
Before the script of a case, the guest prints a mark and looks for every program that the case needs ("programs").
A case with a "door" runs with --net-via: the door is an HTTP proxy of this program that knows the addresses of the case. $BAIT is the port of a
listener on this machine, TCP and UDP, that the guest must not reach; "asked" is what the door has to be asked for, and nothing else.
Exit codes: 0 good, 1 a false pass, a case that did not run or a gap that is not the known one (or, with --strict, a wrong code), 2 usage.
"""
import argparse
import concurrent.futures
import hashlib
import json
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import threading

HERE = pathlib.Path(__file__).resolve().parent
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


class Door:
    """The one place that a guest with --net-via may reach, and a listener beside it that it must not reach."""

    def __init__(self, answers):
        self.answers, self.asked, self.leaked = answers, [], []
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
                self.head(connection)
                body = self.answers[target].encode()
                connection.sendall(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: %d\r\n\r\n" % len(body) + body)
            except OSError:
                pass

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

    def file_of(self, tool):
        for suffix in (".webc", ".wasm"):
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
        if "door" in case:
            door, leaked = Door(case["door"]), []
            try:
                verdict, code, last = self.start({**case, "flags": [*case.get("flags", []), f"--net-via=127.0.0.1:{door.port}"], "env": [*case.get("env", []), f"BAIT={door.bait_port}"]})
                leaked = list(door.leaked)  # the end of the listeners wakes them once more
            finally:
                door.close()
            if verdict in ("ok", "GAP CLOSED") and (leaked or sorted(door.asked) != sorted(case["asked"])):
                return "FALSE PASS", code, f"the guest got out: {leaked}, and the door was asked for {door.asked}"
            return verdict, code, last
        return self.start(case)

    def start(self, case):
        tools = [t for t in case.get("tools", []) if t not in ("bash", "coreutils")]
        missing = [t for t in tools if self.package(t) is None]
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
        if code == 0 and 0 not in want:  # whatever the case knows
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
    args = parser.parse_args(argv)
    cases = load(HERE / "cases.json")
    if len({c["id"] for c in cases}) != len(cases):
        print("cases.json has an id twice", file=sys.stderr)
        return 2
    cases = [c for c in cases if (not args.case or c["id"] in args.case) and (not args.tool or set(args.tool) & set(c["judged"]))]
    if not cases:
        print("no case fits: nothing was proven", file=sys.stderr)
        return 2
    counts, records = {}, {}
    with tempfile.TemporaryDirectory(prefix="conformance-") as work:
        suite = Suite(args.engine, args.files, args.base or args.files, pathlib.Path(work), args.timeout)
        for case in cases:  # one after the other: two threads must not pack one tool at the same time
            for tool in case.get("tools", []):
                if tool not in ("bash", "coreutils"):
                    suite.package(tool)
        with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
            for case, (verdict, code, said) in zip(cases, pool.map(suite.run, cases)):
                counts[verdict] = counts.get(verdict, 0) + 1
                print(f"{verdict:10} | {case['id']} | want {case['want']} got {code} | {said if verdict != 'ok' else ''}", flush=True)
                for tool in case["judged"]:
                    records.setdefault(tool, {}).setdefault(verdict, []).append(case["id"])
        engine = subprocess.run([args.engine, "--version"], capture_output=True, text=True).stdout.strip()
        if args.out:
            out = {"engine": engine, "engine_sha384": sha384(shutil.which(args.engine) or args.engine), "complete": not args.case and not args.tool, "all_cases_of_a_tool": not args.case, "counts": counts, "tools": {}}
            for tool, by in sorted(records.items()):
                # the base of a job is what ran, whatever the folder of the tools has under that name
                file = (args.base or args.files) / f"{tool}.webc" if tool in ("bash", "coreutils") else suite.file_of(tool)
                proven = "ok" in by and not {"FALSE PASS", "NOT RUN", "SKIP", "GAP CHANGED"} & set(by)
                # the shell under every case is the one of --base, which has this name in the store
                out["tools"]["azci-bash" if tool == "bash" else tool] = {"sha384": sha384(file) if file else None, "proven": proven, "cases": by}
            args.out.write_text(json.dumps(out, indent=1, sort_keys=True) + "\n")
    print("SUMMARY | " + ", ".join(f"{k} {v}" for k, v in sorted(counts.items())))
    red = {"FALSE PASS", "NOT RUN", "GAP CLOSED", "GAP CHANGED"} | ({"WRONG CODE"} if args.strict else set())
    return 1 if red & set(counts) else 0


if __name__ == "__main__":
    sys.exit(main())
