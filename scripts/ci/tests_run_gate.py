#!/usr/bin/env python3
"""Every test of this repository runs in a command of our own CI. A test whose feature no command switches on is not compiled, and nobody sees that.

  tests_run_gate.py                 every test against the commands of own_ci.py: one line for each test that none of them runs
  tests_run_gate.py --count [WORD]  how many tests each command runs: the number for a new row of counted_tests.txt or apart_tests.txt

Example: `#[cfg(feature = "sql")] mod sql_test;` in azlin-storage, and the command is `cargo test -p azlin-storage --features testing`. Cargo is green,
and the tests of that file were never compiled. The gate test-targets sees a test program without a command, this one sees the tests in it.

The commands are those of own_ci.py: rust.yml, counted_tests.txt and apart_tests.txt. A hole is closed with a line there: counted_tests.txt when the
package has a row in it, else apart_tests.txt.

A test that cannot run there has a line in scripts/ci/tests_not_run.txt: `package | what | why it cannot run | who runs it, and when`. `what` is what this
gate says of the test (`feature tpm`, `target coretext`), or `test NAME` for the tests whose name begins so. A line that fits no test is red as well.
A line for a while says `until 2027-01-31` in its last part, and is red from the next day on.

How it knows: it reads the sources and compiles nothing. For each target it follows `mod NAME;`, `#[path]` and `include!`, and keeps the `cfg` in and
above each test. The features of a package in a command are worked out from its Cargo.toml and those of the packages that the command takes with it.
It judges for Linux on x86-64, where our commands run. It counts the tests for another system and those with `#[ignore]`, and does not judge them.
It does not see a test that a macro writes, and takes a `cfg` that a build.rs sets for one that is off.

Exit 0: every test runs or has a line. 1: at least one does not. 3: this could not be judged. Standard library only."""

import collections
import datetime
import functools
import itertools
import pathlib
import os
import re
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import own_ci  # noqa: E402
import test_targets_gate as targets  # noqa: E402

LEFT = HERE / "tests_not_run.txt"
FLAGS = frozenset({"test", "unix", "debug_assertions", "true"})
VALUES = {("target_os", "linux"), ("target_family", "unix"), ("target_arch", "x86_64"), ("target_pointer_width", "64"), ("target_env", "gnu"),
          ("target_endian", "little"), ("target_vendor", "unknown"), ("panic", "unwind"), ("target_has_atomic", "64"), ("target_has_atomic", "ptr")}


# ---- the conditions of a test ----

CFG_WORD = re.compile(r'\s*(?:(\w[\w:]*)|"((?:[^"\\]|\\.)*)"|([(),=]))')


@functools.lru_cache(None)
def condition(text):
    """`any(unix, feature = "sql")` as a tuple: ("any", ("flag", "unix"), ("is", "feature", "sql")). What stands behind the first condition is left away."""
    words, at = [], 0
    while found := CFG_WORD.match(text, at):
        at = found.end()
        words.append(("word", found[1]) if found[1] else ("text", found[2]) if found[2] is not None else ("sign", found[3]))
    at = 0

    def sign(which):
        return at < len(words) and words[at] == ("sign", which)

    def one():
        nonlocal at
        name = words[at][1]
        at += 1
        if sign("("):
            at, inside = at + 1, []
            while not sign(")"):
                if sign(","):
                    at += 1
                else:
                    inside.append(one())
            at += 1
            return (name, *inside)
        if sign("="):
            at += 2
            return ("is", name, words[at - 1][1])
        return ("flag", name)

    try:
        return one()
    except IndexError:
        raise ValueError(f"cannot read the condition {text[:80]!r}") from None


def holds(tree, features, flags=FLAGS):
    """Whether a condition holds. With `features` None any of them may be on, and the answer is None when it depends on them."""
    kind = tree[0]
    if kind == "is":
        if tree[1] == "feature":
            return None if features is None else tree[2] in features
        return (tree[1], tree[2]) in VALUES
    if kind == "flag":
        return tree[1] in flags
    said = [holds(one, features, flags) for one in tree[1:]]
    if kind == "all":
        return False if False in said else None if None in said else True
    if kind == "any":
        return True if True in said else None if None in said else False
    if kind == "not" and len(said) == 1:
        return None if said[0] is None else not said[0]
    return False


