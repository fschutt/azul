#!/usr/bin/env python3
"""cargo's unit graph for each cargo command of a workflow, without compiling anything.

    python3 -I unit_graphs.py cargo-uses.json unit-graphs.json.gz [repo-root]

`cargo-uses.json` is `AzCI inventory <workflow.yml> --called --cargo`. For every distinct command
this runs `cargo -Z unstable-options <build|check|test --no-run|doc|...> ... --unit-graph` with
RUSTC_BOOTSTRAP=1 (the answer of cargo's resolver and planner; nothing is compiled) and keeps, for
each unit, four keys:

    full        everything that decides the artifact: package, version, target, features, platform,
                mode, the profile's settings, the flags of the command, and the keys of its dependencies
    noprofile   the same without the profile's settings (here or in a dependency)
    nomode      the same without the mode (check or build)
    noboth      without profile and mode

and a weight: the bytes of Rust source the unit compiles (a proxy for its compile time, see
PLAN_ANALYSIS.md). Commands cargo cannot make a unit graph of (install, deny, tree, ndk, fuzz...)
are listed with the reason.
"""
import gzip
import hashlib
import json
import os
import shlex
import subprocess
import sys

sys.setrecursionlimit(20000)

GRAPH = {"build": "build", "b": "build", "check": "check", "c": "check", "doc": "doc", "rustc": "rustc",
         "run": "build", "r": "build", "bench": "bench", "test": "test", "t": "test", "clippy": "check"}
TAKES_VALUE = {"-Z", "-C", "--config", "--color", "--manifest-path"}
ENV_PREFIXES = ("CARGO_", "RUSTFLAGS", "RUSTDOCFLAGS", "RUSTC", "AZ_")
ENV_SKIP = {"CARGO_HOME", "CARGO_TARGET_DIR", "CARGO_TERM_COLOR", "CARGO_REGISTRIES_CRATES_IO_PROTOCOL"}
TIMEOUT_S = 600


