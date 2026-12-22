#!/usr/bin/env python3
"""Runs the scenario files of the apps (apps/*/e2e*/**.json, examples/azul-widgets/e2e) in the apps themselves, headless: no window opens.

  scripts/ci/app_scenes.py --bins DIR [--build] [--out DIR] [--jobs N] [NAME ...]

DIR holds the programs (AzMail, ...); --build builds the ones that are not there, against the library that AZ_LINK_PATH names (it needs the
features build-dll and test-hooks). NAME is a program (AzMail) or a part of a file's path (calendar_phone); none: all.
scripts/ci/app_scenes.txt says how each file is started. A file of apps/ or examples/ that no row fits is red.

OUT (default target/app-scenes) gets results.txt (file | ok, RED or skipped | passed | failed | seconds), one log a file, the pictures in
shots/PROGRAM-FILE/, and why.txt: for each red file the steps that failed. Exit code 1 when one is red. Standard library only.
"""

import argparse
import concurrent.futures
import fnmatch
import json
import os
import pathlib
import re
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
LIST = ROOT / "scripts/ci/app_scenes.txt"
RESULT = re.compile(r"^test result: .*?(\d+) passed; (\d+) failed", re.M)
COLOUR = re.compile(r"\x1b\[[0-9;]*m")
HOSTS = ["linux", "macos", "windows"]


class Row:
    def __init__(self, line, number):
        parts = [part.strip() for part in line.split("|")]
        if len(parts) != 6 or not parts[0] or not parts[2]:
            sys.exit(f"app_scenes: line {number} is not `program | crate | files | arguments | environment | how`: {line}")
        self.program, crate, self.files, self.args, environment, self.how = parts
        self.crate, _, self.feature = crate.partition("+")
        self.environment = dict(word.split("=", 1) for word in shlex.split(environment))
        if self.how not in ("-", "pixel8") and not self.how.startswith("sh="):
            sys.exit(f"app_scenes: line {number}: `{self.how}` is none of -, pixel8, sh=SCRIPT")


def rows(text):
    return [Row(line, n) for n, line in enumerate(text.splitlines(), 1) if line.strip() and not line.startswith("#")]


def fits(pattern, path):
    """A `*` stays inside one folder."""
    a, b = pattern.split("/"), path.split("/")
    return len(a) == len(b) and all(fnmatch.fnmatchcase(part, want) for want, part in zip(a, b))


def scenes(root):
    found = [path for top in ("apps", "examples") for path in (root / top).glob("*/e2e*/**/*.json")]
    names = (path.relative_to(root) for path in found)
    return sorted(str(name) for name in names if not name.parts[2].endswith("_files"))


def for_a_desktop(text, root):
    """A phone's file as a desktop runs it: on any system, with the display of a Pixel 8. `${REPO}` is this checkout."""
    tests = json.loads(text.replace("${REPO}", str(root)))
    tests = tests if isinstance(tests, list) else [tests]
    for test in tests:
        test["only_on"] = HOSTS
        test["steps"] = [{"op": "resize", "width": 411, "height": 915}, {"op": "set_display_preset", "preset": "pixel8"}] + test["steps"]
    return json.dumps(tests, indent=1)


def verdict(said, code):
    """(word, passed, failed) of a run's output."""
    counts = RESULT.findall(said)
    if not counts:
        return "RED", 0, 0
    passed, failed = map(int, counts[-1])
    if failed or code != 0:
        return "RED", passed, failed
    return ("ok" if passed else "skipped"), passed, failed


def why(said):
    lines = [line.strip() for line in said.splitlines() if re.search(r"^\s*step \d+: .*FAILED|panicked at|^error|app_scenes: ", line)]
    return [line[:400] for line in lines[:6]] or [line[:400] for line in said.splitlines()[-3:]]


