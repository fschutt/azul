#!/usr/bin/env python3
"""grit-compare.py <wasmer> <grit.wasm> <empty scratch folder>

Runs the git commands our CI calls twice: with real git, and with grit under Wasmer. Each has
its own copy of an azul checkout and of its remote. After every command real git reads both
copies. A case passes when exit code, output and both repositories agree.

AZCI_BASE=<repository URL> tries it on another repository (for testing this script)."""
import difflib
import hashlib
import io
import os
import pathlib
import shutil
import subprocess
import sys
import tarfile
import time

WASMER, GRIT = sys.argv[1], sys.argv[2]
S = pathlib.Path(sys.argv[3]).resolve()
ENTRY = []  # flags that name the command when GRIT is a package
A, B = S / "git", S / "grit"  # each holds repo/, origin.git/ and home/
REPOS = ("repo", "origin.git", "wt", "fresh", "cloned", "hello")
DATE = "2026-01-02T03:04:05+0100"
ENV = {
    "GIT_AUTHOR_NAME": "azci", "GIT_AUTHOR_EMAIL": "azci@example.com", "GIT_AUTHOR_DATE": DATE,
    "GIT_COMMITTER_NAME": "azci", "GIT_COMMITTER_EMAIL": "azci@example.com", "GIT_COMMITTER_DATE": DATE,
    "GIT_CONFIG_NOSYSTEM": "1", "GIT_PAGER": "cat", "PAGER": "cat", "LANG": "C", "TZ": "UTC",
}
results = []


def real(cwd, *args, env=None, home=None):
    """Real git in a folder of copy A (or anywhere, for setting up)."""
    e = {k: v for k, v in os.environ.items() if k not in ("GH_TOKEN", "GITHUB_TOKEN")}
    e.update(ENV, HOME=str(home or A / "home"), **(env or {}))
    return subprocess.run(["git", *args], cwd=cwd, env=e, capture_output=True, timeout=600)


def must(cwd, *args, **kw):
    r = real(cwd, *args, **kw)
    if r.returncode:
        sys.exit(f"setup: git {' '.join(args)}: {r.stderr.decode(errors='replace')}")
    return r.stdout


def package(wasm):
    """grit starts itself for fetch, push and clone (`grit upload-pack`). A bare module has no
    command of that name, so the module goes into a package with the commands git and grit."""
    work = S / "package"
    work.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(wasm, work / "grit.wasm")
    (work / "wasmer.toml").write_text("\n".join([
        "[package]", 'name = "azci/grit"', 'version = "0.5.0"', 'description = "grit as git"', "",
        "[[module]]", 'name = "grit"', 'source = "grit.wasm"', "",
        "[[command]]", 'name = "git"', 'module = "grit"', 'runner = "wasi"', "",
        "[command.annotations.wasi]", 'atom = "grit"', 'exec_name = "git"', "",
        "[[command]]", 'name = "grit"', 'module = "grit"', 'runner = "wasi"', "",
        "[command.annotations.wasi]", 'atom = "grit"', 'exec_name = "grit"', ""]))
    out = S / "grit.webc"
    r = subprocess.run([WASMER, "package", "build", "--out", str(out), str(work)], capture_output=True, text=True)
    if r.returncode:
        print("package build failed, running the bare module:", (r.stdout + r.stderr)[-400:], flush=True)
        return None
    return str(out)


def grit(cwd, *args, env=None, net=False):
    # The copy has the same path inside as outside, so that real git can follow every
    # absolute path that grit writes (a worktree keeps two of them).
    flags = ["--volume", f"{B}:{B}", "--cwd", f"{B}/{cwd}"]
    if net:
        flags += ["--net", "--volume", "/etc/ssl/certs:/etc/ssl/certs",
                  "--env", "SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt"]
    for k, v in dict(ENV, HOME=f"{B}/home", **(env or {})).items():
        flags += ["--env", f"{k}={v}"]
    try:
        return subprocess.run([WASMER, "run", GRIT, *ENTRY, *flags, "--", *args], capture_output=True, timeout=300)
    except subprocess.TimeoutExpired:
        return subprocess.CompletedProcess(args, 124, b"", b"timeout after 300 s")


