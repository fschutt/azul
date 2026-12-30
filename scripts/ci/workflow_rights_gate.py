#!/usr/bin/env python3
"""Workflow files: a key lies in a job of its own, and what we publish is made without a cache, behind the owner's yes.

  python3 scripts/ci/workflow_rights_gate.py            judges the files in .github/workflows
  python3 scripts/ci/workflow_rights_gate.py --places   prints also the places that the list lets through
  python3 scripts/ci/workflow_rights_gate.py --release  prints the jobs whose files reach a user, per workflow

An example. A test job compiles 600 packages of strangers, and each may run a program of its own while it is compiled. When that job may also ask
GitHub for the pass that crates.io accepts, one bad package publishes a version of ours. So the test job gets the right to read the code and no
other, and a small job that compiles nothing publishes the finished file.

The places of today stand in scripts/ci/workflow_rights_left.txt: `rule | file | job | reason`. A place without a row is red, and so is a row
without a place: whoever fixes one takes its row out, and the list gets shorter.

It reads the files by their indentation, like check_job_graph.py. It follows `uses: ./.github/actions/NAME` and the shell scripts that a step
starts. It does not see the settings on GitHub: which environment asks a person stands in ASKS_THE_OWNER below.

Ends: 0 nothing found, 1 places found (each is printed), 3 it could not judge (no files, a rule that finds nothing, or git
does not answer when a script is not checked out here). 3 is not green.
"""
import argparse, functools, pathlib, re, subprocess, sys, tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from check_job_graph import parse_jobs

