#!/usr/bin/env python3
"""The jobs of push.yml and nightly.yml in .github/workflows, which run on our own machine for each push to master.

  own_ci.py gates            every command of scripts/ci/own_gates.txt, each one with its result; a red one does not hide the next
  own_ci.py tests [WORD..]   the test commands of .github/workflows/rust.yml and scripts/ci/counted_tests.txt, but for those that passed
                             before on the same files; with words only the commands that contain one of them
  own_ci.py list             the test commands and what each one would do
  own_ci.py clean            empties the build folder but for the memory of this script
  options: --all (also what passed before), --jobs N (cargo -j), --at-once N (commands side by side), --only-with libazul|no-libazul, --minutes N (starts no command after N minutes:
  what is left is named, and the next run begins with it), --without WORD.. (not the commands that contain one of them), --part K/N (the commands K, K+N, K+2N ...),
  --apart (the commands of scripts/ci/apart_tests.txt instead), --near (a command reads only the folders of its packages, without the engine and what is built on it),
  --library FOLDER (a finished libazul.so; without it the library is built when a command links it)

A test command is left out when nothing it reads has changed since it passed: the folders of its packages and of all packages of this repository
below them (from the resolver of cargo), the versions of the crates it takes, the compiler, the generator of the bindings, and the files
elsewhere in the repository that the sources name. A package whose sources work out such a path (`.parent()`, `/../..` behind a variable) reads
the whole commit. The memory is target/own-ci/passed.json. `--all` runs everything, as nightly.yml does on Sundays.

scripts/ci/known_red.txt has the tests and gates that are red on master and known, each with who fixes it. Any other red one makes the job red. A known
one that is green again is said, so that its line goes. Standard library only.
"""

