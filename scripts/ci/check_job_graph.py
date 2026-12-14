#!/usr/bin/env python3
"""The release gate of .github/workflows/rust.yml.

A website or deploy run publishes: deploy_pages writes the Pages site and the Release assets, and in deploy mode the
registry jobs push to crates.io, PyPI, npm, RubyGems, NuGet, Maven Central, the AUR and LuaRocks. None of it may start
unless every other job of the run has passed. The job `release_gate` is that rule:

  * `release_gate` needs every job that is not behind it and not on the allow-list below.
  * Every job that publishes needs `release_gate`, directly or through another job.
  * `release_gate` runs even when a job it needs failed (`!cancelled()`), reads the result of each, and fails unless each one
    succeeded or was skipped for this mode on purpose (its own `if` says so).

`check` holds the YAML to that, so a NEW job cannot be forgotten: it is a red CI step until the job is in the needs of
`release_gate`, behind it, or on ALLOW with a reason. `verdict` is the step of `release_gate` itself.

    python3 scripts/ci/check_job_graph.py check [workflow]      the structure; exit 1 on a finding
    python3 scripts/ci/check_job_graph.py list [workflow]       every job: where it stands and in which modes it runs
    python3 scripts/ci/check_job_graph.py verdict [workflow]    reads RUN_MODE and NEEDS (the JSON of `needs`) from the environment
"""
from __future__ import annotations

import json
import os
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_WORKFLOW = ROOT / ".github" / "workflows" / "rust.yml"

GATE = "release_gate"
# The run modes that publish. Every other mode (ci, demos, a tag push) publishes nothing from this workflow.
GATED_MODES = ("website", "deploy")

# Jobs that the gate does not wait for. A job goes here only with a reason a reader can check; an experimental or
# best-effort job that must not hold a release back. A job that publishes goes behind the gate, never here, except for
# the toolchain asset of the experimental rust9x build.
ALLOW = {
    "build_rust9x": "experimental: builds the Windows 98 and XP compiler from source, fails on memory, continue-on-error; "
    "it publishes only its own toolchain asset; off in every run mode since 2026-12-15",
    "build_mobile": "the old mobile app jobs: best-effort, hours long, continue-on-error; the demos workflow "
    "(run mode demos) builds every app now",
    "coverage": "a measurement: a report and no verdict; it runs in the mode ci only since 2026-12-15, a website or deploy "
    "run does not start it",
    "unsafe_audit": "the cargo-geiger report: continue-on-error, a report and no verdict",
    "mail_corpus_vs_chrome": "an opt-in report (input mail_corpus) that compares the mail corpus with headless Chrome; "
    "it never belongs to a release",
}

# Jobs that must stay in the needs of the gate whatever anyone puts on ALLOW. Each one was a hole once or is a check the
# owner named.
MUST_GATE = (
    "supply_chain_preflight",
    "docs_lock",
    "publish_safety",
    "feature_matrix_check",
    "autofix_check",
    "clippy",
    "test_lib",
    "test_lib_e2e_build",
    "test_lib_e2e",
    "test_lib_e2e_total",
    "build_binaries",
    "e2e_headless",
)

# The commands that publish. A job that matches one is a publisher; it must be behind the gate (or on ALLOW).
# Lines that only print or echo a message, and dry runs, do not count.
PUBLISH_COMMANDS = [
    r"\bcargo\s+publish\b",
    r"scripts/publish-crates\.sh",
    r"\bnpm\s+publish\b",
    r"\bgem\s+push\b",
    r"\bnuget\s+push\b",
    r"\bmvn\b.*\bdeploy\b",
    r"\bluarocks\s+upload\b",
    r"\bgit\s+push\b",
    r"\bgh\s+release\s+(?:create|upload|edit)\b",
]
PUBLISH_ACTIONS = [
    "pypa/gh-action-pypi-publish",
    "rust-lang/crates-io-auth-action",
    "KSXGitHub/github-actions-deploy-aur",
    "actions/deploy-pages",
    "actions/upload-pages-artifact",
]


@dataclass
class Job:
    id: str
    line: int
    needs: list[str] = field(default_factory=list)
    cond: str | None = None
    coe: str | None = None
    uses: str | None = None
    body: list[str] = field(default_factory=list)

    def publishes(self) -> list[str]:
        """What in the job publishes, as short descriptions (empty when nothing does)."""
        found = []
        for raw in self.body:
            text = raw.strip()
            if not text or text.startswith("#"):
                continue
            if re.match(r"(?:-\s*)?(?:print\(|echo\b)", text) or "--dry-run" in text:
                continue
            for action in PUBLISH_ACTIONS:
                if re.search(r"uses:\s*" + re.escape(action) + "@", text):
                    found.append(action)
            for pattern in PUBLISH_COMMANDS:
                if re.search(pattern, text):
                    found.append(text[:60])
                    break
        return found


