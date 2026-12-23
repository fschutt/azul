#!/usr/bin/env python3
"""Every test of this repository has a command of our own CI: a test that no command runs is as good as none.

  test_targets_gate.py       every workspace of the repository against the commands of own_ci.py, and those against nightly.yml

Cargo leaves a test target out without a word when a feature that it requires is off, and a workspace with a Cargo.lock of its own is in no command of
the big one. So this looks at the targets and not at the packages: for each library, program and test file that has tests, is there a command that
builds and runs it whole? The commands are those of own_ci.py: rust.yml, counted_tests.txt and apart_tests.txt. And nightly.yml has to run every one of
them: the parts of its `own_ci.py tests` lines have to add up.

scripts/ci/test_targets_left.txt names the targets that are left out on purpose: `package/target | reason`. A line that is not needed any more is red too.
Exit 0: every one has a command. 1: at least one has none. 3: this could not be judged. Standard library only."""

import enum
import fnmatch
import json
import os
import pathlib
import re
import shlex
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
import own_ci  # noqa: E402

LEFT = HERE / "test_targets_left.txt"
NIGHT = ROOT / ".github/workflows/nightly.yml"
TEST = re.compile(r"^\s*#\[(tokio::|test_case::|rstest::)?(test|test_case|rstest)\b", re.M)
WITH_VALUE = {"-p", "--package", "--exclude", "--features", "-F", "--test", "--bin", "--example", "--bench", "--target", "--profile", "-j", "--jobs", "--target-dir", "--manifest-path", "--config", "--color", "--message-format"}


class Cover(enum.Enum):
    """What a command does with a target."""
    WHOLE = "whole"
    PART = "only the tests of a name"
    FEATURE = "without a feature that it requires"
    NONE = "not at all"


class Command:
    def __init__(self, folder, words):
        self.folder, self.packages, self.excluded, self.features, self.names = folder, [], [], [], []
        self.workspace = self.all_features = self.no_default = False
        self.tests, self.bins, self.kinds = [], [], set()
        behind = words[words.index("--") + 1:] if "--" in words else []
        front = words[: words.index("--")] if "--" in words else words
        at = 0
        while at < len(front):
            word, value = front[at], None
            if word.startswith("--") and "=" in word:
                word, value = word.split("=", 1)
            elif word in WITH_VALUE:
                at += 1
                value = front[at] if at < len(front) else ""
            at += 1
            if word in ("-p", "--package"):
                self.packages.append(value)
            elif word == "--exclude":
                self.excluded.append(value)
            elif word in ("--features", "-F"):
                self.features += re.split(r"[ ,]+", value.strip())
            elif word == "--test":
                self.tests.append(value)
            elif word == "--bin":
                self.bins.append(value)
            elif word in ("--lib", "--bins", "--tests", "--all-targets", "--examples", "--example", "--doc", "--benches", "--bench"):
                self.kinds.add(word)
            elif word in ("--workspace", "--all"):
                self.workspace = True
            elif word == "--all-features":
                self.all_features = True
            elif word == "--no-default-features":
                self.no_default = True
            elif not word.startswith("-"):
                self.names.append(word)
        # behind `--` a name is a filter too. What --skip leaves out is named in the command itself, where whoever reads it sees it
        value = False
        for word in behind:
            if value or word.startswith("-"):
                value = word in ("--skip", "--test-threads", "--format", "--color", "-Z", "--logfile")
            else:
                self.names.append(word)

    def has_package(self, name, members):
        if self.packages:
            return name in self.packages
        return (self.workspace or len(members) == 1) and name not in self.excluded

    def features_on(self, package):
        table = package["features"]
        if self.all_features:
            return set(table)
        todo = [] if self.no_default else ["default"]
        for feature in self.features:
            owner, _, name = feature.rpartition("/")
            if not owner or owner == package["name"]:
                todo.append(name)
        seen = set()
        while todo:
            one = todo.pop()
            if one not in seen:
                seen.add(one)
                todo.extend(name for name in table.get(one, []) if "/" not in name and not name.startswith("dep:"))
        return seen

    def takes(self, kind, name):
        if not (self.kinds or self.tests or self.bins):
            return True
        if self.kinds & {"--all-targets", "--tests"}:
            return True
        if kind == "test":
            return any(fnmatch.fnmatch(name, pattern) for pattern in self.tests)
        if kind == "bin":
            return "--bins" in self.kinds or name in self.bins
        return "--lib" in self.kinds

    def cover(self, package, kind, target, members):
        if not self.has_package(package["name"], members) or not self.takes(kind, target["name"]):
            return Cover.NONE
        if not set(target.get("required-features", [])) <= self.features_on(package):
            return Cover.FEATURE
        return Cover.PART if self.names else Cover.WHOLE


def lines_of(text):
    """The `own_ci.py tests` lines of a workflow file, as own_ci.py reads them. What the shell adds behind them is left away."""
    said = re.findall(r"own_ci\.py (tests\b[^\n]*)", text)
    try:
        return [own_ci.arguments(shlex.split(line.split(" $(")[0])) for line in said]
    except SystemExit as why:
        raise ValueError("own_ci.py does not take a line of the workflow") from why


