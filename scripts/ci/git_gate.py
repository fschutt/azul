#!/usr/bin/env python3
"""azci starts git in one place, `libs/azci/src/git.rs`: a git started anywhere else would obey the settings of a repository of somebody else.

  python3 scripts/ci/git_gate.py            judges the files as they are here
  python3 scripts/ci/git_gate.py --places   prints every place that has a git started, with the function of git.rs that it uses

A place that is right says why, on its line or the line above:   // git: the name of a tool and not a program that starts

Ends: 0 nothing found, 1 places found (each is printed), 3 it could not judge (no files, or a rule that finds nothing). 3 is not green.
"""
import argparse, pathlib, re, sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
SOURCE = "libs/azci/src"
HOME = "git.rs"
RULES = {
    "starts-git": "a git that is started outside of git.rs: take `Repository::at`, `git::own` or another function of git.rs",
    "git-in-shell": "a shell that starts git: git.rs has `held` for the one use of it",
    "looks-into-submodules": "git starts another git in each submodule, with the settings there: add `NOT_IN_SUBMODULES` or `FETCH` of git.rs",
    "gh-in-the-folder": "gh asks git in the folder it is started in, with the settings there: give it another one with `current_dir`",
    "word-git": "the word git where it can be the name of a program that starts: a list, a field, an argument, the value of a match or an if",
    "second-start": "git.rs starts git at one place, in the function `started`",
}
REASON = re.compile(r"// git: \S+(?: \S+){2,}")
# calls that get a word and start nothing
WORDS = r"contains|join|words|starts_with|ends_with|strip_prefix|strip_suffix|eq|eq_ignore_ascii_case|insert|get|field|key|format|folder_of"
TESTS = re.compile(r"_tests?\.rs$|(^|/)tests?(\.rs$|/)")


def code_of(text):
    """The text without comments and tests; every line keeps its number, and strings stay."""
    out, i, n = list(text), 0, len(text)
    def wipe(a, b):
        for k in range(a, min(b, n)):
            if out[k] != "\n": out[k] = " "
    while i < n:
        if text.startswith("//", i):
            e = text.find("\n", i); e = n if e < 0 else e; wipe(i, e); i = e
        elif text.startswith("/*", i):
            depth, e = 1, i + 2
            while e < n and depth:
                if text.startswith("/*", e): depth += 1; e += 2
                elif text.startswith("*/", e): depth -= 1; e += 2
                else: e += 1
            wipe(i, e); i = e
        elif text[i] in "rb" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")) and (m := re.compile(r'b?r(#*)"').match(text, i)):
            e = text.find('"' + m[1], m.end()); i = n if e < 0 else e + 1 + len(m[1])
        elif text[i] == '"':
            e = i + 1
            while e < n and text[e] != '"': e += 2 if text[e] == "\\" else 1
            i = e + 1
        elif text[i] == "'" and (m := re.compile(r"'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])'").match(text, i)): i = m.end()
        else: i += 1
    code = "".join(out)
    for m in reversed(list(re.finditer(r"#\[(?:cfg\(test\)|test)\]", code))):
        e = m.end()
        while e < n and code[e] not in "{;": e += 1
        if e < n and code[e] == "{":
            depth = 0
            while e < n:
                depth += (code[e] == "{") - (code[e] == "}"); e += 1
                if not depth: break
        code = code[: m.start()] + re.sub(r"[^\n]", " ", code[m.start(): e]) + code[e:]
    return code


