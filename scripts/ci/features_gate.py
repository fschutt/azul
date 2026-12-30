#!/usr/bin/env python3
"""A cargo feature that is for tests can weaken a check: a server then trusts the certificates of a test bed, or a variable answers for the person.
A program built with such a feature must not reach anybody. So the feature puts a mark into the program (`azlin_build_marker::weakened!`), and
`scripts/check_no_test_hooks.py` finds it before anything is signed or uploaded. This gate sees that no feature is forgotten.

  python3 scripts/ci/features_gate.py            judges the files as they are here
  python3 scripts/ci/features_gate.py --at REF   judges a commit

Every feature of every Cargo.toml stands in scripts/ci/features.txt: `folder | features | kind | reason`. The kinds:
  harmless   a program with it checks as much as one without it. It must not turn on a feature that weakens
  weakens    the program carries a mark: this crate gives it, or a feature of another crate that this one turns on
  unmarked   it weakens and has no mark yet. The reason names the row of the ledger. New ones are not for this list
A crate that turns such a feature on for its normal dependencies is refused: then every program with that crate has it.

Ends: 0 nothing found, 1 something found (each is printed), 3 it could not judge. 3 is not green.
"""
import argparse, pathlib, posixpath, re, subprocess, sys, tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
LIST = "scripts/ci/features.txt"
KINDS = ("harmless", "weakens", "unmarked")
FEWEST = 50  # manifests with features. Fewer means that this gate looks in the wrong place
MARK = re.compile(r'weakened!\s*\(\s*"([A-Za-z0-9._-]+)"|AZLIN-BUILD-MARKER:([A-Za-z0-9._-]+):')


def git(root, *words, data=None):
    return subprocess.run(["git", "-C", str(root), *words], input=data, capture_output=True, check=True, timeout=300).stdout


def of_commit(root, ref):
    """The manifests, the sources that hold a mark and the list, by their paths at a commit."""
    names = git(root, "ls-tree", "-r", "--name-only", ref).decode().splitlines()
    marked = subprocess.run(["git", "-C", str(root), "grep", "-l", "-E", r"weakened!|AZLIN-BUILD-MARKER:", ref, "--", "*.rs"], capture_output=True, timeout=300)
    if marked.returncode not in (0, 1): raise ValueError(marked.stderr.decode())
    sources = {line.split(":", 1)[1] for line in marked.stdout.decode().splitlines()}
    wanted = [n for n in names if posixpath.basename(n) == "Cargo.toml" or n in sources or n == LIST]
    raw, at, out = git(root, "cat-file", "--batch", data="".join(f"{ref}:{n}\n" for n in wanted).encode()), 0, {}
    for name in wanted:
        end = raw.index(b"\n", at)
        size = int(raw[at:end].split()[2])
        out[name], at = raw[end + 1:end + 1 + size].decode(), end + size + 2
    return out


def of_disk(root):
    out = {}
    for name in git(root, "ls-files", "--", "*Cargo.toml", "*.rs", LIST).decode().splitlines():
        text = (root / name).read_text(encoding="utf-8", errors="replace")
        if not name.endswith(".rs") or MARK.search(text): out[name] = text
    return out


def rows_of(text):
    """{(folder, feature): (kind, reason)}"""
    rows = {}
    for n, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"): continue
        parts = [p.strip() for p in line.split(" | ")]
        if len(parts) != 4 or parts[2] not in KINDS or len(parts[3].split()) < 3: raise ValueError(f"{LIST}:{n}: not `folder | features | kind | reason`")
        if parts[2] == "unmarked" and not re.search(r"\bS\d{4}\b", parts[3]): raise ValueError(f"{LIST}:{n}: `unmarked` names the row of the ledger")
        for feature in parts[1].split():
            if (parts[0], feature) in rows: raise ValueError(f"{LIST}:{n}: {parts[0]} {feature} stands there twice")
            rows[parts[0], feature] = (parts[2], parts[3])
    return rows