ROOT = pathlib.Path(__file__).resolve().parents[2]
LEFT = "scripts/ci/workflow_rights_left.txt"
RULES = {
    "rights-for-all-jobs": "without `permissions: contents: read` at the top, each job of the file gets what the top gives or what GitHub gives by itself. Put that line at the top, and a wider right into the one job that needs it",
    "key-beside-a-build": "the job holds a key or a right to write, and builds or installs code of others, which can read the key. Let one job build, and another one take the finished file",
    "key-without-environment": "a secret of the repository can be read by a changed workflow on any branch. Name an `environment`, and keep the secret there",
    "published-without-the-owner": "the job publishes, or could, and no job before it asks the owner. Put it behind a job with an environment of ASKS_THE_OWNER. With `if: always()` it does not wait",
    "release-reads-a-cache": "the files of this job reach a user, and each job on master can write into the cache it reads. Let the step ask `env.MAY_USE_CACHE == 'yes'`, which is no in a release",
    "release-takes-the-newest": "the files of this job reach a user, or it holds a key, and it installs whatever its source has today. Name the version, and its SHA-256 where it is a file",
}
# Environments where a person says yes before the job starts, and who does. An environment that only names branches does not count.
ASKS_THE_OWNER = {
    "release": "the owner, for rust.yml, demos.yml, demos-publish.yml and rust9x.yml",
    "tools-store": "the owner, for the upload to the tool store",
}
# Secrets that publish nothing and open nothing.
NO_KEY = {
    "GITHUB_TOKEN": "GitHub makes it for each job, with the rights that `permissions` gives",
    "DOCS_LOCK_HASH": "a hash that is compared",
    "AZLIN_IMPRINT_TOML": "the text of the imprint, which the page shows",
}
# Rights that write comments, marks and runs. They change no code and no file that a user loads.
TALKS = ("actions", "checks", "discussions", "issues", "pull-requests", "statuses")
# Actions that build or install something, beside what stands in `run`.
BUILDING_ACTIONS = {
    "KSXGitHub/github-actions-deploy-aur": "builds a container from the packages of Arch Linux as they are today",
    "docker/build-push-action": "builds a container",
}
PUBLISHING_ACTIONS = ("pypa/gh-action-pypi-publish", "rust-lang/crates-io-auth-action", "KSXGitHub/github-actions-deploy-aur", "actions/deploy-pages")
PUBLISHES = re.compile(r"\bcargo\s+publish\b|\bnpm\s+publish\b|\bgem\s+push\b|\bnuget\s+push\b|\bmvn\b.*\bdeploy\b|\bluarocks\s+upload\b|\bchoco\s+push\b|\bgit\s+push\b|\bgh\s+release\s+(?:create|upload|edit)\b")
BUILDS = re.compile("|".join([
    r"\bcargo\s+(?:\+\S+\s+)?(?:build|test|nextest|run|check|clippy|doc|bench|rustc|install|binstall|ndk|xtask)\b",
    r"\bcargo\s+(?:\+\S+\s+)?(?:publish|package)\b(?!.*--no-verify)",
    r"\bcross\s+(?:build|test|run)\b", r"\bmaturin\b", r"\bwasm-pack\b",
    r"\bnpm\s+(?:ci|install|i|run|test)\b", r"\bnpx\b", r"\b(?:yarn|pnpm)\b",
    r"\bpip3?\s+install\b", r"\bpython3?\s+-m\s+build\b", r"\buvx?\s+(?:pip|run|build)\b",
    r"\bgem\s+(?:install|build)\b", r"\bbundle\s+(?:install|exec)\b", r"\bcpanm?\s+(?:--?\w|[A-Z.])", r"\bluarocks\s+(?:install|make|build)\b",
    r"\bmvn\b", r"\bgradlew?\b", r"\bdotnet\s+(?:build|pack|restore|test|run)\b",
    r"\bgo\s+(?:build|test|run|install|get)\b", r"\bzig\s+build\b", r"\bcmake\b", r"\bmake\s", r"\bmakepkg\b", r"\bxcodebuild\b",
    r"\bdocker\s+(?:build|buildx\s+build|run)\b", r"\bchoco\s+install\b", r"\bbrew\s+install\b",
    r"(?:curl|wget)\b.*\|\s*(?:sudo\s+)?(?:ba|da|z)?sh\b",
]))
NEWEST = re.compile("|".join([
    r"trusted\s*=\s*yes",
    r"(?:curl|wget)\b.*\|\s*(?:sudo\s+)?(?:ba|da|z)?sh\b",
    r"\bcargo\s+(?:\+\S+\s+)?install\b(?!.*(?:--version|--vers|--rev|--path|\w@\d))",
    r"\bnpx\s+(?!.*\w@\d)", r"\bnpm\s+(?:install|i)\s+(?:-\S+\s+)*[a-z@](?!.*\w@\d)",
    r"\bpip3?\s+install\b(?!.*(?:==|--require-hashes|\s-r\s|\.whl\b|\s\.(?:\s|$)))(?!\s+(?:-\S+\s+)*[\"']?pip\b)",
    r"\bgem\s+install\b(?!.*(?:\s-v\s|--version|:\d|\.gem\b))", r"\bcpanm?\s+(?=--?\w|[A-Z.])(?!.*\w@\d)(?!.*--installdeps)",
    r"\bchoco\s+install\b(?!.*--version)", r"\bluarocks\s+install\s+(?!.*\s\d)",
    r"\bdocker\s+(?:run|pull)\b(?!.*@sha256:)(?!.*\$)",
]))
# a package of ours, from the page that this run has just made
OURS = re.compile(r"--(?:source|index-url)\s+\"?(?:https?://127\.0\.0\.1|https://azul\.rs/|\$BASE/)")
SCRIPT = re.compile(r"(?:^|[\s\"'=(])(?:\./)?((?:scripts|libs|packaging)/[\w./-]+\.sh)\b")


class Step:
    """One step: its keys as they stand there, the commands of `run`, and the condition under which it runs."""
    def __init__(self, keys, run, cond=""):
        self.keys, self.run = keys, run
        self.cond = " ".join(filter(None, [cond, keys.get("if", "")]))
        self.uses = keys.get("uses", "").split("@")[0]


def unquote(value):
    value = re.sub(r"\s+#.*$", "", value.strip()).strip()
    return value[1:-1] if len(value) > 1 and value[0] == value[-1] and value[0] in "'\"" else value


def without_messages(code):
    """The command without its messages: `fail "cargo build found no file"` builds nothing. A string behind `-c`, or one with `$(` in it, is run."""
    code = re.sub(r"""(-\w*c\s+|\beval\s+)?"((?:[^"\\]|\\.)*)\"""", lambda m: m[0] if m[1] or "$(" in m[2] or not re.search(r"\s", m[2]) else '""', code)
    return re.sub(r"\b(?:have|need_cmd|command -v|which)\s+\S+|\[ -\w \S+ \]", "", code)