def names_in(tree):
    """The features that a condition names."""
    if tree[0] == "is":
        return {tree[2]} if tree[1] == "feature" else set()
    return set().union(*(names_in(one) for one in tree[1:])) if tree[0] in ("all", "any", "not") else set()


@functools.lru_cache(None)
def lacking(tree, on, flags=FLAGS):
    """The smallest change after which the condition holds: (features to switch on, features to switch off). None when no choice of features does it."""
    names = sorted(names_in(tree))
    for number in range(len(names) + 1):
        for changed in itertools.combinations(names, number):
            if holds(tree, on.symmetric_difference(changed), flags):
                return frozenset(changed) - on, on & frozenset(changed)
    return None


# ---- the tests in the sources ----

# what matters in a source: comments and texts (they are stepped over), attributes, macros, functions, modules, braces
PIECE = re.compile(r"""//[^\n]*|/\*|(?<!\w)(?:br|cr|r)(?P<raw>\#*)"|"|'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'])'|\#(?P<inner>!?)\s*\[
                       |(?<!\w)(?P<macro>macro_rules)!\s*\w+\s*\{
                       |(?<![\w#])fn\s+(?:r\#)?(?P<fn>\w+)|(?<![\w#])mod\s+(?:r\#)?(?P<mod>\w+)\s*(?P<body>[;{])|[{};]""", re.X | re.S)
TEXT = re.compile(r'(?:[^"\\]|\\.)*"', re.S)
COMMENT = re.compile(r"/\*|\*/")
INSIDE = re.compile(r'"(?:[^"\\]|\\.)*"|[\[\]]', re.S)
IS_TEST = re.compile(r"(?:tokio::|test_case::|rstest::|async_std::|actix_rt::)?(?:test|test_case|rstest)\b")
HAS_MODULE = re.compile(r"\bmod\s+(?:r#)?\w+\s*;")


def pieces(text):
    """(kind, value) of each attribute, macro, function, module, brace and semicolon that stands in no comment and no text."""
    at = 0
    while found := PIECE.search(text, at):
        at, said = found.end(), found.group()
        if said == "/*":
            depth = 1
            while depth:
                mark = COMMENT.search(text, at)
                if not mark:
                    return
                depth, at = depth + (1 if mark.group() == "/*" else -1), mark.end()
        elif found["raw"] is not None:
            end = text.find('"' + found["raw"], at)
            at = len(text) if end < 0 else end + 1 + len(found["raw"])
        elif said == '"':
            end = TEXT.match(text, at)
            at = end.end() if end else len(text)
        elif found["inner"] is not None:
            depth, begin = 1, at
            while depth:
                mark = INSIDE.search(text, at)
                if not mark:
                    return
                depth, at = depth + {"[": 1, "]": -1}.get(mark.group(), 0), mark.end()
            yield ("of the block" if found["inner"] else "attribute"), text[begin:at - 1].strip()
        elif found["macro"]:
            yield "macro", "{"
        elif found["fn"]:
            yield "fn", found["fn"]
        elif found["mod"]:
            yield f"mod{found['body']}", found["mod"]
        elif said in "{};":
            yield said, said


class Said:
    """What the attributes above an item say."""

    def __init__(self, attributes):
        self.conditions, self.ignored, self.test, self.path = [], [], False, None
        for text in attributes:
            name = re.match(r"\w*", text)[0]
            if name == "cfg":
                self.conditions.append(condition(text[text.index("(") + 1:]))
            elif name == "cfg_attr":
                inside = text[text.index("(") + 1:]
                if re.search(r",\s*ignore\b", inside):
                    self.ignored.append(condition(inside))
                path = re.search(r"\bpath\s*=\s*\"([^\"]+)\"", inside)
                self.path = self.path or (path and path[1])
            elif name == "ignore":
                self.ignored.append(("all",))
            elif name == "path" and (path := re.search(r"\"([^\"]+)\"", text)):
                self.path = path[1]
            elif IS_TEST.match(text):
                self.test = True


Test = collections.namedtuple("Test", "name conditions ignored")
# a file that another one takes in: with `mod NAME;`, or with `include!`
Taken = collections.namedtuple("Taken", "modules conditions path is_included")


