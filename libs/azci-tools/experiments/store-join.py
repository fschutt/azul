#!/usr/bin/env python3
"""store-join.py <azci-out folder> [--exclusions <file>] [--rekey <file>] [--tools-json <file>]

The last step of `store-publish.sh prepare`: joins what other runs made into the folder of this one.
  tools      the ingest.json of the runs in <folder>/from-runs/<id>/ (ingest.sh on another machine): a tool that this folder does not have is added.
             The patched Wasmer comes only this way: tools.json pins one engine per target ("engines": sha384, built_in_run). When a pinned target has no
             wasmer row after the join, it stops with status 1 and names the run that built that engine (add it to INGEST_RUNS).
  artifacts  the artifacts.json of the runs in <folder>/from-runs/<id>/ (artifact-llvm.sh, one per architecture): one list in <folder>/artifacts.json
             - two entries with the same key (module, engine, patch_set, compiler, settings, target, cpu) are one artifact: the first stays (the three
               modules gzip, gunzip and zcat are one wasm file)
             - an entry that a rule of the exclusions file matches is not listed; it goes into <folder>/excluded.json with the reason of the rule
The exclusions file (libs/azci-tools/store-exclusions.json) is a list of rules: {"match": {"cpu": "armv8-neon", "compiler": "llvm-"}, "reason": "..."}.
A rule matches an entry when every key of "match" equals the entry's value, or, for "compiler", is a prefix of it. The reason is printed in the dry run.
             - an entry whose patch_set and target a rule of the re-key file (libs/azci-tools/store-rekey.json) names gets the patch_set of the rule: the artifact
               was made with an older patch file set and the proof (run ids, sha256 of the bytes with both sets) is in the rule. A rule applies only when its
               "to" is the patch_set of tools.json now; otherwise the join stops with status 1 (the key of the rule is stale). <folder>/rekeyed.json lists what changed.
               A rule has "measured": {"names": [...], "text": "..."}: the modules that were compared and what was shown (only the hops that were
               compared; "names" is empty when none was). A hop that rests on an argument is listed in "not_compared": [{"patches": [patch files],
               "text": "..."}]; store-publish-test.py reads the diff headers of those patch files and allows only crates that cannot change generated
               code. The dry run prints both, and prints how many of the re-keyed modules were not compared.
store-join.py <folder> --show prints <folder>/excluded.json and <folder>/rekeyed.json as lines for the dry run (`store-publish.sh list` calls it).
"""
import hashlib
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


def current_patch_set(tools_json):
    """The patch_set key of tools.json: sha384 of the sha384 of each patch of the wasmer entry, one per line, in the order of the file."""
    shas = [p["sha384"] for t in json.loads(pathlib.Path(tools_json).read_text())["tools"] if t["name"] == "wasmer" for p in t["patches"]]
    return "sha384:" + hashlib.sha384("".join(s + "\n" for s in shas).encode()).hexdigest()


def missing_engines(tools, tools_json):
    """One line for every target that tools.json pins an engine for and that has no wasmer row: the run to add to INGEST_RUNS."""
    spec = next((t for t in json.loads(pathlib.Path(tools_json).read_text())["tools"] if t["name"] == "wasmer"), {})
    lines = []
    for target, pin in sorted(spec.get("engines", {}).items()):
        if not any(t["name"] == "wasmer" and t.get("target") == target and t.get("ok", True) for t in tools):
            lines.append("no patched Wasmer for %s: tools.json pins the engine of run %s. Add that run to INGEST_RUNS." % (target, pin["built_in_run"]))
    return lines


