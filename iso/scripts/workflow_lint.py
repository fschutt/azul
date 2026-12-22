#!/usr/bin/env python3
"""workflow_lint.py - a structural lint of the repository's GitHub workflows and composite actions
(ARCH28 RF32, REVIEW28 T2-6, T2-9, T2-10, T2-13, T2-14; X-AR4-32, -33, -34).

    python3 scripts/workflow_lint.py                  lint .github/workflows/*.yml and .github/actions/*/action.yml
    python3 scripts/workflow_lint.py --runs           print every `run:` script as JSON (the Rust gate tests read this
                                                      instead of scanning YAML as text)
    python3 scripts/workflow_lint.py --rules          list the rules
    python3 scripts/workflow_lint.py FILE...          lint these files only

It parses the YAML (PyYAML); the 20-line indentation scanner it replaces could not tell a `run:` key from
a string that contains one, nor see `continue-on-error: true` on a line of its own. Exit 0: no finding;
1: findings (one line each: `path:line: RULE: what`); 2: a usage error.

PyYAML is required. Without it the lint says SKIP and exits 0 - unless AZ_REQUIRE=1 (CI sets it), when a
missing interpreter module FAILS: a gate that passes by not running is no gate.

The rules (never weaken one to make a workflow pass: fix the workflow; an exception is a row in the
tables below with its reason, and the tables only go down):

  WL1  `uses:` is `owner/repo@<40 hex>` with a version comment; a container image carries its digest.
  WL2  a top-level `permissions:` with `contents: read`; a write only where WRITE_PERMISSIONS lists it;
       no `write-all`, no `pull_request_target`.
  WL3  no `${{ inputs.* | github.event.* | steps.*.outputs.* | needs.*.outputs.* | matrix.* | vars.* |
       github.ref... }}` inside `run:` (or a github-script `script:`): hand the value over through `env:`
       and read it as "$NAME" (a value that is a number or a version is checked first).
  WL4  a secret appears only in the `env:` of a step whose `run:` installs and builds nothing (an install
       runs the packages' scripts, a build runs the dependencies' build scripts, with the secret in their
       environment): install in an earlier step, call the installed binary in this one.
  WL5  `actions/checkout` has `persist-credentials: false` unless CHECKOUT_PUSH lists the job.
  WL6  every tool install is pinned and recorded once, in scripts/tool-pins.toml: `cargo install X
       --version V --locked`, `pip install --require-hashes -r <hash-locked file>`, `npm install
       --ignore-scripts X@V`, an exact `toolchain:`, a download with its SHA-256 (`sha256sum -c`).
  WL7  a tag or ref input reaches a checkout only through .github/actions/release-tag, which checks its
       shape, that it is an annotated tag and that the default branch contains it.
  WL8  no 40-hex commit id outside `uses:` (azul's commit is iso/AZUL_CONTRACT's, read from the file).
  WL9  `concurrency.group` contains every dispatch input that selects what runs, so a partial dispatch
       cannot cancel a running full round (PARAMETERS lists the inputs that only size a run).
  WL10 no gate is excused: `continue-on-error: true` only where CONTINUE_ON_ERROR lists the step, and no
       `|| true` on a command that is a gate.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

RULES = {
    "WL1": "uses: is owner/repo@<40 hex> with a version comment; a container image carries its digest",
    "WL2": "a top-level permissions: contents: read; writes only where listed; no write-all, no pull_request_target",
    "WL3": "no ${{ inputs / github.event / steps outputs / matrix / vars / github.ref }} inside run: (use env:)",
    "WL4": "a secret only in the env: of a step whose run: installs and builds nothing",
    "WL5": "actions/checkout has persist-credentials: false unless the job is listed as needing to push",
    "WL6": "tool installs are pinned and match scripts/tool-pins.toml (cargo --version --locked, pip hashes, npm @v --ignore-scripts, SHA-256)",
    "WL7": "a tag or ref input reaches a checkout only through .github/actions/release-tag",
    "WL8": "no 40-hex commit id outside uses: (read iso/AZUL_CONTRACT)",
    "WL9": "concurrency.group contains every dispatch input that selects what runs",
    "WL10": "no gate is excused (continue-on-error, || true)",
}

# --- the exceptions, each with its reason (they only go down) -----------------------------------------

# WL2: workflow file -> (the scopes that may be `write`, why)
WRITE_PERMISSIONS = {
    "iso-kernel-check.yml": (
        {"contents", "pull-requests", "issues"},
        "opens the kernel bump pull request and the CVE issue",
    ),
}

# WL5: (workflow file, job) -> why the job keeps the checkout's credentials (to push with them)
CHECKOUT_PUSH: dict = {}

# WL9: workflow file -> {input: why it only sizes a run and selects nothing}
PARAMETERS = {
    "iso-nightly.yml": {
        "minutes": "the length of the random-fault run",
        "seeds": "the number of simulation seeds",
    },
    "iso-weekly.yml": {"hours": "the length of the soak"},
}

# WL10: (workflow file, step name) -> why the step may fail without failing the job
CONTINUE_ON_ERROR = {
    ("iso-nightly.yml", "the kernel and image iso.yml built of this commit"):
        "an artifact download; the next step fails, and says so, when the kernel is not there",
    ("iso-kernel-check.yml", "compiled file lists from the last kernel build (best effort)"):
        "an optional input of the CVE match, which falls back to the configured directories",
}

# WL10: a command containing one of these is a gate - `|| true` after it is an excuse
GATES = (
    "cargo deny", "cargo audit", "cargo vet", "run_all.sh", "cargo clippy", "cargo test", "cargo fmt",
    "cargo check", "azctl test", "gen_commands_md", "workflow_lint", "manifests_built", "sha256sum -c",
)

# WL7: what .github/actions/release-tag/action.yml must contain
RELEASE_TAG_ACTION = ".github/actions/release-tag/action.yml"
RELEASE_TAG_MARKERS = ("=~", "cat-file -t", "merge-base --is-ancestor", "default_branch")

# WL3: contexts an attacker (a dispatcher with a pushed branch, a kernel.org value, a repository
# variable) can fill; github.sha, github.run_number, github.repository and the like are not in it.
UNSAFE_IN_RUN = (
    r"inputs\.", r"github\.event\.", r"github\.head_ref", r"github\.base_ref", r"github\.ref_name",
    r"github\.ref$", r"steps\.[^.]+\.outputs", r"needs\.[^.]+\.outputs", r"matrix\.", r"vars\.",
)
SECRET_CONTEXTS = (r"secrets\.", r"github\.token$")

# WL4: commands that run other people's code at a package's or crate's say-so
# (wrangler is not one: an installed wrangler called by path, with a config that has no `[build]`, builds
# nothing - scripts/wrangler_deploy_config.py makes that config; `npx wrangler` is an installer by npx)
INSTALLERS = {"npm", "npx", "pnpm", "yarn", "pip", "pip3", "worker-build", "go", "apt", "apt-get"}
CARGO_RUNNERS = {"install", "build", "check", "test", "clippy", "run", "bench", "doc", "zigbuild", "fuzz", "rustc"}

SHA40 = re.compile(r"(?<![0-9A-Fa-f])[0-9a-f]{40}(?![0-9A-Fa-f])")
USES_PINNED = re.compile(r"^[\w.-]+/[\w.-]+(/[\w./-]+)?@[0-9a-f]{40}$")
EXPR = re.compile(r"\$\{\{(.*?)\}\}", re.S)
CTX_PATH = re.compile(r"[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z0-9_\-*]+|\[[^\]]*\])*")
EXACT_VERSION = re.compile(r"^=?\d+\.\d+\.\d+$")
SHA256_HEX = re.compile(r"(?<![0-9a-fA-F])[0-9a-f]{64}(?![0-9a-fA-F])")


# --- a YAML loader that remembers lines ----------------------------------------------------------------

def _yaml():
    try:
        import yaml  # type: ignore
        return yaml
    except ImportError:
        return None


class Str(str):
    """A scalar with the line it starts on and its style (`|` and `>` blocks start on the next line)."""
    line = 0
    style = None

    def line_of(self, offset: int) -> int:
        """The line of the `offset`-th line (0-based) of this scalar."""
        return self.line + 1 + offset if self.style in ("|", ">") else self.line


class Map(dict):
    """A mapping with the line of each key."""

    def __init__(self):
        super().__init__()
        self.line = 0
        self.lines = {}

    def at(self, key) -> int:
        return self.lines.get(key, self.line)


def load(text: str):
    yaml = _yaml()
    assert yaml is not None

    class Loader(yaml.SafeLoader):
        pass

    def mapping(loader, node):
        out = Map()
        out.line = node.start_mark.line + 1
        for k, v in node.value:
            key = loader.construct_object(k, deep=True)
            out[key] = loader.construct_object(v, deep=True)
            out.lines[key] = k.start_mark.line + 1
        return out

    def string(loader, node):
        s = Str(loader.construct_scalar(node))
        s.line = node.start_mark.line + 1
        s.style = node.style
        return s

    Loader.add_constructor(yaml.resolver.BaseResolver.DEFAULT_MAPPING_TAG, mapping)
    Loader.add_constructor("tag:yaml.org,2002:str", string)
    return yaml.load(text, Loader=Loader)


# --- findings and context -------------------------------------------------------------------------------

class Finding:
    def __init__(self, path: str, line: int, rule: str, msg: str):
        self.path, self.line, self.rule, self.msg = path, line, rule, msg

    def __str__(self) -> str:
        return f"{self.path}:{self.line}: {self.rule}: {self.msg}"


class Context:
    """What the rules compare with: the tool pins, the contract's commit, the toolchain's channel."""

    def __init__(self, pins: dict, toolchain: str | None = None, requirements: dict | None = None,
                 release_tag_action: str | None = None):
        self.pins = pins
        self.toolchain = toolchain
        self.requirements = requirements or {}
        self.release_tag_action = release_tag_action

    @classmethod
    def load(cls, root: Path) -> "Context":
        import tomllib
        pins = tomllib.loads((root / "iso/scripts/tool-pins.toml").read_text(encoding="utf-8"))
        chan = tomllib.loads((root / "iso/rust-toolchain.toml").read_text(encoding="utf-8"))
        reqs = {}
        for rel in pins.get("pip", {}).get("requirements", []):
            p = root / rel
            reqs[rel] = p.read_text(encoding="utf-8") if p.is_file() else None
        action = root / RELEASE_TAG_ACTION
        return cls(pins, chan.get("toolchain", {}).get("channel"), reqs,
                   action.read_text(encoding="utf-8") if action.is_file() else None)


# --- shell ------------------------------------------------------------------------------------------------

class Cmd:
    def __init__(self, argv: list[str], line: int):
        self.argv, self.line = argv, line

    @property
    def name(self) -> str:
        return os.path.basename(self.argv[0]) if self.argv else ""


SEPARATORS = {";", "&&", "||", "|", "&", "(", ")", ";;", "|&", "{", "}"}
WRAPPERS = {"sudo", "env", "nice", "time", "exec", "command", "then", "do", "else", "elif", "if", "while", "!"}
REDIRECT = re.compile(r"^[0-9]*[<>]+&?[0-9-]*$")


def shell_commands(script: str, first_line: int = 1) -> list[Cmd]:
    """The simple commands of a shell script, roughly: continuation lines joined, heredoc bodies and
    comments dropped, split at `; && || | ( )`. Enough to see which program runs with which words."""
    out: list[Cmd] = []
    lines = script.split("\n")
    i = 0
    while i < len(lines):
        start = i
        text = lines[i]
        while text.endswith("\\") and i + 1 < len(lines):
            i += 1
            text = text[:-1] + " " + lines[i].strip()
        i += 1
        doc = re.search(r"<<-?\s*['\"]?(\w+)['\"]?", text)
        if doc:
            end = doc.group(1)
            while i < len(lines) and lines[i].strip() != end:
                i += 1
            i += 1
            text = text[: doc.start()]
        stripped = text.strip()
        if not stripped or stripped.startswith("#"):
            continue
        try:
            lex = shlex.shlex(stripped, posix=True, punctuation_chars=True)
            lex.whitespace_split = True
            lex.commenters = "#"
            tokens = list(lex)
        except ValueError:
            tokens = stripped.split()
        seg: list[str] = []

        def flush():
            argv, k = [], 0
            while k < len(seg):
                t = seg[k]
                if REDIRECT.match(t):
                    k += 2  # the redirection and its target
                    if argv and argv[-1].isdigit():
                        argv.pop()
                    continue
                argv.append(t)
                k += 1
            while argv and (argv[0] in WRAPPERS or re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", argv[0])):
                argv.pop(0)
            if argv:
                out.append(Cmd(argv, first_line + start))
            seg.clear()

        for t in tokens:
            if t in SEPARATORS:
                flush()
            else:
                seg.append(t)
        flush()
    return out


def opt_value(argv: list[str], names: tuple[str, ...]) -> str | None:
    for k, t in enumerate(argv):
        for n in names:
            if t == n and k + 1 < len(argv):
                return argv[k + 1]
            if t.startswith(n + "="):
                return t[len(n) + 1:]
    return None


NPM_VALUED = {"--prefix", "--registry", "--cache", "--userconfig", "--loglevel", "-C", "--workspace", "-w"}
CARGO_VALUED = {"--version", "--vers", "--root", "--features", "-F", "--git", "--branch", "--tag", "--rev",
                "--path", "--bin", "--example", "--target", "--jobs", "-j", "--profile", "--registry",
                "--index", "--config", "-Z", "--target-dir", "--color", "-C", "--manifest-path", "-p", "--package"}


def positionals(argv: list[str], valued: set[str]) -> list[str]:
    out, k = [], 0
    while k < len(argv):
        t = argv[k]
        if t.startswith("-"):
            if t in valued:
                k += 1
        else:
            out.append(t)
        k += 1
    return out


def cargo_sub(c: Cmd) -> str | None:
    if c.name != "cargo":
        return None
    for t in c.argv[1:]:
        if t.startswith("+") or t.startswith("-"):
            continue
        return t
    return None


# --- helpers over the documents -----------------------------------------------------------------------------

def workflow_steps(doc, composite: bool):
    """(job id, job, index, step) of every step."""
    if composite:
        for k, s in enumerate((doc.get("runs") or {}).get("steps") or []):
            yield None, None, k, s
        return
    for jid, job in (doc.get("jobs") or {}).items():
        for k, s in enumerate((job or {}).get("steps") or []):
            yield jid, job, k, s


def step_name(step, k: int) -> str:
    return str(step.get("name") or step.get("id") or f"step {k + 1}")


def on_block(doc):
    on = doc.get("on")
    return on if on is not None else doc.get(True)  # YAML 1.1 reads the key `on` as a boolean


def dispatch_inputs(doc) -> list[str]:
    on = on_block(doc)
    if isinstance(on, dict):
        wd = on.get("workflow_dispatch")
        if isinstance(wd, dict):
            return list((wd.get("inputs") or {}).keys())
    return []


def contexts(expr: str) -> list[str]:
    return CTX_PATH.findall(expr)


def matches_any(ctx: str, patterns) -> bool:
    return any(re.match(p, ctx) for p in patterns)


def walk(node, path=()):
    """(path, value) of every string in a document."""
    if isinstance(node, dict):
        for k, v in node.items():
            yield from walk(v, path + (str(k),))
    elif isinstance(node, list):
        for i, v in enumerate(node):
            yield from walk(v, path + (f"[{i}]",))
    elif isinstance(node, str):
        yield path, node


# --- the rules ----------------------------------------------------------------------------------------------

def wl1(f, doc, raw_lines, composite):
    """uses: pinned with a version comment; container images by digest."""
    def check_uses(value, line):
        v = str(value)
        if v.startswith("./") or (v.startswith("docker://") and "@sha256:" in v):
            return
        if not USES_PINNED.match(v):
            f(line, "WL1", f"`uses: {v}` is not owner/repo@<40 hex>: a tag or branch moves, a commit does not")
            return
        text = raw_lines[line - 1] if 0 < line <= len(raw_lines) else ""
        if not re.search(r"#\s*\S", text.split(v, 1)[-1]):
            f(line, "WL1", f"`uses: {v}` has no version comment (`# v4.2.2`): a reader cannot tell which release the commit is")

    for jid, job, k, s in workflow_steps(doc, composite):
        if isinstance(s, dict) and s.get("uses"):
            check_uses(s["uses"], s.at("uses"))
    for jid, job in (doc.get("jobs") or {}).items():
        job = job or {}
        if job.get("uses"):
            check_uses(job["uses"], job.at("uses"))
        for key in ("container",):
            c = job.get(key)
            image = c.get("image") if isinstance(c, dict) else c
            if image and "@sha256:" not in str(image):
                f(job.at(key), "WL1", f"job {jid}: container image {image} has no @sha256: digest")
        for sname, svc in (job.get("services") or {}).items():
            image = svc.get("image") if isinstance(svc, dict) else None
            if image and "@sha256:" not in str(image):
                f(job.at("services"), "WL1", f"job {jid}: service {sname} image {image} has no @sha256: digest")


def wl2(f, doc, name):
    perms = doc.get("permissions")
    allowed, _why = WRITE_PERMISSIONS.get(name, (set(), ""))
    if perms == "write-all":
        f(doc.at("permissions"), "WL2", "`permissions: write-all`")
    elif not isinstance(perms, dict):
        f(doc.line, "WL2", "no top-level `permissions:` mapping (the default token is wider than any job needs)")
    else:
        if perms.get("contents") not in ("read", "write"):
            f(doc.at("permissions"), "WL2", "top-level permissions lacks `contents: read`")
        for scope, level in perms.items():
            if level == "write" and scope not in allowed:
                f(doc.at("permissions"), "WL2", f"`{scope}: write` is not listed in WRITE_PERMISSIONS for {name}")
    for jid, job in (doc.get("jobs") or {}).items():
        jp = (job or {}).get("permissions")
        if jp == "write-all":
            f(job.at("permissions"), "WL2", f"job {jid}: `permissions: write-all`")
        elif isinstance(jp, dict):
            for scope, level in jp.items():
                if level == "write" and scope not in allowed:
                    f(job.at("permissions"), "WL2", f"job {jid}: `{scope}: write` is not listed in WRITE_PERMISSIONS for {name}")
    on = on_block(doc)
    if on == "pull_request_target" or (isinstance(on, dict) and "pull_request_target" in on):
        f(doc.at(True), "WL2", "`pull_request_target` runs fork code with the base repository's secrets")


def wl3(f, doc, composite):
    for jid, job, k, s in workflow_steps(doc, composite):
        if not isinstance(s, dict):
            continue
        scripts = []
        if isinstance(s.get("run"), str):
            scripts.append(("run", s["run"]))
        w = s.get("with")
        if isinstance(w, dict) and isinstance(w.get("script"), str) and "github-script" in str(s.get("uses", "")):
            scripts.append(("script", w["script"]))
        for key, text in scripts:
            for m in EXPR.finditer(text):
                bad = [c for c in contexts(m.group(1)) if matches_any(c, UNSAFE_IN_RUN)]
                if bad:
                    offset = text.count("\n", 0, m.start())
                    line = text.line_of(offset) if isinstance(text, Str) else s.at(key)
                    f(line, "WL3", f"`${{{{ {m.group(1).strip()} }}}}` inside {key}: ({bad[0]} is not the workflow's own): "
                                   f"put it in the step's `env:` and use \"$NAME\"")


def has_runner(argvs: list[Cmd]) -> str | None:
    for c in argvs:
        if c.name == "cargo" and cargo_sub(c) in CARGO_RUNNERS:
            return f"cargo {cargo_sub(c)}"
        if c.name in INSTALLERS:
            return c.name
        if c.name == "python3" and "pip" in c.argv[1:3]:
            return "python3 -m pip"
    return None


def secret_exprs(node):
    """(line, expression) of every `${{ secrets.* }}` (or github.token) in a subtree."""
    for _path, value in walk(node):
        for m in EXPR.finditer(value):
            if any(matches_any(c, SECRET_CONTEXTS) for c in contexts(m.group(1))):
                yield getattr(value, "line", 0) or 1, m.group(1).strip()


def wl4(f, doc, composite):
    """A secret is handed to a step through `env:` (or `with:` of an action) and the step runs nothing that
    installs or builds; anywhere else - a run line, a job's or the workflow's env - it reaches more code."""
    rest = {k: v for k, v in doc.items() if k not in ("jobs", "runs")}  # steps are judged one by one below
    for line, expr in secret_exprs(rest):
        f(line, "WL4", f"`${{{{ {expr} }}}}` outside a step's env: (the workflow's own keys reach every job)")
    for jid, job in (doc.get("jobs") or {}).items():
        job = job or {}
        for line, expr in secret_exprs({k: v for k, v in job.items() if k != "steps"}):
            f(line, "WL4", f"job {jid}: `${{{{ {expr} }}}}` outside a step's env: (the job's own keys reach every step)")
    for jid, job, k, s in workflow_steps(doc, composite):
        if not isinstance(s, dict):
            continue
        for key, val in s.items():
            if key in ("env", "with"):
                continue
            for line, expr in secret_exprs(val):
                f(line, "WL4", f"step {step_name(s, k)}: `${{{{ {expr} }}}}` in `{key}:` (a secret belongs in the step's env:)")
        for line, expr in secret_exprs(s.get("env") or {}):
            bad = has_runner(shell_commands(s["run"])) if isinstance(s.get("run"), str) else None
            if bad:
                f(line, "WL4", f"step {step_name(s, k)}: `${{{{ {expr} }}}}` is in the environment of a step that runs `{bad}`: "
                               f"the scripts of what it fetches or builds see the secret (install in an earlier step)")
            elif not isinstance(s.get("run"), str):
                f(line, "WL4", f"step {step_name(s, k)}: `${{{{ {expr} }}}}` in the env: of a step that runs no script (use `with:`)")


def wl5(f, doc, name, composite):
    for jid, job, k, s in workflow_steps(doc, composite):
        if not isinstance(s, dict) or not str(s.get("uses", "")).startswith("actions/checkout@"):
            continue
        if (name, jid) in CHECKOUT_PUSH:
            continue
        w = s.get("with") or {}
        if w.get("persist-credentials") not in (False, "false"):
            f(s.at("uses"), "WL5", "actions/checkout keeps the job's token in .git/config (add `persist-credentials: false`)")


def wl6(f, doc, ctx, composite, name):
    pins = ctx.pins
    cargo_pins = pins.get("cargo", {})
    npm_pins = pins.get("npm", {})
    pip_pins = pins.get("pip", {})
    apt_ok = set(pins.get("apt", {}).get("ok", []))
    downloads = pins.get("download", {})
    rust = pins.get("rust", {})
    if ctx.toolchain is not None and rust.get("toolchain") != ctx.toolchain:
        f(1, "WL6", f"tool-pins.toml [rust] toolchain {rust.get('toolchain')} is not rust-toolchain.toml's {ctx.toolchain}")
    for jid, job, k, s in workflow_steps(doc, composite):
        if not isinstance(s, dict):
            continue
        uses = str(s.get("uses", ""))
        if uses.startswith("dtolnay/rust-toolchain@"):
            tc = str((s.get("with") or {}).get("toolchain", ""))
            if tc not in (rust.get("toolchain"), rust.get("nightly")):
                f(s.at("uses"), "WL6", f"toolchain `{tc}` is not one of tool-pins.toml's [rust] ({rust.get('toolchain')}, {rust.get('nightly')})")
        run = s.get("run")
        if not isinstance(run, str):
            continue
        first = run.line_of(0) if isinstance(run, Str) else s.at("run")
        cmds = shell_commands(run, first)
        wget = False
        for c in cmds:
            a = c.argv
            if c.name == "cargo" and cargo_sub(c) == "install":
                args = a[a.index("install") + 1:]
                crates = positionals(args, CARGO_VALUED)
                version = opt_value(args, ("--version", "--vers"))
                if opt_value(args, ("--git",)) and not re.fullmatch(r"[0-9a-f]{40}", opt_value(args, ("--rev",)) or ""):
                    f(c.line, "WL6", "`cargo install --git` without `--rev <40 hex>`")
                elif opt_value(args, ("--path",)):
                    continue
                elif len(crates) != 1:
                    f(c.line, "WL6", f"`cargo install` names {len(crates)} crates: one tool per line, so --version names it")
                else:
                    crate = crates[0]
                    if version is None or not EXACT_VERSION.match(version):
                        f(c.line, "WL6", f"`cargo install {crate}` without an exact `--version X.Y.Z`")
                    elif cargo_pins.get(crate) != version.lstrip("="):
                        f(c.line, "WL6", f"cargo install {crate} {version}: tool-pins.toml [cargo] says {cargo_pins.get(crate)!r}")
                    if "--locked" not in args:
                        f(c.line, "WL6", f"`cargo install {crate}` without `--locked`")
            elif c.name in ("pip", "pip3") or (c.name in ("python", "python3") and a[1:3] == ["-m", "pip"]):
                if "install" not in a:
                    continue
                args = a[a.index("install") + 1:]
                req = opt_value(args, ("-r", "--requirement"))
                if req is not None:
                    listed = [r for r in pip_pins.get("requirements", []) if req.endswith(r.split("scripts/", 1)[-1])]
                    if not listed:
                        f(c.line, "WL6", f"pip install -r {req}: not a file of tool-pins.toml [pip] requirements")
                    elif "--require-hashes" not in args:
                        f(c.line, "WL6", "pip install -r without `--require-hashes`")
                    else:
                        text = ctx.requirements.get(listed[0])
                        if text is None:
                            f(c.line, "WL6", f"{listed[0]} does not exist")
                        else:
                            lock_problem(f, c.line, listed[0], text, pip_pins)
                else:
                    for spec in positionals(args, {"-c", "--constraint", "-i", "--index-url", "-f", "--find-links", "--target", "-t", "--prefix"}):
                        if "==" not in spec:
                            f(c.line, "WL6", f"`pip install {spec}` is not an exact `name==version` (and a hash-locked file is better)")
            elif c.name in ("npm", "pnpm", "yarn") and any(t in a for t in ("install", "i", "ci", "add")):
                args = a[1:]
                specs = [t for t in positionals(args, NPM_VALUED) if t not in ("install", "i", "ci", "add")]
                if "--ignore-scripts" not in args:
                    f(c.line, "WL6", f"`{c.name} install` without `--ignore-scripts`: a package's install script runs with the job's rights")
                for spec in specs:
                    name_, _, ver = spec.rpartition("@")
                    if not name_ or not EXACT_VERSION.match(ver):
                        f(c.line, "WL6", f"`{c.name} install {spec}` is not `package@X.Y.Z`")
                    elif npm_pins.get(name_) != ver:
                        f(c.line, "WL6", f"npm {name_}@{ver}: tool-pins.toml [npm] says {npm_pins.get(name_)!r}")
            elif c.name == "npx":
                specs = [t for t in positionals(a[1:], set()) if t]
                spec = specs[0] if specs else ""
                name_, _, ver = spec.rpartition("@")
                if not name_ or not EXACT_VERSION.match(ver) or npm_pins.get(name_) != ver:
                    f(c.line, "WL6", f"`npx {spec}` must be a pinned `package@X.Y.Z` of tool-pins.toml [npm]")
            elif c.name in ("apt-get", "apt") and "install" in a:
                for pkg in positionals(a[a.index("install") + 1:], set()):
                    if "=" not in pkg and pkg not in apt_ok:
                        f(c.line, "WL6", f"apt package `{pkg}` is not in tool-pins.toml [apt] ok (a tool is a pinned download; an OS package is listed there)")
            elif c.name == "go" and "install" in a:
                for spec in positionals(a[a.index("install") + 1:], set()):
                    if not re.search(r"@v\d+\.\d+\.\d+", spec):
                        f(c.line, "WL6", f"`go install {spec}` without an exact version")
            elif c.name in ("curl", "wget"):
                wget = wget or downloads_a_file(c)
        piped = piped_downloads(run)
        for line_no, what in piped:
            f(first + line_no, "WL6", what)
        if wget:
            downloads_checked(f, first, run, cmds, downloads)


def downloads_a_file(c: Cmd) -> bool:
    """curl or wget that writes a file (not /dev/null, not stdout)."""
    a = c.argv
    if c.name == "wget":
        out = opt_value(a, ("-O", "--output-document"))
        if "-qO-" in a or "-O-" in a or out in ("-", "/dev/null"):
            return False
        return True
    for k, t in enumerate(a[1:], start=1):
        if t in ("--remote-name", "-O"):
            return True
        if t.startswith("--output="):
            return t[len("--output="):] not in ("/dev/null", "-")
        if t == "--output" or (t.startswith("-") and not t.startswith("--") and t.endswith("o")):
            target = a[k + 1] if k + 1 < len(a) else ""
            if target not in ("/dev/null", "-"):
                return True
    return False


def piped_downloads(run: str) -> list[tuple[int, str]]:
    out = []
    for i, line in enumerate(run.split("\n")):
        if re.search(r"\b(curl|wget)\b[^|\n]*\|\s*(sudo\s+)?(sh|bash|zsh|python3?|tar|unzip)\b", line) and "sha256" not in line:
            out.append((i, "a download piped into a program: save it, check its SHA-256 (`sha256sum -c`), then use it"))
    return out


def downloads_checked(f, first, run, cmds, downloads):
    if "sha256sum -c" not in run and "shasum -a 256 -c" not in run:
        f(first, "WL6", "a file is downloaded and its SHA-256 is never checked (`echo \"<hash>  <file>\" | sha256sum -c -`)")
        return
    for m in re.finditer(r"([0-9a-f]{64})\s+\S+", run):
        known = [name for name, d in downloads.items() if d.get("sha256") == m.group(1)]
        if not known:
            f(first + run[: m.start()].count("\n"), "WL6", f"the SHA-256 {m.group(1)[:12]}... is not one of tool-pins.toml's [download.*]")
            continue
        version = downloads[known[0]].get("version", "")
        if version and not any(version in t for c in cmds if c.name in ("curl", "wget") for t in c.argv):
            f(first + run[: m.start()].count("\n"), "WL6", f"download {known[0]}: the URL does not carry the pinned version {version}")


def lock_problem(f, line, rel, text, pip_pins):
    """The hash-locked requirements file: every requirement exact and hashed; the pinned tools in it."""
    logical = re.sub(r"\\\n", " ", text)
    names = {}
    for ln in logical.split("\n"):
        ln = ln.strip()
        if not ln or ln.startswith("#"):
            continue
        m = re.match(r"^([A-Za-z0-9_.\-]+)==([^\s;]+)", ln)
        if not m:
            f(line, "WL6", f"{rel}: `{ln[:40]}` is not `name==version --hash=...`")
            continue
        if "--hash=sha256:" not in ln:
            f(line, "WL6", f"{rel}: {m.group(1)} has no hash")
        names[m.group(1).lower()] = m.group(2)
    for tool in ("awscli", "PyYAML"):
        want = pip_pins.get(tool)
        if names.get(tool.lower()) != want:
            f(line, "WL6", f"{rel}: {tool} is {names.get(tool.lower())!r}, tool-pins.toml [pip] says {want!r}")


def wl7(f, doc, ctx, name, composite):
    for jid, job, k, s in workflow_steps(doc, composite):
        if not isinstance(s, dict) or not str(s.get("uses", "")).startswith("actions/checkout@"):
            continue
        ref = (s.get("with") or {}).get("ref")
        if ref is not None and any(matches_any(c, (r"inputs\.", r"github\.event\."))
                                   for m in EXPR.finditer(str(ref)) for c in contexts(m.group(1))):
            f(s.at("uses"), "WL7", "a checkout of a ref taken from an input: use ./.github/actions/release-tag (the shape, an annotated tag, reachable from the default branch)")
    if name == "release-tag" or (composite and name.endswith("release-tag")):
        text = ctx.release_tag_action or ""
        for marker in RELEASE_TAG_MARKERS:
            if marker not in text:
                f(1, "WL7", f"the release-tag action does not check `{marker}`")


def wl8(f, raw_lines):
    for i, line in enumerate(raw_lines, start=1):
        if re.match(r"^\s*-?\s*uses:", line) or line.lstrip().startswith("#"):
            continue
        body = line.split(" #", 1)[0]
        if SHA40.search(body):
            f(i, "WL8", "a 40-hex commit id outside `uses:`: a second owner of which commit is meant (read iso/AZUL_CONTRACT)")


def wl9(f, doc, name):
    conc = doc.get("concurrency")
    if not isinstance(conc, dict) or conc.get("cancel-in-progress") is not True:
        return
    group = str(conc.get("group", ""))
    used = {c.split(".", 1)[1] for m in EXPR.finditer(group) for c in contexts(m.group(1)) if c.startswith("inputs.")}
    params = PARAMETERS.get(name, {})
    for inp in dispatch_inputs(doc):
        if inp not in used and inp not in params:
            f(doc.at("concurrency"), "WL9", f"concurrency.group does not contain `inputs.{inp}`: a dispatch with another {inp} cancels a running round (list it in PARAMETERS if it only sizes a run)")
    for inp in params:
        if inp not in dispatch_inputs(doc):
            f(doc.at("concurrency"), "WL9", f"PARAMETERS names `{inp}`, which {name} has no input of")


def wl10(f, doc, name, composite):
    names = set()
    for jid, job, k, s in workflow_steps(doc, composite):
        if not isinstance(s, dict):
            continue
        names.add((name, step_name(s, k)))
        if s.get("continue-on-error") in (True, "true") and (name, step_name(s, k)) not in CONTINUE_ON_ERROR:
            f(s.at("continue-on-error"), "WL10", f"step `{step_name(s, k)}` is excused with continue-on-error "
                                                  f"(list it in CONTINUE_ON_ERROR with its reason, or fix the step)")
        run = s.get("run")
        if isinstance(run, str):
            for i, line in enumerate(run.split("\n")):
                if re.search(r"\|\|\s*true\b", line) and any(g in line for g in GATES):
                    f(run.line_of(i), "WL10", f"`|| true` after a gate: {line.strip()[:70]}")
    for key in CONTINUE_ON_ERROR:
        if key[0] == name and key not in names:
            f(1, "WL10", f"CONTINUE_ON_ERROR lists step `{key[1]}`, which {name} no longer has")


def lint_text(path: str, text: str, ctx: Context) -> list[Finding]:
    """All findings of one workflow (or composite action) file."""
    found: list[Finding] = []

    def f(line, rule, msg):
        found.append(Finding(path, int(line or 1), rule, msg))

    doc = load(text)
    if not isinstance(doc, dict):
        f(1, "WL1", "the file is not a YAML mapping")
        return found
    raw_lines = text.split("\n")
    base = os.path.basename(path)
    composite = base == "action.yml" or base == "action.yaml"
    name = os.path.basename(os.path.dirname(path)) if composite else base
    wl1(f, doc, raw_lines, composite)
    if not composite:
        wl2(f, doc, name)
        wl9(f, doc, name)
    wl3(f, doc, composite)
    wl4(f, doc, composite)
    wl5(f, doc, name, composite)
    wl6(f, doc, ctx, composite, name)
    wl7(f, doc, ctx, name, composite)
    wl8(f, raw_lines)
    wl10(f, doc, name, composite)
    return found


def files(root: Path) -> list[Path]:
    out = sorted((root / ".github/workflows").glob("*.yml")) + sorted((root / ".github/workflows").glob("*.yaml"))
    out += sorted((root / ".github/actions").glob("*/action.yml"))
    return out


def runs(root: Path, paths: list[Path]) -> list[dict]:
    """Every `run:` script, for the Rust gate tests: file, job, step, line, the script and its lines, the
    working directory it runs in (the step's, else the job's default) and whether the step may fail."""
    out = []
    for p in paths:
        doc = load(p.read_text(encoding="utf-8"))
        composite = p.name == "action.yml"
        for jid, job, k, s in workflow_steps(doc, composite):
            if isinstance(s, dict) and isinstance(s.get("run"), str):
                run = s["run"]
                default_dir = (((job or {}).get("defaults") or {}).get("run") or {}).get("working-directory")
                out.append({
                    "file": str(p.relative_to(root)), "job": jid, "step": step_name(s, k),
                    "line": run.line_of(0) if isinstance(run, Str) else 0, "script": str(run),
                    "lines": [ln.strip() for ln in str(run).split("\n") if ln.strip()],
                    "env": sorted((s.get("env") or {}).keys()),
                    "working_directory": s.get("working-directory") or default_dir,
                    "continue_on_error": s.get("continue-on-error") in (True, "true"),
                })
    return out


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("files", nargs="*")
    ap.add_argument("--root", default=str(ROOT))
    ap.add_argument("--runs", action="store_true", help="print every run: script as JSON")
    ap.add_argument("--rules", action="store_true", help="list the rules")
    args = ap.parse_args(argv)
    if args.rules:
        for k, v in RULES.items():
            print(f"{k:5} {v}")
        return 0
    if _yaml() is None:
        msg = "workflow_lint.py: PyYAML is not installed (pip3 install PyYAML==6.0.2; CI installs iso/scripts/ci-requirements.txt)"
        if os.environ.get("AZ_REQUIRE") == "1":
            print("FAIL " + msg)
            return 1
        print("SKIP " + msg)
        return 0
    root = Path(args.root)
    paths = [Path(p) for p in args.files] or files(root)
    if args.runs:
        json.dump(runs(root, paths), sys.stdout)
        print()
        return 0
    try:
        ctx = Context.load(root)
    except ImportError:
        msg = "workflow_lint.py: needs Python 3.11 or later (tomllib)"
        if os.environ.get("AZ_REQUIRE") == "1":
            print("FAIL " + msg)
            return 1
        print("SKIP " + msg)
        return 0
    findings: list[Finding] = []
    for p in paths:
        rel = str(p.relative_to(root)) if p.is_absolute() and root in p.parents else str(p)
        findings += lint_text(rel, p.read_text(encoding="utf-8"), ctx)
    for fi in sorted(findings, key=lambda x: (x.path, x.line, x.rule)):
        print(fi)
    print(f"workflow_lint: {len(paths)} files, {len(findings)} findings")
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
