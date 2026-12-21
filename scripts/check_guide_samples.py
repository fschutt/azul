#!/usr/bin/env python3
"""check_guide_samples.py: the Rust samples of the guide against the generated API of the `azul` crate.

A sample is a fenced block of doc/guide/en/**/*.md whose language is `rust` (with any tag: `rust,ignore`,
`rust,no_run`). Each is compiled alone, inside a function that has `azul::prelude::*` in scope, with rustc and
`--emit=metadata`: nothing is linked and nothing runs. There are five answers:

    ok        it compiles
    import    it compiles once the types of azul it uses are imported; the sample does not show the `use`
    listing   it is no Rust a compiler reads: signatures without a body, a list of variants, `...`
    fragment  it uses names of the reader's program (`dom_id`, `MyModel`). rustc stops there, so the calls of a
              fragment are NOT checked. Every listing and fragment is printed, none is skipped silently.
    broken    any other error: a method, a field, an import or an argument the API does not have

A broken sample fails the run unless scripts/guide_samples.toml lists it with a reason. The key holds a hash of the
block, so a sample that is edited leaves the list by itself; the run names the lines that can go.

    python3 scripts/check_guide_samples.py [PAGE...]        check (needs target/codegen, or AZ_CODEGEN_DIR)
    python3 scripts/check_guide_samples.py --list [PAGE...]  print every block with its answer
    python3 scripts/check_guide_samples.py --errors PAGE...   print the errors too
    python3 scripts/check_guide_samples.py --baseline         print the list for scripts/guide_samples.toml

--guide DIR reads another guide folder (a branch with proposed texts). The API is the crate a reader gets from the
registry, made from the two generated files.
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

ROOT = pathlib.Path(__file__).resolve().parent.parent
LIST = ROOT / "scripts" / "guide_samples.toml"
FENCE = re.compile(r"^(?P<indent> *)```(?P<lang>[^\n`]*)$")
# unresolved value, type, macro, trait, and "failed to resolve" of a path
NAME_CODES = {"E0423", "E0425", "E0412", "E0405", "E0433", "E0422", "E0531", "E0574", "E0573"}
PRELUDE = "#![allow(warnings)]\nuse azul::prelude::*;\n"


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
    """An error about a name (or a file) the sample leaves to the reader; a path that starts at `azul::` is the API's."""
    if error["message"].startswith(("couldn't read", "cannot find macro")):
        return True
    if (error.get("code") or {}).get("code") not in NAME_CODES:
        return False
    lines = [text["text"] for span in error["spans"] if span["is_primary"] for text in span["text"]]
    return not any("azul::" in line for line in lines)


def answer(errors):
    """The answer for the errors rustc reports as JSON, and the message that decided it."""
    real = [e for e in errors if e["level"] == "error" and not e["message"].startswith("aborting due to")]
    if not real:
        return "ok", ""
    wrong = [e for e in real if not is_missing_name(e)]
    if not wrong:
        return "fragment", real[0]["message"]
    # a block of signatures, whatever else rustc says about them ("associated function in `impl` without body")
    if any("without" in e["message"] and "body" in e["message"] for e in wrong if not e.get("code")):
        return "listing", wrong[0]["message"]
    # an error without a code is the parser's, and where the parser stops there is no error with one
    typed = [e for e in wrong if e.get("code")]
    return ("broken", typed[0]["message"]) if typed else ("listing", wrong[0]["message"])


def every_import(reexports):
    """A `use` of every module of the crate. `str` is left out but for one name: its `String` would hide the one of Rust."""
    modules = [m for m in re.findall(r"^pub mod (\w+) \{", reexports, re.M) if m not in ("prelude", "str")]
    return "".join(f"use azul::{m}::*;\n" for m in modules) + "use azul::str::StringPair;\n"


