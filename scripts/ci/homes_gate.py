#!/usr/bin/env python3
"""Four things are done in one place of this tree, each in its home: a file is opened below a folder, a program is started, an archive is unpacked,
and a path is walked without following links. This gate counts the places that still do one of them by themselves.

  python3 scripts/ci/homes_gate.py              judges the files as they are here
  python3 scripts/ci/homes_gate.py --places F   prints the places of the files whose path begins with F
  python3 scripts/ci/homes_gate.py --folders    prints the numbers for each crate
  python3 scripts/ci/homes_gate.py --write      writes the lower numbers into homes_left.txt; it never writes a higher one

Why: a CI job left a link in its folder, and `std::fs` followed it out. A program was started without a time limit and never ended. Each such fault
was mended in one place, while the same line stood in others. In Rust nobody can take the standard library away from a crate, so the plain calls
are counted.

homes_left.txt beside this file is the register: `RULE NUMBER FILE`, and behind `|` why the file keeps them. A number only falls. One place more
than the register says is an error that shows the line, and so is a new file. One place less is an error too, until `--write` has written it down.

Every Rust file of the tree is read, also that of a folder made today. LEFT_OUT names the folders that are not read, each with its reason.

successors.toml asks one question of each new public function in a home: which old form does it replace, and how many places are left?

What this gate cannot see: a call through a macro, a function of another crate that opens files, and a question such as `path.exists()`.

Ends: 0 nothing found, 1 places found (each is printed), 3 it could not judge. 3 is not green.
"""
import argparse, bisect, concurrent.futures, pathlib, posixpath as P, re, subprocess, sys, tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
REGISTER = "scripts/ci/homes_left.txt"
SUCCESSORS = "scripts/ci/successors.toml"

HOMES = {  # rule: (its home, what to do)
    "files": (("libs/beneath/src/", "libs/storage/src/durable.rs"),
              "in a folder where somebody else can write take `azlin_beneath::Foreign` and `Rel`; for a file of our own take `durable`"),
    "starts": (("libs/run-program/", "libs/walls/"),
               "take `azlin_run_program::Run`: it asks for the environment and a time limit, reads both outputs, and ends what the program started"),
    "archives": ((), "use a function that is there already: `safe_tar.rs` in libs/azci, `archive.rs` in libs/importer, `zip.rs` in layout"),
    "openers": (("libs/beneath/src/",), "a walk that follows no link is in libs/beneath: use it, or add there what it lacks"),
}

LEFT_OUT = [  # the beginning of a path, and why nobody reads it
    ("css/tests/", "what the generator writes, compared as text"),
    ("examples/", "each file is a small program that shows the API to a reader"),
    ("libs/azci-tools/experiments/", "measurements that a person starts by hand"),
    ("libs/azci-tools/patches-wasix-rustc/", "patches for the code of others"),
    ("libs/azci/regress/", "repositories that tests build"),
    ("libs/localai/bench/", "a measurement that a person starts by hand"),
    ("scripts/site_screens/samples/", "text that a picture shows"),
    ("tests/", "tests only"),
    ("webrender/swgl/", "a draft that is not built: some of its modules have no file"),
]

# ---- reading Rust ----

TOKEN = re.compile(r"""
    (?P<space>\s+|//[^\n]*)
  | (?P<block>/\*)
  | (?P<raw>[bc]?r(?P<fence>\#*)")
  | (?P<text>[bc]?"(?:[^"\\]|\\.)*")
  | (?P<char>b?'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'\n])')
  | (?P<life>'\w+)
  | (?:r\#)?(?P<word>\w+)
  | (?P<mark>.)
""", re.X | re.S)


def tokens(text):
    """(kind, text, place): `i` a word, `s` the inside of a text, `p` one mark. Comments, characters and lifetimes are left out."""
    out, at, end, step = [], 0, len(text), TOKEN.match
    while at < end:
        m = step(text, at); kind = m.lastgroup if m.lastgroup != "fence" else "raw"; begin, at = at, m.end()
        if kind == "word": out.append(("i", m["word"], begin))
        elif kind == "mark": out.append(("p", m[0], begin))
        elif kind == "text": out.append(("s", m[0][m[0].index('"') + 1: -1], begin))
        elif kind == "raw":
            close = text.find('"' + m["fence"], at); inside = at; at = end if close < 0 else close + 1 + len(m["fence"])
            out.append(("s", text[inside: end if close < 0 else close], begin))
        elif kind == "block":
            depth = 1
            while depth and (n := re.compile(r"/\*|\*/").search(text, at)): depth += 1 if n[0] == "/*" else -1; at = n.end()
            if depth: at = end
    return out