def digest(value):
    text = json.dumps(value, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(text.encode()).hexdigest()[:16]


def split_command(text):
    """(words before the subcommand, the subcommand, the words after it) or None."""
    try:
        words = shlex.split(text)
    except ValueError:
        return None
    if not words or words[0].rsplit("/", 1)[-1] != "cargo":
        return None
    index, before = 1, []
    while index < len(words):
        word = words[index]
        if word.startswith("+"):
            index += 1
        elif word in TAKES_VALUE:
            before += words[index:index + 2]
            index += 2
        elif word.startswith("-"):
            before.append(word)
            index += 1
        else:
            return before, word, words[index + 1:]
    return None


def make_argv(use):
    """The argv that prints the unit graph, the driver, the extra rustc words, or the reason it cannot."""
    parts = split_command(use["text"])
    if parts is None:
        return None, "", [], "the command could not be read"
    before, sub, after = parts
    if any("$" in w or "`" in w for w in before + after):
        return None, "", [], "a word is made up when the job runs"
    driver, extra = "rustc", []
    if "--" in after:
        cut = after.index("--")
        after, extra = after[:cut], after[cut + 1:]
    if sub == "miri":
        if not after or after[0] not in ("test", "run", "nextest"):
            return None, "", [], "cargo miri without test or run"
        sub, after, driver = "test" if after[0] != "run" else "run", after[1:], "miri"
    elif sub == "clippy":
        driver = "clippy"
    if sub not in GRAPH:
        return None, "", [], f"cargo {sub} is not a build of the workspace"
    kind = GRAPH[sub]
    argv = ["cargo", "-Z", "unstable-options"] + before + [kind if kind != "rustc" else "rustc"] + after
    argv.append("--unit-graph")
    if kind in ("test", "bench"):
        argv.append("--no-run")
    return argv, driver, extra, ""


def source_weight(cache, path, kind):
    """Bytes of Rust source the unit compiles."""
    if not path or not os.path.exists(path):
        return 1024
    if any(k in kind for k in ("custom-build", "test", "bench", "example")):
        return max(1024, os.path.getsize(path))
    folder = os.path.dirname(path)
    if folder not in cache:
        total = 0
        for root, _, names in os.walk(folder):
            for name in names:
                if name.endswith(".rs"):
                    try:
                        total += os.path.getsize(os.path.join(root, name))
                    except OSError:
                        pass
        cache[folder] = max(total, 1024)
    return cache[folder]


def profile_settings(profile):
    return {k: v for k, v in profile.items() if k != "name"}


def keys_of(graph, flags_key, root, weights, extra):
    """The four keys of every unit, and the rows to keep."""
    units = graph["units"]
    roots = set(graph.get("roots", []))
    memo = {}

    def key(index, drop_profile, drop_mode):
        slot = (index, drop_profile, drop_mode)
        if slot in memo:
            return memo[slot]
        memo[slot] = "cycle"
        unit = units[index]
        target = unit["target"]
        body = {
            "pkg": unit["pkg_id"].replace("file://" + root, "file://<root>"),
            "target": [target.get("kind"), target.get("crate_types"), target.get("name"), target.get("edition")],
            "features": sorted(unit.get("features", [])),
            "platform": unit.get("platform"),
            "flags": flags_key,
            "extra": extra if index in roots else None,
            "deps": sorted(
                [d.get("extern_crate_name"), d.get("public"), key(d["index"], drop_profile, drop_mode)]
                for d in unit.get("dependencies", [])
            ),
        }
        if not drop_profile:
            body["profile"] = profile_settings(unit["profile"])
        if not drop_mode:
            body["mode"] = unit["mode"]
        memo[slot] = digest(body)
        return memo[slot]

    rows = []
    for index, unit in enumerate(units):
        target = unit["target"]
        kind = "+".join(target.get("kind", []))
        pkg = unit["pkg_id"]
        name = pkg.split("#", 1)[-1] if "#" in pkg else pkg
        rows.append([
            key(index, False, False), key(index, True, False), key(index, False, True), key(index, True, True),
            source_weight(weights, target.get("src_path"), kind), unit["mode"], name,
            1 if pkg.startswith("path+file://") else 0, kind, unit["profile"].get("name", ""),
        ])
    return rows


def main(argv):
    if len(argv) < 3:
        sys.exit(__doc__)
    uses = json.load(open(argv[1]))
    root = os.path.abspath(argv[3] if len(argv) > 3 else ".")
    out = {
        "rustc": subprocess.run(["rustc", "-vV"], capture_output=True, text=True).stdout,
        "cargo": subprocess.run(["cargo", "-V"], capture_output=True, text=True).stdout.strip(),
        "uses": [],
    }
    weights = {}
    ok = skipped = failed = 0
    for number, use in enumerate(uses):
        argv_graph, driver, extra, why = make_argv(use)
        entry = {"n": number, "text": use["text"], "sub": use["sub"], "os": use["os"], "toolchain": use["toolchain"],
                 "targets": use["targets"], "dir": use["dir"], "jobs": use["jobs"], "places": use["places"],
                 "steps": use["steps"], "driver": driver}
        if argv_graph is None:
            entry.update(status="skipped", why=why, rows=[])
            skipped += 1
            out["uses"].append(entry)
            continue
        folder = os.path.join(root, use["dir"] or ".")
        if not os.path.isdir(folder):
            entry.update(status="skipped", why=f"the folder {use['dir']} is not in the checkout", rows=[])
            skipped += 1
            out["uses"].append(entry)
            continue
        env = dict(os.environ)
        for name, value in use["env"].items():
            if name.startswith(ENV_PREFIXES) and name not in ENV_SKIP:
                env[name] = value
        env["RUSTC_BOOTSTRAP"] = "1"
        env["CARGO_TERM_COLOR"] = "never"
        try:
            run = subprocess.run(argv_graph, cwd=folder, env=env,
                                 capture_output=True, text=True, timeout=TIMEOUT_S)
        except subprocess.TimeoutExpired:
            entry.update(status="failed", why=f"no answer in {TIMEOUT_S} s", rows=[])
            failed += 1
            out["uses"].append(entry)
            continue
        except OSError as error:
            entry.update(status="failed", why=str(error)[:300], rows=[])
            failed += 1
            out["uses"].append(entry)
            continue
        if run.returncode != 0:
            last = [l for l in run.stderr.strip().splitlines() if l.strip()][-1:] or ["no message"]
            entry.update(status="failed", why=last[0][:300], rows=[])
            failed += 1
            out["uses"].append(entry)
            continue
        try:
            graph = json.loads(run.stdout)
        except ValueError:
            entry.update(status="failed", why="the answer is not JSON", rows=[])
            failed += 1
            out["uses"].append(entry)
            continue
        flags = {
            "rustflags": env.get("RUSTFLAGS", ""),
            "encoded": env.get("CARGO_ENCODED_RUSTFLAGS", ""),
            "rustdocflags": env.get("RUSTDOCFLAGS", ""),
            "driver": driver,
            "toolchain": use["toolchain"],
            "os": use["os"],
            "cfg": sorted(f"{k}={v}" for k, v in env.items() if k.startswith("CARGO_PROFILE_") or k.startswith("CARGO_BUILD_")),
        }
        try:
            rows = keys_of(graph, digest(flags), root, weights, extra)
        except (RecursionError, KeyError, TypeError) as error:
            entry.update(status="failed", why=f"the unit graph could not be read: {error!r}"[:300], rows=[])
            failed += 1
            out["uses"].append(entry)
            continue
        entry.update(status="ok", why="", rows=rows, roots=len(graph.get("roots", [])))
        ok += 1
        out["uses"].append(entry)
        print(f"{number + 1}/{len(uses)} {len(entry['rows'])} units  {use['text'][:100]}", flush=True)
    out["summary"] = {"ok": ok, "skipped": skipped, "failed": failed}
    with gzip.open(argv[2], "wt") as handle:
        json.dump(out, handle, separators=(",", ":"))
    print(f"unit graphs: {ok} made, {skipped} not a build, {failed} failed")


main(sys.argv)