import argparse
import concurrent.futures
import hashlib
import json
import os
import pathlib
import re
import resource
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
GATES = ROOT / "scripts/ci/own_gates.txt"
KNOWN = ROOT / "scripts/ci/known_red.txt"
COUNTED = ROOT / "scripts/ci/counted_tests.txt"
APART = ROOT / "scripts/ci/apart_tests.txt"
WORKFLOW = ROOT / ".github/workflows/rust.yml"
RESULT = re.compile(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;", re.M)
FAILED = re.compile(r"^test (.+?) \.\.\. FAILED$", re.M)
# what a source names outside of its own folder: include_str!("../../api.json"), join("../../doc/guide")
OUTSIDE = re.compile(r"(include\w*!\(\s*|path\s*=\s*)?\"((?:\.\./)+[\w@.+/-]*)")
# a path that is worked out: concat!(env!("CARGO_MANIFEST_DIR"), "/../../x"), or the folder of the package and then .parent() or .ancestors()
BEHIND = re.compile(r"\"/((?:\.\./)*\.\.(?:/[\w@.+-]+)*)/?\"")
WORKED_OUT = re.compile(r"\.parent\(\)|\.ancestors\(\)|join\(\s*\"\.\.\"\s*\)|\.push\(\s*\"\.\.\"\s*\)")
# what makes the bindings that azul-dll and everything that links it are compiled with
GENERATOR = ("api.json", "doc/src", "doc/build.rs", "doc/templates", "doc/Cargo.toml")
# what it names from the top of the repository: join("doc"), "doc/guide/en"
BELOW_TOP = re.compile(r"join\(\s*\"([\w@.+-]+)\"|\"([\w@.+-]+(?:/[\w@.+-]+)+)\"")
# their tests ask git for every file of the repository
READ_ALL = {"azlin-srcgate", "azul-doc"}
# they need a program or a folder that only their own job of rust.yml prepares
NOT_HERE = {
    "wpt": "needs a Chrome",
}
# the library that the apps link, with the hooks of the tests, and where it lies then
LIBRARY = "cargo run --locked -r -p azul-doc -- codegen all && cargo build --locked --profile e2e-dll -p azul-dll --features build-dll,test-hooks"
LIBRARY_FOLDER = "e2e-dll"
# also the time that a command waits for the build folder while another one compiles
MOST_SECONDS = 2 * 3600
RUNNING = re.compile(r"^\s+Running .* \((.+)\)$", re.M)


def git(*words):
    return subprocess.run(["git", "-C", str(ROOT), *words], check=True, capture_output=True, text=True).stdout


def known_red(text):
    """The names, and for each the reason."""
    names = {}
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        name, _, why = line.partition(" | ")
        if not why.strip():
            sys.exit(f"known_red.txt: line {number} has no reason after ` | `")
        names[name.strip()] = why.strip()
    return names


def environment_of(lines, at):
    """The `env:` of the step that line `at` of a workflow file belongs to: its plain values. A step begins at its `- `."""
    first = next((n for n in range(at, -1, -1) if re.match(r"\s*- (name|uses|run|if|id|env|shell):", lines[n])), None)
    if first is None:
        return {}
    dent = lines[first].index("-")
    last = next((n for n in range(first + 1, len(lines)) if lines[n].strip() and len(lines[n]) - len(lines[n].lstrip()) <= dent), len(lines))
    found, inside = {}, None
    for line in lines[first:last]:
        depth = len(line) - len(line.lstrip(" -"))
        if inside is not None and line.strip() and depth <= inside:
            inside = None
        if inside is None:
            inside = depth if line.strip(" -") == "env:" else None
            continue
        pair = re.match(r"\s+([A-Za-z_]\w*):\s*(.*?)\s*$", line)
        if pair and pair[2] and "${{" not in pair[2]:
            found[pair[1]] = pair[2].strip("'\"")
    return found


def commands_of(workflow, left=None, environments=None):
    """The `cargo test` commands of a workflow file, once each, as lists of words without `cargo test`. The others go into `left` with the reason.
    `environments` gets the `env:` of the step of each command, by its words: a step says there that a test may not leave itself out."""
    found, left = [], [] if left is None else left
    lines = re.sub(r"\\\n\s*", " ", workflow).splitlines()
    for number, line in enumerate(lines):
        line = line.split(" 2>&1")[0].strip()
        at = re.search(r"(^|&& |\s)cargo test\b(.*)$", line)
        if line.startswith("#") or not at:
            continue
        reason = "it has a value of the matrix" if "${{" in line else "it runs no test itself" if "--no-run" in line else "it needs a server beside it" if "LIBSQL" in line else ""
        if reason:
            left.append((at.group(2).strip(), reason))
            continue
        words = [word for word in shlex.split(at.group(2)) if word not in ("--no-fail-fast", "--locked")]
        if line.startswith("cd dll"):
            words = ["-p", "azul-dll", *words]
        if not any(word in ("-p", "--package") for word in words):
            left.append((" ".join(words), "it names no package"))
            continue
        if words not in found:
            found.append(words)
        if environments is not None:
            environments.setdefault(" ".join(words), {}).update(environment_of(lines, number))
    return found


def counted(text):
    rows = [[part.strip() for part in line.split("|")] for line in text.splitlines() if line.strip() and not line.startswith("#")]
    return [(shlex.split(row[3]), int(row[1])) for row in rows]


class Unit:
    def __init__(self, words, least=0, environment=None, folder=".", links=None):
        # links: whether its programs are linked with the library. None: nobody has said it, `links_azul` works it out
        self.words, self.least, self.environment, self.folder, self.links = words, least, environment or {}, folder, links
        self.name = " ".join(words) + ("" if folder == "." else f" (in {folder})")
        self.packages = [words[at + 1] for at, word in enumerate(words) if word in ("-p", "--package")]
        self.excluded = [words[at + 1] for at, word in enumerate(words) if word == "--exclude"]

    def named_by(self, members):
        """A command without a `-p` takes the members of its workspace, but for those it excludes."""
        self.packages = self.packages or sorted(set(members) - set(self.excluded))


def apart(text=None):
    """The commands of apart_tests.txt: workspaces with a lock file of their own, and what takes too long to stand among the others."""
    rows = [[part.strip() for part in line.split("|")] for line in (APART.read_text() if text is None else text).splitlines() if line.strip() and not line.startswith("#")]
    return [Unit(shlex.split(words), int(least), folder=folder, links={"libazul": True, "-": False}[library]) for least, library, folder, words in rows]


def units(left=None):
    """The commands. Those that are not run here go into `left`, with the reason."""
    left = [] if left is None else left
    environments = {}
    commands = commands_of(WORKFLOW.read_text(), left, environments)
    # a command that counted_tests.txt has too runs with what the workflow gives it
    rows = [Unit(words, least, environments.get(" ".join(words))) for words, least in counted(COUNTED.read_text())]
    names = {frozenset(unit.packages) for unit in rows}
    # a package that is counted is not tested a second time with fewer features
    for unit in (Unit(words, environment=environments[" ".join(words)]) for words in commands):
        reason = next((why for word, why in NOT_HERE.items() if word in unit.name), "")
        if frozenset(unit.packages) in names:
            reason = "counted_tests.txt has the package"
        if reason:
            left.append((unit.name, reason))
        else:
            rows.append(unit)
    return rows


def named_here():
    """The packages of the workspace at the top that a command names, in all three lists."""
    return {name for unit in units() + apart() if unit.folder == "." for name in unit.packages}


class Crates:
    """What cargo says of the packages and of what they take."""

    def __init__(self, metadata):
        self.packages = {package["id"]: package for package in metadata["packages"]}
        self.takes = {node["id"]: node["dependencies"] for node in metadata["resolve"]["nodes"]}
        members = set(metadata["workspace_members"])
        self.by_name = {self.packages[one]["name"]: one for one in members}

    def below(self, names):
        """The ids of the packages and of everything below them."""
        return self.under([self.by_name[name] for name in names])

    def under(self, ids):
        seen, todo = set(), list(ids)
        while todo:
            one = todo.pop()
            if one not in seen:
                seen.add(one)
                todo.extend(self.takes.get(one, []))
        return seen

    def folder(self, one):
        """The folder of a package of this repository, `None` for one from outside."""
        package = self.packages[one]
        if package["source"] is not None:
            return None
        return pathlib.Path(package["manifest_path"]).parent


def outside(folder, texts, own):
    """The files and folders of the repository that the sources in `folder` name outside of it, as paths from its top. `own`: the tests of the
    package run, else only what the compiler reads counts."""
    found, tops, named = set(), False, set()
    for path, text in texts:
        if not own and (path.name.endswith("_test.rs") or "tests" in path.relative_to(folder).parts):
            continue
        if "CARGO_MANIFEST_DIR" in text or "file!()" in text:
            if own and WORKED_OUT.search(text):
                return {"."}
            for name in BEHIND.findall(text):
                there = pathlib.Path(os.path.normpath(folder / name))
                if there == ROOT:
                    tops = True
                elif there.is_relative_to(ROOT) and not there.is_relative_to(folder) and there.exists():
                    found.add(str(there.relative_to(ROOT)))
        for of_the_file, name in OUTSIDE.findall(text):
            if not (own or of_the_file):
                continue
            # include_str! reads from the folder of the file; a test starts at the one of the package (CARGO_MANIFEST_DIR)
            there = pathlib.Path(os.path.normpath((path.parent if of_the_file else folder) / name))
            if there == ROOT:
                tops = True
            elif there.is_relative_to(ROOT) and not there.is_relative_to(folder) and there.exists():
                found.add(str(there.relative_to(ROOT)))
        named.update(BELOW_TOP.findall(text))
    if tops:
        # it goes to the top first: every text of it that is a path from there may be read
        names = {one or other for one, other in named}
        found.update(name for name in names if ".." not in name and (ROOT / name).exists() and not (ROOT / name).is_relative_to(folder))
    return found


class Prints:
    """The print of a test command: the same one means that it reads the same files."""

    def __init__(self, crates, workspace="."):
        self.crates, self.of_folder, self.objects = crates, {}, {}
        shared = [ROOT / folder / name for folder in dict.fromkeys((".", workspace)) for name in ("Cargo.toml", "rust-toolchain.toml", ".cargo/config.toml")]
        self.shared = "\n".join(path.read_text() for path in shared if path.is_file())
        self.compiler = subprocess.run(["rustc", "-vV"], capture_output=True, text=True).stdout

    def object(self, path):
        """The id that git has for a file or a folder of the commit; the top is the commit's own tree."""
        if path not in self.objects:
            asked = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--verify", "-q", "HEAD^{tree}" if path in (".", "") else f"HEAD:{path}"], capture_output=True, text=True)
            self.objects[path] = asked.stdout.strip()
        return self.objects[path]

    def folder(self, folder, own):
        if (folder, own) not in self.of_folder:
            within = str(folder.relative_to(ROOT))
            sources = [ROOT / name for name in git("ls-files", "-z", "--", within).split("\0") if name.endswith(".rs")]
            texts = [(path, path.read_text(errors="replace")) for path in sources if path.is_file()]
            names = sorted(outside(folder, texts, own))
            self.of_folder[folder, own] = "\n".join([f"{within} {self.object(within)}", *(f"{name} {self.object(name)}" for name in names)])
        return self.of_folder[folder, own]

    def near(self, unit):
        """Only the folders of its packages and its lock file: a push that changes something else is left to the night."""
        library = {one for one, package in self.crates.packages.items() if package["name"] == "azul-dll"}
        engine = self.crates.under(library)
        parts = [unit.name, str(unit.least), self.shared, self.compiler, self.object(pathlib.PurePosixPath(unit.folder) / "Cargo.lock")]
        for one in sorted(self.crates.below(unit.packages)):
            folder, own = self.crates.folder(one), self.crates.packages[one]["name"] in unit.packages
            if folder is not None and (own or (one not in engine and not library & self.crates.under([one]))):
                parts.append(f"{folder.relative_to(ROOT)} {self.object(folder.relative_to(ROOT))}")
        return hashlib.sha256("\n".join(parts).encode()).hexdigest()

    def of(self, unit):
        parts = [unit.name, str(unit.least), self.shared, self.compiler]
        if READ_ALL & set(unit.packages):
            parts.append(self.object("."))
        if any(self.crates.packages[one]["name"] == "azul-dll" for one in self.crates.below(unit.packages)):
            parts.extend(self.object(path) for path in GENERATOR)
        own = {self.crates.by_name[name] for name in unit.packages}
        for one in sorted(self.crates.below(unit.packages)):
            folder = self.crates.folder(one)
            parts.append(one if folder is None else self.folder(folder, one in own))
        return hashlib.sha256("\n".join(parts).encode()).hexdigest()


def forgotten(crates):
    """The members of the workspace that have tests and that no command names: each one gets a command here, so that a new crate is tested from
    its first day. The gate workspace-test-coverage asks for a line in one of the lists."""
    named = named_here()
    found = []
    for name in sorted(set(crates.by_name) - named):
        folder = crates.folder(crates.by_name[name])
        if any(re.search(r"#\[(tokio::)?test\]", path.read_text(errors="replace")) for path in folder.rglob("*.rs") if "target" not in path.relative_to(folder).parts):
            found.append(Unit(["-p", name]))
    return found


def links_azul(crates, unit):
    """Whether its programs are linked with the library: without the folder of a finished one the linker finds none."""
    if unit.links is not None:
        return unit.links
    names = {crates.packages[one]["name"] for one in crates.below(unit.packages)}
    return "azul-dll" in names and "azul-dll" not in unit.packages


def drop_test_programs(output, folder):
    """Removes the large test programs below the build folder that a finished command names: a hundred of them fill a disk, and each is linked
    anew when its crate changes. A test can print such a line itself, so nothing outside of the folder is touched."""
    for name in RUNNING.findall(output):
        path = pathlib.Path(os.path.normpath(ROOT / name))
        if path.is_relative_to(folder) and path.is_file() and not path.is_symlink() and os.access(path, os.X_OK) and path.stat().st_size > 20 << 20:
            path.unlink()


def failed_in(unit, output):
    """The red tests as PACKAGE::path. Cargo names the package behind the output of each program that failed."""
    names, waiting = [], []
    for line in output.splitlines():
        red = FAILED.match(line)
        if red:
            waiting.append(red.group(1))
        rerun = re.match(r"error: test failed, to rerun pass `(.*)`", line)
        if rerun:
            words = shlex.split(rerun.group(1))
            package = words[words.index("-p") + 1] if "-p" in words else unit.packages[0]
            names += [f"{package}::{name}" for name in waiting]
            waiting = []
    return names + [f"{unit.packages[0]}::{name}" for name in waiting]


def judge(unit, code, output, known):
    """What a finished command says: the reason why it is red (empty: green), and the known red tests in it."""
    passed = sum(int(one) for one, _, _ in RESULT.findall(output))
    failed = failed_in(unit, output)
    new, old = [name for name in failed if name not in known], [name for name in failed if name in known]
    if new:
        return f"{len(new)} failed: {', '.join(new[:8])}{' ...' if len(new) > 8 else ''}", old
    if re.search(r"process didn't exit successfully: .*\(signal", output):
        return "a test program was ended by a signal", old
    if code != 0:
        # known red tests explain the exit only when every program that failed has said which tests they are, and nothing else went wrong
        errors = [line for line in output.splitlines() if re.match(r"error(\[|:)", line) and not re.match(r"error: (test failed, to rerun|\d+ targets? failed)", line)]
        programs, said = len(re.findall(r"^error: test failed, to rerun", output, re.M)), len(re.findall(r"^test result: FAILED", output, re.M))
        if errors or not old or programs != said:
            return f"exit {code}: {(errors or ['no test says why'])[0][:200]}", old
    if passed == 0:
        return "no test ran", old
    if passed < unit.least:
        return f"{passed} tests passed, {unit.least} are expected", old
    return "", old


def descendants(top):
    """The processes below `top`, the deepest last, from the list of the system."""
    listed = subprocess.run(["ps", "-A", "-o", "pid=,ppid="], capture_output=True, text=True).stdout
    children = {}
    for line in listed.splitlines():
        pid, parent = map(int, line.split())
        children.setdefault(parent, []).append(pid)
    found, todo = [], [top]
    while todo:
        below = children.get(todo.pop(), [])
        found += below
        todo += below
    return found


def end_all(process):
    """Ends a command with everything it started: a test program that hangs would hold the output open."""
    for pid in [process.pid, *descendants(process.pid)]:
        try:
            os.kill(pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass


def run(words, seconds=MOST_SECONDS, env=None, quiet=(), show=sys.stdout.write, folder="."):
    """The exit code and the output, which is shown as it comes, without the lines of green tests and of the tests `quiet`: azci and a reader
    take a line `test NAME ... FAILED` for a new red test, and those are known."""
    process = subprocess.Popen(words, cwd=ROOT / folder, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env)
    lines, late = [], threading.Event()

    def over():
        late.set()
        end_all(process)

    timer = threading.Timer(seconds, over)
    timer.start()
    try:
        for raw in process.stdout:
            line = raw.decode(errors="replace")
            lines.append(line)
            known = line.strip() in quiet or (line.startswith("test ") and line.rstrip().removeprefix("test ").removesuffix(" ... FAILED") in quiet)
            if not known and not re.match(r"test .* \.\.\. ok$", line):
                show(line)
                sys.stdout.flush()
        code = process.wait()
    finally:
        timer.cancel()
    if late.is_set():
        lines.append(f"error: ended after {seconds} s\n")
        show(lines[-1])
        code = code or 124
    return code, "".join(lines)


def table(rows, known, kind):
    """The rows (name, state, text) at the end of the log, and whether all is well."""
    print(f"\n{kind}:")
    for name, state, text in rows:
        print(f"  {state:9} {name}{': ' + text if text else ''}")
    red = [row for row in rows if row[1] == "RED"]
    # azci and a reader find the red ones by these lines
    for name, _, _ in red:
        print(f"test {name} ... FAILED")
    states = {state: sum(row[1] == state for row in rows) for state in dict.fromkeys(row[1] for row in rows)}
    print(f"{kind}: " + ", ".join(f"{count} {state.strip()}" for state, count in states.items()))
    return not red


def side_by_side(options):
    """How many commands run at the same time."""
    return options.at_once or max(1, min(4, (os.cpu_count() or 1) // 4))


def in_turns(rows, at_once, packages, work):
    """Calls `work` for each row, `at_once` of them side by side, and never two of one package: `env!("CARGO_BIN_EXE_x")` names one file, and the
    command that compiled last has put its own program there, which can have other features."""
    waiting, busy, changed = list(rows), set(), threading.Condition()

    def fitting():
        return next((row for row in waiting if not busy & set(packages(row))), None)

    def worker():
        while True:
            with changed:
                while waiting and fitting() is None:
                    changed.wait()
                if not waiting:
                    return
                row = fitting()
                waiting.remove(row)
                busy.update(packages(row))
            try:
                work(row)
            finally:
                with changed:
                    busy.difference_update(packages(row))
                    changed.notify_all()

    with concurrent.futures.ThreadPoolExecutor(at_once) as pool:
        # a fault of this script in one of them is a fault of the run
        for done in [pool.submit(worker) for _ in range(at_once)]:
            done.result()


def gates(options):
    known, chosen = known_red(KNOWN.read_text()), []
    for line in GATES.read_text().splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        name, _, command = line.partition(" | ")
        if not options.words or any(word in name for word in options.words):
            chosen.append((name.strip(), command.strip()))
    if not chosen:
        sys.exit("own_ci: no gate has that name")
    turn = threading.Lock()

    def one(name, command):
        began, said = time.monotonic(), []
        # Gates run side by side: two of them may load the same program, so each has a folder of its own, and it is gone when the gate has ended.
        with tempfile.TemporaryDirectory(prefix="own-gate-", ignore_cleanup_errors=True) as own:
            code, _ = run(["bash", "-o", "pipefail", "-ec", command], 1200, env={**os.environ, "RUNNER_TEMP": own}, show=said.append)
        spent = f"{time.monotonic() - began:.0f} s"
        with turn:
            print(f"\n== {name}: {command}\n{''.join(said)}", flush=True)
        if code == 0:
            return name, "ok", f"{spent}, and known_red.txt still has it: take the line out" if name in known else spent
        return (name, "known red", known[name]) if name in known else (name, "RED", f"exit {code}, {spent}")

    with concurrent.futures.ThreadPoolExecutor(side_by_side(options)) as pool:
        return table(list(pool.map(lambda gate: one(*gate), chosen)), known, "gates")


def wanted(name, words, without):
    """Whether a command is one of this run: it has one of `words` (none: any), and none of `without`."""
    return (not words or any(word in name for word in words)) and not any(word in name for word in without)


def tests(options):
    began, known, seen = time.monotonic(), known_red(KNOWN.read_text()), {}

    def workspace(folder):
        """The packages of the workspace in a folder, and their prints. Asked for once."""
        if folder not in seen:
            crates = Crates(metadata_of(folder))
            seen[folder] = crates, Prints(crates, folder)
        return seen[folder]

    folder = memory_folder()
    memory_file = folder / "passed.json"
    try:
        memory = json.loads(memory_file.read_text())
    except (OSError, ValueError):
        memory = {}
    head, chosen, rows = git("rev-parse", "HEAD").strip(), [], []

    def key(unit):
        return f"{unit.name} (near)" if options.near else unit.name

    left = []
    for unit in apart() if options.apart else units(left) + forgotten(workspace(".")[0]):
        if not wanted(unit.name, options.words, options.without):
            continue
        crates, prints = workspace(unit.folder)
        unit.named_by(crates.by_name)
        lost = [name for name in unit.packages if name not in crates.by_name]
        if lost:
            rows.append((unit.name, "RED", f"the workspace has no {', '.join(lost)}"))
            continue
        library = links_azul(crates, unit)
        if options.only_with and (options.only_with == "libazul") != library:
            continue
        mark = prints.near(unit) if options.near else prints.of(unit)
        before = memory.get(key(unit), {})
        if before.get("print") == mark and not options.all:
            rows.append((unit.name, "unchanged", f"passed at {before['commit'][:10]}"))
        else:
            chosen.append((bool(before), unit, mark, library))
    rows.extend((name, "not here", why) for name, why in left if not options.words and not options.without)
    if options.part:
        part, parts = map(int, options.part.split("/"))
        chosen = chosen[part - 1::parts]
    # one that never passed, or was red the last time, goes first: its answer is the one that is missing
    chosen.sort(key=lambda one: one[0])
    if options.command == "list":
        for _, unit, _, library in chosen:
            print(f"runs      {unit.name}{' (libazul)' if library else ''}")
        for name, state, text in rows:
            print(f"{state:9} {name}: {text}")
        return True
    if not chosen and not rows:
        sys.exit("own_ci: no test command has that word")
    folder.mkdir(parents=True, exist_ok=True)
    environment = dict(os.environ)
    # every workspace compiles into the one build folder: what two of them take is compiled once, and `clean` finds it
    environment["CARGO_TARGET_DIR"] = str(folder.parent)
    if not options.library and any(library for *_, library in chosen):
        code, _ = run(["bash", "-o", "pipefail", "-ec", LIBRARY], env=environment)
        if code != 0:
            return table([("the library that the tests link", "RED", f"exit {code}")], known, "test commands")
        options.library = str(folder.parent / LIBRARY_FOLDER)
    if options.library:
        environment["AZ_LINK_PATH"] = environment["LD_LIBRARY_PATH"] = options.library
    # cargo holds the build folder while it compiles and lets go of it when the tests begin: commands side by side compile in turns and test together
    turn = threading.Lock()

    def one(at, unit, mark):
        if options.minutes and time.monotonic() - began > options.minutes * 60:
            with turn:
                rows.append((unit.name, "RED", f"not run: {options.minutes} minutes were over"))
            return
        with turn:
            print(f"-- {at} of {len(chosen)} begins: cargo test {unit.name}", flush=True)
            memory.pop(key(unit), None)
        start, said = time.monotonic(), []
        # a test that leaves itself out writes `what TAB why` here (leave_out of azlin-leave-out); without a name in AZ_MAY_LEAVE_OUT it is red as well
        out_file = folder / f"left-out-{os.getpid()}-{at}.txt"
        out_file.unlink(missing_ok=True)
        code, output = run(["cargo", "test", "--locked", *(["-j", str(options.jobs)] if options.jobs else []), "--no-fail-fast", *unit.words],
                           env={**unit.environment, **environment, "AZ_LEFT_OUT": str(out_file)}, show=said.append, folder=unit.folder,
                           quiet={name.partition("::")[2] for name in known if name.partition("::")[0] in unit.packages})
        why, old = judge(unit, code, output, known)
        lines = sorted(set(out_file.read_text().splitlines())) if out_file.is_file() else []
        out_file.unlink(missing_ok=True)
        spent = f"{sum(int(one) for one, _, _ in RESULT.findall(output))} passed, {time.monotonic() - start:.0f} s" + (f", {len(lines)} left out: {'; '.join(lines)}" if lines else "")
        with turn:
            print(f"\n== {at} of {len(chosen)}: cargo test {unit.name}: {'RED' if why else 'ok'}, {spent}\n{''.join(said)}", flush=True)
            if why:
                rows.append((unit.name, "RED", f"{why} ({spent})"))
            else:
                rows.append((unit.name, "ok", spent + (f", {len(old)} known red" if old else "")))
                # one with a known red test runs again: the line of that test may be gone from the list by then. So does one with a test that was
                # left out: the tool that it needs may be there by then
                if not old and not lines:
                    memory[key(unit)] = {"print": mark, "commit": head}
            # after each one: a run that is stopped keeps what it has found out
            fresh = memory_file.with_suffix(".new")
            fresh.write_text(json.dumps(memory, indent=1))
            fresh.replace(memory_file)
        drop_test_programs(output, folder.parent)

    in_turns([(at, unit, mark) for at, (_, unit, mark, _) in enumerate(chosen, 1)], side_by_side(options), lambda row: row[1].packages, lambda row: one(*row))
    return table(rows, known, "test commands")


def clean(_options):
    """Empties the build folder: the mark that keeps it a cache for azci and the memory of this script stay."""
    folder = memory_folder().parent
    for path in folder.iterdir() if folder.is_dir() and not folder.is_symlink() else []:
        if path.name in ("own-ci", "CACHEDIR.TAG"):
            continue
        shutil.rmtree(path) if path.is_dir() and not path.is_symlink() else path.unlink()
    return True


def metadata_of(folder):
    """What cargo says of the workspace in a folder of this repository."""
    said = subprocess.run(["cargo", "metadata", "--locked", "--all-features", "--format-version", "1"], cwd=ROOT / folder, check=True, capture_output=True, text=True)
    return json.loads(said.stdout)


def memory_folder():
    """Below the build folder: the place of a job keeps it from one commit to the next."""
    return pathlib.Path(os.path.normpath(ROOT / os.environ.get("CARGO_TARGET_DIR", "target"))) / "own-ci"


def arguments(words=None):
    """What the words of a command line ask for (none: those of this process)."""
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=["gates", "tests", "list", "clean"])
    parser.add_argument("words", nargs="*")
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--jobs", type=int)
    parser.add_argument("--at-once", type=int, help="test commands side by side (a quarter of the processors, at most 4)")
    parser.add_argument("--only-with", choices=["libazul", "no-libazul"])
    parser.add_argument("--minutes", type=int)
    parser.add_argument("--part", type=lambda text: text if re.fullmatch(r"([1-9])/([1-9])", text) and text[0] <= text[2] else parser.error("--part is K/N"))
    parser.add_argument("--without", nargs="+", default=[])
    parser.add_argument("--library", help="the folder of a finished libazul.so")
    parser.add_argument("--apart", action="store_true")
    parser.add_argument("--near", action="store_true")
    # a word may stand behind an option too: before Python 3.13 parse_args refuses it there
    return parser.parse_intermixed_args(words)


def main():
    options = arguments()
    # a server under test opens thousands of connections, and a shell of a service may open 1024 files
    least, most = resource.getrlimit(resource.RLIMIT_NOFILE)
    resource.setrlimit(resource.RLIMIT_NOFILE, (max(least, 65536 if most == resource.RLIM_INFINITY else min(65536, most)), most))
    well = {"gates": gates, "clean": clean}.get(options.command, tests)(options)
    sys.exit(0 if well else 1)


if __name__ == "__main__":
    main()