def found(name, text):
    """(rule, line) of every place of a file without a reason."""
    code, lines, out = code_of(text), text.splitlines(), []
    def hit(rule, at):
        n = code.count("\n", 0, at) + 1
        above = lines[n - 2].strip() if n > 1 else ""
        if not (REASON.search(lines[n - 1]) or (above.startswith("//") and REASON.search(above))): out.append((rule, n))
    git = r'"(?:[^"\s]*/)?git(?:\.exe)?"'
    spans = [m.span() for m in re.finditer(r"\b(?!(?:" + WORDS + r")!?\s*\()\w+!?\s*\(\s*&?\s*" + git, code)]
    spans += [m.span() for m in re.finditer(r"=\s*&?" + git + r"\s*;", code)]
    starts = [first for first, _ in spans]
    if name == HOME:
        first = code.find("fn started("); end = code.find("\n}", first); end = end if end >= 0 else len(code)
        inside = [at for at in starts if first >= 0 and first < at < end]
        for at in [at for at in starts if at not in inside] + inside[1:]: hit("second-start", at)
        if not inside: out.append(("second-start", 1))
    else:
        for at in starts: hit("starts-git", at)
        for m in re.finditer(git, code):
            before, behind = code[max(0, m.start() - 80): m.start()], code[m.end(): code.find("\n", m.end())]
            # compared, a pattern of a match, or a word that is looked for
            is_value = re.search(r"=>\s*&?$", before)
            is_compared = re.search(r"[=!]=\s*&?$", before) or re.match(r"\s*(?:\||=>|\)?\s*[=!]=)|[^;{]*=>|[^\[\]]*\]\s*\.contains\(", behind) or re.search(r"\b(?:" + WORDS + r")!?\s*\(\s*&?$", before)
            if (is_value or not is_compared) and not any(first <= m.start() < end for first, end in spans): hit("word-git", m.start())
    for m in re.finditer(r'"(?:-[a-z]*c|/[cC])"(?:(?!\n\}|;)[\s\S]){0,400}?"(?:(?:[^"\\]|\\.)*?(?:[\s;&|(]|\\n))?git\s', code):
        hit("git-in-shell", m.start())
    for m in re.finditer(r'(?<![\w)\]])\[\s*(?:"-[^"]*"\s*,\s*(?:"[^"]*"|\w+)\s*,\s*)*"(?:status|diff|diff-files|diff-index|add|fetch)"\s*[,\]][^\]]*\]?', code):
        words, before = m[0], code[max(0, m.start() - 60): m.start()]
        is_git = re.search(r"(?:\bgit\w*|\bout|\bout_in|\bline|\bline_in|\bargs|\brun|\bown|\bgit_text|\bin_place|\bin_depot)\s*\(?[^;{}]*$", before)
        if is_git and "NOT_IN_SUBMODULES" not in words: hit("looks-into-submodules", m.start())
    for m in re.finditer(r'\b(?!(?:' + WORDS + r')!?\s*\()\w+!?\s*\(\s*&?\s*"(?:[^"\s]*/)?gh(?:\.exe)?"', code):
        if ".current_dir(" not in code[m.start(): m.start() + 400]: hit("gh-in-the-folder", m.start())
    return out


CASES = [  # (file, text, the rules it must find): a rule that finds nothing must not pass for a clean tree
    ("a.rs", 'fn f() { Command::new("git").arg("x"); }', ["starts-git"]),
    ("a.rs", 'fn f() { std::process::Command::new(\n    "git") }', ["starts-git"]),
    ("a.rs", 'fn f() { Command::new("/usr/bin/git"); output("git", &[]); let g = "git"; }', ["starts-git"] * 3),
    ("a.rs", 'fn f() { tools.contains("git") || a == "git" || cargo.join("git"); match x { "git" => 1, "a" | "git" => 2 } ["a", "git"].contains(&a) }', []),
    ("a.rs", 'fn f() { let l = [("git", 1)]; }', ["word-git"]),
    ("a.rs", 'fn f() { run(&["git", "status"]);\n T { program: "git" };\n let p = if a { "git" } else { "hg" };\n start(x, "git"); }', ["word-git"] * 4),
    ("a.rs", '// git: the name of a tool that a list has\nfn f() { tool("git"); }\nfn g() { tool("git"); } // Command::new("git")', ["starts-git"]),
    ("a.rs", '#[cfg(test)]\nmod t { fn f() { Command::new("git"); } }\nfn h() {}', []),
    ("a.rs", 'fn f() { let s = "a \\" // b"; Command::new("git"); }', ["starts-git"]),
    ("a.rs", 'fn f() { Command::new("sh").args(["-c", "cd x && git status"]); }', ["git-in-shell"]),
    ("a.rs", 'fn f() { Command::new("sh").arg("-c").arg("git status");\n Command::new("cmd").args(["/C", "git status"]); }', ["git-in-shell"] * 2),
    ("a.rs", 'fn f() { Command::new("bash").args(["-ec", "set -u\\ngit status"]); }', ["git-in-shell"]),
    ("a.rs", 'fn f() { let p = match x { 1 => "git", _ => "hg" }; }', ["word-git"]),
    ("a.rs", 'fn f() { repository.out(&["status", "-z"]); out(&["diff", "-z", NOT_IN_SUBMODULES]); json(&["status", "x"]); run["status"]; }', ["looks-into-submodules"]),
    ("a.rs", 'fn f() { repository.command().args(["-c", "a=b", "add", "-u"]); }', ["looks-into-submodules"]),
    ("a.rs", 'fn f() { Command::new("gh").args(x).current_dir(y); }', []),
    ("a.rs", 'fn f() { Command::new("gh").args(x); }', ["gh-in-the-folder"]),
    ("a.rs", 'fn f() { run("gh", x); tools.contains("gh"); }', ["gh-in-the-folder"]),
    ("git.rs", 'fn started(r: R) { Command::new("git") }\n', []),
    ("git.rs", 'fn started(r: R) {\n    Command::new("git");\n}\nfn own() {\n    Command::new("git");\n}\n', ["second-start"]),
    ("git.rs", 'fn own() {\n    Command::new("git");\n}\n', ["second-start"] * 2),
]