@functools.lru_cache(None)
def read(file):
    """The tests that stand in one file, and the files that it takes in."""
    text = file.read_text(errors="replace")
    tests, taken = [], []
    if not targets.TEST.search(text) and not HAS_MODULE.search(text) and "include!" not in text:
        return tests, taken
    whole, blocks, above = [], [], []
    # how deep in the braces of a `macro_rules!`: what stands there is a pattern, as in `#[cfg(feature = $feature)]`
    macro = 0

    def modules():
        return tuple(name for name, _ in blocks if name)

    def conditions(said):
        return (*whole, *(one for _, of_block in blocks for one in of_block), *said.conditions)

    for kind, value in pieces(text):
        if macro or kind == "macro":
            macro += {"macro": 1, "{": 1, "mod{": 1, "}": -1}.get(kind, 0)
            above = []
        elif kind == "attribute":
            above.append(value)
        elif kind == "of the block":
            (blocks[-1][1] if blocks else whole).extend(Said([value]).conditions)
        elif kind == "fn":
            said = Said(above)
            if said.test:
                tests.append(Test("::".join((*modules(), value)), conditions(said), tuple(said.ignored)))
        else:
            said, above = Said(above), []
            if kind == "mod;":
                taken.append(Taken((*modules(), value), conditions(said), said.path, False))
            elif kind in ("mod{", "{"):
                blocks.append((value if kind == "mod{" else None, said.conditions))
            elif kind == "}" and blocks:
                blocks.pop()
    taken += [Taken((), tuple(whole), path, True) for path in targets.INCLUDE.findall(text)]
    return tests, taken


@functools.lru_cache(None)
def tests_of(first):
    """The tests of a target, from its first file along the modules."""
    found, seen = [], set()

    def follow(file, names, above, owns_folder):
        file = pathlib.Path(os.path.normpath(file))
        if (file, names) in seen or not file.is_file():
            return
        seen.add((file, names))
        tests, taken = read(file)
        found.extend(Test("::".join((*names, test.name)), (*above, *test.conditions), test.ignored) for test in tests)
        folder = file.parent if owns_folder or file.name == "mod.rs" else file.parent / file.stem
        for one in taken:
            conditions = (*above, *one.conditions)
            if one.is_included:
                follow(file.parent / one.path, names, conditions, owns_folder)
                continue
            *outer, name = one.modules
            if one.path:
                # beside the file; in `mod outer { }` it lies in the folder of that module
                places = [(folder if outer else file.parent).joinpath(*outer, one.path)]
            else:
                places = [folder.joinpath(*outer, f"{name}.rs"), folder.joinpath(*outer, name, "mod.rs")]
            for place in places:
                follow(place, (*names, *one.modules), conditions, bool(one.path))

    follow(pathlib.Path(first), (), (), True)
    return found


# ---- the commands and their features ----

class Command(targets.Command):
    def __init__(self, folder, words):
        super().__init__(folder, words)
        self.line, self.exact = " ".join(words), "--exact" in words
        self.skips = [words[at + 1] for at, word in enumerate(words[:-1]) if word == "--skip"]
        profile = [words[at + 1] for at, word in enumerate(words[:-1]) if word == "--profile"] + [word.split("=")[1] for word in words if word.startswith("--profile=")]
        # the profiles of our Cargo.toml all come from `release`, which has no debug_assertions
        is_release = {"--release", "-r"} & set(words) or set(profile) - {"dev", "test"}
        self.flags = FLAGS - {"debug_assertions"} if is_release else FLAGS


def is_macro(package):
    return any("proc-macro" in target["kind"] for target in package["targets"])


@functools.lru_cache(None)
def is_for_linux(platform):
    """Whether the lines below `[target.'cfg(unix)'.dependencies]` or `[target.x86_64-pc-windows-msvc.dependencies]` count here."""
    return holds(condition(platform[4:]), frozenset()) if platform.startswith("cfg(") else platform == "x86_64-unknown-linux-gnu"