# --------------------------------------------------------------------------------------------------------------------
# Reading the YAML. The repository reads workflows by indentation (scripts/preflight_contracts.py does too): no library.
# --------------------------------------------------------------------------------------------------------------------
def _strip_comment(value: str) -> str:
    """The value without a trailing ` # comment` (quotes respected)."""
    quote = ""
    for i, ch in enumerate(value):
        if quote:
            if ch == quote:
                quote = ""
        elif ch in "'\"":
            quote = ch
        elif ch == "#" and (i == 0 or value[i - 1] in " \t"):
            return value[:i].rstrip()
    return value.rstrip()


def _flow_list(text: str) -> list[str]:
    return [item.strip() for item in text.strip()[1:-1].split(",") if item.strip()]


def parse_jobs(text: str) -> dict[str, Job]:
    """Every job of `jobs:`, in file order, with its needs, `if`, `continue-on-error`, `uses` and the lines of its body."""
    lines = text.split("\n")
    start = next((i for i, l in enumerate(lines) if l.rstrip() == "jobs:"), None)
    if start is None:
        raise ValueError("no `jobs:` section")
    end = len(lines)
    for i in range(start + 1, len(lines)):
        if lines[i] and not lines[i].startswith((" ", "#")):
            end = i
            break
    header = re.compile(r"^  ([A-Za-z0-9_-]+):\s*(?:#.*)?$")
    starts = [(i, m.group(1)) for i in range(start + 1, end) if (m := header.match(lines[i]))]
    jobs: dict[str, Job] = {}
    for n, (i, name) in enumerate(starts):
        stop = starts[n + 1][0] if n + 1 < len(starts) else end
        body = lines[i + 1 : stop]
        job = Job(id=name, line=i + 1, body=body)
        j = 0
        while j < len(body):
            m = re.match(r"^    ([A-Za-z0-9_-]+):\s*(.*)$", body[j])
            if not m:
                j += 1
                continue
            key, value = m.group(1), m.group(2)
            j += 1
            if key == "needs":
                if value.startswith("["):
                    joined = value
                    while "]" not in _strip_comment(joined) and j < len(body):
                        joined += " " + body[j].strip()
                        j += 1
                    job.needs = _flow_list(_strip_comment(joined))
                elif value.strip() and not value.startswith("#"):
                    job.needs = [_strip_comment(value).strip()]
                else:
                    while j < len(body):
                        item = re.match(r"^\s{6}-\s*([^\s#]+)", body[j])
                        if item:
                            job.needs.append(item.group(1))
                        elif body[j].strip() and not body[j].lstrip().startswith("#"):
                            break
                        j += 1
            elif key == "if":
                if value.strip() in (">", ">-", "|", "|-"):
                    parts = []
                    while j < len(body) and (not body[j].strip() or body[j].startswith("     ")):
                        parts.append(body[j].strip())
                        j += 1
                    job.cond = " ".join(p for p in parts if p)
                else:
                    job.cond = _strip_comment(value).strip()
            elif key == "continue-on-error":
                job.coe = _strip_comment(value).strip()
            elif key == "uses":
                job.uses = _strip_comment(value).strip()
        jobs[name] = job
    return jobs


# --------------------------------------------------------------------------------------------------------------------
# The `if:` expressions of this workflow, evaluated for a workflow_dispatch run in a given mode.
# --------------------------------------------------------------------------------------------------------------------
class UnknownExpression(Exception):
    pass


TOKEN = re.compile(
    r"\s*(?:(?P<op>&&|\|\||==|!=|!|\(|\)|,)|(?P<str>'(?:[^']|'')*')|(?P<num>\d+(?:\.\d+)?)|(?P<name>[A-Za-z_][A-Za-z0-9_.-]*))"
)


def _tokens(expr: str) -> list[tuple[str, str]]:
    out, pos = [], 0
    expr = expr.strip()
    while pos < len(expr):
        m = TOKEN.match(expr, pos)
        if not m or m.end() == pos:
            raise UnknownExpression(f"cannot read `{expr[pos:pos + 20]}` in `{expr}`")
        pos = m.end()
        kind = m.lastgroup
        out.append((kind, m.group(kind)))
    return out


