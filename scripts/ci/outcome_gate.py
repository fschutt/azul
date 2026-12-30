#!/usr/bin/env python3
"""No new code that drops an outcome: a failure, a part left out or an answer that never came must not look like "done".

  python3 scripts/ci/outcome_gate.py [--base REV] [--head REV]   what HEAD adds over the merge base with REV (default origin/master)
  ... --exact                                                    REV itself is the base (the CI has no older commits to look for one)
  ... --since FILE                                               the base is the commit in FILE, the last one that was green here; a green run writes HEAD into it
  python3 scripts/ci/outcome_gate.py --all                       counts every place in HEAD, by folder and rule; judges nothing

It needs git and Python, no build. In Rust it also reads the shell scripts that stand in strings, for the rule or-true.
Tests, benches and examples in Rust are read for one rule only (skipped-in-a-print). A place that moved to another file is not new.

A place that is right says why, on its line or the line above:   // drop: the receiver is gone when the window is closed
In shell, Python and workflow files, and in a script in Rust:    # drop: grep finds nothing when the list is empty

Ends: 0 nothing new, 1 new places (each is printed), 3 it could not judge (no base commit, a rule that finds nothing). 3 is not green.
"""
import argparse, ast, collections, os, re, subprocess, sys

RULES = {
    "let-underscore": "`let _ = call()` drops the result of a call: handle it, hand it on, or show it",
    "ok-dropped": "`.ok();` drops an error: handle it, hand it on, or show it",
    "err-empty": "an `Err` arm that does nothing: the caller hears that all went well",
    "default-for-error": "an unreadable or broken thing becomes an empty one: \"there is none\" and \"it cannot be read\" are two answers",
    "or-true": "`|| true` turns a failure into success: test for the one case that is allowed",
    "pipe-status": "without `set -o pipefail` the exit code is the one of the last program in the pipe",
    "except-pass": "an exception that is passed over: name the one that is allowed, show the others",
    "text-for-outcome": "a decision on the text of a result (`== \"failed\"`, `.starts_with(\"passed\")`): make it an enum; the tag of another program is read once, into an enum whose last word is \"not known\"",
    "outcome-wildcard": "`_ =>` in a match on an outcome: a new end would be taken for one of the old ones, so name them all",
    "skipped-in-a-print": "a test that prints that it was skipped and returns is green: `leave_out(Needs::.., why)` (scripts/ci/leave_out.rs), or let it fail",
    "run-unchecked": "`subprocess.run(...)` whose exit code nobody reads: check=True, or keep the result and look at it",
}
REASON = re.compile(r"(?://|#) drop: \S+(?: \S+){2,}")
READS = r"(?:read|read_to_string|read_dir|from_str|from_slice|from_reader|load|parse|output|metadata|get_text|json|text|bytes|recv|lock)"

# The words of our own outcomes. Not here: error, success, failure, which other programs and services say all day.
WORD = r"(?:passed|failed|skipped|cancelled|refused|ok|done|partly|left out|no answer|not known|never)"
# An enum that is an outcome by its name or by one of its ends. Errors are not: `_ =>` there means "any other error".
OUTCOME = re.compile(r"\b\w*(?:Outcome|Verdict|Ending|Ended|Fate|Refusal|Status)::[A-Z]|\b(?!\w*(?:Error|ErrorKind)::)[A-Z]\w*::(?:Failed|Refused|LeftOut|Skipped|NoAnswer|NotKnown|Partly|TimedOut|Cancelled|Lost)\b")


