"""One case of event_proof.sh: what `azci check` and `azci plan` said for a run, against a second reading of the same workflow file.

    python3 -I event_case.py <name> <out folder> <workflow file> <check exit> <plan exit> [-- --event E --input k=v ...]

The second reading is this file: it scans the text of the workflow (the `if:` of each job, its `needs`, and the inputs of the dispatch),
evaluates each `if:` for the run, and follows the `needs` of the skipped jobs. It shares no code with azci. Every number printed is
measured on the runner that ran it, and says which reading it is.
"""

import json
import math
import os
import re
import sys

UNKNOWN = object()


def scan(path):
    """The jobs of the file: their `if:` text, their `needs`, and the inputs of `workflow_dispatch`."""
    lines = open(path, encoding="utf-8").read().split("\n")
    inputs = {}
    in_dispatch = in_inputs = False
    current = None
    for line in lines:
        if line.startswith("jobs:"):
            break
        if re.match(r"^  workflow_dispatch:\s*$", line):
            in_dispatch = True
            continue
        if in_dispatch and re.match(r"^    inputs:\s*$", line):
            in_inputs = True
            continue
        if in_inputs:
            m = re.match(r"^      ([A-Za-z0-9_-]+):\s*$", line)
            if m:
                current = m.group(1).lower()
                inputs[current] = {"type": "string", "default": None}
                continue
            m = re.match(r"^        (type|default): (.*)$", line)
            if m and current:
                value = m.group(2).strip()
                if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"":
                    value = value[1:-1]
                inputs[current][m.group(1)] = value
                continue
            if line.strip() and not line.startswith("        "):
                in_inputs = in_dispatch = False
    start = lines.index("jobs:")
    jobs = {}
    key = None
    i = start + 1
    while i < len(lines):
        line = lines[i]
        m = re.match(r"^  ([A-Za-z0-9_-]+):\s*$", line)
        if m:
            key = m.group(1)
            jobs[key] = {"if": None, "needs": []}
            i += 1
            continue
        if key is None:
            i += 1
            continue
        m = re.match(r"^    if: (.*)$", line)
        if m:
            text = m.group(1).strip()
            if text in (">-", ">", "|", "|-"):
                parts = []
                i += 1
                while i < len(lines) and (lines[i].startswith("      ") or not lines[i].strip()):
                    parts.append(lines[i].strip())
                    i += 1
                text = " ".join(p for p in parts if p)
                jobs[key]["if"] = text
                continue
            if text.startswith("${{") and text.endswith("}}"):
                text = text[3:-2].strip()
            jobs[key]["if"] = text
            i += 1
            continue
        m = re.match(r"^    needs: (.*)$", line)
        if m:
            text = m.group(1).strip()
            if text:
                jobs[key]["needs"] = [n.strip() for n in text.strip("[]").split(",") if n.strip()]
            else:
                i += 1
                while i < len(lines) and re.match(r"^      - ", lines[i]):
                    jobs[key]["needs"].append(lines[i].strip()[2:].strip())
                    i += 1
                continue
        i += 1
    return jobs, inputs


TOKEN = re.compile(r"\s*(?:(?P<str>'(?:[^']|'')*')|(?P<num>\d+(?:\.\d+)?)|(?P<op>\|\||&&|==|!=|!|\(|\)|,)|(?P<id>[A-Za-z_][A-Za-z0-9_.\-]*))")


def tokens(text):
    out, pos = [], 0
    while pos < len(text):
        if not text[pos:].strip():
            break
        m = TOKEN.match(text, pos)
        if not m:
            raise ValueError(f"cannot read {text[pos:pos + 20]!r}")
        pos = m.end()
        if m.group("str") is not None:
            out.append(("v", m.group("str")[1:-1].replace("''", "'")))
        elif m.group("num") is not None:
            out.append(("v", float(m.group("num"))))
        elif m.group("op") is not None:
            out.append(("op", m.group("op")))
        else:
            word = m.group("id")
            if word == "true":
                out.append(("v", True))
            elif word == "false":
                out.append(("v", False))
            elif word == "null":
                out.append(("v", None))
            else:
                out.append(("id", word))
    return out


