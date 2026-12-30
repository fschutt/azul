#!/usr/bin/env python3
"""Shell scripts and workflow files: a program that waits for ever, and a check that says no although the answer is yes.

  python3 scripts/ci/shell_gate.py            judges every script and workflow file of the repository
  python3 scripts/ci/shell_gate.py --places   prints also the places that the list lets through

It reads the files as they are here, and a file that is not checked out from HEAD. A place that is right says why, on its line or the line above:
    # shell: the server of this test, it runs on this machine
Files that cannot carry the comment, and folders of tries that nobody fixes, stand in scripts/ci/shell_gate_left.txt with a reason.

Ends: 0 nothing found, 1 places found (each is printed), 3 it could not judge (no files, or a rule that finds nothing). 3 is not green.
"""
import argparse, collections, fnmatch, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
LEFT = "scripts/ci/shell_gate_left.txt"
RULES = {
    "grep-q-after-a-pipe": "`list | grep -q name` under pipefail: grep leaves at the first match, `list` dies while it still writes, and the pipe says no. Take `grep -q name <<< \"$(list)\"`",
    "cd-into-a-command": "`cd \"$(find_it)\"` stays where it is when find_it fails, because cd takes the empty word. Take `d=\"$(find_it)\"; cd \"$d\"`",
    "request-without-limit": "curl and wget wait for ever for a server that is silent. Take --max-time, or --speed-limit with --speed-time (wget: --timeout), or fetch of libs/azci-tools/fetch.sh",
    "newest-version": "the newest version is another program tomorrow, and nobody has read it. Name the version, and its SHA-256 where it is a file",
    "ssh-key-stays": "a key in ~/.ssh/authorized_keys stays there after the script, and it opens the ssh server of the computer. libs/azci/analysis/own_sshd.sh starts one of the user on 127.0.0.1 that knows only the key of the test",
    "range-of-a-language": "in en_US.UTF-8 the bash of Linux finds `١` between 0 and 9 and, in a regular expression, `é` between a and z, so a check that wants digits lets other signs through. Set `export LC_ALL=C` at the top of the script; where its programs need the language of the user, write `(LC_ALL=C; [[ ... ]])` or `*[!0123456789]*`",
    "job-without-limit": "a job that hangs holds its machine for six hours. Give it timeout-minutes, three times of what it takes",
}
REASON = re.compile(r"# shell: \S+(?: \S+){2,}")
PIPEFAIL = re.compile(r"set -[a-zA-Z]*o pipefail|set -[a-zA-Z]+ -o pipefail|shopt -so pipefail")
# a check of a word: `*[!0-9]*` in a case or an if, `=~ ^[0-9a-f]+$`. C.UTF-8 compares the signs by their numbers too
RANGE = re.compile(r"\*\[[!^][^\]]*\w-\w|=~[^;]*\[\^?[^\]]*\w-\w")
ONE_LANGUAGE = re.compile(r"^\s*(?:export\s[^#\n]*\b)?LC_ALL=(?:C|C\.UTF-8)(?=\s*(?:[;#]|$)|\s+\w+=)", re.M)
# where a command begins: at the start of a line, behind a sign of the shell, behind a word such as `if`, and behind `NAME=value`
BEGIN = r"(?:^|[;&|({`!]|\$\(|\b(?:if|then|do|else|while|until|sudo|exec|nice|env|run:)(?=\s))\s*(?:\w+=\S*\s+)*"


def commands(lines):
    """Each command with the number of its first line; a line that ends with a backslash goes on in the next one. Without comments and without what stands in single quotes."""
    i = 0
    while i < len(lines):
        first, said = i + 1, lines[i]
        while said.endswith("\\") and i + 1 < len(lines): i += 1; said = said[:-1] + " " + lines[i].strip()
        i += 1
        yield first, re.sub(r"(^|\s)#.*", "", re.sub(r"'[^']*'", "''", said))