def mark(t, at, what): return 0 <= at < len(t) and t[at][0] == "p" and t[at][1] == what
def word(t, at): return t[at][1] if 0 <= at < len(t) and t[at][0] == "i" else None
def path_sign(t, at): return mark(t, at, ":") and mark(t, at + 1, ":")


def attribute_end(t, at):
    """The place behind the attribute that begins at `at`, or None."""
    if not mark(t, at, "#"): return None
    k = at + 2 if mark(t, at + 1, "!") else at + 1
    if not mark(t, k, "["): return None
    depth = 0
    while k < len(t):
        depth += mark(t, k, "[") - mark(t, k, "]"); k += 1
        if not depth: return k
    return len(t)


def needs_test(t, at):
    """Whether the condition of a `cfg` at `at` holds in a test build only, and the place behind it."""
    name = word(t, at)
    if name in ("all", "any", "not") and mark(t, at + 1, "("):
        parts, k = [], at + 2
        while k < len(t) and not mark(t, k, ")"):
            part, k = needs_test(t, k); parts.append(part)
            if mark(t, k, ","): k += 1
        return {"all": any(parts), "any": bool(parts) and all(parts), "not": False}[name], k + 1
    if name == "test" and not mark(t, at + 1, "="): return True, at + 1
    k = at + 1
    while k < len(t) and not mark(t, k, ",") and not mark(t, k, ")"): k += 1
    return False, k


def is_for_tests(attribute):
    """Whether `#[test]`, `#[tokio::test]` or `#[cfg(..)]` keeps an item out of what is shipped."""
    inside = attribute[2 + mark(attribute, 1, "!"): -1]
    if word(inside, 0) == "cfg" and mark(inside, 1, "("): return needs_test(inside, 2)[0]
    path = [x[1] for x in inside[: next((k for k in range(len(inside)) if mark(inside, k, "(")), len(inside))]]
    return bool(path) and path[-1] in ("test", "bench") and all(x == ":" or x.isidentifier() for x in path)


def item_end(t, at):
    braces = others = 0
    for k in range(at, len(t)):
        if t[k][0] != "p": continue
        c = t[k][1]
        if c in "([": others += 1
        elif c in ")]": others -= 1
        elif c == "{": braces += 1
        elif c == "}":
            braces -= 1
            if braces < 0: return k
            if not braces and others <= 0: return k + 1
        elif c == ";" and braces <= 0 and others <= 0: return k + 1
    return len(t)


def shipped(t):
    """The tokens without the items that only a test build has."""
    out, at = [], 0
    while at < len(t):
        end = attribute_end(t, at)
        if end is not None and is_for_tests(t[at:end]):
            if mark(t, at + 1, "!"): return []
            while (more := attribute_end(t, end)) is not None: end = more
            at = max(item_end(t, end), at + 1); continue
        out.append(t[at]); at += 1
    return out


# ---- which files are for tests ----

MODULE = re.compile(r"^[ \t]*((?:#\[[^\n]*\]\s*)*)(?:pub(?:\([^)\n]*\))?\s+)?mod\s+(?:r#)?(\w+)\s*;", re.M)


def modules(name, text):
    """The files that the `mod x;` lines of a file can mean, best first, and whether only a test build reads them: [([file, file], for_tests)]."""
    folder, base = P.split(name)
    own = folder if base in ("mod.rs", "lib.rs", "main.rs", "build.rs") or P.basename(folder) in ("bin", "examples") else P.join(folder, base[:-3])
    out = []
    for m in MODULE.finditer(text):
        t, place, at, for_tests = tokens(m[1]), None, 0, False
        while (end := attribute_end(t, at)) is not None:
            for_tests |= is_for_tests(t[at:end])
            if word(t, at + 2) == "path": place = next((x[1] for x in t[at:end] if x[0] == "s"), None)
            at = end
        out.append(([P.normpath(P.join(folder, place))] if place else [P.join(own, m[2] + ".rs"), P.join(own, m[2], "mod.rs")], for_tests))
    return out


def in_a_test_folder(name, packages):
    """Whether it lies in the folder `tests`, `benches` or `fuzz` of a package."""
    parts = name.split("/")
    return any(part in ("tests", "benches", "fuzz") and "/".join(parts[:k]) in packages for k, part in enumerate(parts))


def test_files(names, packages, declared):
    """The files that only a test build reads: the test folders of a package, and each module behind `#[cfg(test)]` with what lies below it.
    `declared` has the answer of `modules` for each file."""
    names, by_module, ships = set(names), set(), set()
    for name, all_of_it in declared.items():
        for choices, for_tests in all_of_it:
            child = next((c for c in choices if c in names), None)
            if child: (by_module if for_tests else ships).add(child)
    # a file with two parents counts when one of them ships it
    tops = by_module - ships
    below = {(P.dirname(f) if P.basename(f) == "mod.rs" else f[:-3]) for f in tops}
    def is_below(name):
        folder = P.dirname(name)
        while folder and folder not in below: folder = P.dirname(folder)
        return bool(folder)
    return {f for f in names if f in tops or in_a_test_folder(f, packages) or is_below(f)}


