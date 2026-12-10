#!/usr/bin/env python3
"""clippy_summary.py: read the JSON of `cargo clippy --message-format=json` and say what it found.

    python3 scripts/ci/clippy_summary.py <clippy.json> [package-substring]

Three tables, for the findings of the packages whose id holds the substring (default: azul-dll):
  1. by file group and lint, generated code (target/codegen) apart from hand-written code
  2. the hand-written clusters: lint, count, and the three folders that hold most of it
  3. two examples of every lint that fires in generated code, to see what the generator wrote

The file is read line by line; nothing is kept but counts and the first examples.
"""
import collections
import json
import re
import sys


def main() -> int:
    path = sys.argv[1]
    want = sys.argv[2] if len(sys.argv) > 2 else "azul-dll"
    by_file_lint = collections.Counter()
    gen_lint = collections.Counter()
    hand_lint = collections.Counter()
    hand_dirs = collections.defaultdict(collections.Counter)
    examples = collections.defaultdict(list)
    total = collections.Counter()
    with open(path, encoding="utf-8", errors="replace") as handle:
        for line in handle:
            if not line.startswith("{"):
                continue
            try:
                item = json.loads(line)
            except ValueError:
                continue
            if item.get("reason") != "compiler-message":
                continue
            if want not in item.get("package_id", ""):
                continue
            msg = item["message"]
            if msg.get("level") not in ("warning", "error"):
                continue
            spans = [s for s in msg.get("spans", []) if s.get("is_primary")]
            file_name = spans[0]["file_name"] if spans else "-"
            code = (msg.get("code") or {}).get("code") or msg.get("message", "")[:60]
            generated = "target/codegen" in file_name
            if generated:
                key = "GENERATED " + file_name.rsplit("/", 1)[-1]
                gen_lint[(key, code)] += 1
                if len(examples[code]) < 2:
                    examples[code].append(msg.get("rendered", "")[:1800])
                total["generated"] += 1
            else:
                key = file_name
                hand_lint[code] += 1
                parts = file_name.split("/")
                hand_dirs[code]["/".join(parts[:-1]) or file_name] += 1
                total["hand"] += 1
            by_file_lint[(key, code)] += 1
    print(f"findings in packages matching '{want}': generated {total['generated']}, hand-written {total['hand']}")
    print("--- generated code, by file and lint")
    for (name, code), count in sorted(gen_lint.items(), key=lambda kv: -kv[1])[:60]:
        print(f"{count:8d} {name}  {code}")
    print("--- hand-written code, by lint (count, three folders with most)")
    for code, count in hand_lint.most_common(70):
        dirs = ", ".join(f"{d} ({n})" for d, n in hand_dirs[code].most_common(3))
        print(f"{count:8d} {code}  {dirs}")
    print("--- examples of the lints in generated code")
    for code, count in sorted(
        ((c, sum(n for (_, cc), n in gen_lint.items() if cc == c)) for c in examples), key=lambda kv: -kv[1]
    )[:25]:
        print(f"=== {code} x{count}")
        for text in examples[code]:
            print(re.sub(r"\n{3,}", "\n\n", text).rstrip())
    return 0


if __name__ == "__main__":
    sys.exit(main())
