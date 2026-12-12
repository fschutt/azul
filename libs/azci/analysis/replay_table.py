#!/usr/bin/env python3
"""The table of a replay: measured and simulated wall time of real runs.

    python3 -I replay_table.py <replay folder> <log of replay.sh>
"""
import json
import os
import re
import sys


def minutes(seconds):
    return f"{seconds / 60:.0f}" if seconds >= 600 else f"{seconds / 60:.1f}"


def main(argv):
    folder, log = argv[1], argv[2]
    results = {}
    for line in open(log, errors="replace"):
        match = re.search(r"RESULT (\d+) (\w+) (.*)", line)
        if not match:
            continue
        fields = dict(re.findall(r"(\w+)=(\d+)", match.group(3)))
        results[(match.group(1), match.group(2))] = {k: int(v) for k, v in fields.items()}
    print("| run | jobs ran of all | measured (min) | ideal | limits | account | error of account | with a queue | error with a queue | with its own waits | error with its own waits | other runs' spans |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    errors, queued_errors, waited_errors = [], [], []
    for run in sorted(os.listdir(folder), reverse=True):
        meta = json.load(open(os.path.join(folder, run, "run.json")))
        measured = meta["measured_s"]
        cells, sims = [], {}
        for variant in ("ideal", "limits", "account", "queued", "waited"):
            result = results.get((run, variant))
            if not result:
                cells.append("none")
                continue
            sims[variant] = result["makespan_s"]
            cells.append(minutes(result["makespan_s"]))
        queued_error = ""
        if "queued" in sims:
            q = (sims["queued"] - measured) / measured * 100
            queued_errors.append(abs(q))
            queued_error = f"{q:+.0f} %"
        waited_error = ""
        if "waited" in sims:
            w = (sims["waited"] - measured) / measured * 100
            waited_errors.append(abs(w))
            waited_error = f"{w:+.0f} %"
        error = ""
        if "account" in sims:
            e = (sims["account"] - measured) / measured * 100
            errors.append(abs(e))
            error = f"{e:+.0f} %"
        account = results.get((run, "account"), {})
        extra = f", {account.get('placed', '?')} placed, {account.get('dropped', '?')} dropped, {account.get('unused_costs', '?')} costs unused" if account else ""
        ideal, limits, account, queued, waited = (cells + ["none"] * 5)[:5]
        print(f"| {run} | {meta['ran']} of {meta['jobs']}{extra} | {minutes(measured)} | {ideal} | {limits} | {account} | {error} | {queued} | {queued_error} | {waited} | {waited_error} | {meta['background_spans']} |")
    if errors:
        within = sum(1 for e in errors if e <= 15)
        print(f"\nwithin 15 percent: {within} of {len(errors)}; mean absolute error {sum(errors) / len(errors):.0f} percent")
    if queued_errors:
        within = sum(1 for e in queued_errors if e <= 15)
        print(f"with a queue: within 15 percent: {within} of {len(queued_errors)}; mean absolute error {sum(queued_errors) / len(queued_errors):.0f} percent")
    if waited_errors:
        within = sum(1 for e in waited_errors if e <= 15)
        print(f"with its own waits: within 15 percent: {within} of {len(waited_errors)}; mean absolute error {sum(waited_errors) / len(waited_errors):.0f} percent")


main(sys.argv)