# ---- what the rules look for ----

FILE_MODULES = {"std", "tokio", "async_std", "fs_err", "smol", "async_fs", "cap_std"}  # each has a module `fs`
FILE_TYPES = {"File", "OpenOptions", "DirBuilder"}
OF_AN_OPEN_FILE = {"from", "from_std", "from_raw_fd", "from_raw_handle", "from_into_std"}  # they take an open file and open none
METHODS_OF_A_PATH = {"canonicalize", "read_dir", "read_link"}
FILE_CALLS = set("open creat rename unlink mkdir rmdir chmod chown lchown link symlink truncate opendir".split())  # behind `libc::`
FILE_CALLS_WINDOWS = set("CreateFileW MoveFileExW ReplaceFileW DeleteFileW CreateDirectoryW RemoveDirectoryW CopyFileW CopyFileExW CreateSymbolicLinkW CreateHardLinkW".split())
OPENERS = set("""O_NOFOLLOW openat openat2 SYS_openat SYS_openat2 renameat renameat2 unlinkat mkdirat symlinkat linkat fstatat readlinkat fchmodat fchownat
    NtCreateFile FILE_FLAG_OPEN_REPARSE_POINT FILE_OPEN_REPARSE_POINT""".split())
START_CALLS = set("""execl execle execlp execv execve execvp execvpe fexecve popen posix_spawn posix_spawnp vfork CreateProcessA CreateProcessAsUserW CreateProcessW
    CreateProcessWithLogonW CreateProcessWithTokenW ShellExecuteA ShellExecuteExW ShellExecuteW WinExec""".split())
OF_A_TYPE = "|".join(sorted(FILE_TYPES | {"Command", "Archive", "ZipArchive"}))
MAYBE = re.compile(r"\bfs\b|\b(?:" + OF_A_TYPE + r")\s*::|\b(?:" + OF_A_TYPE + r")\s+as\b|\.(?:unpack|unpack_in|" + "|".join(sorted(METHODS_OF_A_PATH)) + r")\s*\(|\blibc\s*::|\b(?:"
                   + "|".join(sorted(FILE_CALLS_WINDOWS | OPENERS | START_CALLS)) + r")\b")


def imports(t):
    """Every name that a `use` brings in: (its path as a tuple, the name in this file), and the places of the tokens of all `use` lines."""
    names, inside, at = [], set(), 0
    while at < len(t):
        if word(t, at) != "use" or not (at == 0 or t[at - 1][0] == "p" or word(t, at - 1) in ("pub", "unsafe")) or mark(t, at + 1, "<"): at += 1; continue
        begin, stack, path, k = at, [], [], at + 1
        def leave():
            if path: names.append((tuple(path), path[-2] if path[-1] == "self" and len(path) > 1 else path[-1]))
        renamed = False
        while k < len(t) and not mark(t, k, ";"):
            w = word(t, k)
            if w == "as":
                names.append((tuple(path[:-1]) if path[-1:] == ["self"] else tuple(path), word(t, k + 1))); renamed = True; k += 1
            elif w: path.append(w)
            elif mark(t, k, "*"): path.append("*")
            elif mark(t, k, "{"): stack.append(list(path))
            elif mark(t, k, ",") or mark(t, k, "}"):
                if not renamed and path != (stack[-1] if stack else []): leave()
                renamed = False
                if mark(t, k, "}") and stack: path = stack.pop(); renamed = True  # the group itself is no name
                else: path = list(stack[-1]) if stack else []
            k += 1
        if not renamed: leave()
        inside.update(range(begin, k + 1)); at = k + 1
    return names, inside


def before_path(t, at):
    """The word before the `::` in front of `at`."""
    return word(t, at - 3) if path_sign(t, at - 2) else None


class Code:
    """The tokens of a file, and what the rules ask of them: the imports, the names that the file gives to things of its own, and the words that can
    be a place."""
    def __init__(self, t):
        self.t = t; self.names, self.inside = imports(t)
        self.made = {t[k + 1][1] for k, x in enumerate(t[:-1]) if x[0] == "i" and x[1] in ("mod", "struct", "enum", "type", "trait") and t[k + 1][0] == "i"}
        brought = {name for _, name in self.names}
        self.words = [k for k, x in enumerate(t) if x[0] == "i" and k not in self.inside and (k and t[k - 1][1] in (":", ".") and t[k - 1][0] == "p" or x[1] in ALONE or x[1] in brought)]


