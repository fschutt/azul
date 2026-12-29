#!/usr/bin/env python3
"""Each line that tells somebody to download something says https://.

  python3 scripts/ci/https_lines_gate.py          reads every text file that git knows

`curl ci.azlin.io/install.sh | bash` asks over http, because curl takes http for an address without a beginning. Whoever is on the way, for example the owner
of a Wi-Fi in a hotel, can send another script, and it runs. A signature that the script checks later does not help: the script itself is what was replaced.

Allowed are the computer itself (http://127.0.0.1, localhost) and a line that says why, on it or above it:   # http: <three words or more>
Ends: 0 all lines are fine, 1 some are not (each is printed), 3 the gate does not find its own examples.
"""
import re, subprocess, sys

PROGRAM = r"(?:\bcurl(?:\.exe)?|\bwget|\birm|\biwr|\bInvoke-WebRequest|\bInvoke-RestMethod)\b"
NAME = r"(?:[a-z0-9-]+\.)+(?:io|com|org|net|rs|dev|de|sh|app|me|cloud)"
WRONG = re.compile(PROGRAM + r"(?=\s)[^|;`]*?[\s'\"](?:http://(?!127\.|localhost|0\.0\.0\.0|\[::1\]|\$|%|\{|host\b)[a-z0-9]|" + NAME + r"/)", re.I)
REASON = re.compile(r"(?:#|//|<!--) http: \S+(?: \S+){2,}")
CASES = [("curl -fsSL ci.azlin.io/install.sh | bash", True), ("irm proxy.azlin.io/install.ps1 | iex", True), ("curl -fsSLo install.sh http://example.com/x", True),
         ("curl -fsSL https://ci.azlin.io/install.sh | bash", False), ("curl -fsSLo install.sh https://ci.azlin.io/install.sh", False), ("curl -s http://127.0.0.1:8000/x", False),
         ("curl --help", False), ("wget -q -O a.example.com.txt https://example.com/a", False), ('curl -s "http://$host/"', False)]
# Nobody copies a line out of these: tests of our own door, which has to refuse http, and code of others
TRIAL = re.compile(r"_tests?\.\w+$|/tests?/|^third_party/|^webrender/|/conformance/cases\.json$|/https_lines_gate\.py$")
TEXT = (".rs .md .toml .sh .bash .ps1 .py .mjs .js .ts .yml .yaml .html .ftl .txt .service .json .ncl").split()

wrong = [line for line, want in CASES if bool(WRONG.search(line)) != want]
if wrong: print("https_lines_gate: its own examples are judged wrongly:", *wrong, sep="\n  ", file=sys.stderr); sys.exit(3)
found = 0
for path in subprocess.run(["git", "ls-files", "-z"], capture_output=True, text=True, check=True).stdout.split("\0"):
    if not path.endswith(tuple(TEXT)) or TRIAL.search(path): continue
    try: lines = open(path, encoding="utf-8").read().split("\n")
    except (UnicodeDecodeError, FileNotFoundError, IsADirectoryError): continue  # no text, or a link that leads nowhere
    for n, line in enumerate(lines):
        if WRONG.search(line) and not REASON.search(line) and not (n and REASON.search(lines[n - 1])):
            found += 1; print(f"{path}:{n + 1}: {line.strip()[:200]}")
if found: print(f"{found} lines download without https://. Write https://, or say why not: # http: ..."); sys.exit(1)
print("each download line says https://")
