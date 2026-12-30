#!/usr/bin/env python3
"""On Linux all users of a computer share the folder for temporary files. A program that looks there for a name that can be guessed, such as
`/tmp/az-lift-cache`, takes what another user has put there first. This gate finds shipped Rust code that names a file in that folder itself, and
the scripts of this repository (.sh, .py) that do.

  python3 scripts/ci/temp_names_gate.py            judges the files as they are here
  python3 scripts/ci/temp_names_gate.py --places   prints every place, also those of the list

The functions that make a safe folder: `own_folder::cache` and `NewFolder` in azul-layout, `Scratch` in azlin-storage, `tempfile` in azctl; in a
script `mktemp -d` or `tempfile.TemporaryDirectory()`.
A place that is right stands with its reason in temp_names_left.txt: `files | rule | words or * | reason`. The words are a part of the place's
own line or of the two lines after it. A row that fits no place makes the gate red, so the list ends when the last place is fixed.

Ends: 0 nothing found, 1 places found or a row too many, 3 it could not judge (no files, or a rule that finds nothing). 3 is not green.
"""
import argparse, ast, fnmatch, pathlib, re, subprocess, sys

from git_gate import code_of

ROOT = pathlib.Path(__file__).resolve().parents[2]
LEFT = "scripts/ci/temp_names_left.txt"
RULES = {
    "name-in-temp": "a name in the shared folder: take `NewFolder::in_temp`, `own_folder::cache` or `Scratch`",
    "asks-for-temp": "code that asks where the shared folder is: take one of the functions that make a safe folder in it",
    "tmp-path": "a path in /tmp, /var/tmp or /dev/shm",
    "script-name": "a script with a fixed name in the shared folder: take `mktemp -d` or `tempfile.TemporaryDirectory()`",
}
JOIN = re.compile(r"\btemp_dir\s*(?:\(\s*\))?\s*\.\s*(?:join|push)\b")
ASK = re.compile(r"\benv\s*::\s*(?:\{[^}]*\b)?temp_dir\b|\bfile\s*::\s*temp_dir\b|\bget_temp_dir\b|(?<![\w.:])temp_dir\s*\(\s*\)")
PATH = re.compile(r"(?<![\w.}/])/(?:tmp|var/tmp|dev/shm)\b")
IN_SCRIPT = re.compile(r"(?<![\w.}/-])/(?:var/)?tmp/(?!\S*XXX)[\w.$*-]|\$\{TMPDIR:-/tmp\}/(?!\S*XXX)")
MADE_THERE = re.compile(r"\bTMPDIR\b|\bgettempdir\b")
TEST_TOO = re.compile(r"#\[cfg\(all\(test\b[^\]\n]*\]")
# tests, and programs that nobody but a developer of this repository starts
NOT_SHIPPED = re.compile(r"_tests?\.rs$|(^|/)tests?(\.rs$|/)|(^|/)(benches|examples|testdata|testing|testbeds|fuzz)(/|\.rs$)|/(testutil|testdir)\.rs$|^doc/|^libs/(azci/regress|azci-tools|srcgate|workspace-testbeds)/")

# a test names such a path as an example, and the cases of this gate stand in it
TEST_SCRIPT = re.compile(r"(^|/)test_[^/]*\.py$|_test\.(py|sh)$|^scripts/ci/temp_names_gate\.py$")

CASES = [
    ('let d = std::env::temp_dir().join("az-cache");', ["name-in-temp"]),
    ('let d = std::env::temp_dir()\n    .join(format!("x-{}", pid));', ["name-in-temp"]),
    ('let d = settings.temp_dir.join("az-cache");', ["name-in-temp"]),
    ('let mut d = temp_dir(); d.push("x");', ["asks-for-temp"]),
    ("let d = home.unwrap_or_else(std::env::temp_dir);", ["asks-for-temp"]),
    ("use std::env::{temp_dir, var};", ["asks-for-temp"]),
    ("let d = FilePath::get_temp_dir();", ["asks-for-temp"]),
    ('let d = home.unwrap_or("/tmp");', ["tmp-path"]),
    ('let d = PathBuf::from("/tmp/azul/x");', ["tmp-path"]),
    ('run("cp a /var/tmp/b");', ["tmp-path"]),
    ('let d = "/data/local/tmp/x"; let r = "refs/tmp/"; // /tmp/x', []),
    ('#[cfg(test)]\nmod t { fn a() { let d = std::env::temp_dir().join("x"); } }', []),
    ('#[cfg(all(test, feature = "std"))]\nmod t { fn a() { b("/tmp/x"); } }\nfn c() { b("/tmp/y"); }', ["tmp-path"]),
    ('let d = NewFolder::in_temp("azul-x-")?; let s = scratch.temp_dir();', []),
]