ALONE = FILE_CALLS_WINDOWS | OPENERS | START_CALLS


def of_files(code):
    t, names = code.t, code.names
    is_std = lambda path: len(path) >= 2 and path[1] == "fs" and path[0] in FILE_MODULES or path[:1] == ("fs_err",)
    other = {name for path, name in names if not is_std(path)} | code.made
    module = {name for path, name in names if is_std(path) and path in ((path[0], "fs"), ("fs_err",))} | {"fs"} - other
    kinds = {name for path, name in names if is_std(path) and path[-1] in FILE_TYPES} | FILE_TYPES - other
    alone = {name for path, name in names if is_std(path) and len(path) > 2 and path[-1][0].islower()}
    out = [k for k in code.inside if mark(t, k, "*") and word(t, k - 3) in module | {"fs"} and word(t, k - 6) in FILE_MODULES]
    for k in code.words:
        w, front = t[k][1], before_path(t, k)
        if front in module and w[0].islower() and not path_sign(t, k + 1):
            further = before_path(t, k - 3)
            if further is None or further in FILE_MODULES: out.append(k)
        elif (front in kinds or front in FILE_TYPES) and w[0].islower() and w not in OF_AN_OPEN_FILE:
            further = before_path(t, k - 3)
            if further in module or further is None and front in kinds: out.append(k)
        elif front == "libc" and w in FILE_CALLS or w in FILE_CALLS_WINDOWS:
            if mark(t, k + 1, "(") and word(t, k - 1) != "fn": out.append(k)
        elif w in alone and front is None and mark(t, k + 1, "(") and not mark(t, k - 1, ".") and word(t, k - 1) != "fn": out.append(k)
        elif w in METHODS_OF_A_PATH and mark(t, k - 1, ".") and mark(t, k + 1, "(") and mark(t, k + 2, ")"): out.append(k)
    return out


def of_starts(code):
    t, names = code.t, code.names
    ones = {name for path, name in names if path[-2:] == ("process", "Command")}
    another = {name for path, name in names if path[-2:] != ("process", "Command")} | code.made
    if "Command" not in another: ones.add("Command")
    out = []
    for k in code.words:
        w, front = t[k][1], before_path(t, k)
        if w in START_CALLS and mark(t, k + 1, "(") and not mark(t, k - 1, ".") and word(t, k - 1) != "fn" and front in (None, "libc", "nix", "unistd"): out.append(k)
        elif w == "new" and front:
            further = before_path(t, k - 3)
            if front == "Command" and further == "process" or front in ones and further is None: out.append(k)
    return out


def of_archives(code):
    t = code.t; has_tar = any(x == ("i", "tar") for x in (x[:2] for x in t))
    another = {name for path, name in code.names if path[0] in ("crate", "super", "self")} | code.made
    kinds = ({"ZipArchive"} | ({"Archive"} if has_tar else set())) - another
    of_tar = {"unpack", "unpack_in"} if has_tar else set()
    return [k for k in code.words if mark(t, k + 1, "(") and (t[k][1] == "new" and before_path(t, k) in kinds or t[k][1] in of_tar and mark(t, k - 1, "."))]


def of_openers(code):
    t = code.t
    return [k for k in code.words if t[k][1] in OPENERS and word(t, k - 1) != "fn" and not mark(t, k - 1, ".")]


RULES = {"files": of_files, "starts": of_starts, "archives": of_archives, "openers": of_openers}


def places(text):
    """{rule: the lines where it finds something} for the text of one file."""
    if not MAYBE.search(text): return {}
    code = Code(shipped(tokens(text))); lines = [m.start() for m in re.finditer("\n", text)]
    return {rule: found for rule, look in RULES.items() if (found := sorted(bisect.bisect_left(lines, code.t[k][2]) + 1 for k in look(code)))}


# ---- the register ----

def read_register(text):
    """{(rule, file): (number, reason or None)}, or a sentence that says which line cannot be read."""
    rows, last = {}, None
    for n, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"): continue
        m = re.fullmatch(r"(\w+) ([1-9]\d*) (\S+\.rs)(?: \| (\S.*))?", line)
        if not m or m[1] not in RULES: return f"{REGISTER}:{n}: a line is `RULE NUMBER FILE` or `RULE NUMBER FILE | REASON`: {line}"
        key = (list(RULES).index(m[1]), m[3])
        if last is not None and key <= last: return f"{REGISTER}:{n}: the lines stand in the order of the rules and of the alphabet, each once: {line}"
        rows[(m[1], m[3])] = (int(m[2]), m[4]); last = key
    return rows


def line_of(rule, number, name, reason): return f"{rule} {number} {name}" + (f" | {reason}" if reason else "")