def run(row, scene, bins, out, root=ROOT):
    name = f"{row.program}-{pathlib.Path(scene).stem}"
    data = out / "data" / name
    shots = out / "shots" / name
    if data.exists():
        shutil.rmtree(data)
    for folder in (data / "home", data / "azlin", data / "tmp", data / "here", shots):
        folder.mkdir(parents=True, exist_ok=True)
    # A scenario names its files from the repository's root, and an app may keep a state beside itself: two runs do not share it.
    for top in ("apps", "doc", "examples"):
        (data / "here" / top).symlink_to(root / top, target_is_directory=True)
    file = root / scene
    if row.how == "pixel8":
        file = data / file.name
        file.write_text(for_a_desktop((root / scene).read_text(encoding="utf-8"), root), encoding="utf-8")
    tests = json.loads(file.read_text(encoding="utf-8"))
    limit = min(1200, 200 * (len(tests) if isinstance(tests, list) else 1))
    program = (bins / row.program).resolve()
    environment = dict(
        os.environ, HOME=str(data / "home"), TMPDIR=str(data / "tmp"), AZLIN_DATA=str(data / "azlin"), AZLIN_CONFIG=str(data / "none.json"),
        AZ_BACKEND="headless", AZ_LOG="off", AZ_KEYRING="file", AZ_KEYRING_FILE=str(data / "keyring.json"),
        AZ_E2E=str(file), AZ_E2E_SHOT_DIR=str(shots),
    )
    environment.update({key: value.replace("{data}", str(data)) for key, value in row.environment.items()})
    environment = {key: value for key, value in environment.items() if value or key not in row.environment}  # NAME= in the table: not set
    link = os.environ.get("AZ_LINK_PATH")
    if link:
        environment["LD_LIBRARY_PATH"] = environment["DYLD_LIBRARY_PATH"] = link
    if row.how.startswith("sh="):
        environment.update(AZ_E2E_SHOT_DIR=str(out / "shots" / row.program), AZDRIVE_E2E_LOGS=str(data))
        command = ["sh", str(root / row.how[3:]), str(program), pathlib.Path(scene).name]
    else:
        command = [str(program), *shlex.split(row.args.replace("{data}", str(data)))]
    began = time.monotonic()
    log = out / "logs" / f"{name}.txt"
    try:
        with open(log, "wb") as file:
            here = root if row.how.startswith("sh=") else data / "here"
            going = subprocess.Popen(command, cwd=here, env=environment, stdin=subprocess.DEVNULL, stdout=file, stderr=subprocess.STDOUT, start_new_session=True)
            code, end = going.wait(limit), ""
    except subprocess.TimeoutExpired:
        os.killpg(going.pid, signal.SIGKILL)  # the script and the app it started
        going.wait()
        code, end = 124, f"\napp_scenes: ended after {limit} s\n"
    said = log.read_text(encoding="utf-8", errors="replace")
    if row.how.startswith("sh="):
        said += "".join(part.read_text(encoding="utf-8", errors="replace") for part in sorted(data.glob("*.log")))
    said = COLOUR.sub("", said) + end
    log.write_text(said, encoding="utf-8")
    word, passed, failed = verdict(said, code)
    return word, passed, failed, round(time.monotonic() - began), why(said) if word == "RED" else []


def has_test_hooks(file):
    """A build without them asks the keyring of the system whatever AZ_KEYRING says (the marker of dll/build.rs, as scripts/check_no_test_hooks.py)."""
    return b"AZLIN-BUILD-MARKER:test-hooks" in pathlib.Path(file).read_bytes()


def build(row, bins):
    if not os.environ.get("AZ_LINK_PATH"):
        sys.exit("app_scenes: --build needs AZ_LINK_PATH, the folder of a libazul with build-dll and test-hooks")
    features = ["--features", row.feature] if row.feature else []
    subprocess.run(["cargo", "build", "--locked", "-p", row.crate, "--bin", row.program, *features], cwd=ROOT, stdin=subprocess.DEVNULL, check=True)
    shutil.copy2(pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug" / row.program, bins / row.program)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bins", type=pathlib.Path, required=True)
    parser.add_argument("--build", action="store_true")
    parser.add_argument("--out", type=pathlib.Path, default=ROOT / "target/app-scenes")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("names", nargs="*")
    options = parser.parse_args()
    table = rows(LIST.read_text(encoding="utf-8"))
    work, lost, others = [], [], 0
    for scene in scenes(ROOT):
        row = next((row for row in table if fits(row.files, scene)), None)
        if row is None:
            lost.append(scene)
        elif row.program == "-":
            others += 1
        elif (not options.names or any(name == row.program or name in scene for name in options.names)):
            work.append((row, scene))
    out = options.out.resolve()
    for folder in (out / "logs", options.bins):
        folder.mkdir(parents=True, exist_ok=True)
    unbuilt = {}
    for row, _ in work:
        if not (options.bins / row.program).is_file() and row.program not in unbuilt:
            unbuilt[row.program] = "it is not in --bins"
            if options.build:
                try:
                    build(row, options.bins)
                    del unbuilt[row.program]
                except subprocess.CalledProcessError:
                    unbuilt[row.program] = "it does not build"
    link = pathlib.Path(os.environ.get("AZ_LINK_PATH") or "/nowhere")
    engines = [file for file in (link / "libazul.so", link / "libazul.dylib") if file.is_file()]
    for program in {row.program for row, _ in work if row.program not in unbuilt}:
        if not any(has_test_hooks(file) for file in engines or [options.bins / program]):
            unbuilt[program] = "its engine has no test hooks: it would ask the keyring of this computer"
    lines, reasons, lock = [], [], threading.Lock()

    def note(scene, word, passed, failed, seconds, steps):
        with lock:
            lines.append(f"{scene} | {word} | {passed} | {failed} | {seconds}")
            if word == "RED":
                reasons.append("\n".join([scene, *(f"  {step}" for step in steps)]))
                print(reasons[-1], flush=True)

    def one(item):
        row, scene = item
        if row.program in unbuilt:
            note(scene, "RED", 0, 0, 0, [f"{row.program}: {unbuilt[row.program]}"])
        else:
            note(scene, *run(row, scene, options.bins, out))

    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        list(pool.map(one, work))
    for scene in lost:
        note(scene, "RED", 0, 0, 0, ["no row of scripts/ci/app_scenes.txt says how it is started"])
    count = {word: sum(f"| {word} |" in line for line in lines) for word in ("ok", "RED", "skipped")}
    last = f"{len(lines)} files: {count['ok']} ok, {count['RED']} red, {count['skipped']} skipped (for another system); {others} more have a runner of their own"
    (out / "results.txt").write_text("\n".join([*sorted(lines), last, ""]), encoding="utf-8")
    (out / "why.txt").write_text("\n".join([*sorted(reasons), ""]), encoding="utf-8")
    print(last)
    return 1 if count["RED"] or not lines else 0


if __name__ == "__main__":
    sys.exit(main())