def norm(data, root):
    return data.replace(str(root).encode(), b"/w")


def state(root):
    """What real git sees in every repository of a copy."""
    seen = {}
    for name in REPOS:
        d = root / name
        if not d.is_dir():
            continue
        bare = name.endswith(".git")
        ask = [("HEAD", ["rev-parse", "HEAD"]), ("branch", ["symbolic-ref", "-q", "HEAD"]),
               ("refs", ["for-each-ref", "--format=%(refname) %(objectname)"]),
               ("config", ["config", "--local", "--list"])]
        if not bare:
            ask += [("index", ["ls-files", "-s"]), ("status", ["--no-optional-locks", "status", "--porcelain", "-uall"])]
        for what, args in ask:
            r = real(d, *args, home=root / "home")
            text = norm(r.stdout, root).decode(errors="replace")
            if what == "config":
                text = "\n".join(sorted(text.split("\n")))
            seen[f"{name} {what}"] = f"{r.returncode}:{text}"
        if not bare:  # the content of everything that differs from the index
            changed = real(d, "ls-files", "-z", "-m", "-o", "--exclude-standard", home=root / "home").stdout
            for path in changed.split(b"\0"):
                p = d / os.fsdecode(path)
                if path and p.is_file():
                    seen[f"{name} file {os.fsdecode(path)}"] = hashlib.sha1(p.read_bytes()).hexdigest()
    return seen


def resync():
    n = 1
    while (S / f"bad-{n}").exists():
        n += 1
    B.rename(S / f"bad-{n}")
    shutil.copytree(A, B, symlinks=True)
    for pointer in [B / "wt/.git", *B.glob("repo/.git/worktrees/*/gitdir")]:
        if pointer.is_file():
            pointer.write_text(pointer.read_text().replace(str(A), str(B)))


def report(label, problems, seconds, detail=""):
    ok = not problems
    results.append(ok)
    print(f"RESULT | {label} | {'ok' if ok else 'FAIL'} | {seconds} | {'; '.join(problems)}"[:400], flush=True)
    if detail and not ok:
        print(detail[:1500], flush=True)


def case(*args, cwd="repo", output=True, env=None, net=False, label=None):
    t0 = time.time()
    a = real(A / cwd, *args, env=env)
    t1 = time.time()
    b = grit(cwd, *args, env=env, net=net)
    t2 = time.time()
    problems, detail = [], ""
    if a.returncode != b.returncode:
        problems.append(f"exit {b.returncode}, git {a.returncode}")
    out_a, out_b = norm(a.stdout, A), norm(b.stdout, B)
    if output == "tar":
        same = tar_of(out_a) == tar_of(out_b)
    else:
        same = not output or out_a == out_b
    if not same:
        problems.append("output differs")
        if output != "tar":
            la, lb = out_a.decode(errors="replace").splitlines(), out_b.decode(errors="replace").splitlines()
            first = next((f"line {i + 1}: git {x[:150]!r} / grit {y[:150]!r}" for i, (x, y) in enumerate(zip(la, lb)) if x != y),
                         f"{len(la)} lines from git, {len(lb)} from grit")
            detail = "first difference, " + first + "\n"
            lines = difflib.unified_diff(out_a.decode(errors="replace").splitlines(), out_b.decode(errors="replace").splitlines(),
                                         "git", "grit", lineterm="", n=1)
            detail += "\n".join(list(lines)[:14])
    sa, sb = state(A), state(B)
    differs = sorted(k for k in sa.keys() | sb.keys() if sa.get(k) != sb.get(k))
    if differs:
        problems.append(f"repository differs: {', '.join(differs[:4])}")
    if problems and b.stderr:
        detail += "\ngrit says: " + b.stderr.decode(errors="replace")[:600]
    report(label or " ".join(args), problems, f"grit {t2 - t1:.1f}s, git {t1 - t0:.1f}s", detail)
    if differs:
        resync()