def not_at_night(units, text):
    """The commands that no line of the workflow runs, or only one side of them: with the library, or without it. Lines that differ in nothing but
    `--part` run a command together, when no part is missing."""
    groups = {}
    for line in lines_of(text):
        if line.near:
            continue
        part, parts = map(int, (line.part or "1/1").split("/"))
        groups.setdefault((tuple(line.words), tuple(line.without), line.only_with, line.apart, parts), set()).add(part)
    whole = [one[:4] for one, there in groups.items() if there == set(range(1, one[4] + 1))]
    apart = {unit.name for unit in own_ci.apart()}
    return [unit.name for unit in units if not all(
        any(own_ci.wanted(unit.name, words, without) and only in (None, side) and is_apart == (unit.name in apart) for words, without, only, is_apart in whole)
        for side in ("libazul", "no-libazul"))]


def kind_of(target):
    if "test" in target["kind"]:
        return "test"
    if "bin" in target["kind"]:
        return "bin"
    return "lib" if set(target["kind"]) & {"lib", "rlib", "cdylib", "staticlib", "dylib", "proc-macro"} else None


MOD = re.compile(r"(?:#\[(?:cfg_attr\([^\]]*?)?path\s*=\s*\"([^\"]+)\"[^\]]*\]\s*(?:#\[[^\]]*\]\s*)*)?^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(?:r#)?(\w+)\s*;", re.M)
INCLUDE = re.compile(r"\binclude!\(\s*\"([^\"]+)\"")


def files_of(first):
    """The files that cargo compiles for a target: from its first file along `mod NAME;`, `#[path]` and `include!`."""
    seen, todo = set(), [(first, True)]
    while todo:
        file, is_first = todo.pop()
        file = pathlib.Path(os.path.normpath(file))
        if file in seen or not file.is_file():
            continue
        seen.add(file)
        text = file.read_text(errors="replace")
        folder = file.parent if is_first or file.name == "mod.rs" else file.parent / file.stem
        for path, name in MOD.findall(text):
            if path:
                todo.append((file.parent / path, False))
                continue
            there = [one for one in (folder / f"{name}.rs", folder / name / "mod.rs") if one.is_file()]
            # inside of `mod outer { mod name; }` it lies one folder deeper
            todo.extend((one, False) for one in there or [*folder.glob(f"*/{name}.rs"), *folder.glob(f"*/{name}/mod.rs")])
        todo.extend((file.parent / path, False) for path in INCLUDE.findall(text))
    return seen


def tests_below(target):
    return any(TEST.search(file.read_text(errors="replace")) for file in files_of(pathlib.Path(target["src_path"])))


def workspaces():
    said = subprocess.run(["git", "-C", str(ROOT), "ls-files", "--", "Cargo.lock", "*/Cargo.lock"], check=True, capture_output=True, text=True).stdout.split()
    if "Cargo.lock" not in said:
        raise ValueError("git names no Cargo.lock of this repository")
    return [str(pathlib.PurePosixPath(path).parent) for path in said]


def packages_of(folder):
    said = subprocess.run(["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1", "--manifest-path", str(ROOT / folder / "Cargo.toml")], check=True, capture_output=True, text=True).stdout
    return json.loads(said)["packages"]


def judge(folder, packages, commands, has_tests=tests_below):
    """For each target with tests and without a command: its name and the best that a command does with it."""
    here, bad = [one for one in commands if one.folder == folder], {}
    order = [Cover.WHOLE, Cover.PART, Cover.FEATURE, Cover.NONE]
    for package in packages:
        for target in package["targets"]:
            kind = kind_of(target)
            if kind is None or not target.get("test", True):
                continue
            best = min((one.cover(package, kind, target, packages) for one in here), key=order.index, default=Cover.NONE)
            if best is not Cover.WHOLE and has_tests(target):
                name = {"lib": "lib", "bin": f"bin {target['name']}", "test": f"test {target['name']}"}[kind]
                bad[f"{package['name']}/{name}"] = best
    return bad


def left_out(text):
    names = {}
    for number, line in enumerate(text.splitlines(), 1):
        if line.strip() and not line.startswith("#"):
            name, _, why = line.partition(" | ")
            if len(why.split()) < 3:
                raise ValueError(f"{LEFT.name}: line {number} has no reason of three words behind ` | `")
            names[name.strip()] = why.strip()
    return names


def main():
    units = own_ci.units() + own_ci.apart()
    if len(units) < 50:
        raise ValueError(f"own_ci.py names {len(units)} commands, and there are more than 50")
    commands = [Command(unit.folder, unit.words) for unit in units]
    bad, count = {}, 0
    for folder in workspaces():
        packages = packages_of(folder)
        count += len(packages)
        bad.update(judge(folder, packages, commands))
    left = left_out(LEFT.read_text()) if LEFT.exists() else {}
    for name, cover in sorted(bad.items()):
        if name not in left:
            print(f"no command for {name}: {cover.value}")
    for name in sorted(set(left) - set(bad)):
        print(f"{LEFT.name}: {name} has a command now, its line can go")
    lost = not_at_night(units, NIGHT.read_text())
    for name in lost:
        print(f"{NIGHT.name} never runs: cargo test {name}")
    wrong = len(set(bad) ^ set(left)) + len(lost)
    print(f"test_targets_gate: {count} packages, {len(bad)} targets without a whole command, {len(left)} of them with a reason: {'red' if wrong else 'green'}")
    return 1 if wrong else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, subprocess.CalledProcessError) as why:
        print(f"test_targets_gate: not judged: {why}", file=sys.stderr)
        sys.exit(3)
