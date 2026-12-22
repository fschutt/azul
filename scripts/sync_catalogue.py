#!/usr/bin/env python3
"""Runs AzDrive's sync catalogue and writes one table: every case with its verdict, its time and why.

  scripts/sync_catalogue.py                      build what is missing, run every case
  scripts/sync_catalogue.py --bin AzDrive --lib DIR   run with a program and a libazul that are there
  scripts/sync_catalogue.py --only 'dropbox-0'   the cases whose name holds this (a regular expression)
  scripts/sync_catalogue.py --check              red when a case of the list of green ones is not green
  scripts/sync_catalogue.py --write-green        write that list from this run (it may only grow)
  scripts/sync_catalogue.py --try-pending        run the pending cases without their marker, too

The cases are apps/drive/e2e/sync/**/*.json (what a step does: apps/drive/e2e/COMMANDS.md). Each case
runs in an AzDrive of its own, headless, in folders of its own, with its keyring in a file: nothing of
the computer or of its user is read or written. A libazul without the test hooks ignores that file and
would use the user's keychain, so the run refuses to begin with one.

Verdicts: pass, fail, timeout (over --limit), crash (no report), pending (the case waits for a part that
is not built: its marker says which), not-applicable, skip (another operating system). A case that did
not pass runs once more, alone: when it passes then it is "flaky", which is not green.

The table is <out>/cases.tsv and <out>/cases.md, the output of each case <out>/logs/<case>.log.
Exit status: 0 when every case that ran is green (with --check: when a case of the list ran and none is lost).
Standard library only.
"""

import argparse
import concurrent.futures
import json
import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
CASES = ROOT / "apps/drive/e2e/sync"
HOOKS = b"azul-keyring-test-hooks-enabled"
HOST = {"darwin": "macos", "win32": "windows"}.get(sys.platform, "linux")
COLOUR = re.compile(r"\x1b\[[0-9;]*m")
RESULT = re.compile(r"^test .* \.\.\. (PASS|FAIL|XFAIL|XPASS|SKIP|PENDING) \((\d+) ms\)(.*)$", re.M)
STEP = re.compile(r"^  step (\d+): (.*?) → FAILED: (.*)$", re.M)
# The most of one case's output that is kept: a loop that prints must not fill the disk.
LOG_MAX = 4 * 1024 * 1024


class Case:
    def __init__(self, path, test):
        self.file = path.relative_to(CASES).with_suffix("").as_posix()
        self.name = test["name"]
        self.test = test
        self.verdict, self.seconds, self.why = "", 0.0, ""

    @property
    def id(self):
        return self.file.replace("catalogue/", "") + "/" + self.name

    @property
    def slug(self):
        return re.sub(r"[^A-Za-z0-9._-]+", "-", self.id)[:150]


def load(only):
    cases, seen = [], set()
    for path in sorted(CASES.rglob("*.json")):
        tests = json.loads(path.read_text(encoding="utf-8"))
        for test in tests if isinstance(tests, list) else [tests]:
            case = Case(path, test)
            if case.id in seen:
                sys.exit(f"two cases are called {case.id}")
            seen.add(case.id)
            if only is None or only(case):
                cases.append(case)
    return cases


def build(args):
    """AzDrive and libazul as the scenarios need them. Both stay in the target folder."""
    cargo = ["cargo", "build", "--locked"] + (["-j", str(args.build_jobs)] if args.build_jobs else [])
    target = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    if not args.lib:
        subprocess.run(cargo + ["--profile", "e2e-dll", "-p", "azul-dll", "--features", "build-dll,test-hooks"], cwd=ROOT, check=True)
        args.lib = target / "e2e-dll"
    env = dict(os.environ, AZ_LINK_PATH=str(args.lib))
    subprocess.run(
        cargo + ["--profile", "e2e-unwind", "-p", "azlin-drive", "--features", "fake-providers,test-hooks"], cwd=ROOT, env=env, check=True
    )
    args.bin = target / "e2e-unwind" / ("AzDrive.exe" if HOST == "windows" else "AzDrive")


def check_library(folder):
    names = {"macos": "libazul.dylib", "windows": "azul.dll"}.get(HOST, "libazul.so")
    library = pathlib.Path(folder) / names
    if not library.is_file():
        sys.exit(f"{library} is not there")
    if HOOKS not in library.read_bytes():
        sys.exit(f"{library} was built without the test hooks: the cases would use your own keychain. Build it with --features build-dll,test-hooks")