def context(mode: str) -> dict[str, str]:
    """What the expressions of this workflow may read, for a manual run in `mode`."""
    return {
        "github.event_name": "workflow_dispatch",
        "github.event.inputs.run_mode": mode,
        "github.event.inputs.publish_demos": "false",
        "github.event.inputs.demos_e2e": "false",
        "github.event.inputs.cache_bust": "false",
        "github.event.inputs.mail_corpus": "false",
        "github.ref": "refs/heads/some-branch",
    }


class _Eval:
    def __init__(self, expr: str, ctx: dict[str, str]):
        self.expr, self.ctx, self.toks, self.i = expr, ctx, _tokens(expr), 0
        self.status_function = False

    def peek(self):
        return self.toks[self.i] if self.i < len(self.toks) else (None, None)

    def take(self):
        t = self.toks[self.i]
        self.i += 1
        return t

    def run(self):
        value = self.or_()
        if self.i != len(self.toks):
            raise UnknownExpression(f"trailing text in `{self.expr}`")
        return value

    def or_(self):
        left = self.and_()
        while self.peek() == ("op", "||"):
            self.take()
            right = self.and_()
            left = _truthy(left) or _truthy(right)
        return left

    def and_(self):
        left = self.eq()
        while self.peek() == ("op", "&&"):
            self.take()
            right = self.eq()
            left = _truthy(left) and _truthy(right)
        return left

    def eq(self):
        left = self.unary()
        while self.peek() in (("op", "=="), ("op", "!=")):
            op = self.take()[1]
            right = self.unary()
            same = str(left).lower() == str(right).lower()
            left = same if op == "==" else not same
        return left

    def unary(self):
        if self.peek() == ("op", "!"):
            self.take()
            return not _truthy(self.unary())
        return self.primary()

    def primary(self):
        kind, text = self.peek()
        if kind is None:
            raise UnknownExpression(f"unfinished `{self.expr}`")
        self.take()
        if (kind, text) == ("op", "("):
            value = self.or_()
            if self.take() != ("op", ")"):
                raise UnknownExpression(f"missing `)` in `{self.expr}`")
            return value
        if kind == "str":
            return text[1:-1].replace("''", "'")
        if kind == "num":
            return text
        if kind == "name":
            if self.peek() == ("op", "("):
                return self.call(text)
            if text in ("true", "false"):
                return text == "true"
            if text not in self.ctx:
                raise UnknownExpression(f"`{text}` is not a value this checker knows (in `{self.expr}`)")
            return self.ctx[text]
        raise UnknownExpression(f"unexpected `{text}` in `{self.expr}`")

    def call(self, name: str):
        self.take()  # (
        args = []
        if self.peek() != ("op", ")"):
            args.append(self.or_())
            while self.peek() == ("op", ","):
                self.take()
                args.append(self.or_())
        if self.take() != ("op", ")"):
            raise UnknownExpression(f"missing `)` after `{name}(` in `{self.expr}`")
        if name == "startsWith" and len(args) == 2:
            return str(args[0]).lower().startswith(str(args[1]).lower())
        if name == "contains" and len(args) == 2:
            return str(args[1]).lower() in str(args[0]).lower()
        if name in ("always", "cancelled", "success", "failure"):
            self.status_function = True
            return {"always": True, "cancelled": False, "success": True, "failure": False}[name]
        raise UnknownExpression(f"the function `{name}` is not known to this checker (in `{self.expr}`)")


def _truthy(value) -> bool:
    return bool(value) and str(value).lower() not in ("false", "0")


def evaluate(cond: str | None, mode: str) -> tuple[bool, bool]:
    """(the `if` is true in this mode, the `if` uses a status function such as always()). No `if` is true."""
    if cond is None or cond == "":
        return True, False
    expr = cond.strip()
    if expr.startswith("${{") and expr.endswith("}}"):
        expr = expr[3:-2]
    ev = _Eval(expr, context(mode))
    value = ev.run()
    return _truthy(value), ev.status_function


def will_run(jobs: dict[str, Job], mode: str) -> dict[str, bool]:
    """Whether each job runs in a manual run in `mode`, by its own `if` and by the jobs it needs (a skipped need skips it)."""
    memo: dict[str, bool] = {}

    def run(job_id: str, trail: tuple[str, ...] = ()) -> bool:
        if job_id in memo:
            return memo[job_id]
        if job_id in trail:
            raise ValueError("a cycle in needs: " + " -> ".join(trail + (job_id,)))
        job = jobs[job_id]
        ok, status_function = evaluate(job.cond, mode)
        if ok and not status_function:
            ok = all(run(n, trail + (job_id,)) for n in job.needs if n in jobs)
        memo[job_id] = ok
        return ok

    return {j: run(j) for j in jobs}