def blank(text, tests=False, strings=None):
    """Rust: comments, strings and (without `tests`) test items become spaces; every line keeps its number and length.
    `strings` takes (place of the first quote, begin, end, raw) of each string."""
    out = list(text)
    n, i = len(text), 0
    def wipe(a, b):
        for k in range(a, min(b, n)):
            if out[k] != "\n":
                out[k] = " "
    while i < n:
        c = text[i]
        if text.startswith("//", i):
            e = text.find("\n", i); e = n if e < 0 else e; wipe(i, e); i = e
        elif text.startswith("/*", i):
            d, e = 1, i + 2
            while e < n and d:
                if text.startswith("/*", e): d += 1; e += 2
                elif text.startswith("*/", e): d -= 1; e += 2
                else: e += 1
            wipe(i, e); i = e
        elif c in "rb" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")) and (m := re.compile(r'b?r(#*)"').match(text, i)):
            e = text.find('"' + m[1], m.end()); e = n if e < 0 else e + 1 + len(m[1]); wipe(m.end(), e - 1 - len(m[1])); i = e
            if strings is not None: strings.append((m.end() - 1, m.end(), e - 1 - len(m[1]), True))
        elif c == '"':
            e = i + 1
            while e < n and text[e] != '"': e += 2 if text[e] == "\\" else 1
            if strings is not None: strings.append((i, i + 1, min(e, n), False))
            wipe(i + 1, e); i = e + 1
        elif c == "'" and (m := re.compile(r"'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])'").match(text, i)):
            wipe(i + 1, m.end() - 1); i = m.end()
        else: i += 1
    code = "".join(out)
    if tests: return code
    for m in reversed(list(re.finditer(r"#\[(?:cfg\((?:test|all\(test\b[^\]]*)\)|test|bench)\]", code))):
        e = m.end()
        while e < n and code[e] not in "{;": e += 1
        if e < n and code[e] == "{":
            d = 0
            while e < n:
                d += (code[e] == "{") - (code[e] == "}"); e += 1
                if not d: break
        code = code[: m.start()] + re.sub(r"[^\n]", " ", code[m.start(): e]) + code[e:]
    return code


def arms(code, at):
    """The patterns of the match whose value begins at `at`, each with its place."""
    depth, n = 0, len(code)
    while at < n and not (code[at] == "{" and not depth):
        depth += (code[at] in "([{") - (code[at] in ")]}")
        if depth < 0 or (code[at] == ";" and not depth): return
        at += 1
    at += 1; begin, depth = at, 0
    while at < n:
        if not depth and code.startswith("=>", at):
            yield at, code[begin: at].strip()
            at += 2
            while at < n and code[at].isspace(): at += 1
            block = code[at: at + 1] == "{"
            while at < n:                                           # the arm: a block, or all up to the comma
                if not depth and (code[at] == "," or code[at] in ")]}"): break
                depth += (code[at] in "([{") - (code[at] in ")]}"); at += 1
                if block and not depth: break
            while at < n and (code[at].isspace() or code[at] == ","): at += 1
            begin = at; continue
        depth += (code[at] in "([{") - (code[at] in ")]}")
        if depth < 0: return
        at += 1


def script(text, begin, end, raw):
    """What a string holds, and for each of its lines the line of the source."""
    if raw: return text[begin: end], [text.count("\n", 0, begin) + 1 + k for k in range(text.count("\n", begin, end) + 1)]
    out, line = [], text.count("\n", 0, begin) + 1
    lines, i = [line], begin
    while i < end:
        c = text[i]
        if c == "\\" and i + 1 < end:
            c = text[i + 1]; i += 2
            if c == "\n":                                           # a line that goes on: the break and the spaces after it are not in the string
                line += 1
                while i < end and text[i].isspace(): line += text[i] == "\n"; i += 1
                if out and out[-1] == "\n": lines[-1] = line
                continue
            c = {"n": "\n", "t": "\t", "r": "\r", "0": "\0"}.get(c, c)
        else:
            i += 1; line += c == "\n"
        out.append(c)
        if c == "\n": lines.append(line)
    return "".join(out), lines


