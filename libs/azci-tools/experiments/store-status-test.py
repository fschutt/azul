#!/usr/bin/env python3
"""store-status-test.py <work dir>: the words of store-status.py. A fake store list and fake dry run lists: a new row, a row with other bytes, a row with the
same bytes, a row that is new but whose bytes are in the store, a row the list does not name, a tool that failed with and without an older row, no record of
the store, a broken list, and the recorded list of the repository against itself (every row unchanged). Nothing is contacted."""
import importlib.util
import io
import json
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("store_status", HERE / "store-status.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

work = pathlib.Path(sys.argv[1])
work.mkdir(parents=True, exist_ok=True)
bad = 0


def check(name, ok, detail=""):
    global bad
    print(("ok   " if ok else "FAIL ") + name + ("" if ok else f": {detail}"))
    bad += not ok


def tool(name, version, digest, size=10, target="wasm32-wasix"):
    return {"key": ["tools", name, version, target], "label": f"{name} {version}", "target": target, "digest": "sha384:" + digest * 96, "size": size,
            "stored": size, "encoding": "identity"}


def art(module, patch_set, digest, cpu="x86-64-v3"):
    return {"key": ["artifacts", module, "7.6.0", patch_set, "llvm-23.1.8", "opt=aggressive", "x86_64-unknown-linux-gnu", cpu],
            "label": f"{module}:x", "target": "x86_64-unknown-linux-gnu", "digest": "sha384:" + digest * 96, "size": 20, "stored": 20, "encoding": "identity"}


held = {"format": 1, "upload_run": "111", "objects": [tool("awk", "1", "a"), tool("jq", "1", "b"), tool("git", "2", "c"), tool("sed", "4", "d"),
                                                      art("m1", "sha384:old", "e"), art("m2", "sha384:old", "f")]}
listing = {"format": 1, "objects": [tool("awk", "1", "a"),            # unchanged
                                    tool("jq", "1", "9", size=12),     # replaced
                                    tool("ruby", "3", "8"),            # new, new bytes
                                    art("m1", "sha384:new", "e")]}     # new key, bytes held: row only
ingest = {"tools": [{"name": "awk", "ok": True}, {"name": "git", "version": "2", "ok": False, "provenance": {"big": "x" * 5000}, "error": "boom"},
                    {"name": "shellcheck", "version": "0.9", "ok": False}]}
ingest["tools"][0]["version"] = "1"

lines = []
count, failed, kept = mod.report(listing, ingest, held, out=lines.append)
text = "\n".join(lines)
print(text)
check("one new tool row and one new artifact row", count["NEW"] == 2, count)
check("the tool with other bytes is replaced", count["REPLACED"] == 1 and "was sha384:bbbbbbbbbbbb.. 10 bytes, is 12 bytes" in text, text)
check("the tool with the same bytes is unchanged", count["UNCHANGED"] == 1 and "awk 1" in text, text)
check("an artifact whose bytes are held is a row only", "row only, the bytes are in the store under another key" in text, text)
check("a new tool says new bytes", "(new bytes)" in text, text)
check("a failed tool with an older row says the store keeps it", "FAILED     tools      git 2:" in text and "the store keeps its row sha384:cccccccccccc.." in text, text)
check("a failed tool without a row says so", "shellcheck 0.9: no reason recorded (the store has no row of this name and version" in text, text)
check("the provenance of a failed tool is not printed", "xxxxx" not in text, text)
check("the rows the list does not name are kept, tools and artifacts apart", len(kept) == 4 and "2 tools" in text and "2 artifacts of patch set sha384:old" in text, text)
check("the result line counts all five", "RESULT | store status | 2 new, 1 replaced, 1 unchanged, 2 failed, 4 kept" in text, text)
check("a reason is cut", all(len(r) <= mod.LIMIT for _, r, _ in failed))

# the files, through the command line
out = work / "azci-out"
out.mkdir(exist_ok=True)
(out / "dry-run-list.json").write_text(json.dumps(listing))
(out / "ingest.json").write_text(json.dumps(ingest))
(work / "held.json").write_text(json.dumps(held))
r = subprocess.run([sys.executable, "-I", str(HERE / "store-status.py"), "--held", str(work / "held.json"), str(out)], capture_output=True, text=True)
check("the command line prints the same result line", r.returncode == 0 and "RESULT | store status | 2 new, 1 replaced, 1 unchanged, 2 failed, 4 kept" in r.stdout, r.stdout + r.stderr)
r = subprocess.run([sys.executable, "-I", str(HERE / "store-status.py"), "--held", str(work / "nothing.json"), str(out)], capture_output=True, text=True)
check("no record of the store: it says so and claims nothing", r.returncode == 0 and "not compared (no record of the store)" in r.stdout and "NEW" not in r.stdout, r.stdout + r.stderr)
(out / "dry-run-list.json").write_text("{")
r = subprocess.run([sys.executable, "-I", str(HERE / "store-status.py"), "--held", str(work / "held.json"), str(out)], capture_output=True, text=True)
check("a broken list stops with a message", r.returncode != 0 and "dry-run-list.json" in r.stderr, r.stdout + r.stderr)
r = subprocess.run([sys.executable, "-I", str(HERE / "store-status.py"), "--held"], capture_output=True, text=True)
check("--held without a file stops", r.returncode != 0 and "needs a file" in r.stderr, r.stdout + r.stderr)

# the recorded list of the repository against itself: nothing changes, nothing is new
recorded = json.loads((HERE.parent / "store-held.json").read_text())
lines = []
count, failed, kept = mod.report({"objects": recorded["objects"]}, {"tools": []}, recorded, out=lines.append)
check("store-held.json against itself: every row unchanged", count == {"NEW": 0, "REPLACED": 0, "UNCHANGED": len(recorded["objects"])} and not failed and not kept, lines)
rows = recorded["objects"]
check("store-held.json names the dry run and the upload it records", bool(recorded.get("dry_run")) and bool(recorded.get("upload_run")), recorded.get("upload_run"))
check("store-held.json holds 54 tools and 84 artifact rows, no key twice", [sum(o["key"][0] == k for o in rows) for k in ("tools", "artifacts")] == [54, 84] and len({tuple(o["key"]) for o in rows}) == len(rows), len(rows))
print(f"RESULT | store-status-test | {'FAIL' if bad else 'pass'} | {bad} failed")
sys.exit(1 if bad else 0)
