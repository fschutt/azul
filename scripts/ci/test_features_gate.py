#!/usr/bin/env python3
"""A feature that is there for tests is in no program that people get.

  python3 scripts/ci/test_features_gate.py

An example. libs/trust has the feature `testing`: with it a test chooses which certificates count and which server is asked for a token. In a
program of a release that would be a door. Cargo turns a feature on for the whole build as soon as one dependency asks for it, so a single
`features = ["testing"]` under `[dependencies]` is enough. Three places are looked at:

  dependency   a Cargo.toml asks for such a feature outside `[dev-dependencies]`
  feature      an ordinary feature turns such a one on, for example `default = ["azlin-trust/testing"]`
  command      a script or a workflow builds, installs or packs a program with `--features testing`; `cargo test` and `cargo clippy` may

Ends: 0 nothing found, 1 places found (each is printed), 3 it could not judge. 3 is not green.
"""
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
FOR_TESTS = re.compile(r"(?:[a-z0-9-]+-)?testing|test-hooks|test-support|test-util|test-space|testkit|fake-providers")
TABLE = re.compile(r"^\s*\[\[?([^\]]+)\]\]?\s*$", re.M)
COMMAND = re.compile(r"\bcargo\s+(?:\+\S+\s+)?(?:build|rustc|install|run|package|publish|ndk|xwin)\b|\bcross\s+build\b|\bmaturin\s+(?:build|publish)\b")
# (file, word, reason): these stay. `fuzz` crates are left out as a whole: they are programs that throw random input at ours.
STAYS = [
    ("libs/sim/Cargo.toml", "test-support", "the crate is the simulator of the tests, and no other crate asks for it"),
    ("libs/dav-core/Cargo.toml", "real-server = testing", "the feature itself is for the tests against real servers"),
    ("libs/forge-ui/Cargo.toml", "preview = azlin-forge/testing", "the preview window on the stand-in, for pictures; no app turns it on"),
]
FEATURES = re.compile(r"(?:--features|-F)(?:\s+|=)(\"[^\"]*\"|'[^']*'|\S+)")


def bare(text):
    """The text without its comments. A `#` in a string is left alone."""
    return re.sub(r"^((?:[^#\"'\n]|\"[^\"\n]*\"|'[^'\n]*')*)#[^\n]*", r"\1", text, flags=re.M)


def tables(text):
    """(name, line of the header, body) for each table of a Cargo.toml."""
    heads = list(TABLE.finditer(text))
    for i, head in enumerate(heads):
        end = heads[i + 1].start() if i + 1 < len(heads) else len(text)
        yield head.group(1).strip(), text.count("\n", 0, head.start(1)) + 1, text[head.end():end]


def words(array):
    return re.findall(r"[\"']([^\"']+)[\"']", array)


def manifest(text):
    found = []
    for name, line, body in tables(bare(text)):
        parts = re.sub(r"'[^']*'|\"[^\"]*\"", "x", name).split(".")
        if any(p in ("dependencies", "build-dependencies") for p in parts):
            for m in re.finditer(r"\bfeatures\s*=\s*\[([^\]]*)\]", body):
                for word in words(m.group(1)):
                    if FOR_TESTS.fullmatch(word.split("/")[-1]):
                        found.append(("dependency", line + body.count("\n", 0, m.start()), word))
        elif name == "features":
            for m in re.finditer(r"^[ \t]*[\"']?([A-Za-z0-9_-]+)[\"']?\s*=\s*\[([^\]]*)\]", body, re.M):
                if FOR_TESTS.fullmatch(m.group(1)):
                    continue
                for word in words(m.group(2)):
                    if FOR_TESTS.fullmatch(re.split(r"[/:?]+", word)[-1]):
                        found.append(("feature", line + body.count("\n", 0, m.start(1)), f"{m.group(1)} = {word}"))
    return found