def rust(text):
    strings = []
    code = blank(text, strings=strings)
    hit = lambda rule, pattern: [(rule, code.count("\n", 0, m.start("at")) + 1) for m in re.finditer(pattern, code)]
    found = []
    # `let _ = write!(text, ..)` into a String cannot fail; `let _ = name;` only says that a name is not used.
    found += hit("let-underscore", r"(?P<at>let\s+_\s*(?::[^=;]+)?=)(?!=)(?!\s*(?:std::)?write(?:ln)?!)(?=[^;{]*[(!])")
    found += hit("ok-dropped", r"(?P<at>\.ok\(\))\s*;(?<!\?;)")
    found += hit("err-empty", r"(?P<at>\bErr\((?:_\w*|\.\.)\))\s*=>\s*(?:\{\s*\}|\(\))")
    found += hit("default-for-error", r"\b" + READS + r"(?:::<[^;{}()]*>)?\([^;{}]*?\)\s*(?:\.(?:ok|await|unwrap_or_else)\b[^;{}]*?)?(?P<at>\.unwrap_or_default\(\))")
    word_at = lambda m: text[m.end(): text.find('"', m.end())]
    found += [("text-for-outcome", code.count("\n", 0, m.start()) + 1) for m in re.finditer(r'[!=]=\s*(?:Some\(\s*)?b?"', code) if re.fullmatch(WORD + r"\W*", word_at(m))]
    found += [("text-for-outcome", code.count("\n", 0, m.start()) + 1) for m in re.finditer(r'\.(?:starts_with|contains)\(\s*&?b?"', code) if re.fullmatch(r"\W*" + WORD + r"\W*", word_at(m))]
    for m in re.finditer(r"\bmatch\b", code):
        patterns = list(arms(code, m.end()))
        if any(OUTCOME.search(re.split(r"\bif\b", p)[0]) for _, p in patterns): found += [("outcome-wildcard", code.count("\n", 0, at) + 1) for at, p in patterns if p == "_"]
    for quote, begin, end, raw in strings:
        if code[quote] != '"' or "||" not in text[begin: end]: continue      # it stands in a test, or it cannot have one
        said, lines = script(text, begin, end, raw)
        found += [(rule, lines[n - 1]) for rule, n in shell(said, whole=False)]
    kept = {line for rule, line in found if rule == "ok-dropped"}  # `let x = y.ok();` keeps the answer
    for line in kept:
        start = max(code.rfind(c, 0, pos(code, line)) for c in ";{}") if line > 1 else -1
        end = pos(code, line + 1)
        if re.search(r"(?:\blet\s+(?!_\b)[^=]+=|\breturn\b|[^=!<>]=[^=>])", code[start + 1: end]):
            found = [f for f in found if f != ("ok-dropped", line)]
    return found


def rust_tests(text, whole=True):
    """Tests: only whether one says "skipped" and returns. `whole`: the file is a test file; else only its test items."""
    code, outside = blank(text, tests=True), "" if whole else blank(text)
    return [("skipped-in-a-print", code.count("\n", 0, m.start()) + 1) for m in re.finditer(r'\be?println!\(\s*"([^"]*)"[^;]*\);\s*return\b', code)
            if re.search(r"\b(?:skip(?:s|ped|ping)?|left out|not run)\b", text[m.start(1): m.end(1)], re.I) and (whole or not outside[m.start(): m.end()].strip())]


def pos(text, line):
    p = 0
    for _ in range(line - 1):
        p = text.find("\n", p) + 1
        if not p: return len(text)
    return p


def shell(text, whole=True):
    lines, found = text.splitlines(), []
    # GitHub starts `shell: bash` with pipefail, a step without `shell:` without it; a file says it itself.
    strict = bool(re.search(r"set -[a-zA-Z]*o pipefail|set -[a-zA-Z]+ pipefail|shopt -so pipefail", text))
    for i, l in enumerate(lines, 1):
        code = re.sub(r"(^|\s)#.*", "", re.sub(r"'[^']*'", "''", l))
        if re.search(r"\|\|\s*(?:true|:)\s*(?:$|[;)&}])", code): found.append(("or-true", i))
        if whole and not strict and re.search(r"[^|]\|\s*(?:tee|tail|head|sort|grep|sed|awk|cut)\b", code) and re.match(r"\s*(?:cargo|bash|sh|\./|python3?|node|npm|npx|make|azci|timeout|xvfb-run)\b", code):
            found.append(("pipe-status", i))
    return found


def workflow(text):
    found, lines, i = [], text.splitlines(), 0
    default = bool(re.search(r"^defaults:\s*\n\s+run:\s*\n\s+shell:\s*bash", text, re.M))
    while i < len(lines):
        m = re.match(r"(\s*)(- )?run:\s*(.*)$", lines[i])
        if not m: i += 1; continue
        depth, first, body = len(m[1]) + len(m[2] or ""), i + 1, [m[3] if m[3] not in ("|", "|-", ">", ">-", "|+") else ""]
        i += 1
        while i < len(lines) and (not lines[i].strip() or len(lines[i]) - len(lines[i].lstrip()) > depth): body.append(lines[i]); i += 1
        around = "\n".join(lines[max(0, first - 12): first] + lines[i: i + 6])
        bash = default or bool(re.search(r"^\s*shell:\s*bash\s*$", around, re.M))
        found += [(r, first + n - 1) for r, n in shell("\n".join(body), whole=not bash)]
    return found


