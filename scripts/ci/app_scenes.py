#!/usr/bin/env python3
"""Runs the scenario files of the apps (apps/*/e2e*/**.json, apps/widgets/e2e) in the apps themselves, headless: no window opens.

  scripts/ci/app_scenes.py --bins DIR [--build] [--out DIR] [--jobs N] [NAME ...]

DIR holds the programs (AzMail, ...); --build builds the ones that are not there, against the library that AZ_LINK_PATH names (it needs the
features build-dll and test-hooks). NAME is a program (AzMail) or a part of a file's path (calendar_phone); none: all.
scripts/ci/app_scenes.txt says how each file is started. A file of apps/ or examples/ that no row fits is red.

The scenes of scripts/ci/editing/scenes.txt (typing, lists, Undo, Paste, input methods ...) run in every text of scripts/ci/editing/programs.txt:
they are named editing/TEXT/SCENE, `editing` as NAME runs these alone, and OUT/editing.txt is their table. What is red there today stands in
scripts/ci/editing/known_red.txt and is `known`; a line of it that is green again is RED until it is taken out: the list only shrinks.

first-start/PROGRAM/desktop and .../phone need no file: every program of the list starts with an empty folder, and its window paints words
(scripts/ci/first_start.py). `first-start` as NAME runs these alone.

interface/PROGRAM is what all scenes of a program saw of its interface: what can be selected, over what the pointer is a hand and by what the window is moved; frame/PROGRAM/desktop
and .../phone are the scenes for it that every program has (scripts/ci/interface_gate.py). `frame` as NAME runs these alone. OUT/interface/ holds the lists.

OUT (default target/app-scenes) gets results.txt (file | ok, RED or skipped | passed | failed | seconds), one log a file, the pictures in
shots/PROGRAM-FILE/, and why.txt: for each red file the steps that failed. Exit code 1 when one is red, when a NAME fits
nothing, and when nothing ran. Standard library only.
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

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import editing_scenes  # noqa: E402
import first_start  # noqa: E402
import interface_gate  # noqa: E402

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


def folders(out, name, root):
    """The empty home of a run, and the place of its pictures."""
    data = out / "data" / name
    shots = out / "shots" / name
    if data.exists():
        shutil.rmtree(data)
    for folder in (data / "home", data / "azlin", data / "tmp", data / "here", shots):
        folder.mkdir(parents=True, exist_ok=True)
    # A scenario names its files from the repository's root, and an app may keep a state beside itself: two runs do not share it.
    for top in ("apps", "doc", "examples"):
        (data / "here" / top).symlink_to(root / top, target_is_directory=True)
    return data, shots


def surroundings(data, shots, more, file=None):
    """The environment of a run: nothing of the person whose computer this is."""
    environment = dict(
        os.environ, HOME=str(data / "home"), TMPDIR=str(data / "tmp"), AZLIN_DATA=str(data / "azlin"), AZLIN_CONFIG=str(data / "none.json"),
        AZ_BACKEND="headless", AZ_LOG="off", AZ_KEYRING="file", AZ_KEYRING_FILE=str(data / "keyring.json"), AZ_E2E_SHOT_DIR=str(shots),
    )
    if file:
        environment["AZ_E2E"] = str(file)
    environment.update({key: value.replace("{data}", str(data)) for key, value in more.items()})
    environment = {key: value for key, value in environment.items() if value or key not in more}  # NAME= in the table: not set
    link = os.environ.get("AZ_LINK_PATH")
    if link:
        environment["LD_LIBRARY_PATH"] = environment["DYLD_LIBRARY_PATH"] = link
    return environment


def run_first_start(row, form, bins, out, root=ROOT):
    name = f"first-start-{row.program}-{form}"
    data, shots = folders(out, name, root)
    command = [str((bins / row.program).resolve()), *first_start.arguments(row, data)]
    began = time.monotonic()
    log = out / "logs" / f"{name}.txt"
    letters, error = first_start.look(command, surroundings(data, shots, first_start.environment(row)), data / "here", log, form)
    full = letters >= first_start.LEAST
    said = f"first start: {letters} letters are painted"
    with open(log, "a", encoding="utf-8") as file:
        file.write(f"\n{said} {error}\n")
    steps = [] if full else [f"{said}, at least {first_start.LEAST} are wanted: the window is empty", *([error] if error else []), *why(log.read_text(encoding="utf-8", errors="replace"))]
    return "ok" if full else "RED", int(full), int(not full), round(time.monotonic() - began), steps


def interface_file(row, scene, out):
    """Where the runner writes what a scene sees of the interface."""
    return out / "interface" / f"{row.program}-{pathlib.Path(scene).stem}.jsonl"


def run(row, scene, bins, out, root=ROOT):
    name = f"{row.program}-{pathlib.Path(scene).stem}"
    data, shots = folders(out, name, root)
    file = root / scene
    if row.how == "pixel8":
        file = data / file.name
        file.write_text(for_a_desktop((root / scene).read_text(encoding="utf-8"), root), encoding="utf-8")
    tests = json.loads(file.read_text(encoding="utf-8"))
    limit = min(1200, 200 * (len(tests) if isinstance(tests, list) else 1))
    program = (bins / row.program).resolve()
    environment = surroundings(data, shots, row.environment, file)
    seen = interface_file(row, scene, out)
    seen.parent.mkdir(parents=True, exist_ok=True)
    seen.write_bytes(b"")  # the runner adds to it, and the run before may have left one
    environment["AZ_E2E_INTERFACE"] = str(seen)
    if row.how.startswith("sh="):
        environment.update(AZ_E2E_SHOT_DIR=str(out / "shots" / row.program), AZDRIVE_E2E_LOGS=str(data))
        command = ["sh", str(root / row.how[3:]), str(program), pathlib.Path(scene).name]
    else:
        command = [str(program), *shlex.split(row.args.replace("{data}", str(data)))]
    began = time.monotonic()
    log = out / "logs" / f"{name}.txt"
    here = root if row.how.startswith("sh=") else data / "here"
    try:
        with open(log, "wb") as file:
            if any("window" in test for test in tests if isinstance(tests, list)):
                code, end = editing_scenes.over_the_debug_server(command, environment, here, file, tests, limit)
            else:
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
        elif not options.names or any(name == row.program or name in scene for name in options.names):
            work.append((row, scene, scene))
    out = options.out.resolve()
    for folder in (out / "logs", out / "editing", out / "frame", options.bins):
        folder.mkdir(parents=True, exist_ok=True)
    editing = []
    for text, scene, tests in editing_scenes.all_cases():
        label = f"editing/{text.name}/{scene.name}"
        if not options.names or any(name == text.program or name in label for name in options.names):
            file = out / "editing" / f"{text.name}-{scene.name}.json"
            file.write_text(json.dumps(tests, indent=1, ensure_ascii=False), encoding="utf-8")
            editing.append((text, scene, tests))
            work.append((Row(text.row, 0), label, str(file)))
    for program, row in first_start.starts(table).items():
        for form in first_start.FORMS:
            label = f"first-start/{program}/{form}"
            if not options.names or any(name == program or name in label for name in options.names):
                work.append((row, label, form))
    for program, row in interface_gate.starts(table).items():
        for form in first_start.FORMS:
            label = f"frame/{program}/{form}"
            if not options.names or any(name == program or name in label for name in options.names):
                file = out / "frame" / f"frame-{form}.json"
                file.write_text(json.dumps(interface_gate.frame_scene(form), indent=1), encoding="utf-8")
                work.append((row, label, str(file)))
    unfit = [name for name in options.names if not any(name == row.program or name in label for row, label, _ in work)]
    unbuilt = {}
    for row, _, _ in work:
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
    for program in {row.program for row, _, _ in work if row.program not in unbuilt}:
        if not any(has_test_hooks(file) for file in engines or [options.bins / program]):
            unbuilt[program] = "its engine has no test hooks: it would ask the keyring of this computer"
    for number in (signal.SIGTERM, signal.SIGINT):
        signal.signal(number, lambda *_: (editing_scenes.RUNNING.end_all(), os._exit(130)))
    lines, reasons, lock = [], [], threading.Lock()
    known = editing_scenes.known_reds()

    def note(scene, word, passed, failed, seconds, steps):
        case = scene.removeprefix("editing/")
        if case != scene and case in known:
            if word != "RED" and not known[case][0].startswith(editing_scenes.SOMETIMES):
                word, steps = "RED", ["it is green now: take its line out of scripts/ci/editing/known_red.txt"]
            elif editing_scenes.is_known(known, case, steps):
                word = "known"
            elif word == "RED":
                steps = [*steps, f"scripts/ci/editing/known_red.txt knows another red of it: {known[case][0]}"]
        with lock:
            lines.append(f"{scene} | {word} | {passed} | {failed} | {seconds}")
            if word in ("RED", "known"):
                reasons.append("\n".join([f"{scene} (known)" if word == "known" else scene, *(f"  {step}" for step in steps)]))
            if word == "RED":
                print(reasons[-1], flush=True)

    def one(item):
        row, label, scene = item
        if row.program in unbuilt:
            note(label, "RED", 0, 0, 0, [f"{row.program}: {unbuilt[row.program]}"])
        elif label.startswith("first-start/"):
            note(label, *run_first_start(row, scene, options.bins, out))
        else:
            note(label, *run(row, scene, options.bins, out))

    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        list(pool.map(one, work))
    ran = [(row.program, label, interface_file(row, scene, out)) for row, label, scene in work if row.program not in unbuilt and not label.startswith("first-start/")]
    for label, word, passed, failed, steps in interface_gate.verdicts(ran, out / "interface", not options.names):
        note(label, word, passed, failed, 0, steps)
    for scene in lost:
        note(scene, "RED", 0, 0, 0, ["no row of scripts/ci/app_scenes.txt says how it is started"])
    count = {word: sum(f"| {word} |" in line for line in lines) for word in ("ok", "RED", "known", "skipped")}
    last = f"{len(lines)} files: {count['ok']} ok, {count['RED']} red, {count['known']} known red, {count['skipped']} skipped (for another system); {others} more have a runner of their own"
    (out / "results.txt").write_text("\n".join([*sorted(lines), last, ""]), encoding="utf-8")
    (out / "why.txt").write_text("\n".join([*sorted(reasons), ""]), encoding="utf-8")
    if editing:
        words = {line.split(" | ")[0].removeprefix("editing/"): line.split(" | ")[1] for line in lines if line.startswith("editing/")}
        (out / "editing.txt").write_text(editing_scenes.table(editing, words) + "\n", encoding="utf-8")
    print(last)
    if unfit:
        print(f"app_scenes: no program and no file has the name {', '.join(unfit)}")
    if not count["ok"] and not count["RED"] and not count["known"]:
        print("app_scenes: nothing ran")
        return 1
    return 1 if count["RED"] or unfit else 0


if __name__ == "__main__":
    sys.exit(main())