def compile_block(code, crate, folder, imports=""):
    """rustc's errors for one block."""
    source = pathlib.Path(folder) / f"s{hashlib.sha256((imports + code).encode()).hexdigest()[:16]}.rs"
    source.write_text(PRELUDE + imports + "fn sample() {\n" + code + "\n;}\n", encoding="utf-8")
    run = subprocess.run(
        ["rustc", "--edition", "2021", "--crate-type", "lib", "--emit=metadata", "--error-format=json",
         "--extern", f"azul={crate}", "-o", str(source.with_suffix(".rmeta")), str(source)],
        capture_output=True, text=True, check=False, env={**os.environ, "CARGO_PKG_VERSION": "1.0.0"})
    errors = [json.loads(line) for line in run.stderr.splitlines() if line.startswith("{")]
    if run.returncode and not any(e.get("level") == "error" for e in errors):
        raise RuntimeError(f"rustc failed without an error message: {run.stderr[:500]}")
    return errors


def judge(code, crate, folder, imports):
    """The answer for one block, the message that decided it, and the errors behind it."""
    errors = compile_block(code, crate, folder)
    verdict, first = answer(errors)
    if verdict != "fragment":
        return verdict, first, errors
    # with all types of azul in scope only the reader's names are left, and what they hid shows
    more = compile_block(code, crate, folder, imports)
    verdict, message = answer(more)
    return ("import", first, errors) if verdict == "ok" else (verdict, message, more)


def published_crate(codegen, folder):
    """Compiles the crate `azul` as the registry serves it (doc/src/dllgen/bundles.rs, rust_crate_lib_rs) to metadata: the two
    generated files behind one lib.rs, without a dependency and without the native library."""
    for name in ("dll_api_external.rs", "reexports.rs"):
        if not (codegen / name).is_file():
            raise SystemExit(f"{codegen / name} is missing: cargo run --release -p azul-doc -- codegen all")
    source, crate = pathlib.Path(folder) / "azul.rs", pathlib.Path(folder) / "libazul.rmeta"
    source.write_text(f"""#![allow(warnings)]
#[macro_use]
extern crate alloc;
#[path = "{codegen / 'dll_api_external.rs'}"]
mod __ffi_external;
pub use __ffi_external::__dll_api_inner::dll;
pub mod ffi {{ pub use crate::__ffi_external::__dll_api_inner::*; }}
include!("{codegen / 'reexports.rs'}");
""", encoding="utf-8")
    subprocess.run(["rustc", "--edition", "2021", "--crate-name", "azul", "--crate-type", "lib", "--emit=metadata",
                    "-o", str(crate), str(source)], check=True)
    return crate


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
    import tomllib  # Python 3.11: the unit tests of this file run on an older one

    known = tomllib.loads(LIST.read_text(encoding="utf-8"))["broken"] if LIST.exists() else {}
    codegen = pathlib.Path(os.environ.get("AZ_CODEGEN_DIR") or ROOT / "target" / "codegen").resolve()
    with tempfile.TemporaryDirectory() as folder, concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        crate = published_crate(codegen, folder)
        imports = every_import((codegen / "reexports.rs").read_text(encoding="utf-8"))
        results = list(pool.map(lambda item: judge(item[2], crate, folder, imports), todo))

    count, failures, seen = {"ok": 0, "import": 0, "listing": 0, "fragment": 0, "broken": 0}, [], set()
    for (page, line, code), (verdict, first, errors) in zip(todo, results):
        name = key(page, code)
        count[verdict] += 1
        if verdict == "broken":
            seen.add(name)
            if args.baseline:
                print(f'"{name}" = {json.dumps(first)}')
            elif name not in known:
                failures.append(f"{page}:{line}: {first}")
        if args.list or args.errors or (verdict in ("fragment", "listing", "import") and not args.baseline):
            print(f"{verdict:8} {page}:{line} {name.split('#')[1]} {first}")
        if args.errors and verdict == "broken":
            for error in errors:
                if error["level"] == "error":
                    print("    " + (error.get("rendered") or error["message"]).strip().replace("\n", "\n    "))
    if args.baseline:
        return 0
    stale = [name for name in known if name.split("#")[0] in pages and name not in seen]
    print(f"guide samples: {len(todo)} blocks, {count['ok']} ok, {count['import']} need an import, {count['listing']} listings, "
          f"{count['fragment']} fragments (names only), {count['broken']} broken, {sum(name in known for name in seen)} of them listed")
    for name in stale:
        print(f"note {name}: the sample is gone or compiles, its line in {LIST.name} can go")
    for failure in failures:
        print("FAIL " + failure)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