def shell(text, strict):
    """`strict`: the shell runs with pipefail."""
    found, one_language = [], bool(ONE_LANGUAGE.search(text))
    for n, code in commands(text.splitlines()):
        if RANGE.search(code) and not one_language and "(LC_ALL=C;" not in code: found.append(("range-of-a-language", n))
        # `bash -c "a | grep -q b"` is a shell of its own, without pipefail
        here = re.sub(r"\b(?:ba|da|z)?sh -c \"(?:[^\"\\]|\\.)*\"", "", code)
        if strict and re.search(r"(?<!\|)\|&?\s*[ef]?grep\s+(?:-\S+\s+)*(?:-[a-zA-Z]*q|--quiet)", here): found.append(("grep-q-after-a-pipe", n))
        if re.search(BEGIN + r"cd \"?\$\((?!\s*dirname\b)", code): found.append(("cd-into-a-command", n))
        if re.search(BEGIN + r"curl\s", code) and not re.search(r"--max-time|--speed-time|\s-[a-zA-Z]*m\s*\d|\bcurl --(?:version|help)", code): found.append(("request-without-limit", n))
        if re.search(BEGIN + r"wget\s", code) and not re.search(r"--timeout|--read-timeout|\s-T\s*\d|\bwget --(?:version|help)", code): found.append(("request-without-limit", n))
        if re.search(r">\s*\"?(?:~|\$HOME|\$\{HOME\})/\.ssh/authorized_keys", code): found.append(("ssh-key-stays", n))
        if re.search(r"@latest\b|/releases/latest/", code): found.append(("newest-version", n))
    return found


def step(lines, at, column):
    """The text of the step that line `at` belongs to, from its `- ` to the next one. Its keys begin in `column`."""
    def outside(line): return line.strip() and len(line) - len(line.lstrip()) < column
    first = last = at
    while first > 0 and not outside(lines[first]): first -= 1
    while last + 1 < len(lines) and not outside(lines[last + 1]): last += 1
    return "\n".join(lines[first: last + 1])


def workflow(text):
    found, lines, i = [], text.splitlines(), 0
    everywhere = bool(re.search(r"^defaults:\s*\n\s+run:\s*\n\s+shell:\s*bash", text, re.M))
    while i < len(lines):
        m = re.match(r"(\s*)(- )?run:\s*(.*)$", lines[i])
        if not m: i += 1; continue
        column, first, body = len(m[1]) + len(m[2] or ""), i, [m[3] if m[3] not in ("|", "|-", ">", ">-", "|+") else ""]
        i += 1
        while i < len(lines) and (not lines[i].strip() or len(lines[i]) - len(lines[i].lstrip()) > column): body.append(lines[i]); i += 1
        # GitHub starts bash with pipefail when a step says `shell: bash`, and without it when the step says no shell
        strict = everywhere or bool(re.search(r"^\s*(?:- )?shell:\s*bash\s*$", step(lines, first, column), re.M)) or bool(PIPEFAIL.search("\n".join(body)))
        found += [(rule, first + n) for rule, n in shell("\n".join(body), strict) if rule != "ssh-key-stays"]   # the runner of a workflow is thrown away
    return found + endless_jobs(lines)


def endless_jobs(lines):
    """The jobs without timeout-minutes. GitHub refuses it in a job that calls another workflow file with `uses:`."""
    found, job, body, inside = [], None, [], False
    for n, line in enumerate([*lines, "end:"], 1):
        top = bool(re.match(r"[^\s#]", line))
        if top or re.match(r"  [\w-]+:\s*(?:#.*)?$", line):
            if job and not re.search(r"^    (?:timeout-minutes|uses):", "\n".join(body), re.M): found.append(("job-without-limit", job))
            if top: inside = line.startswith("jobs:")
            job, body = (n if inside and not top else None), []
        body.append(line)
    return found


def is_workflow(name): return bool(re.match(r"\.github/(?:workflows|actions)/.*\.ya?ml$", name))


def places(name, text, strict_files=frozenset()):
    """(rule, line, text of the line, has it a reason) of every place of a file. `strict_files`: scripts that turn pipefail on for the one that reads them in."""
    lines, out = text.splitlines(), []
    if is_workflow(name): hits = workflow(text)
    else: hits = shell(text, bool(PIPEFAIL.search(text)) or any(f in strict_files for f in re.findall(r"^\s*(?:\.|source)\s+\S*?([\w.-]+\.sh)\b", text, re.M)))
    for rule, n in hits:
        above = lines[n - 2].strip() if n > 1 else ""
        out.append((rule, n, " ".join(lines[n - 1].split()), bool(REASON.search(lines[n - 1]) or (above.startswith("#") and REASON.search(above)))))
    return out


