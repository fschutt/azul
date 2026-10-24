"""The sync chaos harness's command line (local/sync-chaos/run.sh calls it).

    python3 -m synchaos --list
    python3 -m synchaos --host [--adapter reference|azcloud|engine] [--scenario ID]... [--class C]
    python3 -m synchaos --selftest          every scenario against the reference AND its mutants
    python3 -m synchaos --dc                the server scenarios (a running stack)
    python3 -m synchaos --coverage [--catalogue F]   every catalogue id named by a scenario's
                                            sources, and no scenario naming an unknown id
    options: --full (the slow ones too), --work DIR, --keep, --json FILE
"""

import argparse
import json
import os
import sys
import time
import tomllib

from . import adapters, harness
from . import platform as plat
from .refsync import MUTANTS
from .scenario import load_all

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_WORK = os.path.join(HERE, "..", "state", "sync-chaos")
DEFAULT_CATALOGUE = os.path.join(HERE, "..", "..", "planning", "research", "sync-bugs", "catalogue.toml")


def coverage(scenarios, path):
    """Fails when a catalogue entry has no scenario or a scenario names an id the catalogue
    does not have."""
    if not os.path.exists(path):
        print(f"no catalogue at {path} (pass --catalogue)")
        return 2
    with open(path, "rb") as f:
        ids = [b["id"] for b in tomllib.load(f)["bug"]]
    by_id = {}
    for s in scenarios:
        for i in s.sources:
            by_id.setdefault(i, []).append(s.id)
    uncovered = [i for i in ids if i not in by_id]
    unknown = sorted(set(by_id) - set(ids))
    states = {}
    for i in ids:
        for sid in by_id.get(i, []):
            sc = next(s for s in scenarios if s.id == sid)
            states.setdefault(i, set()).add("pending" if sc.status == "pending" else sc.mode)
    runnable_here = sum(1 for i in ids if "host" in states.get(i, set()))
    print(f"{len(ids)} catalogue entries; {len(ids) - len(uncovered)} named by {sum(1 for s in scenarios if s.sources)} scenarios; "
          f"{runnable_here} by at least one host scenario")
    for i in uncovered:
        print(f"UNCOVERED {i}")
    for i in unknown:
        print(f"UNKNOWN {i} (named by {', '.join(by_id[i])})")
    return 1 if uncovered or unknown else 0


def pick(scenarios, args):
    out = scenarios
    if args.scenario:
        want = set(args.scenario)
        out = [s for s in out if s.id in want or any(s.id.startswith(w.rstrip("*")) for w in want if w.endswith("*"))]
    if args.cls:
        out = [s for s in out if s.cls in args.cls]
    if not args.full and not args.scenario:
        out = [s for s in out if not s.slow]
    return out


def show(o, verbose=False):
    mark = {"pass": "PASS", "fail": "FAIL", "skip": "SKIP", "pending": "PEND"}[o.status]
    line = f"{mark} {o.sc.id:<44} {o.client:<26} {o.seconds:6.2f}s"
    if o.messages and (o.status != "pass" or verbose):
        line += "  " + " | ".join(o.messages)[:600]
    print(line, flush=True)


def main(argv=None):
    ap = argparse.ArgumentParser(prog="synchaos")
    mode = ap.add_mutually_exclusive_group()
    mode.add_argument("--host", action="store_true")
    mode.add_argument("--dc", action="store_true")
    mode.add_argument("--vm-guest", action="store_true", help="inside a run.sh --vm guest: the vm scenarios run here")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--adapter", default="reference")
    ap.add_argument("--scenario", action="append")
    ap.add_argument("--class", dest="cls", action="append")
    ap.add_argument("--full", action="store_true")
    ap.add_argument("--work", default=os.environ.get("SYNCCHAOS_WORK", DEFAULT_WORK))
    ap.add_argument("--keep", action="store_true")
    ap.add_argument("--json")
    ap.add_argument("--scenarios", default=os.path.join(HERE, "scenarios"))
    ap.add_argument("--coverage", action="store_true")
    ap.add_argument("--catalogue", default=DEFAULT_CATALOGUE)
    args = ap.parse_args(argv)

    scenarios = load_all(args.scenarios)
    if args.coverage:
        return coverage(scenarios, args.catalogue)
    if args.list:
        for s in scenarios:
            state = s.status if s.status == "pending" else s.mode
            print(f"{s.id:<44} {s.cls:<12} {state:<8} {','.join(s.rules):<18} {s.title}")
        counts = {}
        for s in scenarios:
            key = "pending" if s.status == "pending" else s.mode
            counts[(s.cls, key)] = counts.get((s.cls, key), 0) + 1
        print(f"\n{len(scenarios)} scenarios:", ", ".join(f"{c}/{k} {n}" for (c, k), n in sorted(counts.items())))
        return 0

    mode_name = "dc" if args.dc else "vm" if args.vm_guest else "host"
    chosen = pick(scenarios, args)
    os.makedirs(args.work, exist_ok=True)
    outcomes = []
    t0 = time.monotonic()
    print(f"sync chaos: {len(chosen)} scenarios, {mode_name} mode on {plat.system()}, work {os.path.abspath(args.work)}")

    if args.selftest:
        ref = adapters.make("reference")
        bad = 0
        for s in chosen:
            o = harness.run(s, ref, args.work, mode_name, args.keep)
            outcomes.append(o)
            show(o)
            if o.status == "fail":
                bad += 1
            if o.status != "pass":
                continue
            for m in s.catches:
                mo = harness.run(s, adapters.make(f"mutant:{m}"), args.work, mode_name, args.keep)
                caught = mo.status == "fail"
                mo.status = "pass" if caught else "fail"
                mo.messages = ([f"caught: {mo.messages[0][:200]}"] if caught and mo.messages else
                               ["NOT CAUGHT: the scenario passes with this protection off"])
                outcomes.append(mo)
                show(mo, verbose=True)
                if not caught:
                    bad += 1
        summary(outcomes, t0, args)
        return 1 if bad else 0

    if args.dc and args.adapter == "reference":
        # The server scenarios run against the real stack, so their client is the real one.
        args.adapter = "azcloud"
    try:
        client = adapters.make(args.adapter)
    except adapters.Pending as e:
        print(f"{args.adapter}: {e}")
        for s in chosen:
            outcomes.append(harness.Outcome(s, args.adapter, "pending", [str(e)]))
        summary(outcomes, t0, args)
        return 0
    for s in chosen:
        o = harness.run(s, client, args.work, mode_name, args.keep)
        outcomes.append(o)
        show(o)
    summary(outcomes, t0, args)
    return 1 if any(o.status == "fail" for o in outcomes) else 0


def summary(outcomes, t0, args):
    counts = {}
    for o in outcomes:
        counts[o.status] = counts.get(o.status, 0) + 1
    print(f"\n{len(outcomes)} runs in {time.monotonic() - t0:.1f}s: " + ", ".join(f"{k} {v}" for k, v in sorted(counts.items())))
    if args.json:
        with open(args.json, "w") as f:
            json.dump({"system": plat.system(), "runs": [o.as_dict() for o in outcomes], "mutants": sorted(MUTANTS)}, f, indent=1)


if __name__ == "__main__":
    sys.exit(main())