def judge(rows, found, texts):
    """The sentences about places that are too many, and about numbers that are too high."""
    more, fewer = [], []
    for (rule, name), lines in sorted(found.items()):
        allowed = rows.get((rule, name), (0, None))[0]
        if len(lines) > allowed:
            source = texts[name].splitlines()
            more.append(f"{rule}: {name} has {len(lines)} places, and the register allows {allowed}:" + "".join(f"\n    line {n}: {source[n - 1].strip()[:140]}" for n in lines[:40]))
    for (rule, name), (allowed, _) in rows.items():
        now = len(found.get((rule, name), ()))
        if now < allowed: fewer.append(f"{rule}: {name}: the register says {allowed}, and {now} are left")
    return more, fewer


# ---- which old form a new function replaces ----

def as_written(t):
    """The tokens as one text without spaces that mean nothing: `fs :: copy( a )` and `fs::copy(a)` are the same."""
    out = []
    for k, (kind, text, _) in enumerate(t):
        if out and kind == "i" and t[k - 1][0] == "i": out.append(" ")
        out.append('"' + text + '"' if kind == "s" else text)
    return "".join(out)


def public_functions(text):
    """The names of the functions that other crates can call: `Foreign::copy_to`, or `path_of` for one that stands alone."""
    t = shipped(tokens(text)); out, depth, blocks = [], 0, []
    for k in range(len(t)):
        if mark(t, k, "{"): depth += 1
        elif mark(t, k, "}"):
            depth -= 1
            if blocks and blocks[-1][0] > depth: blocks.pop()
        elif word(t, k) == "impl" and (k == 0 or not mark(t, k - 1, "&") and not mark(t, k - 1, "(") and not mark(t, k - 1, ":") and word(t, k - 1) != "dyn") and (k == 0 or mark(t, k - 1, "}") or mark(t, k - 1, ";") or mark(t, k - 1, "]") or mark(t, k - 1, "{") or word(t, k - 1) == "unsafe"):
            end = k + 1; angle = 0; name = None; is_trait = False
            while end < len(t) and not (mark(t, end, "{") and angle <= 0) and not mark(t, end, ";"):
                if mark(t, end, "<"): angle += 1
                elif mark(t, end, ">") and not mark(t, end - 1, "-"): angle -= 1
                elif angle <= 0 and word(t, end) == "for": is_trait = True
                elif angle <= 0 and word(t, end) == "where": break
                elif angle <= 0 and word(t, end): name = word(t, end)
                end += 1
            blocks.append((depth + 1, None if is_trait else name))
        elif word(t, k) == "fn" and word(t, k + 1):
            back = k - 1
            while word(t, back) in ("const", "async", "unsafe", "extern") or 0 <= back < len(t) and t[back][0] == "s": back -= 1
            if word(t, back) != "pub": continue
            of = next((name for at, name in reversed(blocks) if at == depth), "")
            if of is not None: out.append(f"{of}::{word(t, k + 1)}" if of else word(t, k + 1))
    return out


def judge_successors(given, names, texts):
    """The sentences about new functions of a home without an answer, and about answers that are not true."""
    wrong, there = [], {}
    for name in sorted(names):
        if any(name.startswith(home) for homes, _ in HOMES.values() for home in homes):
            there[name] = set(public_functions(texts[name]))
    before = {(name, function) for name, functions in given.get("before", {}).items() for function in functions}
    answers = {}
    for row in given.get("function", []):
        key = tuple(row.get("is", "").split(" ", 1)) if " " in row.get("is", "") else None
        if key is None or key[1] not in there.get(key[0], ()): wrong.append(f"{SUCCESSORS}: `is` names a file and a public function in it: {row.get('is')}"); continue
        answers[key] = row
        if ("replaces" in row) == ("replaces_none" in row): wrong.append(f"{SUCCESSORS}: {row['is']}: either `replaces` with the old form, or `replaces_none` with the reason"); continue
        if "replaces_none" in row: continue
        old, within, left = as_written(tokens(row["replaces"])), row.get("within", []), row.get("left")
        if not old or not within or not isinstance(left, int): wrong.append(f"{SUCCESSORS}: {row['is']}: `replaces` needs `within`, a list of folders, and `left`, a number"); continue
        read = [name for name in names if any(name.startswith(folder) for folder in within)]
        for folder in within:
            if not any(name.startswith(folder) for name in read): wrong.append(f"{SUCCESSORS}: {row['is']}: no file is below {folder}")
        first = re.compile(re.escape(next(x[1] for x in tokens(row["replaces"]) if x[0] != "p")))
        now = {name: n for name in read if first.search(texts[name]) and (n := as_written(shipped(tokens(texts[name]))).count(old))}
        if sum(now.values()) != left:
            wrong.append(f"{SUCCESSORS}: {row['is']} replaces `{row['replaces']}`: `left` says {left}, and {sum(now.values())} are there: " + ", ".join(f"{name} {n}" for name, n in sorted(now.items())))
        elif left and not re.fullmatch(r"N\d+(, N\d+)*", row.get("ledger", "")):
            wrong.append(f"{SUCCESSORS}: {row['is']} replaces `{row['replaces']}`, and {left} places are left. Change them in this landing, or name the row of the ledger that does: ledger = \"N1\"")
    for name, functions in there.items():
        for function in sorted(functions):
            if (name, function) not in before and (name, function) not in answers:
                wrong.append(f"{SUCCESSORS}: {name} {function} is new and has no line. Which old form does it replace, and how many places are left?")
    return wrong