class Tree:
    def __init__(self, files):
        self.manifests = {posixpath.dirname(n) or ".": tomllib.loads(t) for n, t in files.items() if posixpath.basename(n) == "Cargo.toml"}
        self.features = {(folder, f): on for folder, m in self.manifests.items() if "package" in m for f, on in m.get("features", {}).items()}
        self.marks = set()
        for name, text in files.items():
            if not name.endswith(".rs"): continue
            home = posixpath.dirname(name)
            while home and home not in self.manifests: home = posixpath.dirname(home)
            self.marks |= {(home or ".", one or two) for one, two in MARK.findall(text)}

    def path_of(self, folder, how):
        """The folder of a dependency that is in this repository."""
        base = folder
        if isinstance(how, dict) and how.get("workspace"): return None
        path = how.get("path") if isinstance(how, dict) else None
        return posixpath.normpath(posixpath.join(base, path)) if path else None

    def shared(self, folder, name):
        """What the workspace above says about a dependency that is taken over from it."""
        at = folder
        while True:
            table = self.manifests.get(at, {}).get("workspace", {})
            if name in table.get("dependencies", {}): return at, table["dependencies"][name]
            if at in (".", ""): return None
            at = posixpath.dirname(at) or "."

    def dependencies(self, folder, kinds):
        """(name in this manifest, folder or None, features that are turned on)"""
        manifest = self.manifests[folder]
        for table in [manifest, *manifest.get("target", {}).values()]:
            for kind in kinds:
                for name, how in table.get(kind, {}).items():
                    on = list(how.get("features", [])) if isinstance(how, dict) else []
                    base = folder
                    if isinstance(how, dict) and how.get("workspace"):
                        found = self.shared(folder, name)
                        if found is None: continue
                        base, how = found
                        on += how.get("features", []) if isinstance(how, dict) else []
                    yield name, self.path_of(base, how), on

    def turns_on(self, folder, feature):
        """The features that this one turns on directly."""
        places = {name: at for name, at, _ in self.dependencies(folder, ("dependencies", "build-dependencies", "dev-dependencies")) if at}
        for word in self.features.get((folder, feature), []):
            if word.startswith("dep:"): continue
            if "/" in word:
                name, other = word.split("/", 1)
                at = places.get(name.rstrip("?"))
                if at: yield at, other
            else:
                yield folder, word

    def reach(self, start):
        seen, todo = set(), [start]
        while todo:
            for more in self.turns_on(*todo.pop()):
                if more not in seen:
                    seen.add(more)
                    todo.append(more)
        return seen


def judge(files):
    """Sentences about what is wrong."""
    if LIST not in files: raise ValueError(f"no {LIST}")
    tree, rows, bad = Tree(files), rows_of(files[LIST]), []
    for folder, feature in sorted(set(tree.features) - set(rows)):
        bad.append(f"{folder}: the feature {feature} stands nowhere in {LIST}: does it weaken a check?")
    for folder, feature in sorted(set(rows) - set(tree.features)):
        bad.append(f"{LIST}: {folder} has no feature {feature}")
    kind = lambda at: rows.get(at, ("harmless", ""))[0]
    for at in sorted(set(rows) & set(tree.features)):
        reached = tree.reach(at)
        if kind(at) == "harmless":
            bad += [f"{at[0]}: {at[1]} is called harmless and turns on {f} of {d}, which is not" for d, f in sorted(reached) if kind((d, f)) != "harmless"]
            if at in tree.marks: bad.append(f"{at[0]}: {at[1]} is called harmless and has a mark")
        else:
            is_marked = at in tree.marks or any(more in tree.marks for more in reached)
            if kind(at) == "weakens" and not is_marked: bad.append(f"{at[0]}: {at[1]} weakens a check and gives no mark: `azlin_build_marker::weakened!`")
            if kind(at) == "unmarked" and is_marked: bad.append(f"{LIST}: {at[0]} {at[1]} has its mark now, so it is `weakens`")
    for folder in sorted(tree.manifests):
        if "package" not in tree.manifests[folder]: continue
        for name, place, on in tree.dependencies(folder, ("dependencies", "build-dependencies")):
            bad += [f"{folder}: every build of it turns on {f} of {name}, which weakens a check" for f in on if place and kind((place, f)) != "harmless"]
    return tree, bad


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--at")
    args = parser.parse_args(argv)
    try:
        tree, bad = judge(of_commit(ROOT, args.at) if args.at else of_disk(ROOT))
    except (ValueError, OSError, subprocess.SubprocessError, tomllib.TOMLDecodeError) as error:
        print(f"features_gate: could not judge: {error}", file=sys.stderr)
        return 3
    folders = {folder for folder, _ in tree.features}
    if len(folders) < FEWEST:
        print(f"features_gate: only {len(folders)} manifests with features: this is not the whole repository", file=sys.stderr)
        return 3
    print("\n".join(f"features_gate: {line}" for line in bad), file=sys.stderr) if bad else None
    print(f"features_gate: {len(tree.features)} features in {len(folders)} manifests, {len(bad)} found")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