def environment(folder, args):
    """What the program reads instead of the user's files. Nothing of the caller's environment that
    points at a home, a login or a setting goes through."""
    for name in ("data", "home", "downloads", "cache", "work", "systemp"):
        (folder / name).mkdir()
    keep = ("PATH", "LANG", "LC_ALL", "SYSTEMROOT", "WINDIR", "TZ")
    env = {name: os.environ[name] for name in keep if name in os.environ}
    paths = {
        "HOME": "home", "USERPROFILE": "home", "AZLIN_DATA": "data", "AZDRIVE_HOME": "home", "AZDRIVE_DOWNLOADS": "downloads",
        "AZDRIVE_CACHE": "cache", "AZDRIVE_E2E_WORK": "work", "TMPDIR": "systemp", "TEMP": "systemp", "TMP": "systemp",
        "XDG_CONFIG_HOME": "home/config", "XDG_DATA_HOME": "home/share", "XDG_CACHE_HOME": "cache", "XDG_STATE_HOME": "home/state",
        "XDG_RUNTIME_DIR": "systemp", "AZLIN_CONFIG": "no-azlin-config.json", "AZUL_DRIVES": "drives.json", "AZ_KEYRING_FILE": "keyring.json",
    }
    env.update({name: str(folder / path) for name, path in paths.items()})
    env.update(AZ_BACKEND="headless", AZDRIVE_DIALOGS="inline", AZDRIVE_SYNC_POLL="3600", AZDRIVE_SYNC_SETTLE_MS="0")
    library = {"macos": "DYLD_LIBRARY_PATH", "windows": "PATH"}.get(HOST, "LD_LIBRARY_PATH")
    env[library] = os.pathsep.join(filter(None, [str(args.lib), env.get(library, "")]))
    return env


def unmount(folder):
    """A case that failed before its clean-up leaves the volumes it made mounted in its folder."""
    if HOST == "windows":
        return
    inside = str(folder.resolve()) + "/"
    lines = subprocess.run(["mount"], capture_output=True, text=True, check=False).stdout.splitlines()
    for line in reversed(lines):
        point = re.sub(r" (type .*|\(.*)$", "", line.partition(" on ")[2])
        if point.startswith(inside):
            # On Linux the cases mount with sudo -n, so that is what takes it away.
            tools = [["hdiutil", "detach", "-force", point]] if HOST == "macos" else [["umount", point], ["sudo", "-n", "umount", point]]
            any(shutil.which(tool[0]) and subprocess.run(tool, capture_output=True, check=False).returncode == 0 for tool in tools)


def stop(process):
    """Ends the program of a case and what it started: the group this run made for it, nothing else."""
    if HOST == "windows":
        process.kill()
    else:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    process.wait()