def tar_of(data):
    """Names, modes and contents of an archive, without its other metadata."""
    try:
        with tarfile.open(fileobj=io.BytesIO(data)) as tar:
            return [(m.name, m.mode & 0o111, tar.extractfile(m).read() if m.isfile() else m.linkname) for m in tar]
    except tarfile.TarError:
        return data


def both(change):
    """The same change to files in both copies."""
    change(A)
    change(B)


def append(path, text):
    def change(root):
        with open(root / path, "a") as f:
            f.write(text)
    return change


def write(path, text):
    def change(root):
        (root / path).parent.mkdir(parents=True, exist_ok=True)
        (root / path).write_text(text)
    return change


# ------------------------------------------------------------------ the two copies
base = S / "base"
(base / "home").mkdir(parents=True)
source = os.environ.get("AZCI_BASE", "https://github.com/fschutt/azul")
must(base, "clone", "-q", "--depth", "40", "--branch", "master", source, "repo", home=base / "home")
must(base, "clone", "-q", "--bare", "repo", "origin.git", home=base / "home")
must(base / "repo", "remote", "set-url", "origin", "../origin.git", home=base / "home")
must(base / "repo", "config", "user.name", "azci", home=base / "home")
must(base / "repo", "config", "user.email", "azci@example.com", home=base / "home")
# Real git abbreviates to as many characters as the repository needs (8 here), grit always to 7.
# A fixed length keeps that known difference out of every other case. Run 48910062516 showed it.
must(base / "repo", "config", "core.abbrev", "12", home=base / "home")
# WASIX has no executable bit: a checkout without it must not read as a change of every script (the
# advice to users is core.filemode=false). Real git decorates `log` only on a terminal, grit always.
must(base / "repo", "config", "core.filemode", "false", home=base / "home")
must(base / "repo", "config", "log.decorate", "no", home=base / "home")
shutil.copytree(base, A, symlinks=True)
shutil.copytree(base, B, symlinks=True)
files = must(A / "repo", "ls-files").count(b"\n")
print(f"scratch repository: azul master, {files} files, 40 commits")

pkg = package(GRIT)
if pkg:
    GRIT = pkg
    ENTRY += ["--entrypoint", "git"]
version = grit("repo", "--version")
print("grit --version:", version.returncode, version.stdout.decode(errors="replace").strip(), version.stderr.decode(errors="replace")[:600])

print("--- reading")
case("status", "--porcelain")
for args in ("HEAD", "--short HEAD", "--abbrev-ref HEAD", "--show-toplevel", "--git-dir", "--is-inside-work-tree",
             "--verify HEAD~3", "HEAD:Cargo.toml"):
    case("rev-parse", *args.split())
case("log", "--oneline", "-15")
case("log", "-1", "--format=%H%n%an%n%ae%n%ad%n%s")
case("log", "-3", "--date=iso", "--format=%h %cd")
case("log", "-1", "--date=local", "--format=%cd", env={"TZ": "Europe/Berlin"}, label="log --date=local, TZ=Europe/Berlin")
case("log", "-2", "--stat")
case("show", "--stat", "HEAD")
case("show", "HEAD:Cargo.toml")
case("show", "-s", "--format=%ct", "HEAD")
case("ls-files", "apps")
case("ls-files", "-s", "Cargo.toml")
case("config", "--get", "remote.origin.url")
case("remote", "-v")
case("ls-remote", "origin")
case("check-ignore", "-v", "target/x.o")
case("check-ignore", "Cargo.toml")
case("diff", "--name-status", "HEAD~5", "HEAD")
case("diff", "--stat", "HEAD~3", "HEAD")
case("diff", "HEAD~2", "HEAD")
case("archive", "--format=tar", "HEAD", "dll", output="tar")