def left_out(text, rules=RULES):
    """The rows of the list: (files, rule, words, reason). `words` are what the line begins with, `*` is every line."""
    rows = []
    for n, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"): continue
        part = [p.strip() for p in line.split("|", 3)]
        if len(part) != 4 or part[1] not in rules or len(part[3].split()) < 3: raise ValueError(f"line {n} is not `files | rule | words or * | reason of three words or more`: {line[:120]}")
        rows.append((part[0], part[1], [w.strip() for w in part[2].split(",")], part[3]))
    return rows


def judge(files, rows, places=places):
    """(places without a reason, words of the list that fit no place). `files`: name and text. https_lines_gate.py gives its own `places`."""
    strict_files = {n.rsplit("/", 1)[-1] for n, t in files if not is_workflow(n) and PIPEFAIL.search(t)}
    fresh, used = [], set()
    for name, text in files:
        for rule, n, line, reason in places(name, text, strict_files):
            if reason: continue
            fits = [(k, w) for k, (glob, r, words, _) in enumerate(rows) if r == rule and fnmatch.fnmatchcase(name, glob) for w in words if w == "*" or re.match(re.escape(w) + r"(?![\w-])", line)]
            used.update(fits)
            if not fits: fresh.append((name, rule, n, line))
    return fresh, [(rows[k][0], rows[k][1], w) for k in range(len(rows)) for w in rows[k][2] if (k, w) not in used]


CASES = [  # (file, text, the rules it must find): a rule that a change has broken is seen here
    ("a.sh", "set -euo pipefail\nif unzip -l a.jar | grep -qE 'x'; then echo; fi\nls | grep -i -q a || b\n", ["grep-q-after-a-pipe"] * 2),
    ("a.sh", "set -euo pipefail\ngrep -q x <<< \"$(ls)\"\na || grep -q b c\nls | grep -c x > /dev/null\nbash -c \"ls | grep -q x\"\nbox 'ls | grep -q x' # a | grep -q b\n", []),
    ("a.sh", "set -eu\nls | grep -q x\n", []),
    ("a.sh", ". \"$HERE/strict.sh\"\nls | grep -q x\n", ["grep-q-after-a-pipe"]),
    ("a.sh", ". \"$HERE/other.sh\"\nls | grep -q x\n", []),
    ("a.sh", "cd \"$(folder zlib-)\"; make\n(cd $(ls -d x-*) && make)\n", ["cd-into-a-command"] * 2),
    ("a.sh", "HERE=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\nd=\"$(folder x)\"; cd \"$d\"\n", []),
    ("a.sh", "curl -fsSL -o a \\\n  https://example.org/a\nif a; then wget -q https://example.org/b; fi\n", ["request-without-limit"] * 2),
    ("a.sh", "curl -fsSL -m 60 -o a https://example.org/a\ncurl -f --speed-limit 1000 \\\n  --speed-time 60 https://example.org/a\nneeds curl wget\nwget -q --timeout=30 https://example.org/b\ncurl --version\n", []),
    ("a.sh", "# shell: the server of this test\ncurl http://127.0.0.1/\ncurl http://127.0.0.1/ # shell: our server\n", ["request-without-limit"]),
    ("a.sh", "npx --yes tool@latest\n# not tool@latest\nfetch https://example.org/a/b/releases/latest/download/c\n", ["newest-version"] * 2),
    ("a.sh", "cat key.pub >> ~/.ssh/authorized_keys\ntest -n \"${CI:-}\" || { echo no; exit 1; }\ncat key.pub >> \"$HOME/.ssh/authorized_keys\"\n", ["ssh-key-stays"] * 2),
    ("a.sh", "case \"$1\" in '' | *[!0-9]*) exit 2 ;; esac\n[[ $1 =~ ^[0-9a-f]{40}$ ]] || exit 2\n# LC_ALL=C\n", ["range-of-a-language"] * 2),
    ("a.sh", "LC_ALL=C sort a\ncase \"$1\" in *[!0-9]*) exit 2 ;; esac\n", ["range-of-a-language"]),
    ("a.sh", "export LC_ALL=C TZ=UTC\ncase \"$1\" in *[!0-9]*) exit 2 ;; esac\n", []),
    ("a.sh", "(LC_ALL=C; [[ $1 =~ ^[0-9]+$ ]]) || exit 2\n", []),
    ("a.sh", "ls x-[0-9]*\ncase \"$1\" in *[!0123456789]*) exit 2 ;; esac\n[[ $1 =~ ^v ]] || exit 2\n", []),
    (".github/workflows/a.yml", "on: push\njobs:\n  a:\n    runs-on: x\n    steps:\n      - run: a\n        timeout-minutes: 3\n  b:\n    timeout-minutes: 5\n    steps: []\n  c:\n    uses: ./d.yml\n", ["job-without-limit"]),
    (".github/workflows/a.yml", "jobs:\n  a:\n    timeout-minutes: 5\n    steps:\n      - shell: bash\n        run: ls | grep -q x\n      - run: ls | grep -q x\n      - run: |\n          curl -O https://example.org/a\n", ["grep-q-after-a-pipe", "request-without-limit"]),
]