def truthy(value):
    if value is UNKNOWN:
        return None
    if value is None or value is False or value == "" or value == 0:
        return False
    return True


def number(value):
    if value is None:
        return 0.0
    if value is True:
        return 1.0
    if value is False:
        return 0.0
    if isinstance(value, float):
        return value
    text = value.strip()
    if not text:
        return 0.0
    try:
        return float(text)
    except ValueError:
        return math.nan


def equal(a, b):
    if a is UNKNOWN or b is UNKNOWN:
        return UNKNOWN
    if isinstance(a, str) and isinstance(b, str):
        return a.lower() == b.lower()
    if isinstance(a, bool) and isinstance(b, bool):
        return a == b
    if a is None and b is None:
        return True
    return number(a) == number(b)


class Run:
    """What the run is: the event, and for a dispatch every input with its value."""

    def __init__(self, event, given, declared):
        self.event = event
        self.values = {}
        if event == "workflow_dispatch":
            for name, spec in declared.items():
                text = given.get(name, spec["default"] if spec["default"] is not None else ("false" if spec["type"] == "boolean" else ""))
                self.values[name] = (text, spec["type"])

    def path(self, path):
        path = path.lower()
        if path == "github.event_name":
            return self.event
        for prefix, typed in (("github.event.inputs.", False), ("inputs.", True)):
            if path.startswith(prefix):
                name = path[len(prefix):]
                if self.event != "workflow_dispatch":
                    return None if self.event != "workflow_call" or not typed else UNKNOWN
                if name not in self.values:
                    return None
                text, kind = self.values[name]
                if typed and kind == "boolean":
                    return text == "true"
                if typed and kind == "number":
                    return number(text)
                return text
        return UNKNOWN


def evaluate(text, run):
    toks = tokens(text)
    pos = [0]

    def peek():
        return toks[pos[0]] if pos[0] < len(toks) else (None, None)

    def take():
        pos[0] += 1
        return toks[pos[0] - 1]

    def expect(op):
        kind, value = take()
        if (kind, value) != ("op", op):
            raise ValueError(f"expected {op}")

    def parse_or():
        left = parse_and()
        while peek() == ("op", "||"):
            take()
            right = parse_and()
            t = truthy(left)
            if t is True:
                pass
            elif t is False:
                left = right
            else:
                left = True if truthy(right) is True else UNKNOWN
        return left

    def parse_and():
        left = parse_eq()
        while peek() == ("op", "&&"):
            take()
            right = parse_eq()
            t = truthy(left)
            if t is False:
                pass
            elif t is True:
                left = right
            else:
                left = False if truthy(right) is False else UNKNOWN
        return left

    def parse_eq():
        left = parse_not()
        while peek() in (("op", "=="), ("op", "!=")):
            op = take()[1]
            right = parse_not()
            answer = equal(left, right)
            left = answer if answer is UNKNOWN else (answer if op == "==" else not answer)
        return left

    def parse_not():
        if peek() == ("op", "!"):
            take()
            inner = parse_not()
            t = truthy(inner)
            return UNKNOWN if t is None else (not t)
        return parse_primary()

    def parse_primary():
        kind, value = take()
        if kind == "v":
            return value
        if kind == "op" and value == "(":
            inner = parse_or()
            expect(")")
            return inner
        if kind == "id":
            if peek() == ("op", "("):
                take()
                args = []
                if peek() != ("op", ")"):
                    args.append(parse_or())
                    while peek() == ("op", ","):
                        take()
                        args.append(parse_or())
                expect(")")
                name = value.lower()
                if name == "always":
                    return True
                if name == "startswith" and len(args) == 2 and UNKNOWN not in args:
                    return str(args[0]).lower().startswith(str(args[1]).lower())
                return UNKNOWN
            return run.path(value)
        raise ValueError("unexpected token")

    result = parse_or()
    if pos[0] != len(toks):
        raise ValueError("text left over")
    return result


def names_status(text):
    squeezed = re.sub(r"\s+", "", text or "").lower()
    return any(f in squeezed for f in ("always()", "failure()", "cancelled()"))