SCRIPT_CASES = [
    ("a.sh", "cargo clippy > /tmp/clippy.log 2>&1", 1),
    ("a.sh", 'fetch "$url" "$sum" /tmp/llvm-snapshot.gpg.key && sudo cp /tmp/llvm-snapshot.gpg.key /etc/apt/keyrings/x.asc', 1),
    ("a.sh", 'LOCK="${TMPDIR:-/tmp}/azul-e2e.lock"', 1),
    ("a.sh", '# writes /tmp/x\nW="$(mktemp -d "${TMPDIR:-/tmp}/azul.XXXXXX")"; ls /data/local/tmp/x "$W/tmp/y"; mktemp -d /tmp/x.XXXX', 0),
    ("a.py", '"""Usage: a.py --out /tmp/shots"""\nOUT = "/tmp/azshot.png"', 1),
    ("a.py", 'd = os.path.join(os.environ.get("TMPDIR", "/tmp"), "remote-sh-cache")', 1),
    ("a.py", 'd = os.path.join(tempfile.gettempdir(), "x")\nwith tempfile.TemporaryDirectory() as t: os.path.join(t, "x")', 1),
]


def places(text):
    """(rule, line) of every place in the code of a file, without its comments and tests."""
    code, out = code_of(TEST_TOO.sub(lambda m: "#[cfg(test)]".ljust(len(m[0])), text)), []
    joined = [m.span() for m in JOIN.finditer(code)]
    out += [("name-in-temp", a) for a, _ in joined]
    out += [("asks-for-temp", m.start()) for m in ASK.finditer(code) if not any(a < m.end() and m.start() < b for a, b in joined)]
    out += [("tmp-path", m.start()) for m in PATH.finditer(code)]
    return sorted({(code.count("\n", 0, at) + 1, rule) for rule, at in out})


def script_places(name, text):
    """The same for a script: its lines without the comments, and of a Python file the texts that are no documentation."""
    if not name.endswith(".py"):
        return [(n, "script-name") for n, line in enumerate(text.splitlines(), 1) if not line.lstrip().startswith("#") and IN_SCRIPT.search(line)]
    tree = ast.parse(text)
    told = {id(node.body[0].value) for node in ast.walk(tree) if isinstance(node, (ast.Module, ast.FunctionDef, ast.ClassDef)) and node.body and isinstance(node.body[0], ast.Expr)}
    out = {node.lineno for node in ast.walk(tree) if isinstance(node, ast.Constant) and isinstance(node.value, str) and id(node) not in told and IN_SCRIPT.search(node.value)}
    # os.path.join(os.environ.get("TMPDIR", "/tmp"), "a-name") and os.path.join(tempfile.gettempdir(), "a-name")
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and getattr(node.func, "attr", "") == "join" and node.args and MADE_THERE.search(ast.unparse(node.args[0])): out.add(node.lineno)
    return sorted((n, "script-name") for n in out)


def left_out(text):
    rows = []
    for n, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"): continue
        parts = [p.strip() for p in line.split(" | ")]
        if len(parts) != 4 or parts[1] not in RULES or not parts[2] or len(parts[3].split()) < 3: raise ValueError(f"line {n} is not `files | rule | words or * | reason`")
        rows.append(tuple(parts[:3]))
    return rows


