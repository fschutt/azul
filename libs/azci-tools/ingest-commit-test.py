#!/usr/bin/env python3
"""ingest-commit-test.py: which commit ingest.sh writes into the provenance of a tool that is built from this repository.

The function is read from ingest.sh (the text between `def provenance` and the next `def`) and run here, so the test covers the text that ingest.sh runs.
A wrong AZCI_REPO_COMMIT has to stop the run: the store would name a commit that the tool was not built from.
Run: python3 -I libs/azci-tools/ingest-commit-test.py"""
import os, pathlib, re, subprocess, tempfile

HERE = pathlib.Path(__file__).resolve().parent
m = re.search(r"^def provenance\(t\):.*?(?=\n\n\n)", (HERE / "ingest.sh").read_text(), re.S | re.M)
command = lambda args, check=False, text=False, **more: subprocess.run(args, capture_output=True, check=check, text=text, **more)  # stands for the function of ingest.sh
assert m, "ingest.sh has no provenance"
ROW = {"name": "t", "version": "1", "crate": "t"}


def said(repo, commit):
    """The base that provenance writes for a tool of ours, or the text of its refusal."""
    os.environ.pop("AZCI_REPO_COMMIT", None)
    os.environ.pop("AZCI_REPO_BRANCH", None)
    if commit is not None:
        os.environ["AZCI_REPO_COMMIT"] = commit
    env = {"os": os, "re": re, "command": command, "REPO": repo, "sysroot_row": lambda t: False}
    exec(m.group(0), env)
    try:
        return env["provenance"](ROW)["base"]
    except RuntimeError as why:
        return str(why)


with tempfile.TemporaryDirectory(prefix="ingest-commit-") as folder:
    folder = pathlib.Path(folder)
    plain, repo = folder / "plain", folder / "repo"
    plain.mkdir()
    repo.mkdir()
    git = lambda *a: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.org", *a], cwd=repo, capture_output=True, text=True, check=True).stdout.strip()
    git("init", "-q")
    git("commit", "-q", "--allow-empty", "-m", "one")
    head, other = git("rev-parse", "HEAD"), "ab" * 20
    for wrong in ("abc", "master", other + "0", other.upper(), other + "\nx"):
        assert "is not a commit" in said(plain, wrong), wrong
    assert said(plain, other)["commit"] == other, "an unpacked archive has no .git: the variable is all there is"
    assert "this checkout is at" in said(repo, other), "the variable of an earlier run"
    assert said(repo, head)["commit"] == head
    assert said(repo, None)["commit"] == head
print("ingest-commit-test: all passed")
