#!/usr/bin/env python3
"""clippy_summary.py: read the JSON of `cargo clippy --message-format=json` and say what it found.

    python3 scripts/ci/clippy_summary.py <clippy.json> [package-substring] [--gate] [--cargo-exit N]

The findings of the packages whose id holds the substring (default: azul-dll) are sorted into three kinds:
  generated     a file under target/codegen (the bindings `azul-doc codegen all` writes)
  build script  the build scripts of the package (dll/build.rs, dll/build_link.rs)
  hand-written  everything else

Without --gate the script prints three tables: the generated findings by file and lint, the hand-written clusters (lint,
count, the three folders that hold most of it) and two examples of every lint that fires in generated code.

With --gate it prints the findings of the generated files and the build scripts only, and exits 1 if there is one.
The hand-written code is not judged. Exit 1 as well if cargo failed and clippy never got to its lints (no `clippy::`
finding at all): a compile error in the hand-written code would else read as a clean run. `--cargo-exit` is cargo's own
exit code (cargo exits 101 when a deny-level lint fires in the hand-written code, and the lints still ran).

The file is read line by line; nothing is kept but counts and the first examples.
"""
import collections
import json
import re
import sys

GENERATED_MARK = "target/codegen"
BUILD_SCRIPTS = ("dll/build.rs", "dll/build_link.rs")


def kind_of(file_name, target_kinds):
    """generated, build script or hand-written."""
    if GENERATED_MARK in file_name:
        return "generated"
    if "custom-build" in target_kinds or file_name in BUILD_SCRIPTS:
        return "build script"
    return "hand-written"


def read_findings(path, want):
    """Every warning and error of the wanted package that has a place in a file: (kind, file, lint, level, rendered)."""
    found = []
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
            if not spans:
                # "`azul-dll` (lib) generated 8132 warnings", "aborting due to ..." and the like say nothing about a place
                continue
            file_name = spans[0]["file_name"]
            code = (msg.get("code") or {}).get("code") or msg.get("message", "")[:60]
            kinds = item.get("target", {}).get("kind", [])
            found.append((kind_of(file_name, kinds), file_name, code, msg["level"], msg.get("rendered", "")))
    return found


def squeeze(text, limit):
    return re.sub(r"\n{3,}", "\n\n", text[:limit]).rstrip()


def report(found):
    total = collections.Counter(kind for kind, *_ in found)
    levels = collections.Counter((kind, level) for kind, _, _, level, _ in found)
    print(
        f"findings: generated {total['generated']}, build script {total['build script']}, "
        f"hand-written {total['hand-written']}"
    )
    print(
        "by level: "
        + ", ".join(f"{kind} {level} {count}" for (kind, level), count in sorted(levels.items()))
    )
    gen_lint = collections.Counter()
    scripts_lint = collections.Counter()
    hand_lint = collections.Counter()
    hand_errors = collections.Counter()
    hand_dirs = collections.defaultdict(collections.Counter)
    examples = collections.defaultdict(list)
    for kind, file_name, code, level, rendered in found:
        if kind == "hand-written" and level == "error":
            hand_errors[code] += 1
        if kind == "generated":
            gen_lint[(file_name.rsplit("/", 1)[-1], code)] += 1
            if len(examples[code]) < 2:
                examples[code].append(rendered)
        elif kind == "build script":
            scripts_lint[(file_name, code)] += 1
        else:
            hand_lint[code] += 1
            parts = file_name.split("/")
            hand_dirs[code]["/".join(parts[:-1]) or file_name] += 1
    print("--- generated code, by file and lint")
    for (name, code), count in sorted(gen_lint.items(), key=lambda kv: -kv[1])[:60]:
        print(f"{count:8d} GENERATED {name}  {code}")
    print("--- build scripts, by file and lint")
    for (name, code), count in sorted(scripts_lint.items(), key=lambda kv: -kv[1])[:60]:
        print(f"{count:8d} {name}  {code}")
    print("--- hand-written code, by lint (count, three folders with most)")
    for code, count in hand_lint.most_common(70):
        dirs = ", ".join(f"{d} ({n})" for d, n in hand_dirs[code].most_common(3))
        print(f"{count:8d} {code}  {dirs}")
    print("--- hand-written code, the findings at level error (cargo exits 101 on them), by lint")
    for code, count in hand_errors.most_common(20):
        print(f"{count:8d} {code}")
    print("--- examples of the lints in generated code")
    for code, count in sorted(
        ((c, sum(n for (_, cc), n in gen_lint.items() if cc == c)) for c in examples), key=lambda kv: -kv[1]
    )[:25]:
        print(f"=== {code} x{count}")
        for text in examples[code]:
            print(squeeze(text, 1800))


def gate(found, cargo_exit):
    """Print the findings that the gate judges; the exit code."""
    judged = [f for f in found if f[0] in ("generated", "build script")]
    lints_ran = any(code.startswith("clippy::") for _, _, code, _, _ in found)
    print(
        f"gate: {len(judged)} findings in generated files and build scripts; "
        f"{sum(1 for f in found if f[0] == 'hand-written')} in hand-written code (not judged)"
    )
    by_lint = collections.Counter((kind, code) for kind, _, code, _, _ in judged)
    for (kind, code), count in by_lint.most_common():
        print(f"{count:8d} {kind}  {code}")
    shown = collections.Counter()
    for kind, _, code, _, rendered in judged:
        if shown[code] < 3:
            shown[code] += 1
            print(squeeze(rendered, 1800))
    if cargo_exit != 0 and not lints_ran:
        print("gate: cargo failed and no clippy lint was reported: the lint stage was never reached")
        return 1
    return 1 if judged else 0


def main():
    args = sys.argv[1:]
    cargo_exit = 0
    if "--cargo-exit" in args:
        at = args.index("--cargo-exit")
        cargo_exit = int(args[at + 1])
        del args[at : at + 2]
    in_gate_mode = "--gate" in args
    args = [a for a in args if a != "--gate"]
    path = args[0]
    want = args[1] if len(args) > 1 else "azul-dll"
    found = read_findings(path, want)
    if in_gate_mode:
        return gate(found, cargo_exit)
    report(found)
    return 0


if __name__ == "__main__":
    sys.exit(main())
