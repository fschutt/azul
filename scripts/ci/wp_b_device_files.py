#!/usr/bin/env python3
"""wp_b_device_files.py <App> <android|ios>: the scenario files of WP-B's apps that run on that phone (a test of the file lists the platform in its `only_on`),
space separated, in the order of their names: what scripts/ci/wp_b_android_job.sh and wp_b_ios_job.sh hand to the e2e session."""
import glob
import json
import os
import sys


def main():
    app, platform = sys.argv[1], sys.argv[2]
    folder = "azul-" + app[2:].lower() if app.startswith("Az") else app.lower()
    here = os.path.dirname(os.path.abspath(__file__))
    root = os.path.abspath(os.path.join(here, "..", ".."))
    out = []
    for path in sorted(glob.glob(os.path.join(root, "examples", folder, "e2e", "*.json"))):
        try:
            with open(path, encoding="utf-8") as f:
                data = json.load(f)
        except (OSError, ValueError):
            continue
        tests = data if isinstance(data, list) else data.get("tests", [data])
        if any(platform in (t.get("only_on") or []) for t in tests if isinstance(t, dict)):
            out.append(os.path.relpath(path, root))
    print(" ".join(out))


if __name__ == "__main__":
    main()