def commands(text):
    found, lines, n = [], text.splitlines(), 0
    while n < len(lines):
        first, line = n, lines[n]
        while line.rstrip().endswith("\\") and n + 1 < len(lines):
            n += 1
            line = line.rstrip()[:-1] + " " + lines[n].strip()
        n += 1
        if line.lstrip().startswith("#"):
            continue
        # each command of the line for itself: `cargo test --features testing && cargo build`
        for part in re.split(r"&&|\|\||;|\|", line):
            if not COMMAND.search(part):
                continue
            for m in FEATURES.finditer(part):
                for word in re.split(r"[\s,]+", m.group(1).strip("\"'")):
                    word_alone = word.split("/")[-1]
                    # the pictures and the scenes are made with `test-hooks`. A program with it carries the text AZLIN-BUILD-MARKER,
                    # and what we sign and upload is searched for that text
                    if FOR_TESTS.fullmatch(word_alone) and word_alone != "test-hooks":
                        found.append(("command", first + 1, word))
    return found


# A text, the judge, and how many places it has to find.
TRIES = [
    (manifest, '[dependencies]\nazlin-trust = { path = "x", features = ["testing"] }\n', 1),
    (manifest, '[dependencies.azlin-trust]\npath = "x"\nfeatures = [\n  "roots",\n  "testing", # for the tests\n]\n', 1),
    (manifest, "[target.'cfg(unix)'.dependencies] # a word\na = { version = \"1\", features = [\"tls-testing\"] }\n", 1),
    (manifest, "[target.'cfg(unix)'.dev-dependencies]\na = { version = \"1\", features = [\"testing\"] }\n", 0),
    (manifest, '[dev-dependencies]\nazlin-trust = { path = "x", features = ["testing"] }\n[dependencies]\nb = "1"\n', 0),
    (manifest, '[workspace.dependencies]\na = { path = "x", features = ["testing"] }\n', 1),
    (manifest, '[features]\ndefault = ["azlin-trust/testing"]\ntesting = ["azlin-storage/testing"]\n', 1),
    (manifest, '[features]\nfull = ["a?/test-hooks"]\ntested = ["b/latest"]\n# old = ["a/testing"]\n', 1),
    (commands, "cargo build --release \\\n  --features desktop,testing\ncargo test --features testing\n", 1),
    (commands, "cargo test --features testing && cargo build --features=server\n# cargo build --features testing\n", 0),
]


def read(name):
    """A file of the repository, also when a sparse checkout does not hold it. None: git does not hand it out."""
    path = ROOT / name
    if path.is_file():
        return path.read_text(encoding="utf-8")
    blob = subprocess.run(["git", "-C", str(ROOT), "show", f":{name}"], capture_output=True)
    return None if blob.returncode else blob.stdout.decode("utf-8")


def main():
    wrong = [(text, want, judge(text)) for judge, text, want in TRIES if len(judge(text)) != want]
    if wrong:
        print(f"test_features_gate: the gate itself judges wrongly: {wrong}")
        return 3
    git = subprocess.run(["git", "-C", str(ROOT), "ls-files", "-z", "--", "*Cargo.toml", "*.sh", "*.yml", "*.yaml", "*.mjs", "*.ps1"], capture_output=True, text=True)
    if git.returncode:
        print("test_features_gate: git does not name the files: " + git.stderr.strip())
        return 3
    names = [n for n in git.stdout.split("\0") if n]
    manifests = [n for n in names if n.endswith("Cargo.toml")]
    if len(manifests) < 50:
        print(f"test_features_gate: only {len(manifests)} Cargo.toml were found, so this is not the whole repository")
        return 3
    found = []
    for name in names:
        text = read(name)
        if text is None:
            print(f"test_features_gate: git does not hand out {name}")
            return 3
        judge = manifest if name.endswith("Cargo.toml") else commands
        if "/fuzz/" in name:
            continue
        found += [(name, line, kind, word) for kind, line, word in judge(text)]
    stays = {(name, word) for name, word, _ in STAYS}
    idle = stays - {(name, word) for name, _, _, word in found}
    found = [f"{name}:{line}: {kind}: {word}" for name, line, kind, word in found if (name, word) not in stays]
    found += [f"{name}: `{word}` is not there any more: take the row out of STAYS" for name, word in sorted(idle)]
    if found:
        print("\n".join(found))
        print(f"test_features_gate: {len(found)} places give a feature for tests to a program that people get. A test asks for it under [dev-dependencies]")
        return 1
    print(f"test_features_gate: {len(names)} files, no feature for tests outside the tests")
    return 0


sys.exit(main())