# ---- the cases of its own ----

CASES = [  # (the text of a file, what each rule finds in it): a rule that finds nothing must not pass for a clean tree
    ("use std::fs;\nfs::read(p);\nstd::fs::write(p, b);\nlet a = names.map(fs::metadata);", {"files": [2, 3, 4]}),
    ("use std::{fs::{self as disk, File as Open, read}, io};\ndisk::copy(a, b);\nOpen::open(p);\nread(p);\nx.read(p);", {"files": [2, 3, 4]}),
    ("use std::fs::*;", {"files": [1]}),
    ("use tokio::fs::OpenOptions;\nOpenOptions::new().read(true);\nstd::fs::File::create(p);\nFile::open(p);\nfs::DirBuilder::new();", {"files": [2, 3, 4, 5]}),
    ("p.canonicalize(); p.read_dir();\np.read_link();\nfolder.read_link(name);", {"files": [1, 1, 2]}),
    ("unsafe { libc::rename(a, b) };\nlet h = unsafe { CreateFileW(p) };", {"files": [1, 2]}),
    ("use crate::fs;\nfs::read(p);\nmod other { }\ncrate::fs::read(p);", {}),
    ("use zip::File;\nFile::open(p);\nstruct OpenOptions;\nOpenOptions::new();", {}),
    ("use std::fs::File;\nlet file = File::from(handle);\nlet file = unsafe { File::from_raw_fd(3) };\nfn f(file: &File, all: fs::Metadata) {}", {}),
    ("// fs::read(p)\n/* fs::read(p) /* fs::read(p) */ */ let a = \"fs::read(p)\"; let b = r#\"fs::read(\"p\")\"#; let c = '\"'; let d: &'a str = x;", {}),
    ("#[cfg(test)]\nmod tests { fn a() { std::fs::read(p); } }\n#[test]\nfn b() { std::fs::read(p); }\n#[cfg(all(unix, test))]\nuse x;\n#[tokio::test]\nasync fn c() { std::fs::read(p); }\nfn d() { std::fs::read(p); }", {"files": [9]}),
    ("#[cfg(not(test))]\nfn a() { std::fs::read(p); }\n#[cfg(any(test, feature = \"testing\"))]\nfn b() { std::fs::read(p); }", {"files": [2, 4]}),
    ("#![cfg(test)]\nfn a() { std::fs::read(p); }", {}),
    ("std::process::Command::new(\"git\").output();\nuse std::process::{Child, Command};\nCommand::new(program);", {"starts": [1, 3]}),
    ("use std::process::Command as Process;\nProcess::new(\"git\");", {"starts": [2]}),
    ("use std::{io, process::{Command as Process, Stdio}};\nProcess::new(\"git\");\nnames.map(Process::new);", {"starts": [2, 3]}),
    ("use tokio::process::Command; Command::new(\"git\")", {"starts": [1]}),
    ("use crate::keys::Command as Key;\nuse std::process::Command as Process;\nProcess::new(\"git\");", {"starts": [3]}),
    ("use std::process::Command;\nfn on(key: crate::keys::Command) {}\nCommand::new(\"git\");", {"starts": [3]}),
    ("unsafe { libc::execv(path, words) };\nunsafe { CreateProcessW(name) };", {"starts": [1, 2]}),
    ("use clap::{Arg, Command}; Command::new(\"azctl\"); clap::Command::new(\"azctl\");", {}),
    ("enum Command { New } Command::new()", {}),
    ("use crate::command_bar::{Args, Command as Row}; Row::new(\"Save\")", {}),
    ("Run::new(Program::on_path(\"git\"), words, env, time); let popen = 1; let text = \"execv(\";", {}),
    ("let mut all = tar::Archive::new(read);\nall.unpack(folder);\nentry.unpack_in(folder);", {"archives": [1, 2, 3]}),
    ("use zip::ZipArchive;\nlet all = ZipArchive::new(read);\nlet all = zip::ZipArchive::new(read);", {"archives": [2, 3]}),
    ("let archive = Archive::new(title); picture.unpack(room);", {}),
    ("use libc::O_NOFOLLOW;\nlet how = libc::O_RDONLY | libc::O_NOFOLLOW;\nunsafe { libc::openat(folder, name, how) };", {"openers": [2, 3]}),
    ("options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);\nfn openat() {}\nfolder.openat(name);", {"openers": [1]}),
]