def expected_skipped(jobs, run):
    """The jobs whose own `if` is false for the run, the jobs that are skipped with them (a job that needs a skipped job, unless its own
    `if` names a status function), and the `if` texts that could not be read."""
    own_false = set()
    unreadable = []
    for key, job in jobs.items():
        if job["if"] is None:
            continue
        try:
            value = evaluate(job["if"], run)
        except ValueError as why:
            unreadable.append((key, str(why)))
            continue
        if truthy(value) is False:
            own_false.add(key)
    expected = set(own_false)
    for _ in range(len(jobs) + 1):
        more = {key for key, job in jobs.items()
                if key not in expected and not names_status(job["if"]) and any(n in expected for n in job["needs"])}
        if not more:
            break
        expected |= more
    return own_false, expected, unreadable


def called(path):
    """`azci check --called --json`: how many jobs of the called workflow of the demos were read, and what their steps are."""
    doc = json.load(open(path))
    inside = [job for job in doc["steps_wasm"] if job.startswith("demos / ")]
    steps = {}
    for job in inside:
        for row in doc["steps_wasm"][job]:
            steps[row["wasm"]] = steps.get(row["wasm"], 0) + 1
    print(f"{doc['jobs']['defined']} jobs defined, {doc['jobs']['expanded']} after the matrices, {len(doc['skipped'])} skipped, "
          f"{len(inside)} jobs of the demos workflow are read, their steps by flag {dict(sorted(steps.items()))}")


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "called":
        called(sys.argv[2])
        return
    name, out, file, check_exit, plan_exit = sys.argv[1:6]
    rest = sys.argv[7:] if len(sys.argv) > 6 and sys.argv[6] == "--" else []
    event, given, i = None, {}, 0
    while i < len(rest):
        if rest[i] == "--event":
            event = rest[i + 1]
            i += 2
        elif rest[i] == "--input":
            k, _, v = rest[i + 1].partition("=")
            given[k.lower()] = v
            i += 2
        else:
            i += 1
    if event is None and given:
        event = "workflow_dispatch"
    say = lambda text: print(f"EVENTPROOF {text}")
    check = json.load(open(os.path.join(out, f"check-{name}.json")))
    plan = json.load(open(os.path.join(out, f"plan-{name}.json")))
    jobs, declared = scan(file)
    skipped_by_azci = check["skipped"]
    steps = {}
    for rows in check["steps_wasm"].values():
        for row in rows:
            steps[row["wasm"]] = steps.get(row["wasm"], 0) + 1
    say(f"case {name}: azci check exit {check_exit}, {check['jobs']['defined']} jobs defined, {check['jobs']['expanded']} after the matrices, "
        f"{len(skipped_by_azci)} skipped by the run (azci), {len(check['ready']['ready'])} ready, steps by flag {dict(sorted(steps.items()))}")
    say(f"case {name}: judged as: {check['ready']['assumes'][:110]}")
    plan_steps = {}
    for job in plan["jobs"]:
        for row in job["steps"]:
            plan_steps[row["wasm"]] = plan_steps.get(row["wasm"], 0) + 1
    say(f"case {name}: azci plan exit {plan_exit}, {len(plan['jobs'])} jobs in the plan, run {plan['run']!r}, skipped_jobs {plan['skipped_jobs']}, steps by flag {dict(sorted(plan_steps.items()))}")
    if event is None:
        # nothing was said about the run: only an `if` that is false whatever the run is can leave a job out
        run = Run("unknown", {}, declared)
        run.path = lambda path: UNKNOWN
    else:
        run = Run(event, given, declared)
    own_false, expected, unreadable = expected_skipped(jobs, run)
    azci = set(skipped_by_azci)
    say(f"case {name}: second reading (text scan, no shared code): {len(jobs)} jobs, own `if` false {len(own_false)}, skipped with the jobs that need them {len(expected)}; "
        f"azci skipped {len(azci)}; equal sets: {expected == azci}")
    if expected != azci:
        say(f"case {name}: only the second reading skips: {sorted(expected - azci)}")
        say(f"case {name}: only azci skips: {sorted(azci - expected)}")
    if unreadable:
        say(f"case {name}: the second reading could not read the `if` of {unreadable}")


if __name__ == "__main__":
    main()