def python(text):
    try: tree = ast.parse(text)
    except SyntaxError: return []
    found = []
    for x in ast.walk(tree):
        if isinstance(x, ast.ExceptHandler) and all(isinstance(b, ast.Pass) for b in x.body):
            name = ast.unparse(x.type) if x.type else ""
            if name in ("", "Exception", "BaseException"): found.append(("except-pass", x.lineno))
        if isinstance(x, ast.Expr) and isinstance(x.value, ast.Call) and ast.unparse(x.value.func) in ("subprocess.run", "subprocess.call", "os.system"):
            if not any(k.arg == "check" and not (isinstance(k.value, ast.Constant) and not k.value.value) for k in x.value.keywords): found.append(("run-unchecked", x.lineno))
    return found


def reader(path):
    if path.endswith(".rs"):
        return rust_tests if re.search(r"(^|/)(tests?|benches|examples|fuzz|testdata)/|_tests?\.rs$|(^|/)tests?\.rs$|_tests?/", path) else lambda text: rust(text) + rust_tests(text, whole=False)
    if re.match(r"\.github/(workflows|actions)/.*\.ya?ml$", path): return workflow
    if path.endswith((".sh", ".bash")): return shell
    return python if path.endswith(".py") else None


def places(path, text):
    """(rule, line, the line's text) of every place without a reason."""
    read = reader(path)
    lines = text.splitlines()
    out = []
    for rule, n in read(text) if read else []:
        here = lines[n - 1] if n <= len(lines) else ""
        above = lines[n - 2].strip() if n > 1 else ""
        if REASON.search(here) or (above.startswith(("//", "#")) and REASON.search(above)): continue
        out.append((rule, n, " ".join(here.split())))
    return out