print("--- changing files")
both(append("repo/Cargo.toml", "# azci scratch line\n"))
both(write("repo/apps/azci-scratch/new file.txt", "new\n"))
both(lambda root: (root / "repo/README.md").unlink())
case("status", "--porcelain")
case("status", "--short")
case("diff")
case("diff", "--stat")
case("diff", "--numstat")
case("diff", "--name-only")
case("diff", "--quiet")
case("diff", "--exit-code", "--stat", "Cargo.toml")
case("ls-files", "-m")
case("ls-files", "--others", "--exclude-standard")
case("add", "-A")
case("diff", "--cached", "--stat")
case("diff", "--cached", "--name-status")
case("commit", "-q", "-m", "a scratch change")
case("log", "--oneline", "-2")
case("config", "azci.probe", "yes")
case("tag", "v-azci-scratch")
case("tag", "-l", "v-azci*")
case("push", "-q", "origin", "HEAD:refs/heads/azci-pushed")

print("--- fetch and merge")


def upstream_commit(root):
    up = root / "up"
    must(root, "clone", "-q", "origin.git", "up", home=root / "home")
    (up / "azci-upstream.txt").write_text("from upstream\n")
    must(up, "add", "azci-upstream.txt", home=root / "home")
    must(up, "commit", "-q", "-m", "upstream change", home=root / "home")
    must(up, "push", "-q", "origin", "HEAD:refs/heads/azci-upstream", home=root / "home")


both(upstream_commit)
case("fetch", "-q", "origin")
case("merge", "-q", "--no-edit", "origin/azci-upstream")
case("log", "--oneline", "-4")

print("--- checkout")
case("checkout", "-q", "HEAD~10")
case("checkout", "-q", "master")
case("checkout", "-q", "-b", "azci-branch")
both(append("repo/Cargo.toml", "# to be thrown away\n"))
case("checkout", "--", "Cargo.toml")
case("checkout", "-q", "HEAD~5", "--", "apps")
case("checkout", "-q", "-f", "master")

print("--- apply")
patch = must(A / "repo", "diff", "--binary", "HEAD~6", "HEAD")
both(lambda root: (root / "p.patch").write_bytes(patch))
print(f"the patch: {len(patch)} bytes")
case("checkout", "-q", "HEAD~6")
case("apply", "--check", "../p.patch")
case("apply", "../p.patch")
case("status", "--porcelain", label="status after apply")
case("apply", "-R", "../p.patch")
case("apply", "--index", "../p.patch")
case("checkout", "-q", "-f", "master")

print("--- the rest")
case("sparse-checkout", "set", "apps")
case("status", "--porcelain", label="status in a sparse checkout")
case("sparse-checkout", "disable")
case("worktree", "add", "-q", "--detach", "../wt", "HEAD~1")
case("rev-parse", "HEAD", cwd="wt", label="rev-parse HEAD in the new worktree")
case("update-server-info", cwd="origin.git")
case("init", "-q", "../fresh")
both(write("fresh/a/b.txt", "first\n"))
case("add", ".", cwd="fresh", label="add . (new repository)")
case("commit", "-q", "-m", "first", cwd="fresh", label="commit (first of a new repository)")
case("clone", "-q", "../origin.git", "../cloned")
case("status", "--porcelain", cwd="cloned", label="status of the clone")
case("clone", "-q", "--depth", "1", "https://github.com/octocat/Hello-World", "../hello", net=True,
     label="clone over https")

print("--- the repositories grit wrote to")
for name in ("repo", "fresh", "cloned"):
    if (B / name).is_dir():
        r = real(B / name, "fsck", "--full", home=B / "home")
        report(f"git fsck of {name}", [] if r.returncode == 0 else [f"exit {r.returncode}"], "",
               (r.stdout + r.stderr).decode(errors="replace"))
print(f"grit-compare: {sum(results)} of {len(results)} cases agree with git")