# --------------------------------------------------------------------------------------------------------------------
# The structure.
# --------------------------------------------------------------------------------------------------------------------
def descendants(jobs: dict[str, Job], root: str) -> set[str]:
    """The jobs that need `root`, directly or through other jobs."""
    out: set[str] = set()
    grew = True
    while grew:
        grew = False
        for job in jobs.values():
            if job.id not in out and any(n == root or n in out for n in job.needs):
                out.add(job.id)
                grew = True
    return out


def classify(jobs: dict[str, Job]) -> dict[str, str]:
    """gate (in the needs of release_gate), behind (needs it), allow, or `lost` (none of the three)."""
    gate = jobs.get(GATE)
    gated = set(gate.needs) if gate else set()
    behind = descendants(jobs, GATE) if gate else set()
    out = {}
    for job_id in jobs:
        if job_id == GATE:
            out[job_id] = "the gate"
        elif job_id in behind:
            out[job_id] = "behind"
        elif job_id in gated:
            out[job_id] = "gate"
        elif job_id in ALLOW:
            out[job_id] = "allow"
        else:
            out[job_id] = "lost"
    return out


def check(jobs: dict[str, Job]) -> list[str]:
    """The findings; an empty list when the graph is right."""
    problems = []
    gate = jobs.get(GATE)
    if gate is None:
        return [f"there is no job `{GATE}`: nothing stops a deploy when a job of the run failed"]
    for need in gate.needs:
        if need not in jobs:
            problems.append(f"`{GATE}` needs `{need}`, which is no job of the workflow")
    for name in ALLOW:
        if name not in jobs:
            problems.append(f"ALLOW names `{name}`, which is no job of the workflow: remove it from scripts/ci/check_job_graph.py")
    behind = descendants(jobs, GATE)
    for need in gate.needs:
        if need in behind:
            problems.append(f"`{GATE}` needs `{need}`, which needs `{GATE}` (a cycle)")
        if need in ALLOW:
            problems.append(f"`{need}` is on ALLOW and in the needs of `{GATE}`: choose one")
    classes = classify(jobs)
    for job_id, kind in classes.items():
        if kind == "lost":
            problems.append(
                f"job `{job_id}` (line {jobs[job_id].line}) is not in the needs of `{GATE}`, not behind it and not on ALLOW: "
                f"add it to the needs of `{GATE}`, or let it need `{GATE}` if it publishes, or put it on ALLOW in "
                f"scripts/ci/check_job_graph.py with a reason"
            )
    for name in MUST_GATE:
        if name not in jobs:
            problems.append(f"MUST_GATE names `{name}`, which is no job of the workflow")
        elif classes.get(name) != "gate":
            problems.append(f"`{name}` has to be in the needs of `{GATE}`; it is `{classes.get(name)}`")
    for job_id, job in jobs.items():
        what = job.publishes()
        if what and classes[job_id] not in ("behind", "allow"):
            problems.append(f"job `{job_id}` publishes ({what[0]}) but does not need `{GATE}`")
    if "deploy_pages" not in jobs:
        problems.append("there is no job `deploy_pages`")
    elif GATE not in jobs["deploy_pages"].needs:
        problems.append(f"`deploy_pages` does not list `{GATE}` in its needs (the registry jobs it waits for need the gate, but this job names it too)")
    try:
        _, status_function = evaluate(gate.cond, GATED_MODES[0])
    except UnknownExpression:
        status_function = False
    if not status_function:
        problems.append(f"`{GATE}` has no status function (`!cancelled()` or `always()`) in its `if`: a failed job would skip it, and the run would show no verdict")
    for mode in GATED_MODES:
        try:
            ok, _ = evaluate(gate.cond, mode)
        except UnknownExpression as e:
            problems.append(f"the `if` of `{GATE}` cannot be read: {e}")
            continue
        if not ok:
            problems.append(f"`{GATE}` does not run in the mode `{mode}`")
    for mode in ("ci", "demos"):
        try:
            ok, _ = evaluate(gate.cond, mode)
        except UnknownExpression:
            continue
        if ok:
            problems.append(f"`{GATE}` runs in the mode `{mode}`, which publishes nothing")
    # every `if` of a job in the gate must be readable, or the verdict cannot tell a wanted skip from a lost job
    for mode in GATED_MODES:
        for job_id in gate.needs:
            if job_id in jobs:
                try:
                    evaluate(jobs[job_id].cond, mode)
                except UnknownExpression as e:
                    problems.append(f"the `if` of `{job_id}` cannot be read by this checker ({e}): teach it to evaluate() or put the job on ALLOW")
    try:
        will_run(jobs, GATED_MODES[0])
    except ValueError as e:
        problems.append(str(e))
    # A job without a status function is skipped when a job it needs is skipped. A job behind the gate (the deploy, the registries)
    # must not be lost that way: its own `if` holds in the mode, so it is meant to run.
    for mode in GATED_MODES:
        try:
            runs = will_run(jobs, mode)
            for job_id in sorted(behind):
                if runs[job_id]:
                    continue
                own, status_function = evaluate(jobs[job_id].cond, mode)
                if own and not status_function:
                    idle = [n for n in jobs[job_id].needs if n in jobs and not runs[n]]
                    problems.append(
                        f"job `{job_id}` is behind `{GATE}` and meant to run in the mode `{mode}`, but it would be skipped: "
                        f"it needs {', '.join('`' + n + '`' for n in idle)}, which does not run in that mode"
                    )
        except (UnknownExpression, ValueError):
            pass
    return problems


