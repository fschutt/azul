#!/usr/bin/env python3
"""make.py PROGRAM... : prints the notice that goes with files we publish: which programs are inside, and the text of each licence, once.

PROGRAM is one of
  engine, php                          the rows of parts.tsv with that first word
  crates:MANIFEST:PACKAGE:TARGET:FEATURES   the Rust crates that cargo links into PACKAGE of the workspace MANIFEST for TARGET, without its
                                       default features. The crates of the workspace itself have the licence of the program and are not
                                       named, but for those that bring a licence file of their own (two compilers of Wasmer do)

Every crate must have a text of its own in its folder, or a sister of the same project that has it, or a licence whose text is known ([`assumed`]). One that has neither
ends this script with an error: then somebody has to look.
"""
import enum
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
NAMES = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense)([-_.].*)?$", re.I)
CREDITS = """This product includes PHP software, freely available from <http://www.php.net/software/>.
This product includes the Zend Engine, freely available at <http://www.zend.com>.
This software is based in part on the work of the Independent JPEG Group.
Portions of this software are copyright The FreeType Project (www.freetype.org). All rights reserved.
"""


class Assumed(enum.Enum):
    """What is known of the text of a crate that brings none."""
    TEXT = "the licence has one text"
    NONE_ASKED = "the licence asks for no text"
    NOT_KNOWN = "somebody has to look"


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return "\n".join(line.rstrip() for line in f.read().replace("\r\n", "\n").strip().split("\n"))


def parts(program):
    """The rows of parts.tsv of one program, as (name, version, licence, source, [text])."""
    for line in read(os.path.join(HERE, "parts.tsv")).split("\n"):
        if line.startswith("#") or not line:
            continue
        fields = line.split("\t")
        if len(fields) < 5:
            sys.exit(f"make.py: a row of parts.tsv has too few fields: {line}")
        if fields[0] == program:
            texts = fields[5].split() if len(fields) > 5 else []
            yield fields[1], fields[2], fields[3], fields[4], [read(os.path.join(HERE, "texts", t + ".txt")) for t in texts]


def cargo(*args):
    return subprocess.run(["cargo", *args], check=True, stdout=subprocess.PIPE, text=True).stdout


def own_texts(crate):
    """The licence files in the folder of a crate."""
    folder = os.path.dirname(crate["manifest_path"])
    files = sorted(f for f in os.listdir(folder) if NAMES.match(f) and os.path.isfile(os.path.join(folder, f)))
    if crate["license_file"] and os.path.isfile(os.path.join(folder, crate["license_file"])) and crate["license_file"] not in files:
        files.append(crate["license_file"])
    return [read(os.path.join(folder, f)) for f in files]


def crates(manifest, package, target, features):
    """The crates that cargo links into a package, as the rows of parts()."""
    chosen = ["--manifest-path", manifest, "--locked", "--no-default-features"]
    if features:
        chosen += ["--features", features]
    tree = cargo("tree", "-p", package, "--target", target, "-e", "normal", "--prefix", "none", "--no-dedupe", "-f", "{p}", *chosen)
    wanted = {tuple(line.split()[:2]) for line in tree.split("\n") if line.strip()}
    known = json.loads(cargo("metadata", "--format-version", "1", "--manifest-path", manifest, "--locked", "--filter-platform", target))
    yield from rows_of(known, wanted)


def rows_of(known, wanted):
    """The rows of the crates in `wanted` ((name, "v" + version)), from the answer of `cargo metadata`."""
    own = set(known["workspace_members"])
    missing = []
    for crate in sorted(known["packages"], key=lambda c: (c["name"], c["version"])):
        if (crate["name"], "v" + crate["version"]) not in wanted or crate["id"] in own and not crate["license_file"]:
            continue
        texts = own_texts(crate)
        licence = crate["license"] or ("BUSL-1.1" if any("Business Source License 1.1" in text for text in texts) else "see the text")
        if not texts and crate["repository"] and crate["license"]:
            sisters = (c for c in known["packages"] if (c["repository"], c["license"]) == (crate["repository"], crate["license"]))
            texts = next(filter(None, map(own_texts, sisters)), [])
        if not texts:
            what, texts = assumed(crate, licence)
            match what:
                case Assumed.TEXT | Assumed.NONE_ASKED:
                    pass
                case Assumed.NOT_KNOWN:
                    missing.append(f"{crate['name']} {crate['version']} ({licence})")
                    continue
                case _:
                    raise ValueError(what)
        source = crate["repository"] if crate["id"] in own else f"https://crates.io/crates/{crate['name']}/{crate['version']}"
        yield crate["name"], crate["version"], licence, source, texts
    if missing:
        sys.exit("make.py: no licence text for " + ", ".join(missing))


def assumed(crate, licence):
    """The text for a crate that names its licence and brings no file: (Assumed, [text])."""
    choices = re.split(r"\s+OR\s+|/", licence.replace("(", "").replace(")", ""))
    if "MIT" in choices:
        text = read(os.path.join(HERE, "texts", "wasmer.txt"))
        text = text[text.index("Permission is hereby granted"):]
        who = ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in crate["authors"]) or f"the authors of {crate['name']}"
        return Assumed.TEXT, [f"MIT License\n\nCopyright (c) {who}\n\n{text}"]
    if "Apache-2.0" in choices or "Apache-2.0 WITH LLVM-exception" in choices:
        return Assumed.TEXT, [read(os.path.join(HERE, "texts", "rust-apache.txt" if "Apache-2.0" in choices else "llvm.txt"))]
    if "MPL-2.0" in choices:
        return Assumed.TEXT, [read(os.path.join(HERE, "texts", "mpl-2.0.txt"))]
    if "Unlicense" in choices or "CC0-1.0" in choices or "0BSD" in choices:
        return Assumed.NONE_ASKED, []
    return Assumed.NOT_KNOWN, []


def main(programs):
    if not programs:
        sys.exit(__doc__)
    out, numbers, order = [], {}, []
    for program in programs:
        if program.startswith("crates:"):
            fields = program.split(":")
            if len(fields) != 5:
                sys.exit(__doc__)
            title, rows = f"The Rust crates in {fields[2]}", list(crates(*fields[1:]))
        else:
            title, rows = {"engine": "The engine (Wasmer)", "php": "The PHP package"}.get(program, program), list(parts(program))
        if not rows:
            sys.exit(f"make.py: nothing is known of {program}")
        out += ["", title, "=" * len(title), ""]
        for name, version, licence, source, texts in rows:
            marks = []
            for text in texts:
                if text not in numbers:
                    numbers[text] = len(numbers) + 1
                    order.append(text)
                marks.append(f"[{numbers[text]}]")
            out.append(f"{name} {version}: {licence} {' '.join(marks)}\n    {source}".replace("  \n", "\n").replace(" \n", "\n"))
    print("The programs in these files, their licences, and where their source is. The numbers name the texts below.")
    if "php" in programs:
        print("\n" + CREDITS.strip())
    print("\n".join(out))
    for text in order:
        print(f"\n\n[{numbers[text]}] " + "-" * 70 + f"\n\n{text}")


if __name__ == "__main__":
    main(sys.argv[1:])
