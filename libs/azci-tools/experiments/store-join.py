#!/usr/bin/env python3
"""store-join.py <azci-out folder> [--exclusions <file>]

The last step of `store-publish.sh prepare`: joins what other runs made into the folder of this one.
  tools      the ingest.json of the runs in <folder>/from-runs/<id>/ (ingest.sh on another machine): a tool that this folder does not have is added
  artifacts  the artifacts.json of the runs in <folder>/from-runs/<id>/ (artifact-llvm.sh, one per architecture): one list in <folder>/artifacts.json
             - two entries with the same key (module, engine, patch_set, compiler, settings, target, cpu) are one artifact: the first stays (the three
               modules gzip, gunzip and zcat are one wasm file)
             - an entry that a rule of the exclusions file matches is not listed; it goes into <folder>/excluded.json with the reason of the rule
The exclusions file (libs/azci-tools/store-exclusions.json) is a list of rules: {"match": {"cpu": "armv8-neon", "compiler": "llvm-"}, "reason": "..."}.
A rule matches an entry when every key of "match" equals the entry's value, or, for "compiler", is a prefix of it. The reason is printed in the dry run.
store-join.py <folder> --show prints <folder>/excluded.json as lines for the dry run (`store-publish.sh list` calls it).
"""
import json
import pathlib
import sys

KEY = ("module", "engine", "patch_set", "compiler", "settings", "target", "cpu")


def matches(rule, entry):
    for k, v in rule["match"].items():
        have = entry.get(k, "")
        if k == "compiler":
            if not have.startswith(v):
                return False
        elif have != v:
            return False
    return True


def main(argv):
    exclusions = []
    if "--exclusions" in argv:
        i = argv.index("--exclusions")
        path = pathlib.Path(argv[i + 1])
        del argv[i : i + 2]
        if path.is_file():
            exclusions = json.loads(path.read_text())["exclude"]
    show = "--show" in argv
    if show:
        argv.remove("--show")
    if len(argv) != 1:
        print(__doc__)
        return 2
    out = pathlib.Path(argv[0])
    if show:
        listing = out / "excluded.json"
        rows = json.loads(listing.read_text())["excluded"] if listing.is_file() else []
        print("NOT IN THIS UPLOAD (named exclusions, libs/azci-tools/store-exclusions.json): %d artifacts" % len(rows))
        for e in rows:
            print("  excluded: %-34s %-12s %-14s %s" % (e["name"], e["cpu"], e["compiler"], e["file"]))
        for reason in sorted({e["reason"] for e in rows}):
            print("  reason: " + reason)
        return 0
    own = out / "ingest.json"
    data = json.loads(own.read_text()) if own.is_file() else {"tools": []}
    have = {(t["name"], t["version"], t.get("target")) for t in data["tools"]}
    arts, keys, excluded = [], {}, []
    for f in sorted((out / "from-runs").glob("*/**/ingest.json")):
        for t in json.loads(f.read_text())["tools"]:
            k = (t["name"], t["version"], t.get("target"))
            if k not in have:
                have.add(k)
                data["tools"].append(t)
                print("from another run: %s %s %s" % k)
    for f in sorted((out / "from-runs").glob("*/**/artifacts.json")):
        for a in json.loads(f.read_text())["artifacts"]:
            rule = next((r for r in exclusions if matches(r, a)), None)
            if rule:
                excluded.append({"name": a.get("name", a["file"]), "file": a["file"], "cpu": a["cpu"], "compiler": a["compiler"], "reason": rule["reason"]})
                continue
            key = tuple(a[k] for k in KEY)
            if key in keys:
                print("same key as %s, not listed again: %s" % (keys[key], a.get("name", a["file"])))
                continue
            keys[key] = a.get("name", a["file"])
            arts.append(a)
    if data["tools"]:
        own.write_text(json.dumps(data, indent=1))
    (out / "excluded.json").write_text(json.dumps({"excluded": excluded}, indent=1))
    if arts:
        (out / "artifacts.json").write_text(json.dumps({"artifacts": arts}, indent=1))
        print("artifacts.json: %d artifacts (%s)" % (len(arts), ", ".join(sorted({a["cpu"] for a in arts}))))
    if excluded:
        print("excluded: %d artifacts (%s): %s" % (len(excluded), ", ".join(sorted({e["cpu"] + " " + e["compiler"] for e in excluded})), excluded[0]["reason"]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
