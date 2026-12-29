#!/usr/bin/env python3
"""Scenario files through the debug server of a DESKTOP app, with the answer of every step kept.

The in-app executor (`AZ_E2E=<file>`, what scripts/ci/e2e_matrix.py runs) keeps only a verdict per step. The debug server's
`run_e2e_tests` returns each step with its response (get_node_layout, get_scrollable_nodes, get_node_css_properties, ...), which
is how scripts/ci/mobile_e2e.py reads a phone; this is the same call on a headless host build, so a defect that shows on the
host as well (and does not need a device) can be probed in one runner job:

    e2e_host_probe.py --exe demo-out/apps/AzWidgets-e2e-linux --out demo-out/probe apps/widgets/e2e/tab_ribbon_band.json

Per file it writes `<out>/scenario-<stem>.json` (the whole answer), the pictures of the take_screenshot steps as
`scenario-<stem>-shot-NNN.png`, and prints one line per step: its number, op, status and the first `--chars` characters of its
response. The app is started with AZ_DEBUG=<port> AZ_BACKEND=headless and stopped at the end.
"""
import argparse
import base64
import json
import os
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from mobile_e2e import Server, debug_key, scenario_pictures  # noqa: E402


def results_of(answer):
    """The list of test results of a `run_e2e_tests` answer, wherever the server put it."""
    data = answer.get("data") if isinstance(answer, dict) else None
    results = (data or {}).get("results") if isinstance(data, dict) else None
    if results is None and isinstance(data, dict) and isinstance(data.get("value"), dict):
        results = data["value"].get("results")
    return results


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", required=True, help="the desktop QA build of the app (debug server + e2e executor)")
    parser.add_argument("--out", required=True)
    parser.add_argument("--port", type=int, default=8797)
    parser.add_argument("--chars", type=int, default=320, help="characters of each step's response to print")
    parser.add_argument("--wait", type=float, default=60.0, help="seconds to wait for the server")
    parser.add_argument("files", nargs="+")
    args = parser.parse_args(argv)

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, **debug_key.env(args.port), AZ_BACKEND="headless", AZ_LOG="off")
    app = subprocess.Popen([args.exe], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    failed = 0
    try:
        server = Server(args.port)
        waited, state = server.ready(args.wait)
        if waited is None:
            print(f"e2e_host_probe: the server did not answer in {args.wait} s: {state}", file=sys.stderr)
            return 2
        print(f"e2e_host_probe: the server answered after {waited:.1f} s")
        for path in args.files:
            stem = Path(path).stem
            tests = json.loads(Path(path).read_text(encoding="utf-8"))
            if isinstance(tests, dict):
                tests = tests.get("tests", [tests])
            started = time.time()
            answer = server.op("run_e2e_tests", timeout=300, timeout_secs=300, tests=tests)
            (out / f"scenario-{stem}.json").write_text(json.dumps(answer, indent=2), encoding="utf-8")
            for k, png in enumerate(scenario_pictures(answer)):
                (out / f"scenario-{stem}-shot-{k:03d}.png").write_bytes(base64.b64decode(png))
            results = results_of(answer)
            if results is None:
                print(f"{path}: no results in the answer: {json.dumps(answer)[:300]}")
                failed += 1
                continue
            print(f"{path}: {len(results)} test(s) in {time.time() - started:.1f} s")
            for result in results:
                print(f"  test {result.get('name', '?')[:90]}: {result.get('status')}")
                for i, step in enumerate(result.get("steps") or []):
                    response = step.get("response")
                    text = "" if response is None else json.dumps(response)
                    if "data:image/png" in text:
                        text = "(a picture)"
                    print(f"    {i:3d} {step.get('op', '?'):<22} {step.get('status', '?'):<5} {text[: args.chars]}")
                    if step.get("error"):
                        print(f"        error: {step['error'][:300]}")
                if result.get("status") != "pass":
                    failed += 1
    finally:
        app.terminate()
        try:
            app.wait(timeout=10)
        except subprocess.TimeoutExpired:
            app.kill()
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
