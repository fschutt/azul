#!/usr/bin/env python3
"""The table of calibrate.sh: the error of the plan against the measured wall time of each run, for each setting of the model.

    python3 -I calibrate_table.py <replay folder> <cal.log>

Prints the mean absolute error of each setting over the runs, the best setting, and a leave-one-out check: for each run the
setting that is best on the other runs, and its error on the run left out (a prediction, not a fit).
"""
import json
import os
import sys


def main(argv):
    folder, log = argv[1], argv[2]
    measured = {}
    for run in os.listdir(folder):
        path = os.path.join(folder, run, "run.json")
        if os.path.exists(path):
            measured[run] = json.load(open(path))["measured_s"]
    table = {}
    for line in open(log, errors="replace"):
        parts = line.split()
        if len(parts) == 6 and parts[0] == "CAL" and parts[5].isdigit():
            run, order, g, m, span = parts[1], parts[2], int(parts[3]), int(parts[4]), int(parts[5])
            if run in measured:
                table.setdefault((order, g, m), {})[run] = span
    runs = sorted(measured)

    def errors(setting, leave=None):
        values = table[setting]
        return [abs(values[r] - measured[r]) / measured[r] * 100 for r in runs if r in values and r != leave]

    settings = sorted(s for s in table if all(r in table[s] for r in runs))
    rows = sorted(((sum(errors(s)) / len(runs), s) for s in settings))
    print("| order | jobs at once | on macOS | mean absolute error | " + " | ".join(runs) + " |")
    print("|---|---:|---:|---:|" + "---:|" * len(runs))
    for mean, setting in rows[:12] + [r for r in rows if r[1] == ("rank", 20, 5)]:
        cells = " | ".join("%+.0f %%" % ((table[setting][r] - measured[r]) / measured[r] * 100) for r in runs)
        print("| %s | %d | %d | %.1f %% | %s |" % (setting[0], setting[1], setting[2], mean, cells))
    print()
    loo = []
    for leave in runs:
        best = min(settings, key=lambda s: sum(errors(s, leave)) / max(1, len(runs) - 1))
        err = abs(table[best][leave] - measured[leave]) / measured[leave] * 100
        loo.append(err)
        print("leave out %s: best on the others %s, error on this run %.0f %%" % (leave, best, err))
    print("leave-one-out mean absolute error %.1f %% (within 15 percent: %d of %d)" % (sum(loo) / len(loo), sum(1 for e in loo if e <= 15), len(loo)))


main(sys.argv)