def self_test():
    wrong = []
    for name, text, want in CASES:
        got = [rule for rule, _, _, reason in places(name, text, {"strict.sh"}) if not reason]
        if sorted(got) != sorted(want): wrong.append(f"{name} {text!r}\n  wanted {want}, found {got}")
    if {r for _, _, want in CASES for r in want} != set(RULES): wrong.append("a rule has no case")
    jobs = "jobs:\n  a:\n    steps: []\n  a-b:\n    steps: []\n"
    rows = left_out("# files | rule | words | reason\n.github/workflows/*.yml | job-without-limit | a, gone | the owner changes these files\n")
    if judge([(".github/workflows/a.yml", jobs)], rows) != ([(".github/workflows/a.yml", "job-without-limit", 4, "a-b:")], [(".github/workflows/*.yml", "job-without-limit", "gone")]): wrong.append("the list with the reasons lets the wrong places through")
    try: left_out("*.sh | newest-version | * | no reason\n"); wrong.append("a row without a reason is taken")
    except ValueError: pass
    for w in wrong: print(f"shell_gate: its own case is wrong: {w}", file=sys.stderr)
    if wrong: sys.exit(3)


def git(*words, given=None):
    r = subprocess.run(["git", "-C", str(ROOT), *words], input=given, stdin=subprocess.DEVNULL if given is None else None, capture_output=True, timeout=300)
    if r.returncode: print(f"shell_gate: cannot judge: git {words[0]}: {r.stderr.decode(errors='replace').strip()[:300]}", file=sys.stderr); sys.exit(3)
    return r.stdout


def files():
    """Name and text of every script and workflow file that git knows."""
    names = [n for n in git("ls-files", "-z").decode().split("\0") if n.endswith((".sh", ".bash")) or is_workflow(n)]
    texts, away = {}, []
    for n in names:
        try: texts[n] = (ROOT / n).read_text(errors="replace")
        except FileNotFoundError: away.append(n)
    data, at = git("cat-file", "--batch", given="".join(f"HEAD:{n}\n" for n in away).encode()) if away else b"", 0
    for n in away:
        end = data.index(b"\n", at); head = data[at: end].split(); at = end + 1
        if head[-1] == b"missing": continue          # added and taken away again before a commit
        size = int(head[-1]); texts[n] = data[at: at + size].decode(errors="replace"); at += size + 1
    return [(n, texts[n]) for n in names if n in texts]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--places", action="store_true")
    a = ap.parse_args(); self_test()
    all_files = files()
    if not all_files: print("shell_gate: cannot judge: there is no script here", file=sys.stderr); sys.exit(3)
    if a.places: rows = []
    else:
        try: rows = left_out((ROOT / LEFT).read_text())
        except (OSError, ValueError) as e: print(f"shell_gate: cannot judge: {LEFT}: {e}", file=sys.stderr); sys.exit(3)
    fresh, idle = judge(all_files, rows)
    for name, rule, n, line in fresh: print(f"{name}:{n}: {rule}: {line[:140]}")
    if a.places: print(f"shell_gate: {len(fresh)} places in {len(all_files)} files: {dict(collections.Counter(f[1] for f in fresh))}"); return
    for rule in sorted({f[1] for f in fresh}): print(f"  {rule}: {RULES[rule]}")
    for glob, rule, word in idle: print(f"{LEFT}: `{glob} | {rule} | {word}` fits no place any more: take it out")
    if fresh: print(f"shell_gate: {len(fresh)} places. Fix them, or say why each is right: `# shell: <reason>`")
    if fresh or idle: sys.exit(1)
    print(f"shell_gate: {len(all_files)} files, every place fixed or with a reason")


if __name__ == "__main__": main()