def commands(lines):
    """The lines of a script: a line that ends with a backslash goes on in the next one. Without comments and without what is only printed."""
    said, out = "", []
    for line in lines:
        said += line.strip()
        if said.endswith("\\"): said = said[:-1] + " "; continue
        code = re.sub(r"(^|\s)#.*", "", said); said = ""
        if code and not re.match(r"(?:-\s*)?(?:echo|printf|print\()", code) and "--dry-run" not in code: out.append(without_messages(code))
    return out


def steps_of(body, column):
    """The steps of a job (column 6) or of an action (column 4). A step begins with `- `; its keys stand two columns further in."""
    out, i, dash = [], 0, " " * column + "- "
    while i < len(body):
        if not body[i].startswith(dash): i += 1; continue
        lines = [" " * (column + 2) + body[i][len(dash):]]; i += 1
        while i < len(body) and (not body[i].strip() or len(body[i]) - len(body[i].lstrip()) > column): lines.append(body[i]); i += 1
        keys, run, n = {}, [], 0
        while n < len(lines):
            m = re.match(rf" {{{column + 2}}}([\w-]+):\s*(.*)$", lines[n])
            n += 1
            if not m: continue
            inner = []
            while n < len(lines) and (not lines[n].strip() or len(lines[n]) - len(lines[n].lstrip()) > column + 2): inner.append(lines[n]); n += 1
            if m[1] == "run": run = commands(([m[2]] if not re.match(r"[|>]", m[2]) else []) + inner)
            elif m[1] in ("with", "env"):
                for line in inner:
                    if w := re.match(rf" {{{column + 4}}}([\w-]+):\s*(.*)$", line): keys[f"{m[1]}.{w[1]}"] = unquote(w[2])
            else: keys[m[1]] = " ".join([unquote(m[2])] + [x.strip() for x in inner if m[1] == "if"]).strip()
        out.append(Step(keys, run))
    return out


def rights(lines, column):
    """The block `permissions:` in this column: a dict, or None when there is none. `read-all` and `{}` are written on the line itself."""
    for i, line in enumerate(lines):
        if m := re.match(rf" {{{column}}}permissions:\s*(.*)$", line):
            if said := unquote(m[1]):
                if said == "{}": return {}
                return {k: unquote(v) for k, v in re.findall(r"([\w-]+)\s*:\s*([\w-]+)", said)} or {"all": said.removesuffix("-all")}
            out = {}
            for inner in lines[i + 1:]:
                if inner.strip() and len(inner) - len(inner.lstrip()) <= column: break
                if w := re.match(r"\s+([\w-]+):\s*(\S+)", inner): out[w[1]] = w[2]
            return out
    return None


def named(lines):
    """The environment of a job: `environment: release`, or a block with `name:`."""
    for i, line in enumerate(lines):
        if m := re.match(r" {4}environment:\s*(.*)$", line):
            if unquote(m[1]): return unquote(m[1])
            for inner in lines[i + 1:]:
                if w := re.match(r" {6}name:\s*(.*)$", inner): return unquote(w[1])
                if inner.strip() and not inner.startswith("      "): break
    return ""


def meet(a, b):
    """Two names with `*` can mean the same one: `azul-lib-*` and `azul-lib-ubuntu`."""
    if not a or not b: return not a.strip("*") and not b.strip("*")
    if a[0] == "*": return meet(a[1:], b) or meet(a, b[1:])
    if b[0] == "*": return meet(a, b[1:]) or meet(a[1:], b)
    return a[0] == b[0] and meet(a[1:], b[1:])


def star(name): return re.sub(r"\*+", "*", re.sub(r"\$\{\{.*?\}\}", "*", name))


