#!/usr/bin/env python3
"""prove-exit.py <cases.json> <work folder> --engine <command ...> [--native <go>]: a go command must fail when the work it started failed.

Each case runs as one process with its arguments as a list, without a shell, so that the exit code is the one of the program. --native runs the cases with a
native go first: that shows that the cases themselves are right. In the engine command {work} is the folder with the files of the cases and {tmp} a scratch
folder. Prints one line per case and exits 1 when one differs. A difference of the
engine that the cases name ("known") is printed as KNOWN and does not fail the run."""
import argparse, json, pathlib, subprocess, sys, time

p = argparse.ArgumentParser()
p.add_argument("cases")
p.add_argument("work")
p.add_argument("--native")
p.add_argument("--timeout", type=int, default=600)
at = sys.argv.index("--engine") if "--engine" in sys.argv else len(sys.argv)
own, engine = sys.argv[1:at], sys.argv[at + 1:]  # the rest of the line is the engine command, its own -- too
a = p.parse_args(own)
spec = json.loads(pathlib.Path(a.cases).read_text())
work = pathlib.Path(a.work).resolve()
src, tmp = work / "src", work / "tmp"
tmp.mkdir(parents=True, exist_ok=True)
for name, text in spec["files"].items():
    f = src / name
    f.parent.mkdir(parents=True, exist_ok=True)
    f.write_text(text)


def one(side, command, case):
    start = time.monotonic()
    try:
        r = subprocess.run([*command, *case["args"]], cwd=src, capture_output=True, stdin=subprocess.DEVNULL, timeout=a.timeout)
        code, text = r.returncode, (r.stdout + r.stderr).decode("utf-8", "replace")
    except subprocess.TimeoutExpired as e:
        code, text = "timeout", ((e.stdout or b"") + (e.stderr or b"")).decode("utf-8", "replace")
    missing = [w for w in case["words"] if w not in text]
    known = [w for w in missing if side == "engine" and case.get("known", {}).get(w, "\0") in text]
    missing = [w for w in missing if w not in known]
    ok = code == case["exit"] and not missing
    print(f"{'FAIL' if not ok else 'KNOWN' if known else 'ok'} {side:6} {case['name']:28} exit {code} (want {case['exit']}) {time.monotonic() - start:.1f} s" + (f" missing {missing}" if missing else "") + "".join(f" {w!r} is {case['known'][w]!r}" for w in known), flush=True)
    if not ok:
        print(text[-1500:], flush=True)
    return ok


bad = 0
for case in spec["cases"]:
    if a.native:
        bad += not one("native", [a.native], case)
    if engine:
        bad += not one("engine", [x.replace("{work}", str(src)).replace("{tmp}", str(tmp)) for x in engine], case)
print(f"prove-exit: {len(spec['cases'])} cases, {bad} failed")
sys.exit(1 if bad else 0)