class Features:
    """What one call of cargo switches on, in each package of this repository that it compiles. `packages`: by name, those of all workspaces, because one of
    them can switch on a feature in another one."""

    def __init__(self, packages, chosen, command):
        self.packages, self.chosen = packages, {package["name"] for package in chosen}
        # the features of each package, its optional dependencies that are there now, and the lines `x/y` of its features
        self.on, self.optional, self.inner = {}, collections.defaultdict(set), []
        for package in chosen:
            self.compile(package)
            asked = package["features"] if command.all_features else [*([] if command.no_default else ["default"]), *command.features]
            for name in asked:
                owner, _, inner = name.rpartition("/")
                self.switch_on(package, inner if owner == package["name"] else name)
        # `x/y` is y in the package behind x. That can bring new ones along, so the list grows meanwhile
        for owner, dependency, feature in self.inner:
            for line in owner["dependencies"]:
                if (line["rename"] or line["name"]) == dependency and line["name"] in self.on and (not line["optional"] or dependency in self.optional[owner["name"]]):
                    self.switch_on(self.packages[line["name"]], feature)

    def compile(self, package):
        if package["name"] not in self.on:
            self.on[package["name"]] = set()
            for line in package["dependencies"]:
                if not line["optional"]:
                    self.enter(package, line)

    def enter(self, package, line):
        """The package behind a line of `[dependencies]` is compiled, with the features that the line names."""
        there = self.packages.get(line["name"])
        # a build script and a macro are compiled for themselves and share no features with the rest
        if there is None or not line.get("path") or line["kind"] == "build" or is_macro(there):
            return
        if (line["kind"] == "dev" and package["name"] not in self.chosen) or (line["target"] and not is_for_linux(line["target"])):
            return
        self.compile(there)
        for name in [*(["default"] if line["uses_default_features"] else []), *line["features"]]:
            self.switch_on(there, name)

    def switch_on(self, package, name):
        """A feature, or what stands in the list of one: `dep:x`, `x/y`, `x?/y`."""
        if name.startswith("dep:"):
            self.take(package, name[4:])
        elif "/" in name:
            dependency, _, feature = name.partition("/")
            if not dependency.endswith("?"):
                # without `dep:` in front the optional dependency is a feature of the same name
                if dependency in package["features"]:
                    self.switch_on(package, dependency)
                self.take(package, dependency)
            self.inner.append((package, dependency.rstrip("?"), feature))
        elif name in package["features"] and name not in self.on[package["name"]]:
            self.on[package["name"]].add(name)
            for one in package["features"][name]:
                self.switch_on(package, one)

    def take(self, package, dependency):
        """An optional dependency is there now."""
        if dependency not in self.optional[package["name"]]:
            self.optional[package["name"]].add(dependency)
            for line in package["dependencies"]:
                if line["optional"] and (line["rename"] or line["name"]) == dependency:
                    self.enter(package, line)


# ---- the judgement ----

def why_not(test, kind, target, command, on):
    """Why a command does not run a test, and None when it does."""
    if ("all",) in test.ignored:
        return "ignored"
    if not command.takes(kind, target["name"]):
        return f"target {target['name']}"
    needs = ("all", *(("is", "feature", name) for name in target.get("required-features", [])), *test.conditions)
    if not holds(needs, on, command.flags):
        change = lacking(needs, frozenset(on & names_in(needs)), command.flags)
        if change is None:
            return "no build"
        return "feature " + "+".join(sorted(change[0])) if change[0] else "without feature " + "+".join(sorted(change[1]))
    if command.names and not any(test.name == name if command.exact else name in test.name for name in command.names):
        return "name"
    if any(name in test.name for name in command.skips):
        return "name"
    return "ignored" if any(holds(one, on, command.flags) for one in test.ignored) else None


# which reason is named when several commands do not run a test: the one of the command that comes nearest
NEAREST = ["ignored", "name", "feature", "without", "no", "target"]


def judge(folder, members, commands, everything=(), tests=lambda target: tests_of(target["src_path"])):
    """[(package, target, name of the test, why)] for each test that no command runs, and two counters: of all tests, and of those that each command runs."""
    lost, counts, runs = [], collections.Counter(), collections.Counter()
    packages, here = {package["name"]: package for package in [*everything, *members]}, []
    for command in commands:
        if command.folder == folder:
            here.append((command, Features(packages, [package for package in members if command.has_package(package["name"], members)], command).on))
    for package in members:
        mine = [(command, on[package["name"]]) for command, on in here if command.has_package(package["name"], members)]
        for target in package["targets"]:
            kind = targets.kind_of(target)
            if kind is None or not target.get("test", True):
                continue
            for test in tests(target):
                if holds(("all", *test.conditions), None) is False:
                    counts["for another system"] += 1
                    continue
                counts["tests"] += 1
                whys = [why_not(test, kind, target, command, on) for command, on in mine]
                runs.update(command.line for (command, _), why in zip(mine, whys) if why is None)
                if None in whys:
                    continue
                nearest = min(whys, key=lambda why: (NEAREST.index(why.split()[0]), len(why), why), default="command")
                if nearest == "ignored":
                    counts["with #[ignore]"] += 1
                else:
                    lost.append((package["name"], "lib" if kind == "lib" else f"{kind} {target['name']}", test.name, nearest))
    return lost, counts, runs