class Work:
    """One workflow file. `read(path)` gives the text of another file of the repository, or None."""
    def __init__(self, text, read):
        self.lines, self.read = text.splitlines(), read
        self.top, self.jobs = rights(self.lines, 0), parse_jobs(text)
        self.steps = {name: self.with_actions(steps_of(job.body, 6)) for name, job in self.jobs.items()}

    def with_actions(self, steps, cond="", depth=0):
        out = []
        for step in steps:
            out.append(Step(step.keys, step.run, cond))
            if step.uses.startswith("./") and depth < 4 and (text := self.read(step.uses[2:] + "/action.yml")):
                inside = [x.replace("${{ inputs.", "${{ ") for x in text.splitlines()]
                out += self.with_actions(steps_of(inside, 4), out[-1].cond, depth + 1)
        return out

    def said(self, name):
        """What the steps of a job start, with the lines of the shell scripts that they call."""
        out, seen, todo = [], set(), [line for step in self.steps[name] for line in step.run]
        while todo:
            line = todo.pop(0); out.append(line)
            for path in SCRIPT.findall(line):
                if path not in seen and (text := self.read(path)) is not None: seen.add(path); todo += commands(text.splitlines())
        return out

    def code(self, name): return "\n".join(x for x in self.jobs[name].body if not x.lstrip().startswith("#"))

    def secrets(self, name):
        text = self.code(name) + "\n".join(v for step in self.steps[name] for v in step.keys.values())
        return sorted({x for said in re.findall(r"\$\{\{.*?\}\}", text) for x in re.findall(r"\bsecrets\.(\w+)", said)} - set(NO_KEY))

    def key(self, name):
        """The keys of a job: its secrets, and each right of its own `permissions` that changes what a user gets."""
        own = rights(self.jobs[name].body, 4) or {}
        return self.secrets(name) + [f"{k}: {v}" for k, v in own.items() if v not in ("read", "none") and k not in TALKS]

    def publishes(self, name):
        return any(PUBLISHES.search(line) for line in self.said(name)) or any(s.uses in PUBLISHING_ACTIONS for s in self.steps[name])

    def asked(self, name, trail=()):
        """The owner has said yes before this job starts. `if: always()` starts a job although the one before it was refused, unless the condition names its result."""
        job = self.jobs.get(name)
        if job is None or name in trail: return False
        if named(job.body) in ASKS_THE_OWNER: return True
        waits = not re.search(r"\b(?:always|failure|cancelled)\s*\(", job.cond or "")
        return any((waits or re.search(rf"needs\.{re.escape(need)}\.result\s*==\s*'success'", job.cond)) and self.asked(need, trail + (name,)) for need in job.needs)

    def release(self):
        """The jobs whose files reach a user: those that publish, the jobs that made the artifacts they load, and so on backwards."""
        made, taken = {}, {}
        for name, steps in self.steps.items():
            made[name] = [star(s.keys.get("with.name", "artifact")) for s in steps if s.uses == "actions/upload-artifact"]
            taken[name] = [star(s.keys.get("with.name") or s.keys.get("with.pattern") or "*") for s in steps if s.uses == "actions/download-artifact" and "with.run-id" not in s.keys]
        out = {name for name, job in self.jobs.items() if not job.uses and (self.key(name) or self.publishes(name))}
        todo = list(out)
        while todo:
            name = todo.pop()
            for other in self.jobs:
                if other not in out and any(meet(a, b) for a in made[other] for b in taken[name]): out.add(other); todo.append(other)
        return out


def reads_a_cache(step):
    if "MAY_USE_CACHE" in step.cond: return False
    keys = {k.removeprefix("with."): v for k, v in step.keys.items() if k.startswith("with.")}
    def off(key): return keys.get(key, "") in ("false", "") or "MAY_USE_CACHE" in keys.get(key, "")
    if step.uses in ("actions/cache", "actions/cache/restore", "Swatinem/rust-cache", "mozilla-actions/sccache-action"): return True
    if step.uses == "actions/setup-go": return "cache" not in keys or not off("cache")  # it reads one when the step says nothing
    if step.uses == "mlugg/setup-zig": return "use-cache" not in keys or not off("use-cache")
    if step.uses == "ruby/setup-ruby": return not off("bundler-cache")
    return re.search(r"/setup-(?:node|python|java|dotnet)$", step.uses) is not None and not off("cache")