def self_test():
    bad = [f"{text!r}\n  wanted {want}, found {got}" for text, want in CASES if (got := places(text)) != want]
    bad += [f"{rule}: no case finds it" for rule in RULES if not any(rule in want for _, want in CASES)]
    texts = {"a/src/lib.rs": "mod x;\n#[cfg(test)]\nmod y;\n#[cfg(test)]\n#[path = \"z_test.rs\"]\nmod tests;\n#[cfg(test)]\nmod both;\nmod both;\n", "a/src/x.rs": "", "a/src/y/mod.rs": "mod under;",
             "a/src/y/under.rs": "", "a/src/z_test.rs": "", "a/src/looks_like_a_test.rs": "", "a/src/both.rs": "", "a/tests/all.rs": "", "a/tests/child/main.rs": ""}
    want = {"a/src/y/mod.rs", "a/src/y/under.rs", "a/src/z_test.rs", "a/tests/all.rs", "a/tests/child/main.rs"}
    declared = {name: modules(name, text) for name, text in texts.items()}
    if (got := test_files(texts, {"a"}, declared)) != want: bad.append(f"the files of tests: wanted {sorted(want)}, found {sorted(got)}")
    if read_register("files 2 a.rs\nfiles 1 b.rs | ours\nstarts 1 a.rs\n") != {("files", "a.rs"): (2, None), ("files", "b.rs"): (1, "ours"), ("starts", "a.rs"): (1, None)}: bad.append("the register is read wrongly")
    bad += [f"the register takes {text!r}" for text in ("files a.rs", "files 0 a.rs", "other 1 a.rs", "files 1 a.rs |", "files 1 b.rs\nfiles 1 a.rs", "files 1 a.rs\nfiles 1 a.rs", "starts 1 a.rs\nfiles 1 a.rs") if not isinstance(read_register(text), str)]
    rows, text = {("files", "a.rs"): (2, None)}, {"a.rs": "one\ntwo\nthree\n", "new.rs": "one\n"}
    if judge(rows, {("files", "a.rs"): [1, 2]}, text) != ([], []): bad.append("the right number is refused")
    if [len(x) for x in judge(rows, {("files", "a.rs"): [1, 2, 3], ("files", "new.rs"): [1]}, text)] != [2, 0]: bad.append("a place more passes")
    if [len(x) for x in judge(rows, {("files", "a.rs"): [1]}, text)] != [0, 1] or [len(x) for x in judge(rows, {}, text)] != [0, 1]: bad.append("a number that is too high passes")
    home = "libs/beneath/src/new.rs"
    of = {home: "pub struct F; impl F { pub fn copy_below(&self) {} fn own(&self) {} pub(crate) fn ours() {} } impl Drop for F { fn drop(&mut self) {} } pub const fn alone() {}", "libs/a/src/x.rs": "use std::fs;\nfn a() { fs::copy( a, b); } // fs::copy(\n"}
    if public_functions(of[home]) != ["F::copy_below", "alone"]: bad.append(f"the public functions: {public_functions(of[home])}")
    line = {"is": f"{home} F::copy_below", "replaces": "fs::copy(", "within": ["libs/a/"], "left": 1, "ledger": "N1"}
    known = {"before": {home: ["alone"]}}
    for change, want in (({}, 0), ({"ledger": ""}, 1), ({"left": 0}, 1), ({"within": ["libs/none/"]}, 2), ({"replaces_none": "x"}, 1), ({"is": f"{home} F::own"}, 2)):
        if len(got := judge_successors({**known, "function": [{**line, **change}]}, of, of)) != want: bad.append(f"successors with {change}: wanted {want} sentences, found {got}")
    if len(judge_successors(known, of, of)) != 1: bad.append("a new function without a line passes")
    if bad: print("homes_gate: its own case is wrong:\n" + "\n".join(bad), file=sys.stderr); sys.exit(3)


# ---- the tree ----

def cannot(why): print(f"homes_gate: cannot judge: {why}", file=sys.stderr); sys.exit(3)


class Texts(dict):
    """The text of each file, read when somebody asks for it."""
    def __missing__(self, name): self[name] = text = (ROOT / name).read_text(encoding="utf-8", errors="replace"); return text


