#!/usr/bin/env python3
"""vendor.py OUT: the sources of every crate of every tracked Cargo.lock in the folder OUT, as `cargo vendor --locked --versioned-dirs` writes them.
It downloads and copies, and runs no code of a crate.

`cargo vendor` refuses a tree in which one crate at one version comes from two commits of one repository, and azci and azrun may have the engine (our
fork of Wasmer) at two commits. Then there is one round for each commit, in a scratch checkout whose manifests name only that one. The tree of the
first round is the whole one; of the others only the crates of that commit are added, as `name-version@commit`, so that the gates read both.
"""
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

SOURCE = re.compile(r'^source = "git\+(?P<url>[^?"#]+)\?rev=(?P<rev>[0-9a-f]+)#', re.M)


def packages(lock):
    """(name, version, url, commit) of each package of a lock that comes from a commit of a git repository."""
    for block in lock.split("[[package]]")[1:]:
        name, version = (re.search(rf'^{key} = "([^"]+)"', block, re.M) for key in ("name", "version"))
        source = SOURCE.search(block)
        if name and version and source:
            yield name[1], version[1], source["url"], source["rev"]


def double(locks):
    """{repository: [commits]} where one crate at one version is there from more than one commit."""
    seen, out = {}, {}
    for name, version, url, rev in (package for lock in locks for package in packages(lock)):
        seen.setdefault((name, version, url), set()).add(rev)
    for (_, _, url), revs in seen.items():
        if len(revs) > 1:
            out[url] = sorted(set(out.get(url, [])) | revs)
    return out


def added(before, after):
    """The packages of a lock that another one does not have, as (name, version, source, checksum)."""
    def of(lock):
        found = set()
        for block in lock.split("[[package]]")[1:]:
            rows = dict(re.findall(r'^(name|version|source|checksum) = "([^"]+)"', block, re.M))
            found.add((rows.get("name"), rows.get("version"), rows.get("source"), rows.get("checksum")))
        return found
    return sorted(of(after) - of(before), key=str)


def vendor(root, locks, out, locked):
    sync = [word for lock in locks if lock != "Cargo.lock" for word in ("--sync", str(pathlib.Path(lock).with_name("Cargo.toml")))]
    command = ["cargo", "vendor", *(["--locked"] if locked else []), "--versioned-dirs", *sync, str(out)]
    subprocess.run(command, cwd=root, check=True, stdout=subprocess.DEVNULL)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    git = lambda *words, at=None: subprocess.run(["git", *words], cwd=at, check=True, capture_output=True, text=True).stdout
    root, out = pathlib.Path(git("rev-parse", "--show-toplevel").strip()), pathlib.Path(sys.argv[1]).resolve()
    guard = [sys.executable, str(root / "scripts/supply-chain/lockfile_guard.py"), "--list-locks"]
    locks = subprocess.run(guard, cwd=root, check=True, capture_output=True, text=True).stdout.split()
    twice = double([(root / lock).read_text() for lock in locks])
    if not twice:
        return vendor(root, locks, out, True)
    if len(twice) > 1:
        sys.exit(f"vendor.py: more than one repository is there at two commits, and it can take one: {', '.join(sorted(twice))}")
    (url, revs), = twice.items()
    with tempfile.TemporaryDirectory(prefix="sc-vendor-", dir=os.environ.get("AZ_SC_TMP")) as scratch:
        tree = pathlib.Path(scratch) / "tree"
        git("worktree", "add", "--quiet", "--detach", str(tree), "HEAD", at=root)
        try:
            tracked = git("ls-files", "*Cargo.toml", "*Cargo.lock", at=root).split("\n")[:-1]
            for number, rev in enumerate(revs):
                for file in tracked:  # also what is not committed yet
                    text = (root / file).read_text() if (root / file).is_file() else ""
                    if text and file.endswith("Cargo.toml") and url in text:
                        for other in revs:
                            text = text.replace(other, rev)
                    if text:
                        (tree / file).write_text(text)
                part = out if number == 0 else pathlib.Path(scratch) / rev
                vendor(tree, locks, part, False)
                # cargo has to take the other commit out of the lock here, so it runs without --locked. It may take away and never add.
                for lock in locks:
                    strange = added((root / lock).read_text(), (tree / lock).read_text())
                    if strange:
                        sys.exit(f"vendor.py: in the round of {rev[:12]} cargo took packages that {lock} does not name: {strange}")
                for name, version, at, commit in sorted({p for lock in locks for p in packages((root / lock).read_text())}):
                    if at == url and commit == rev and not (part / f"{name}-{version}").is_dir():
                        sys.exit(f"vendor.py: {name} {version} of {rev[:12]} is not in its round")
                    if at == url and commit == rev and number > 0:
                        shutil.move(part / f"{name}-{version}", out / f"{name}-{version}@{rev[:12]}")
                print(f"vendor.py: {url} at {rev[:12]}, round {number + 1} of {len(revs)}")
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", str(tree)], cwd=root, check=False)


if __name__ == "__main__":
    main()