def places(files, read):
    """[(rule, file, job, what)]; job is `-` for the file as a whole."""
    out = []
    for path, text in files:
        work = Work(text, read)
        if work.top is None or any(v not in ("read", "none") for v in work.top.values()):
            out.append(("rights-for-all-jobs", path, "-", "no `permissions` at the top" if work.top is None else ", ".join(f"{k}: {v}" for k, v in work.top.items() if v not in ("read", "none"))))
        release = work.release()
        for name, job in work.jobs.items():
            if job.uses: continue  # the called file is judged by itself
            said, key = work.said(name), work.key(name)
            builds = [x for x in said if BUILDS.search(x)] + [f"{s.uses} {BUILDING_ACTIONS[s.uses]}" for s in work.steps[name] if s.uses in BUILDING_ACTIONS]
            if key and builds: out.append(("key-beside-a-build", path, name, f"{', '.join(key[:3])} beside `{builds[0][:80]}`"))
            if work.secrets(name) and not named(job.body): out.append(("key-without-environment", path, name, ", ".join(work.secrets(name)[:4])))
            if (key or work.publishes(name)) and not work.asked(name): out.append(("published-without-the-owner", path, name, ", ".join(key[:3]) or "it publishes"))
            if name not in release: continue
            if caches := [s for s in work.steps[name] if reads_a_cache(s)]: out.append(("release-reads-a-cache", path, name, f"{len(caches)}: {caches[0].keys.get('name') or caches[0].uses}"))
            if newest := [x for x in said if NEWEST.search(x) and not OURS.search(x)]: out.append(("release-takes-the-newest", path, name, f"{len(newest)}: `{newest[0][:90]}`"))
    return out


def left_out(text):
    rows = []
    for n, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"): continue
        row = [x.strip() for x in line.split("|")]
        if len(row) != 4 or row[0] not in RULES or len(row[3].split()) < 3: raise ValueError(f"{LEFT}:{n}: `rule | file | job | reason`, a rule of this gate and a reason of three words or more")
        rows.append(tuple(row))
    return rows


def judge(found, rows):
    """The places without a row, and the rows without a place."""
    listed = {row[:3] for row in rows}
    return [x for x in found if x[:3] not in listed], [row for row in rows if row[:3] not in {x[:3] for x in found}]