def judge(files, rows):
    """The places that no row names, and the rows that name no place."""
    fresh, used = [], set()
    for name, text in files:
        lines = text.splitlines()
        for n, rule in places(text) if name.endswith(".rs") else script_places(name, text):
            near = "\n".join(lines[n - 1: n + 2])
            fits = [r for r in rows if r[1] == rule and fnmatch.fnmatchcase(name, r[0]) and (r[2] == "*" or r[2] in near)]
            used.update(fits)
            if not fits: fresh.append((name, n, rule, lines[n - 1].strip()))
    return fresh, [r for r in rows if r not in used]


def self_test():
    wrong = [f"{text!r}: wanted {want}, found {got}" for text, want in CASES if (got := [r for _, r in places(text)]) != want]
    for name, text, want in SCRIPT_CASES:
        if (got := len(script_places(name, text))) != want: wrong.append(f"{name}: {text!r}: wanted {want}, found {got}")
    if {r for _, want in CASES for r in want} != set(RULES) - {"script-name"}: wrong.append("a rule has no case")
    rows = left_out('# a comment\na/*.rs | tmp-path | "/tmp/box | it is inside of the box\na/*.rs | tmp-path | gone | it was here before\n')
    if judge([("a/b.rs", 'x("/tmp/box");\n\n\ny("/tmp/other");')], rows) != ([("a/b.rs", 4, "tmp-path", 'y("/tmp/other");')], [rows[1]]): wrong.append("the list lets the wrong places through")
    try: left_out("*.rs | tmp-path | * | no reason\n"); wrong.append("a row without a reason is taken")
    except ValueError: pass
    for w in wrong: print(f"temp_names_gate: its own case is wrong: {w}", file=sys.stderr)
    if wrong: sys.exit(3)


def git(*words, given=None):
    r = subprocess.run(["git", "-C", str(ROOT), *words], input=given, stdin=subprocess.DEVNULL if given is None else None, capture_output=True, timeout=300)
    if r.returncode: print(f"temp_names_gate: cannot judge: git {words[0]}: {r.stderr.decode(errors='replace').strip()[:300]}", file=sys.stderr); sys.exit(3)
    return r.stdout


def files():
    """Name and text of every shipped Rust file and every script that git knows; what is not checked out here is read from the commit."""
    names = [n for n in git("ls-files", "-z", "--", "*.rs").decode().split("\0") if n and not NOT_SHIPPED.search(n)]
    names += [n for n in git("ls-files", "-z", "--", "*.sh", "*.py").decode().split("\0") if n and not TEST_SCRIPT.search(n)]
    texts, away = {}, []
    for n in names:
        try: texts[n] = (ROOT / n).read_text(errors="replace")
        except FileNotFoundError: away.append(n)
    data, at = git("cat-file", "--batch", given="".join(f"HEAD:{n}\n" for n in away).encode()) if away else b"", 0
    for n in away:
        end = data.index(b"\n", at); head = data[at: end].split(); at = end + 1
        if head[-1] == b"missing": continue          # added and taken away again before a commit
        size = int(head[-1]); texts[n] = data[at: at + size].decode(errors="replace"); at += size + 1
    return [(n, t) for n, t in texts.items() if "temp_dir" in t or "/tmp" in t or "/dev/shm" in t or "gettempdir" in t]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--places", action="store_true")
    a = ap.parse_args(); self_test()
    all_files = files()
    if not all_files: print("temp_names_gate: cannot judge: there is no Rust file and no script here", file=sys.stderr); sys.exit(3)
    try: rows = [] if a.places else left_out((ROOT / LEFT).read_text())
    except (OSError, ValueError) as e: print(f"temp_names_gate: cannot judge: {LEFT}: {e}", file=sys.stderr); sys.exit(3)
    fresh, idle = judge(all_files, rows)
    for name, n, rule, line in fresh: print(f"{name}:{n}: {rule}: {line[:150]}")
    if a.places: print(f"temp_names_gate: {len(fresh)} places"); return
    for rule in sorted({f[2] for f in fresh}): print(f"  {rule}: {RULES[rule]}")
    for row in idle: print(f"{LEFT}: `{' | '.join(row)}` fits no place any more: take it out")
    if fresh or idle: sys.exit(1)
    print(f"temp_names_gate: {len(all_files)} files name the shared folder, each place has its reason")


if __name__ == "__main__": main()