def main(argv):
    rekeys = []
    tools_json = pathlib.Path(__file__).resolve().parent.parent / "tools.json"
    if "--tools-json" in argv:
        i = argv.index("--tools-json")
        tools_json = pathlib.Path(argv[i + 1])
        del argv[i : i + 2]
    if "--rekey" in argv:
        i = argv.index("--rekey")
        path = pathlib.Path(argv[i + 1])
        del argv[i : i + 2]
        if path.is_file():
            rekeys = json.loads(path.read_text())["rekey"]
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
        listing = out / "rekeyed.json"
        done = json.loads(listing.read_text())["rekeyed"] if listing.is_file() else []
        print("RE-KEYED (the patch_set of the artifact was changed by a proven rule, libs/azci-tools/store-rekey.json): %d artifacts" % len(done))
        keyed = lambda d: (d["target"], d["from"][:14], d["to"][:14], d["proof"], d["measured"], json.dumps(d.get("not_compared", []), sort_keys=True))
        for r in sorted({keyed(d) for d in done}):
            group = [d for d in done if keyed(d) == r]
            names = set(group[0]["measured_names"])
            measured = [d for d in group if d["name"] in names]
            rest = len(group) - len(measured)
            print("  %d artifacts for %s: %s to %s" % (len(group), r[0], r[1], r[2]))
            print("    re-keyed by rule, compared on %d modules: %s" % (len(measured), r[4] or "no module was compared"))
            print("    the other %d modules: re-keyed by rule, not compared" % rest)
            for hop in json.loads(r[5]):
                print("    hop not compared (argued), patch files %s: %s" % (", ".join(hop["patches"]), hop["text"]))
            print("    proof: %s" % r[3])
        return 0
    own = out / "ingest.json"
    data = json.loads(own.read_text()) if own.is_file() else {"tools": []}
    have = {(t["name"], t["version"], t.get("target")) for t in data["tools"]}
    arts, keys, excluded, rekeyed = [], {}, [], []
    now = current_patch_set(tools_json) if rekeys else None
    for f in sorted((out / "from-runs").glob("*/**/ingest.json")):
        for t in json.loads(f.read_text())["tools"]:
            k = (t["name"], t["version"], t.get("target"))
            if k not in have:
                have.add(k)
                data["tools"].append(t)
                print("from another run: %s %s %s" % k)
    gaps = missing_engines(data["tools"], tools_json)
    if gaps:
        print("\n".join(gaps))
        return 1
    for f in sorted((out / "from-runs").glob("*/**/artifacts.json")):
        for a in json.loads(f.read_text())["artifacts"]:
            rule = next((r for r in exclusions if matches(r, a)), None)
            if rule:
                excluded.append({"name": a.get("name", a["file"]), "file": a["file"], "cpu": a["cpu"], "compiler": a["compiler"], "reason": rule["reason"]})
                continue
            rk = next((r for r in rekeys if r["from"] == a["patch_set"] and r["target"] == a["target"]), None)
            old_key = a["patch_set"]
            if rk:
                if rk["to"] != now:
                    print("re-key refused: the rule for %s names %s, tools.json has %s now (a patch file changed after the proof). Rerun the proof or the artifacts." % (a["target"], rk["to"], now))
                    return 1
                a = {**a, "patch_set": rk["to"]}
            key = tuple(a[k] for k in KEY)
            if key in keys:
                print("same key as %s, not listed again: %s" % (keys[key], a.get("name", a["file"])))
                continue
            keys[key] = a.get("name", a["file"])
            arts.append(a)
            if rk:
                m = rk.get("measured", {})
                rekeyed.append({"name": a.get("name", a["file"]), "file": a["file"], "target": a["target"], "cpu": a["cpu"], "from": old_key, "to": rk["to"],
                                "proof": rk["proof"], "measured_names": m.get("names", []), "measured": m.get("text", ""),
                                "not_compared": rk.get("not_compared", [])})
    if data["tools"]:
        own.write_text(json.dumps(data, indent=1))
    (out / "excluded.json").write_text(json.dumps({"excluded": excluded}, indent=1))
    (out / "rekeyed.json").write_text(json.dumps({"rekeyed": rekeyed}, indent=1))
    if arts:
        (out / "artifacts.json").write_text(json.dumps({"artifacts": arts}, indent=1))
        print("artifacts.json: %d artifacts (%s)" % (len(arts), ", ".join(sorted({a["cpu"] for a in arts}))))
    if rekeyed:
        print("re-keyed: %d artifacts (%s)" % (len(rekeyed), ", ".join(sorted({r["target"] for r in rekeyed}))))
    if excluded:
        print("excluded: %d artifacts (%s): %s" % (len(excluded), ", ".join(sorted({e["cpu"] + " " + e["compiler"] for e in excluded})), excluded[0]["reason"]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