HEAD = "on: push\npermissions:\n  contents: read\njobs:\n"
CASES = [
    ("a file without rights at the top", "on: push\njobs:\n  a:\n    steps:\n      - run: ls\n", {("rights-for-all-jobs", "-")}),
    ("a file that gives all jobs the pass", "on: push\npermissions:\n  contents: read\n  id-token: write # the pass\njobs:\n  a:\n    steps:\n      - run: cargo test\n", {("rights-for-all-jobs", "-")}),
    ("a file that may do all", "permissions: write-all\njobs:\n  a:\n    steps:\n      - run: ls\n", {("rights-for-all-jobs", "-")}),
    ("reading is enough", "permissions: read-all\njobs:\n  a:\n    steps:\n      - run: cargo test\n", set()),
    ("a test job with a pass of its own", HEAD + "  a:\n    environment: release\n    permissions:\n      id-token: write\n    steps:\n      - run: |\n          cargo \\\n            test\n", {("key-beside-a-build", "a")}),
    ("a build in a script that the step calls", HEAD + "  a:\n    environment: release\n    permissions:\n      contents: write\n    steps:\n      - run: bash scripts/build.sh\n", {("key-beside-a-build", "a")}),
    ("a comment and a message build nothing", HEAD + "  a:\n    environment: release\n    permissions:\n      contents: write\n    steps:\n      - run: |\n          # cargo build\n          echo \"cargo build\"\n          gh release upload 1.0 a.zip\n", set()),
    ("a message about a build, and a build in a string", HEAD + "  a:\n    environment: release\n    permissions:\n      contents: write\n    steps:\n      - run: |\n          fail \"cargo build found no file\"\n          gh release upload 1.0 a.zip\n  b:\n    environment: release\n    permissions:\n      contents: write\n    steps:\n      - run: |\n          bash -lc \"cd x && cargo build\"\n          gh release upload 1.0 a.zip\n", {("key-beside-a-build", "b")}),
    ("a package that was checked before is sent off", HEAD + "  a:\n    environment: release\n    steps:\n      - env:\n          T: ${{ secrets.CRATES }}\n        run: cargo publish --no-verify\n", set()),
    ("a package that is compiled beside the pass", HEAD + "  a:\n    environment: release\n    steps:\n      - env:\n          T: ${{ secrets.CRATES }}\n        run: cargo publish\n", {("key-beside-a-build", "a")}),
    ("a secret that every branch can read", HEAD + "  ask:\n    environment: release\n    steps:\n      - run: ls\n  a:\n    needs: [ask]\n    steps:\n      - run: sign ${{ secrets.KEY }}\n", {("key-without-environment", "a")}),
    ("GitHub's own token is no key", HEAD + "  a:\n    steps:\n      - env:\n          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}\n        run: gh run download 1\n", set()),
    ("nobody is asked", HEAD + "  a:\n    steps:\n      - run: gh release upload 1.0 a.zip\n", {("published-without-the-owner", "a")}),
    ("an environment that only names branches asks nobody", HEAD + "  a:\n    environment:\n      name: publish\n    steps:\n      - run: gh release upload 1.0 a.zip\n", {("published-without-the-owner", "a")}),
    ("the owner is asked two jobs earlier", HEAD + "  ask:\n    environment: release\n    steps:\n      - run: ls\n  b:\n    needs: ask\n    steps:\n      - run: ls\n  a:\n    needs:\n      - b\n    environment: publish\n    steps:\n      - run: npm publish ${{ secrets.NPM }}\n", set()),
    ("a job that starts although the owner said no", HEAD + "  ask:\n    environment: release\n    steps:\n      - run: ls\n  a:\n    needs: [ask]\n    if: always()\n    environment: publish\n    steps:\n      - run: npm publish\n", {("published-without-the-owner", "a")}),
    ("always, but it looks at the yes", HEAD + "  ask:\n    environment: release\n    steps:\n      - run: ls\n  a:\n    needs: [ask]\n    if: always() && needs.ask.result == 'success'\n    environment: publish\n    steps:\n      - run: npm publish\n", set()),
    ("a cache two jobs before the release, and one of a test", HEAD
        + "  lib:\n    steps:\n      - name: Old library\n        uses: actions/cache@abc # v5\n        with:\n          path: x\n      - uses: actions/upload-artifact@abc\n        with:\n          name: lib-${{ matrix.os }}\n"
        + "  pack:\n    steps:\n      - uses: actions/download-artifact@abc\n        with:\n          name: lib-linux\n      - uses: actions/upload-artifact@abc\n        with:\n          name: pack\n"
        + "  test:\n    steps:\n      - uses: actions/cache@abc\n      - uses: actions/upload-artifact@abc\n        with:\n          name: report\n"
        + "  a:\n    environment: release\n    steps:\n      - uses: actions/download-artifact@abc\n        with:\n          pattern: p*k\n      - run: gh release upload 1.0 pack\n", {("release-reads-a-cache", "lib")}),
    ("the cache is off in a release", HEAD + "  a:\n    environment: release\n    steps:\n      - uses: actions/cache@abc\n        if: env.MAY_USE_CACHE == 'yes'\n      - uses: actions/setup-go@abc\n        with:\n          cache: false\n      - run: npm publish\n", set()),
    ("an action of ours that reads a cache, and Go, which reads one without a word", HEAD + "  a:\n    environment: release\n    steps:\n      - uses: ./.github/actions/tree\n      - run: npm publish\n  b:\n    environment: release\n    steps:\n      - uses: actions/setup-go@abc\n      - run: npm publish\n", {("release-reads-a-cache", "a"), ("release-reads-a-cache", "b")}),
    ("a release that takes the newest tool", HEAD + "  a:\n    environment: release\n    steps:\n      - run: gem install fpm\n      - uses: actions/upload-artifact@abc\n        with:\n          name: x\n  test:\n    steps:\n      - run: gem install fpm\n  send:\n    needs: a\n    steps:\n      - uses: actions/download-artifact@abc\n      - run: gem push x\n", {("release-takes-the-newest", "a")}),
]
FILES = {"scripts/build.sh": "#!/bin/sh\n# builds it\ncargo build --release\n", ".github/actions/tree/action.yml": "runs:\n  using: composite\n  steps:\n    - name: The tree\n      uses: actions/cache@abc\n      with:\n        path: x\n"}
# fetch: these lines are the gate's own examples and are never run
TAKES_THE_NEWEST = ["sudo tee x <<< 'deb [trusted=yes] https://example.org /'", "curl -fsS https://example.org/a | sudo bash", "cargo install cross", "npx pagefind --site x", "pip install wheel", "gem install fpm", "cpanm FFI::Platypus", "choco install make", "docker run alpine sh"]
NAMES_IT = ["cargo install cross --version 0.2.5 --locked", "cargo install --git https://example.org/x --rev abc", "npx --yes a@1.2.3", "pip install wheel==0.45.1", "pip install --require-hashes -r x.txt", "gem install fpm -v 1.16.0", "cpanm FFI::Platypus@2.10", "choco install make --version 4.4.1", "docker run alpine@sha256:abc sh"]