def look_at(name):
    text = (ROOT / name).read_text(encoding="utf-8", errors="replace")
    return modules(name, text), places(text)


def look_through():
    """The names of the files that are read, those of them that only tests need, the crates, and {(rule, file): lines}."""
    run = subprocess.run(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "*.rs", "*Cargo.toml"], cwd=ROOT, capture_output=True)
    if run.returncode: cannot(run.stderr.decode(errors="replace").strip())
    names = sorted({name for name in run.stdout.decode().split("\0") if name and not name.startswith(tuple(folder for folder, _ in LEFT_OUT))})
    names = [name for name in names if (ROOT / name).is_file() and not (ROOT / name).is_symlink()]  # one that is deleted here is still in the index
    packages, names = {P.dirname(name) for name in names if P.basename(name) == "Cargo.toml"}, [name for name in names if name.endswith(".rs")]
    if len(names) < 1000: cannot(f"only {len(names)} files were found; is {ROOT} the top of the repository?")
    to_read = [name for name in names if not in_a_test_folder(name, packages)]
    with concurrent.futures.ProcessPoolExecutor() as pool: results = dict(zip(to_read, pool.map(look_at, to_read, chunksize=24)))
    tests = test_files(names, packages, {name: declared for name, (declared, _) in results.items()})
    found = {(rule, name): lines for name, (_, rules) in results.items() if name not in tests for rule, lines in rules.items() if not name.startswith(HOMES[rule][0] or ("\0",))}
    return [name for name in names if name not in tests], packages, found


def crate_of(name, packages):
    folder = P.dirname(name)
    while folder and folder not in packages: folder = P.dirname(folder)
    return folder or P.dirname(name)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    what = ap.add_mutually_exclusive_group()
    what.add_argument("--places", metavar="F"); what.add_argument("--folders", action="store_true"); what.add_argument("--write", action="store_true")
    a = ap.parse_args(); self_test()
    names, packages, found = look_through(); texts = Texts()
    for rule in RULES:
        if not any(of == rule for of, _ in found): cannot(f"the rule {rule} finds no place in the whole tree")
    if a.places is not None:
        for (rule, name), lines in sorted(found.items()):
            if name.startswith(a.places):
                source = texts[name].splitlines()
                for n in lines: print(f"{rule}: {name}:{n}: {source[n - 1].strip()[:160]}")
        return
    if a.folders:
        sums = {}
        for (rule, name), lines in found.items(): sums.setdefault(crate_of(name, packages), dict.fromkeys(RULES, 0))[rule] += len(lines)
        print(f"{'':44}" + "".join(f"{rule:>10}" for rule in RULES))
        for crate, numbers in sorted(sums.items(), key=lambda x: (-sum(x[1].values()), x[0])): print(f"{crate:44}" + "".join(f"{numbers[rule]:>10}" for rule in RULES))
        print(f"{'all':44}" + "".join(f"{sum(numbers[rule] for numbers in sums.values()):>10}" for rule in RULES)); return
    text = (ROOT / REGISTER).read_text(encoding="utf-8"); rows = read_register(text)
    if isinstance(rows, str): cannot(rows)
    more, fewer = judge(rows, found, texts)
    if a.write:
        kept = []
        for line in text.splitlines():
            row = None if not line.strip() or line.startswith("#") else read_register(line)
            if row is None: kept.append(line); continue
            ((rule, name), (number, reason)), = row.items()
            now = min(number, len(found.get((rule, name), ())))
            if now: kept.append(line_of(rule, now, name, reason))
        (ROOT / REGISTER).write_text("\n".join(kept) + "\n", encoding="utf-8")
        print(f"homes_gate: {len(fewer)} lines of {REGISTER} have a lower number or are gone"); fewer = []
    wrong = judge_successors(tomllib.loads((ROOT / SUCCESSORS).read_text(encoding="utf-8")), names, texts)
    for line in more: print(line)
    for rule in RULES:
        if any(line.startswith(f"{rule}:") for line in more): print(f"  {rule}: {HOMES[rule][1]}.")
    for line in fewer: print(line)
    if fewer: print("  That is good. Write the lower number down: python3 scripts/ci/homes_gate.py --write")
    for line in wrong: print(line)
    if more or fewer or wrong: print(f"homes_gate: {len(more)} files with a place too many, {len(fewer)} numbers too high, {len(wrong)} answers missing or wrong"); sys.exit(1)
    for rule in RULES:
        of = [(number, reason) for (which, _), (number, reason) in rows.items() if which == rule]
        print(f"homes_gate: {rule}: {sum(n for n, _ in of)} places in {len(of)} files, {sum(n for n, reason in of if reason is None)} of them without a reason to stay")
    print(f"homes_gate: no new place; {len(names)} files read")


if __name__ == "__main__": main()