CASES = [  # (file, text, the rules it must find): a rule that finds nothing must not pass for a clean tree
    ("a.rs", "fn f() { let _ = send(x); }", ["let-underscore"]),
    ("a.rs", "fn f() {\n    let _ =\n        std::fs::remove_file(p);\n}", ["let-underscore"]),
    ("a.rs", "fn f() { let _ = write!(s, \"{x}\"); let _ = unused; let _guard = lock(); }", []),
    ("a.rs", "fn f() {\n    // drop: the window is closed then\n    let _ = tx.send(1);\n}", []),
    ("a.rs", "fn f() {\n    // drop: no\n    let _ = tx.send(1);\n}", ["let-underscore"]),
    ("a.rs", "fn f() { save(x).ok(); }", ["ok-dropped"]),
    ("a.rs", "fn f() { let a = save(x).ok(); b = c().ok(); }", []),
    ("a.rs", "fn f() { match g() { Ok(()) => {} Err(_) => {} } }", ["err-empty"]),
    ("a.rs", "fn f() { match g() { Ok(()) => {} Err(e) => show(e) } }", []),
    ("a.rs", "fn f() { let t = std::fs::read_to_string(p).unwrap_or_default(); }", ["default-for-error"]),
    ("a.rs", "fn f() { let l = serde_json::from_slice::<Vec<A>>(&b).ok().unwrap_or_default(); }", ["default-for-error"]),
    ("a.rs", "fn f() { let l = map.get(k).copied().unwrap_or_default(); }", []),
    ("a.rs", "#[cfg(test)]\nmod t { fn f() { let _ = g(); } }\nfn h() { k().ok(); }", ["ok-dropped"]),
    ("a.rs", "fn f() { say(\"let _ = g(); x.ok();\"); /* let _ = g(); */ let c = '\"'; let _ = g(); }", ["let-underscore"]),
    ("a_test.rs", "fn f() { let _ = g(); }", []),
    ("a.rs", "fn f() { if state == \"failed\" || said.starts_with(\"passed: \") { g(); } }", ["text-for-outcome"] * 2),
    ("a.rs", "fn f() { let a = name == \"failed-jobs\" || t.contains(\"failed to look up\") || kind != \"error\"; say(\"it is == failed\"); }", []),
    ("a.rs", "fn f() {\n    // drop: systemd's own word, read here once\n    let up = word == \"failed\";\n}", []),
    ("a.rs", "fn f() { match end { Outcome::Done(x) => { match x { _ => 1 } } Outcome::Failed => (2, 3), _ => 4 } }", ["outcome-wildcard"]),
    ("a.rs", "fn f() { match row { Row::Ready => a(|x, y| z), Row::Skipped { why, .. } if why => b, _ => c } }", ["outcome-wildcard"]),
    ("a.rs", "fn f() { match e { Error::Refused => 1, io::ErrorKind::TimedOut => 2, _ => 3 } match k { Key::Up if s == Status::Open => 1, _ => 2 } match o { Outcome::Done => 1, Outcome::Failed(_) => 2 } }", []),
    ("tests/a.rs", "#[test]\nfn t() { if no { eprintln!(\"SKIPPED: no {x}\"); return; } }", ["skipped-in-a-print"]),
    ("a.rs", "fn f() { println!(\"skipped\"); return; }\n#[test]\nfn t() { if no { println!(\"left out, no php\");\n return } }", ["skipped-in-a-print"]),
    ("a_test.rs", "fn t() { println!(\"the rest\"); return; }", []),
    ("a.rs", "static S: &str = r#\"set -e\nsystemctl stop x || true\necho \"done\"\n\"#;", ["or-true"]),
    ("a.rs", "fn f() { run(\"a=$(systemctl is-active x 2>/dev/null || true)\\n\\\n      make it || :\\n\"); }", ["or-true"] * 2),
    ("a.rs", "static S: &str = r\"\n# drop: the service may not be there yet\nsystemctl stop x || true\n\";\nfn f() {\n    // drop: the folder may hold a file of the person\n    run(\"rmdir x || true\"); }", []),
    ("a.rs", "fn f() { ask(&|| true); say(\"`|| true` hides a failure\"); } // x || true\n#[test]\nfn t() { run(\"x || true\"); }", []),
    ("a_test.rs", "fn t() { run(\"x || true\"); }", []),
    ("a.sh", "#!/bin/bash\nset -e\nmake it || true\n", ["or-true"]),
    ("a.sh", "set -e\ncargo test 2>&1 | tee out.txt\n", ["pipe-status"]),
    ("a.sh", "set -euo pipefail\ncargo test 2>&1 | tee out.txt\nls | sort\n", []),
    ("a.sh", "grep -c x f || true # drop: grep ends with 1 when it counts none\n", []),
    (".github/workflows/a.yml", "jobs:\n  a:\n    steps:\n      - name: t\n        run: |\n          cargo test | tee x\n          b || true\n", ["pipe-status", "or-true"]),
    (".github/workflows/a.yml", "jobs:\n  a:\n    steps:\n      - name: t\n        shell: bash\n        run: |\n          cargo test | tee x\n", []),
    ("a.py", "try:\n    f()\nexcept Exception:\n    pass\n", ["except-pass"]),
    ("a.py", "try:\n    f()\nexcept FileNotFoundError:\n    pass\n", []),
    ("a.py", "import subprocess\nsubprocess.run(['a'])\nsubprocess.run(['a'], check=True)\nr = subprocess.run(['a'])\n", ["run-unchecked"]),
]


def self_test():
    bad = [(f, t, want, got) for f, t, want in CASES if sorted(got := [p[0] for p in places(f, t)]) != sorted(want)]
    for f, t, want, got in bad: print(f"outcome_gate: its own case is wrong: {f} {t!r}\n  wanted {want}, found {got}", file=sys.stderr)
    if bad or {r for _, _, w in CASES for r in w} != set(RULES): sys.exit(3)


def git(*a, ok=(0,)):
    r = subprocess.run(["git", *a], capture_output=True)
    if r.returncode not in ok:
        print(f"outcome_gate: cannot judge: git {' '.join(a[:3])}: {r.stderr.decode(errors='replace').strip()[:300]}", file=sys.stderr); sys.exit(3)
    return r.stdout.decode(errors="replace")


def texts(names):
    """The text of each REV:path, None where that commit has no such file. One git process for all of them."""
    r = subprocess.run(["git", "cat-file", "--batch"], input="\n".join(names).encode() + b"\n", capture_output=True)
    if r.returncode: print(f"outcome_gate: cannot judge: git cat-file: {r.stderr.decode(errors='replace').strip()[:300]}", file=sys.stderr); sys.exit(3)
    data, at, out = r.stdout, 0, []
    for _ in names:
        end = data.index(b"\n", at); head = data[at:end].split(); at = end + 1
        if head[-1] == b"missing": out.append(None); continue
        size = int(head[-1]); out.append(data[at: at + size].decode(errors="replace")); at += size + 1
    return out


