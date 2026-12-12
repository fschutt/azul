#!/usr/bin/env python3
"""branch-patch.py <throwaway worktree> <rev of the branch> <base rev> [--header <file>] > out.patch

Makes a store patch from a branch of a Wasmer pull request: the diff of the branch against the base, without the unit tests the branch added.

The worktree is a detached checkout of a clone of Wasmer that this script may overwrite: it runs `git checkout -f --detach <rev>` there. A test module is
a block at the left margin that starts with the line `#[cfg(test)]`, then `mod <name> {`, and ends with the first line that is only `}`. For every file
that the branch changed: a test module that the base has under the same name is replaced by the one of the base (the tests of the branch are gone, the tests
that the base had stay); a test module that the base does not have is removed. Then it prints the header (if any) and `git diff <base>` of the changed files, and on stderr the sha384 of that text.
Run it on the laptop: it needs git and python, nothing is built.
"""
import hashlib
import re
import subprocess
import sys

TEST_MODULE = re.compile(r"^#\[cfg\(test\)\]\nmod (\w+) \{\n.*?^\}\n", re.S | re.M)


def git(tree, *args, check=True):
    r = subprocess.run(["git", "-C", tree] + list(args), capture_output=True, text=True)
    if check and r.returncode != 0:
        sys.exit("git %s failed: %s" % (" ".join(args), r.stderr.strip()[:300]))
    return r.stdout


def main(argv):
    header = None
    if "--header" in argv:
        i = argv.index("--header")
        header = open(argv[i + 1]).read()
        del argv[i : i + 2]
    if len(argv) != 3:
        print(__doc__)
        return 2
    tree, rev, base = argv
    git(tree, "checkout", "-q", "-f", "--detach", rev)
    files = [f for f in git(tree, "diff", "--name-only", base, "HEAD").split("\n") if f]
    for f in files:
        path = tree + "/" + f
        text = open(path).read()
        if not TEST_MODULE.search(text):
            continue
        old = subprocess.run(["git", "-C", tree, "show", "%s:%s" % (base, f)], capture_output=True, text=True).stdout
        base_modules = {m.group(1): m.group(0) for m in TEST_MODULE.finditer(old)}

        def swap(m):
            if m.group(1) in base_modules:
                return base_modules[m.group(1)]
            return "\x00"  # removed, with the blank line in front of it, below

        new = TEST_MODULE.sub(swap, text)
        new = re.sub(r"\n+\x00", "\n", new)
        new = new.replace("\x00", "")
        open(path, "w").write(new)
        sys.stderr.write("%s: tests of the branch removed (modules: %s)\n" % (f, ", ".join(m.group(1) for m in TEST_MODULE.finditer(text))))
    diff = git(tree, "diff", base, "--", *files)
    out = (header.rstrip("\n") + "\n\n" if header else "") + diff
    sys.stderr.write("sha384 %s, %d bytes, files: %s\n" % (hashlib.sha384(out.encode()).hexdigest(), len(out), ", ".join(files)))
    sys.stdout.write(out)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
