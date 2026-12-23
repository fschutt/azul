"""The result rows of a folder as one Markdown table: rows.py FOLDER"""
import json
import os
import sys

for name in ("proxy", "app", "azci", "mail"):
    path = os.path.join(sys.argv[1], name + ".jsonl")
    if not os.path.exists(path):
        print(f"\n### {name}\n\nNo result: this suite did not run.")
        continue
    print(f"\n### {name}\n\n| Test | Promise | Expected | Measured | Verdict |\n|---|---|---|---|---|")
    with open(path) as f:
        for line in f:
            r = json.loads(line)
            print("| " + " | ".join(str(r[k]).replace("|", "/").replace("\n", " ") for k in ("test", "promise", "expected", "measured", "verdict")) + " |")