def self_test():
    bad = [(name, text, want, got) for name, text, want in CASES if sorted(got := [rule for rule, _ in found(name, text)]) != sorted(want)]
    for name, text, want, got in bad: print(f"git_gate: its own case is wrong: {name} {text!r}\n  wanted {want}, found {got}", file=sys.stderr)
    if bad or {rule for _, _, want in CASES for rule in want} != set(RULES): sys.exit(3)


def places(files):
    """Every use of a function of git.rs that opens a repository or makes a git: file, line, function, and the words for git where they stand there."""
    use = r"(?:\bgit::(?P<free>out_in|line_in|own_from|own|init|version|Nowhere::new|Source::\w+)|\bRepository::(?P<open>at|as_the_person_sees_it)|(?<=\.)(?P<reach>reach_address|reach|add_worktree|forget_worktree|set_ref|drop_ref))\s*\("
    rows = []
    for name, text in files:
        if name == HOME: continue
        code = code_of(text)
        for m in re.finditer(use, code):
            used = m["free"] or (f"Repository::{m['open']}" if m["open"] else f"Repository::{m['reach']}")
            rest = code[m.end(): code.find("\n", m.end())]
            words = re.search(r'\[((?:"[^"]*"(?:,\s*)?)+)', rest)
            rows.append((name, code.count("\n", 0, m.start()) + 1, used, words[1].replace('"', "").replace(",", "").strip()[:60] if words else ""))
    return rows


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--places", action="store_true")
    a = ap.parse_args(); self_test()
    folder = ROOT / SOURCE
    files = [(str(p.relative_to(folder)), p.read_text(encoding="utf-8")) for p in sorted(folder.rglob("*.rs")) if not TESTS.search(str(p.relative_to(folder)))]
    if not any(name == HOME for name, _ in files): print(f"git_gate: cannot judge: {SOURCE}/{HOME} is not there", file=sys.stderr); sys.exit(3)
    if a.places:
        rows = places(files)
        for name, line, used, words in rows: print(f"{SOURCE}/{name}:{line}: {used}  {words}".rstrip())
        print(f"git_gate: {len(rows)} places in {len({row[0] for row in rows})} files"); return
    bad = [(name, line, rule) for name, text in files for rule, line in found(name, text)]
    for name, line, rule in bad: print(f"{SOURCE}/{name}:{line}: {rule}")
    for rule in sorted({rule for _, _, rule in bad}): print(f"  {rule}: {RULES[rule]}")
    if bad: print(f"git_gate: {len(bad)} places. Mend them, or say why each is right: `// git: <reason>`."); sys.exit(1)
    print(f"git_gate: every git starts in {SOURCE}/{HOME}, {len(files)} files read")


if __name__ == "__main__": main()
