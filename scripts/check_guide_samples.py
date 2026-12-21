#!/usr/bin/env python3
"""check_guide_samples.py: the Rust samples of the guide against the generated API of the `azul` crate.

A sample is a fenced block of doc/guide/en/**/*.md whose language is `rust` (with any tag: `rust,ignore`,
`rust,no_run`). Each is compiled alone, inside a function that has `azul::prelude::*` in scope, with rustc and
`--emit=metadata`: nothing is linked and nothing runs. There are three answers:

    ok        it compiles
    fragment  the only errors are names the sample leaves to the reader (`dom_id`, `MyModel`). rustc stops there, so
              the calls of a fragment are NOT checked. Every fragment is listed, none is skipped silently.
    broken    any other error: a method, a field, an import or an argument the API does not have

A broken sample fails the run unless scripts/guide_samples.toml lists it with a reason. The key holds a hash of the
block, so a sample that is edited leaves the list by itself; a listed sample that is gone or compiles fails too.

    python3 scripts/check_guide_samples.py [PAGE...]        check (needs target/codegen, or AZ_CODEGEN_DIR)
    python3 scripts/check_guide_samples.py --list [PAGE...]  print every block with its answer
    python3 scripts/check_guide_samples.py --errors PAGE...   print the errors too
    python3 scripts/check_guide_samples.py --baseline         print the list for scripts/guide_samples.toml

--guide DIR reads another guide folder (a branch with proposed texts). The API is `cargo check -p azul-dll
--no-default-features --features link-dynamic`, the crate a reader gets from the registry.
"""
import argparse
import concurrent.futures
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import tomllib

ROOT = pathlib.Path(__file__).resolve().parent.parent
LIST = ROOT / "scripts" / "guide_samples.toml"
FENCE = re.compile(r"^(?P<indent> *)```(?P<lang>[^\n`]*)$")
# unresolved value, type, macro, trait, and "failed to resolve" of a path
NAME_CODES = {"E0425", "E0412", "E0405", "E0433", "E0422", "E0531", "E0574", "E0573"}
PRELUDE = "#![allow(warnings)]\nuse azul::prelude::*;\nfn sample() {\n"


def blocks(text):
    """(line, code) of every Rust block of a page."""
    out, lang, start, indent, body = [], None, 0, "", []
    for number, line in enumerate(text.split("\n"), 1):
        fence = FENCE.match(line)
        if lang is None:
            if fence:
                lang, start, indent, body = fence["lang"].strip(), number, fence["indent"], []
        elif fence and not fence["lang"].strip():
            if re.split(r"[,\s]", lang)[0] == "rust":
                out.append((start, "\n".join(body)))
            lang = None
        else:
            body.append(line[len(indent):] if line.startswith(indent) else line)
    return out


def key(page, code):
    return f"{page}#{hashlib.sha256(code.encode()).hexdigest()[:10]}"


def is_missing_name(error):
    """An error about a name the sample does not define; a path that starts at `azul::` is the API's, not the reader's."""
    if (error.get("code") or {}).get("code") not in NAME_CODES:
        return False
    lines = [text["text"] for span in error["spans"] if span["is_primary"] for text in span["text"]]
    return not any("azul::" in line for line in lines)


def answer(errors):
    """`ok`, `fragment` or `broken` for the errors rustc reports as JSON."""
    real = [e for e in errors if e["level"] == "error" and not e["message"].startswith("aborting due to")]
    if not real:
        return "ok"
    return "fragment" if all(is_missing_name(e) for e in real) else "broken"


def compile_block(code, crate, deps, folder):
    """rustc's errors for one block."""
    source = pathlib.Path(folder) / f"s{hashlib.sha256(code.encode()).hexdigest()[:16]}.rs"
    source.write_text(PRELUDE + code + "\n;}\n", encoding="utf-8")
    run = subprocess.run(
        ["rustc", "--edition", "2021", "--crate-type", "lib", "--emit=metadata", "--error-format=json",
         "--extern", f"azul={crate}", "-L", f"dependency={deps}", "-o", str(source.with_suffix(".rmeta")), str(source)],
        capture_output=True, text=True, check=False)
    errors = [json.loads(line) for line in run.stderr.splitlines() if line.startswith("{")]
    if run.returncode and not any(e.get("level") == "error" for e in errors):
        raise RuntimeError(f"rustc failed without an error message: {run.stderr[:500]}")
    return errors


def azul_metadata():
    """Checks the published shape of the crate and returns (its .rmeta, the folder of its dependencies)."""
    run = subprocess.run(
        ["cargo", "check", "--locked", "-p", "azul-dll", "--no-default-features", "--features", "link-dynamic",
         "--message-format=json"], cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True)
    for line in run.stdout.splitlines():
        message = json.loads(line)
        if message.get("reason") == "compiler-artifact" and message["target"]["name"] == "azul" \
                and "lib" in "".join(message["target"]["kind"]):
            found = [f for f in message["filenames"] if f.endswith(".rmeta")]
            if found:
                return found[0], str(pathlib.Path(found[0]).parent)
    raise SystemExit("cargo check made no metadata of the crate `azul`")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("pages", nargs="*", help="pages below doc/guide/en, such as system/windowing.md")
    parser.add_argument("--guide", type=pathlib.Path, default=ROOT / "doc" / "guide" / "en")
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--errors", action="store_true")
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("-j", "--jobs", type=int, default=min(4, os.cpu_count() or 1))
    args = parser.parse_args()

    pages = args.pages or sorted(str(p.relative_to(args.guide)) for p in args.guide.rglob("*.md"))
    todo = [(page, line, code) for page in pages for line, code in blocks((args.guide / page).read_text(encoding="utf-8"))]
    known = tomllib.loads(LIST.read_text(encoding="utf-8"))["broken"] if LIST.exists() else {}
    crate, deps = azul_metadata()
    with tempfile.TemporaryDirectory() as folder, concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        results = list(pool.map(lambda item: compile_block(item[2], crate, deps, folder), todo))

    count, failures, seen = {"ok": 0, "fragment": 0, "broken": 0}, [], set()
    for (page, line, code), errors in zip(todo, results):
        verdict, name = answer(errors), key(page, code)
        count[verdict] += 1
        first = next((e["message"] for e in errors if e["level"] == "error"), "")
        if verdict == "broken":
            seen.add(name)
            if args.baseline:
                print(f'"{name}" = {json.dumps(first)}')
            elif name not in known:
                failures.append(f"{page}:{line}: {first}")
        if args.list or args.errors or (verdict == "fragment" and not args.baseline):
            print(f"{verdict:8} {page}:{line} {name.split('#')[1]} {first}")
        if args.errors and verdict == "broken":
            for error in errors:
                if error["level"] == "error":
                    print("    " + (error.get("rendered") or error["message"]).strip().replace("\n", "\n    "))
    if args.baseline:
        return 0
    stale = [name for name in known if name.split("#")[0] in pages and name not in seen]
    failures += [f"{name}: listed in {LIST.name}, but the sample is gone or compiles: delete the line" for name in stale]
    print(f"guide samples: {len(todo)} blocks, {count['ok']} ok, {count['fragment']} fragments (names only), "
          f"{count['broken']} broken, {len(known)} of them listed")
    for failure in failures:
        print("FAIL " + failure)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