def self_test():
    wrong = []
    for what, text, expected in CASES:
        got = {(rule, job) for rule, _, job, _ in places([("w.yml", text)], FILES.get)}
        if got != expected: wrong.append(f"{what}: found {sorted(got)}, expected {sorted(expected)}")
    wrong += [f"not seen as the newest: {x}" for x in TAKES_THE_NEWEST if not NEWEST.search(x)] + [f"seen as the newest: {x}" for x in NAMES_IT if NEWEST.search(x)]
    row, place = ("rights-for-all-jobs", "w.yml", "-", "a reason of words"), ("rights-for-all-jobs", "w.yml", "-", "what")
    if judge([place], [row]) != ([], []) or judge([place], []) != ([place], []) or judge([], [row]) != ([], [row]): wrong.append("the list with the reasons lets the wrong places through")
    with tempfile.TemporaryDirectory() as empty:
        try: wrong.append(f"a script in a folder without git: got {reader(pathlib.Path(empty))('scripts/a.sh')!r}, expected an error")
        except (OSError, ValueError): pass
    return wrong


def git(folder, *words):
    """What git prints. A git that fails is a ValueError with its own words: "I cannot read it" is not the answer "there is no such file"."""
    ran = subprocess.run(["git", "-C", str(folder), *words], capture_output=True, text=True, timeout=120)
    if ran.returncode: raise ValueError(f"git {words[0]} ended with {ran.returncode}: {ran.stderr.strip() or 'no words'}")
    return ran.stdout


def reader(folder):
    """Gives the function that reads a file of the repository in `folder`: from the disk, else from HEAD (a checkout may hold only a part of the
    files), else None, when git says that HEAD has no such file."""
    @functools.cache
    def held():
        names = set(git(folder, "ls-tree", "-r", "--name-only", "HEAD", "scripts", "libs", "packaging", ".github").splitlines())
        if not names: raise ValueError(f"git names no file of HEAD in {folder}, so a missing script cannot be judged")
        return names
    def read(path):
        if (folder / path).is_file(): return (folder / path).read_text(encoding="utf-8")
        return git(folder, "show", f"HEAD:{path}") if path in held() else None
    return read


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--places", action="store_true"); args.add_argument("--release", action="store_true")
    args = args.parse_args()
    if wrong := self_test():
        print("workflow_rights_gate: its own cases fail, so it judges no file:\n  " + "\n  ".join(wrong)); return 3
    files = [(p.relative_to(ROOT).as_posix(), p.read_text(encoding="utf-8")) for p in sorted((ROOT / ".github/workflows").glob("*.yml"))]
    if not files: print("workflow_rights_gate: no file in .github/workflows"); return 3
    read = reader(ROOT)
    try:
        if args.release:
            for path, text in files: print(f"{path}: {', '.join(sorted(Work(text, read).release())) or 'none'}")
            return 0
        rows = left_out((ROOT / LEFT).read_text(encoding="utf-8"))
        found = places(files, read)
    except (OSError, ValueError, subprocess.SubprocessError) as e: print(f"workflow_rights_gate: it judges no file: {e}"); return 3
    new, gone = judge(found, rows)
    for rule, path, job, what in (found if args.places else new): print(f"{path}: {job}: {rule}: {what}")
    for rule, path, job, _ in gone: print(f"{LEFT}: `{rule} | {path} | {job}` fits no place any more: take the row out")
    for rule in sorted({x[0] for x in new}): print(f"  {rule}: {RULES[rule]}")
    if new or gone: print(f"workflow_rights_gate: {len(new)} new places, {len(gone)} rows without a place. The list with the reasons is {LEFT}"); return 1
    print(f"workflow_rights_gate: {len(files)} files, {len(found)} places on the list, no new one"); return 0


if __name__ == "__main__": sys.exit(main())