def sentence(why):
    word, _, rest = why.partition(" ")
    names = rest.replace("+", " and ")
    return {
        "command": "no command names the package",
        "name": "the commands name other tests",
        "no": "no choice of features compiles it: its conditions exclude each other, or a build script sets one of them",
        "target": f"no command runs the target {names}",
        "feature": f"no command switches on the feature {names}",
        "without": f"no command switches off the {names}",
    }[word]


def left_out(text):
    """The lines of tests_not_run.txt: (package, what) -> the last day of the line, None when it has none."""
    lines = {}
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        parts = [part.strip() for part in line.split(" | ")]
        if len(parts) != 4 or not all(parts) or min(len(part.split()) for part in parts[2:]) < 3:
            raise ValueError(f"{LEFT.name}: line {number} is not `package | what | why it cannot run | who runs it, and when`, with three words or more in the last two")
        if tuple(parts[:2]) in lines:
            raise ValueError(f"{LEFT.name}: line {number} says `{parts[0]} | {parts[1]}` a second time")
        until = re.search(r"\buntil (\d[\d-]*)", parts[3])
        try:
            lines[tuple(parts[:2])] = datetime.date.fromisoformat(until[1]) if until else None
        except ValueError:
            raise ValueError(f"{LEFT.name}: line {number} has the date {until[1]!r}, and it is written as 2027-01-31") from None
    return lines


def compare(lost, left):
    """The tests without a line, and the lines without a test."""
    bad, used = [], set()
    for package, target, name, why in lost:
        fitting = {(owner, what) for owner, what in left if owner == package and (what == why or (what.startswith("test ") and name.startswith(what[5:])))}
        used |= fitting
        if not fitting:
            bad.append((package, target, name, why))
    return bad, [line for line in left if line not in used]


def overdue(left, today):
    """The lines whose last day is over."""
    return [line for line, until in left.items() if until and until < today]


def main(words):
    units = own_ci.units() + own_ci.apart()
    if len(units) < 50:
        raise ValueError(f"own_ci.py names {len(units)} commands, and there are more than 50")
    commands = [Command(unit.folder, unit.words) for unit in units]
    packages = {folder: targets.packages_of(folder) for folder in targets.workspaces()}
    everything = [package for members in packages.values() for package in members]
    lost, counts, runs = [], collections.Counter(), collections.Counter()
    for folder, members in packages.items():
        found, there, ran = judge(folder, members, commands, everything)
        lost += found
        counts += there
        runs.update({(folder, line): number for line, number in ran.items()})
    if words[:1] == ["--count"]:
        for command in commands:
            if not words[1:] or any(word in command.line for word in words[1:]):
                print(f"{runs[command.folder, command.line]:6} {command.folder} | {command.line}")
        return 0
    left = left_out(LEFT.read_text()) if LEFT.exists() else {}
    bad, idle = compare(lost, left)
    late = overdue(left, datetime.date.today())
    for package, target, name, why in bad:
        print(f"{package} ({target}) {name}: {sentence(why)}")
    together = collections.Counter((package, why) for package, _, _, why in bad)
    for (package, why), number in sorted(together.items()):
        print(f"{number:6} of {package}: {sentence(why)} ({why})")
    for package, what in idle:
        print(f"{LEFT.name}: `{package} | {what}` fits no test that is left out, its line can go")
    for package, what in late:
        print(f"{LEFT.name}: `{package} | {what}` was left out until {left[package, what]}, and that day is over")
    print(f"tests_run_gate: {counts['tests']} tests, {len(bad)} in no command, {len(lost) - len(bad)} left out with a reason; not judged: "
          f"{counts['for another system']} for another system, {counts['with #[ignore]']} with #[ignore]: {'red' if bad or idle or late else 'green'}")
    return 1 if bad or idle or late else 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (OSError, ValueError, subprocess.CalledProcessError) as why:
        print(f"tests_run_gate: not judged: {why}", file=sys.stderr)
        sys.exit(3)