# --------------------------------------------------------------------------------------------------------------------
# The verdict: the step of release_gate.
# --------------------------------------------------------------------------------------------------------------------
def verdict(jobs: dict[str, Job], mode: str, needs: dict[str, dict]) -> tuple[list[str], list[str]]:
    """(the lines of the report, the reasons the run may not publish). No reasons: the run may publish."""
    gate = jobs[GATE]
    runs = will_run(jobs, mode)
    report, bad = [], []
    for job_id in gate.needs:
        result = (needs.get(job_id) or {}).get("result", "missing")
        if result == "success":
            state = "ok"
        elif result == "skipped" and not runs.get(job_id, True):
            state = "ok (skipped on purpose in the mode " + mode + ")"
        else:
            state = "NOT OK"
            if result == "skipped":
                bad.append(f"`{job_id}` was skipped, but it belongs to a {mode} run: a job it needs did not succeed")
            else:
                bad.append(f"`{job_id}` finished with `{result}`")
        report.append(f"{job_id.ljust(28)} {result.ljust(10)} {state}")
    return report, bad


def cmd_verdict(jobs: dict[str, Job]) -> int:
    mode = os.environ.get("RUN_MODE", "")
    if mode not in GATED_MODES:
        print(f"::error::release_gate ran in the mode `{mode}`; it exists for {', '.join(GATED_MODES)}")
        return 1
    try:
        needs = json.loads(os.environ.get("NEEDS", ""))
    except ValueError:
        print("::error::the environment variable NEEDS does not hold the JSON of `needs`")
        return 1
    structure = check(jobs)
    report, bad = verdict(jobs, mode, needs)
    bad = [f"the graph: {p}" for p in structure] + bad
    print("\n".join(report))
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write(f"## Release gate ({mode})\n\n```\n" + "\n".join(report) + "\n```\n")
            if bad:
                f.write("\nNothing is published. The run stopped at:\n\n" + "\n".join(f"- {b}" for b in bad) + "\n")
    if bad:
        for reason in bad:
            print(f"::error::{reason}")
        print(f"::error::release_gate: {len(bad)} job(s) did not pass. Nothing is deployed or published.")
        return 1
    print(f"release_gate: {len(report)} jobs passed or were skipped on purpose. The run may publish.")
    return 0


def cmd_list(jobs: dict[str, Job]) -> int:
    classes = classify(jobs)
    runs = {mode: will_run(jobs, mode) for mode in ("ci", "website", "deploy")}
    print(f"{'job'.ljust(28)} {'where'.ljust(9)} {'ci':3} {'web':3} {'dep':3}  publishes")
    for job_id, job in jobs.items():
        flags = ["yes" if runs[m][job_id] else "-" for m in ("ci", "website", "deploy")]
        what = job.publishes()
        print(f"{job_id.ljust(28)} {classes[job_id].ljust(9)} {flags[0]:3} {flags[1]:3} {flags[2]:3}  {what[0] if what else ''}")
    return 0


def main(argv: list[str]) -> int:
    command = argv[1] if len(argv) > 1 else "check"
    workflow = Path(argv[2]) if len(argv) > 2 else DEFAULT_WORKFLOW
    jobs = parse_jobs(workflow.read_text(encoding="utf-8"))
    if command == "check":
        problems = check(jobs)
        for p in problems:
            print(f"::error::job graph: {p}")
        if problems:
            return 1
        classes = classify(jobs)
        counts = {k: sum(1 for v in classes.values() if v == k) for k in ("gate", "behind", "allow")}
        print(f"job graph ok: {len(jobs)} jobs, {counts['gate']} in the needs of {GATE}, {counts['behind']} behind it, {counts['allow']} on the allow-list")
        return 0
    if command == "list":
        return cmd_list(jobs)
    if command == "verdict":
        return cmd_verdict(jobs)
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