def commit_since(path):
    """The commit in the file: the last one that was judged and green in this checkout. None when there is no such file."""
    try:
        with open(path) as f: said = f.read().strip()
    except FileNotFoundError: return None
    if not re.fullmatch(r"[0-9a-f]{40,64}", said): print(f"outcome_gate: cannot judge: {path} names no commit", file=sys.stderr); sys.exit(3)
    return said


def base_since(path, head):
    """The base for --since: that commit, or where the history of HEAD left it. The first time: where HEAD left origin/master, and on master itself the commit before HEAD."""
    known = commit_since(path)
    if known is None:
        r = subprocess.run(["git", "merge-base", "origin/master", head], capture_output=True, text=True)      # fails in a checkout that knows no origin/master
        left = r.stdout.strip()
        if r.returncode == 0 and left != head:
            print(f"outcome_gate: {path} is not there yet: everything since {left[:10]} of origin/master is judged"); return left
        print(f"outcome_gate: {path} is not there yet: only the last commit is judged")
    wanted, depth = (known, 1) if known else (head, 2)
    there = subprocess.run(["git", "rev-parse", "-q", "--verify", (known or f"{head}~1") + "^{commit}"], capture_output=True).returncode == 0
    if not there: git("fetch", "-q", "--no-tags", f"--depth={depth}", "origin", wanted)
    if known is None: return git("rev-parse", f"{head}~1").strip()
    return git("merge-base", known, head, ok=(0, 1)).strip() or known      # 1: a checkout without the history between the two


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", default="origin/master"); ap.add_argument("--head", default="HEAD"); ap.add_argument("--all", action="store_true"); ap.add_argument("--exact", action="store_true"); ap.add_argument("--since")
    a = ap.parse_args(); self_test()
    head = git("rev-parse", a.head + "^{commit}").strip()
    if a.all:
        count = collections.Counter()
        paths = [p for p in git("ls-tree", "-r", "--name-only", head).splitlines() if reader(p)]; files = len(paths)
        for path, text in zip(paths, texts([f"{head}:{p}" for p in paths])):
            for rule, _, _ in places(path, text or ""): count[("/".join(path.split("/")[:2]), rule)] += 1
        for (folder, rule), n in count.most_common(60): print(f"{n:6} {folder:<28} {rule}")
        print(f"outcome_gate: {sum(count.values())} places in {files} files"); return
    base = base_since(a.since, head) if a.since else (git("rev-parse", "--verify", a.base + "^{commit}") if a.exact else git("merge-base", a.base, head)).strip()
    old, new = collections.Counter(), []
    paths = [p for p in git("diff", "--name-only", "--no-renames", "-z", base, head).split("\0") if p and reader(p)]; files = len(paths)
    was, now = texts([f"{base}:{p}" for p in paths]) if paths else [], texts([f"{head}:{p}" for p in paths]) if paths else []
    if paths and not any(now) and not any(was): print("outcome_gate: cannot judge: none of the changed files could be read", file=sys.stderr); sys.exit(3)
    for path, a_text, b_text in zip(paths, was, now):
        old.update((r, t) for r, _, t in places(path, a_text or "")); new += [(path, *p) for p in places(path, b_text or "")]
    fresh = []
    for path, rule, n, text in new:
        if old[(rule, text)] > 0: old[(rule, text)] -= 1
        else: fresh.append((path, rule, n, text))
    for path, rule, n, text in fresh: print(f"{path}:{n}: {rule}: {text[:140]}")
    for rule in sorted({f[1] for f in fresh}): print(f"  {rule}: {RULES[rule]}")
    if fresh: print(f"outcome_gate: {len(fresh)} new places in {files} changed files. Fix them, or say why each is right: `// drop: <reason>` (shell, Python: `# drop: <reason>`)."); sys.exit(1)
    if a.since:
        os.makedirs(os.path.dirname(a.since) or ".", exist_ok=True)
        with open(a.since, "w") as f: f.write(head + "\n")
    print(f"outcome_gate: nothing new in {files} changed files ({base[:10]}..{head[:10]})" if files else f"outcome_gate: no Rust, shell, Python or workflow file changed ({base[:10]}..{head[:10]})")


if __name__ == "__main__": main()