def run(case, args, tmp, marker_off=False):
    folder = pathlib.Path(tempfile.mkdtemp(prefix=case.slug[:40] + "-", dir=tmp))
    test = {k: v for k, v in case.test.items() if not (marker_off and k in ("pending", "expect"))}
    scenario = folder / "case.json"
    scenario.write_text(json.dumps(test), encoding="utf-8")
    log = args.out / "logs" / (case.slug + (".try.log" if marker_off else ".log"))
    begin = time.monotonic()
    late = False
    try:
        with open(folder / "output", "wb") as output:
            process = subprocess.Popen(
                [str(args.bin)], env=dict(environment(folder, args), AZ_E2E=str(scenario)), cwd=folder, stdin=subprocess.DEVNULL,
                stdout=output, stderr=subprocess.STDOUT, start_new_session=HOST != "windows",
            )
            args.running.add(process)
            try:
                process.wait(timeout=args.limit)
            except subprocess.TimeoutExpired:
                late = True
            finally:
                code = process.returncode
                stop(process)
                args.running.discard(process)
        seconds = time.monotonic() - begin
        with open(folder / "output", "rb") as output:
            text = output.read(LOG_MAX // 2).decode("utf-8", "replace")
            # The report stands at the end.
            left = os.fstat(output.fileno()).st_size - output.tell()
            if left > LOG_MAX // 2:
                output.seek(-(LOG_MAX // 2), os.SEEK_END)
                text += f"\n[{left - LOG_MAX // 2} bytes are left out]\n"
            text += output.read().decode("utf-8", "replace")
    finally:
        unmount(folder)
        if not args.keep:
            shutil.rmtree(folder, ignore_errors=True)
    text = COLOUR.sub("", text)
    log.write_text(text, encoding="utf-8")
    found = RESULT.search(text)
    if late:
        steps = re.findall(r"step \d+[^\n]*", text)
        return "timeout", seconds, f"over {args.limit} s" + (f", last: {steps[-1][:120]}" if steps else "")
    if not found:
        lines = [line.strip() for line in text.splitlines() if line.strip()]
        panics = [line for line in lines if "panicked" in line or line.startswith("error")]
        return "crash", seconds, f"exit {process.returncode}: " + ((panics or lines or ["no output"])[-1])[:200]
    word, _, more = found.groups()
    if word == "PASS":
        return ("pass", seconds, "") if code == 0 else ("crash", seconds, f"passed, then ended with exit {code}")
    if word == "XFAIL":
        return "fail", seconds, "as its own mark expects: this case is not green"
    if word == "SKIP":
        return "skip", seconds, more.strip(" ()")
    if word == "PENDING":
        return "pending", seconds, more.strip(" ()")
    step = STEP.search(text)
    return "fail", seconds, f"step {step[1]} {step[2]}: {step[3]}" if step else "passed, and its marker says it should fail"


def note(case, verdict, seconds, why):
    case.verdict, case.seconds, case.why = verdict, seconds, re.sub(r"\s+", " ", why).strip()


def attempt(case, args, tmp, marker_off=False):
    try:
        return run(case, args, tmp, marker_off)
    except OSError as error:
        return "crash", 0.0, f"the case could not be run: {error}"


def run_all(cases, args, tmp):
    todo = []
    for case in cases:
        marker = "pending" if "pending" in case.test else "not_applicable" if "not_applicable" in case.test else ""
        only_on = case.test.get("only_on")
        if marker and not (marker == "pending" and args.try_pending):
            note(case, marker.replace("_", "-"), 0.0, str(case.test[marker]))
        elif only_on and HOST not in only_on:
            note(case, "skip", 0.0, "only on " + ", ".join(only_on))
        else:
            todo.append(case)
    done = 0
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        jobs = {pool.submit(attempt, case, args, tmp, args.try_pending and "pending" in case.test): case for case in todo}
        try:
            for job in concurrent.futures.as_completed(jobs):
                case, done = jobs[job], done + 1
                note(case, *job.result())
                print(f"[{done}/{len(todo)}] {case.verdict:8} {case.seconds:6.1f} s  {case.id}  {case.why[:140]}", flush=True)
        except BaseException:
            # Ended from outside: nothing new starts, and no AzDrive of this run stays behind.
            pool.shutdown(wait=False, cancel_futures=True)
            for process in list(args.running):
                stop(process)
            raise
    for case in todo:
        waits = "pending" in case.test
        if case.verdict in ("fail", "timeout", "crash") and not waits:
            first = (case.verdict, case.why)
            again = attempt(case, args, tmp)
            if again[0] == "pass":
                note(case, "flaky", again[1], f"passes alone; first {first[0]}: {first[1]}")
                print(f"[again] flaky {case.id}", flush=True)
        if waits:
            could = "PASSES without its marker" if case.verdict == "pass" else f"still {case.verdict} ({case.why[:160]})"
            note(case, "pending", case.seconds, f"{could}; marker: {case.test['pending']}")


def write_table(cases, args, seconds):
    order = ["fail", "crash", "timeout", "flaky", "pass", "pending", "not-applicable", "skip"]
    count = {word: sum(case.verdict == word for case in cases) for word in order}
    rows = sorted(cases, key=lambda case: (order.index(case.verdict), case.id))
    with open(args.out / "cases.tsv", "w", encoding="utf-8") as table:
        table.write("case\tverdict\tseconds\twhy\n")
        for case in rows:
            table.write(f"{case.id}\t{case.verdict}\t{case.seconds:.1f}\t{case.why}\n")
    summary = ", ".join(f"{count[word]} {word}" for word in order if count[word])
    with open(args.out / "cases.md", "w", encoding="utf-8") as table:
        table.write(f"# The sync catalogue on {HOST}\n\n{len(cases)} cases in {seconds:.0f} s: {summary}.\n\n")
        table.write("| Case | Verdict | Seconds | Why |\n|---|---|---|---|\n")
        for case in rows:
            table.write(f"| {case.id} | {case.verdict} | {case.seconds:.1f} | {case.why.replace('|', '/')} |\n")
    print(f"\nsync catalogue: {len(cases)} cases in {seconds:.0f} s: {summary}\ntable: {args.out / 'cases.md'}")
    return count


def green_file():
    return CASES / f"GREEN-{HOST}.txt"


def read_list(path):
    if not path.is_file():
        return []
    return [line for line in path.read_text(encoding="utf-8").splitlines() if line and not line.startswith("#")]


def compare(cases, args):
    """The cases that were green once must be green: exit status 1 and their names when one is not."""
    known, now = set(read_list(green_file())), {case.id: case for case in cases}
    every = {case.id for case in load(None)}
    lost = [now[name] for name in sorted(known) if name in now and now[name].verdict != "pass"]
    compared = sum(name in now for name in known)
    gone = sorted(known - every)
    new = sorted(case.id for case in cases if case.verdict == "pass" and case.id not in known)
    if args.write_green:
        if lost or gone:
            print(f"the list is not written: {len(lost) + len(gone)} case(s) of it are not green", file=sys.stderr)
        else:
            head = f"# The cases of the sync catalogue that are green on {HOST}. A line is never taken out: a case that\n# turns red is a fault. Written by scripts/sync_catalogue.py --write-green.\n"
            green_file().write_text(head + "\n".join(sorted(known | set(new))) + "\n", encoding="utf-8")
            print(f"{green_file()}: {len(known)} -> {len(known | set(new))} cases")
    for case in lost:
        print(f"LOST {case.id}: {case.verdict}: {case.why}")
    for name in gone:
        print(f"GONE {name}: no case has this name any more")
    if new and not args.write_green:
        print(f"{len(new)} case(s) are green and not in {green_file().name}: --write-green adds them")
    red = sum(case.verdict in ("fail", "crash", "timeout", "flaky") and case.id not in known for case in cases)
    print(f"{compared} of the {len(known)} listed cases were compared, {len(lost)} lost; {red} red case(s) are not on the list")
    if args.check and not compared:
        print("no listed case ran: this check says nothing", file=sys.stderr)
        return 1
    return 1 if lost or gone else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    cores = os.cpu_count() or 2
    parser.add_argument("--bin", type=pathlib.Path, help="an AzDrive of the profile e2e-unwind; default: build it")
    parser.add_argument("--lib", type=pathlib.Path, help="the folder of a libazul with the test hooks; default: build it")
    parser.add_argument("--out", type=pathlib.Path, default=ROOT / "target/sync-catalogue", help="a folder for the table and the logs")
    parser.add_argument("--jobs", type=int, default=max(1, cores - 1), help="cases side by side")
    parser.add_argument("--build-jobs", type=int, help="cargo -j")
    parser.add_argument("--limit", type=int, default=600, help="seconds for one case")
    parser.add_argument("--only", help="a regular expression for the names of the cases")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--write-green", action="store_true")
    parser.add_argument("--try-pending", action="store_true")
    parser.add_argument("--keep", action="store_true", help="keep the folders of the cases")
    args = parser.parse_args()
    only = None
    if args.only:
        pattern = re.compile(args.only)
        only = lambda case: pattern.search(case.id)
    cases = load(only)
    if not cases:
        sys.exit("no case has such a name")
    if not args.bin:
        build(args)
    if not args.lib:
        sys.exit("--bin needs --lib, the folder of its libazul")
    args.bin, args.lib, args.out = args.bin.resolve(), args.lib.resolve(), args.out.resolve()
    if not os.access(args.bin, os.X_OK):
        sys.exit(f"{args.bin} is no program")
    check_library(args.lib)
    (args.out / "logs").mkdir(parents=True, exist_ok=True)
    for table in ("cases.tsv", "cases.md"):
        (args.out / table).unlink(missing_ok=True)
    args.running = set()
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    begin = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="azsync-", ignore_cleanup_errors=True) as tmp:
        run_all(cases, args, tmp)
        if args.keep:
            kept = args.out / "folders"
            shutil.copytree(tmp, kept, dirs_exist_ok=True, symlinks=True)
    count = write_table(cases, args, time.monotonic() - begin)
    if args.check or args.write_green:
        return compare(cases, args)
    return 1 if count["fail"] + count["crash"] + count["timeout"] + count["flaky"] else 0


if __name__ == "__main__":
    sys.exit(main())
