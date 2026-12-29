#!/usr/bin/env python3
"""store-publish-test.py <work folder>: tests of experiments/store-publish.sh without a network and without a store.

What it proves:
  1. a run id is digits and nothing else: `../x`, `*`, an empty word, `123abc`, a list with one bad word, all fail with status 2
  2. `gh run view` is asked for every id, and a run that did not end with conclusion success is refused (fake `gh` in front of the path)
  3. `prepare` and `list` refuse to start when a secret of the store is in the environment
  4. `write` compares GO with the exact text first (case, a trailing blank, an empty value: refused, before any other check),
     needs both secrets, and runs only upload.py (a copy of the script in a work tree with a fake upload.py that records its arguments);
     it never runs ingest.sh and never calls `gh`
  4b. the dry run and the upload that takes its files (a fake `gh`, the real upload.py and store-join.py in a work tree): `list` writes the list and the meta file of
     the run; `fetch-dry-run` refuses a bad id before any call of `gh`, a run that is not a successful dry run of this workflow on master, a missing or expired
     artifact, an artifact of another run, deciding files that are not the ones of the dry run, and files that are not the list (one wrong digest, one wrong size,
     both, an object that the list does not name, an object that the files do not have); `write upload` runs upload.py with the list and sends the objects
  5. the workflow .github/workflows/tools-store.yml (read as text): the secrets are named in one step, the last step of the job `write`; the job `ingest`
     has no environment and no secret; `write` has the environment, needs `ingest` and does not run for dry-run; the actions are pinned to a commit
  6. store-join.py: the artifact lists of two runs are one list; an entry with the same key as an earlier one is not listed twice; an entry that a rule of the
     exclusions file matches goes to excluded.json with the reason and is printed by `--show`; the exclusions file of the repository holds no rule now (the Arm LLVM artifacts are in the upload)
Run: python3 -I libs/azci-tools/experiments/store-publish-test.py <work folder>
"""
import json
import os
import pathlib
import shutil
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "store-publish.sh"
GO = "the owner said go (T2)"
failures = []


def check(name, ok, detail=""):
    print(("ok    " if ok else "FAIL  ") + name + ("" if ok else "  " + detail))
    if not ok:
        failures.append(name)


def run(script, args, env_extra=None, path_front=None, cwd=None, drop=()):
    env = {k: v for k, v in os.environ.items() if k not in ("AZCI_TURSO_URL", "AZCI_TURSO_TOKEN", "GO", "ARTIFACT_RUN", "INGEST_RUNS") and k not in drop}
    if path_front:
        env["PATH"] = str(path_front) + os.pathsep + env["PATH"]
    env.update(env_extra or {})
    p = subprocess.run(["bash", str(script)] + args, env=env, cwd=cwd, capture_output=True, text=True, timeout=60)
    return p.returncode, p.stdout + p.stderr


def runpy(script, args):
    p = subprocess.run([sys.executable, "-I", str(script)] + args, capture_output=True, text=True, timeout=60)
    return p.returncode, p.stdout + p.stderr


def main():
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    work = pathlib.Path(sys.argv[1]).resolve()
    work.mkdir(parents=True, exist_ok=True)
    if any(work.iterdir()):
        print("the work folder is not empty: " + str(work))
        return 2

    # 1. run ids
    good = "49018810775"
    code, out = run(SCRIPT, ["check-ids", good])
    check("check-ids: a good id", code == 0 and out.strip() == "ok", out)
    code, out = run(SCRIPT, ["check-ids", good, "49021326363"])
    check("check-ids: two good ids", code == 0, out)
    code, out = run(SCRIPT, ["check-ids"])
    check("check-ids: an empty list is fine", code == 0, out)
    for bad in ["../x", "*", "", "123abc", "-1", "12 34 ../x", "1;ls", "$(id)", "12/34", "١٢٣"]:
        code, out = run(SCRIPT, ["check-ids", bad])
        check("check-ids: refuses %r" % bad, code == 2 and "not a run id" in out, "%d %s" % (code, out))
    code, out = run(SCRIPT, ["check-ids", good, "../x"])
    check("check-ids: a list with one bad word", code == 2 and "not a run id: ../x" in out, "%d %s" % (code, out))
    # the folder with a file `1` in it: a glob must not turn into the file name
    glob_dir = work / "globdir"
    glob_dir.mkdir()
    (glob_dir / "1").write_text("")
    code, out = run(SCRIPT, ["check-ids", "*"], cwd=glob_dir)
    check("check-ids: a glob is not expanded", code == 2 and "not a run id: *" in out, "%d %s" % (code, out))

    # 2. check-runs with a fake gh
    fake = work / "fakebin"
    fake.mkdir()
    calls = work / "gh-calls.txt"
    (fake / "gh").write_text(
        "#!/usr/bin/env bash\n"
        'echo "$*" >> "%s"\n'
        'id="$3"\n'
        'case "$id" in\n'
        '  111) echo \'{"conclusion":"success","event":"workflow_dispatch","headSha":"aaaa","workflowName":"remote"}\' ;;\n'
        '  222) echo \'{"conclusion":"failure","event":"workflow_dispatch","headSha":"bbbb","workflowName":"remote"}\' ;;\n'
        '  333) echo \'{"conclusion":"","event":"workflow_dispatch","headSha":"cccc","workflowName":"remote"}\' ;;\n'
        '  *) echo "HTTP 404: Not Found" >&2; exit 1 ;;\n'
        "esac\n" % calls
    )
    (fake / "gh").chmod(0o755)
    code, out = run(SCRIPT, ["check-runs", "111"], path_front=fake)
    check("check-runs: a successful run", code == 0 and "run 111:" in out and "aaaa" in out, "%d %s" % (code, out))
    code, out = run(SCRIPT, ["check-runs", "111", "222"], path_front=fake)
    check("check-runs: a failed run is refused", code == 1 and "did not end with conclusion success" in out, "%d %s" % (code, out))
    code, out = run(SCRIPT, ["check-runs", "333"], path_front=fake)
    check("check-runs: a run that is not finished is refused", code == 1, "%d %s" % (code, out))
    code, out = run(SCRIPT, ["check-runs", "999"], path_front=fake)
    check("check-runs: an unknown run is refused", code == 1 and "gh run view failed" in out, "%d %s" % (code, out))
    calls.write_text("")
    code, out = run(SCRIPT, ["check-runs", "111", "../x"], path_front=fake)
    check("check-runs: a bad id stops before any call of gh", code == 2 and calls.read_text() == "", "%d %s calls=%r" % (code, out, calls.read_text()))

    # 3. the steps with foreign code refuse the secrets
    for mode in ["prepare", "dry-run", "list", "folder", "make-folder"]:
        code, out = run(SCRIPT, [mode], env_extra={"AZCI_TURSO_TOKEN": "x"}, path_front=fake)
        check("%s: refuses to start with a secret in the environment" % mode, code == 3 and "secrets" in out, "%d %s" % (code, out))
        code, out = run(SCRIPT, [mode], env_extra={"AZCI_TURSO_URL": "x"}, path_front=fake)
        check("%s: refuses with the address of the store" % mode, code == 3, "%d %s" % (code, out))

    # 4. write: a copy of the script in a work tree, with a fake upload.py and a gh that must not be called
    tree = work / "tree"
    exp = tree / "libs" / "azci-tools" / "experiments"
    exp.mkdir(parents=True)
    shutil.copy(SCRIPT, exp / "store-publish.sh")
    record = work / "upload-args.txt"
    (tree / "libs" / "azci-tools" / "upload.py").write_text(
        "import sys\nopen(%r, 'a').write(' '.join(sys.argv[1:]) + '\\n')\n" % str(record)
    )
    (tree / "libs" / "azci-tools" / "ingest.sh").write_text('echo "ingest.sh must not run" >> %s\n' % str(work / "ingest-ran.txt"))
    (tree / "azci-out").mkdir()
    (tree / "azci-out" / "ingest.json").write_text("{}")
    (tree / "azci-out" / "dry-run-list.json").write_text("{}")
    s = exp / "store-publish.sh"
    gh_calls_before = calls.read_text()
    secrets = {"AZCI_TURSO_URL": "libsql://nowhere.invalid", "AZCI_TURSO_TOKEN": "tok"}
    for op in ["migrate", "upload", "recompress"]:
        for go in ["", "go", "GO", "yes", GO.upper(), GO + " ", " " + GO, "the owner said go (t2)"]:
            code, out = run(s, ["write", op], env_extra=dict(secrets, GO=go), path_front=fake)
            check("write %s: GO=%r is refused" % (op, go), code == 3 and "Nothing was done" in out and not record.exists(), "%d %s" % (code, out))
        code, out = run(s, ["write", op], env_extra={"GO": GO, "AZCI_TURSO_URL": "x"}, path_front=fake)
        check("write %s: needs both secrets (token missing)" % op, code == 3 and not record.exists(), "%d %s" % (code, out))
        code, out = run(s, ["write", op], env_extra={"GO": GO, "AZCI_TURSO_TOKEN": "x"}, path_front=fake)
        check("write %s: needs both secrets (address missing)" % op, code == 3 and not record.exists(), "%d %s" % (code, out))
    code, out = run(s, ["write", "delete"], env_extra=dict(secrets, GO=GO), path_front=fake)
    check("write: an unknown operation is refused", code == 2 and not record.exists(), "%d %s" % (code, out))
    code, out = run(s, ["write"], env_extra=dict(secrets, GO=GO), path_front=fake)
    check("write: no operation is refused", code == 2 and not record.exists(), "%d %s" % (code, out))

    # the three that are allowed run exactly upload.py with the arguments below, and nothing else
    want = {"migrate": "--migrate", "upload": "--list azci-out/dry-run-list.json azci-out", "recompress": "--recompress azci-out"}
    for op, args in want.items():
        if record.exists():
            record.write_text("")
        code, out = run(s, ["write", op], env_extra=dict(secrets, GO=GO), path_front=fake, cwd=tree)
        got = record.read_text().strip() if record.exists() else ""
        check("write %s: with the exact go and both secrets runs upload.py %s" % (op, args), code == 0 and got == args, "%d %r %s" % (code, got, out))
    check("write: ingest.sh never ran", not (work / "ingest-ran.txt").exists())
    check("write: gh was never called", calls.read_text() == gh_calls_before, calls.read_text())
    (tree / "azci-out" / "ingest.json").unlink()
    code, out = run(s, ["write", "upload"], env_extra=dict(secrets, GO=GO), path_front=fake, cwd=tree)
    check("write upload: no folder from the job ingest is an error", code == 1 and "azci-out/ingest.json is missing" in out, "%d %s" % (code, out))
    (tree / "azci-out" / "ingest.json").write_text("{}")
    (tree / "azci-out" / "dry-run-list.json").unlink()
    record.write_text("")
    code, out = run(s, ["write", "upload"], env_extra=dict(secrets, GO=GO), path_front=fake, cwd=tree)
    check("write upload: without the list of the dry run it stops before upload.py", code == 1 and "dry-run-list.json is missing" in out and record.read_text() == "", "%d %s" % (code, out))

    # 7. prepare, end to end with a fake gh (run view, run download), a fake sudo and a fake ingest.sh: the files of the runs land in azci-out
    ptree = work / "ptree"
    pexp = ptree / "libs" / "azci-tools" / "experiments"
    pexp.mkdir(parents=True)
    for name in ("store-publish.sh", "store-join.py"):
        shutil.copy(HERE / name, pexp / name)
    (ptree / "libs" / "azci-tools" / "store-exclusions.json").write_text(json.dumps({"exclude": []}))
    pin = lambda run: {"size": 1, "sha384": "0" * 96, "built_in_run": run, "regress_run": 1000000001}
    (ptree / "libs" / "azci-tools" / "tools.json").write_text(json.dumps({"tools": [
        {"name": "wasmer", "version": "7.6.0", "get": "build", "patches": [], "engines": {"x86_64-unknown-linux-gnu": pin(333), "aarch64-unknown-linux-gnu": pin(222)}},
        {"name": "own", "version": "1", "get": "build"},
        {"name": "foo", "version": "1", "get": "package"},
        {"name": "later", "version": "1", "get": "no"},
    ]}))
    (ptree / "libs" / "azci-tools" / "ingest.sh").write_text(
        'echo "$@" > "$PWD/ingest-args.txt"\n'
        'mkdir -p azci-out/files; echo "bytes of a tool" > azci-out/files/own-tool.wasm\n'
        'echo \'{"tools": [{"name": "own", "version": "1", "target": "wasm32-wasix", "ok": true, "file": "files/own-tool.wasm"}]}\' > azci-out/ingest.json\n'
        'echo \'== foo 1 (build)\'; echo \'error: a compile error\'; echo \'{"name": "foo", "ok": false}\'; exit 1\n'
    )
    pbin = work / "pbin"
    pbin.mkdir()
    (pbin / "sudo").write_text("#!/usr/bin/env bash\nexit 0\n")
    (pbin / "sudo").chmod(0o755)
    (pbin / "gh").write_text(
        "#!/usr/bin/env bash\n"
        'if [ "$2" = view ]; then echo \'{"conclusion":"success","event":"workflow_dispatch","headSha":"abc","workflowName":"remote"}\'; exit 0; fi\n'
        'id="$3"; dir=""; while [ $# -gt 0 ]; do [ "$1" = -D ] && dir="$2"; shift; done\n'
        'mkdir -p "$dir/azci-out/artifacts" "$dir/azci-out/files"\n'
        'case "$id" in\n'
        '  111) echo bytes-x86 > "$dir/azci-out/artifacts/rustc.x86-64-v3.llvm.wasmu"\n'
        '       echo \'{"artifacts": [{"module": "sha384:aa", "engine": "7.6.0", "patch_set": "sha384:ps", "compiler": "llvm-23.1.8", "settings": "a=b", "target": "t", "cpu": "x86-64-v3", "file": "artifacts/rustc.x86-64-v3.llvm.wasmu", "name": "rustc"}]}\' > "$dir/azci-out/artifacts.json" ;;\n'
        '  222) echo bytes-arm > "$dir/azci-out/files/wasmer-7.6.0-aarch64"\n'
        '       echo \'{"tools": [{"name": "wasmer", "version": "7.6.0", "target": "aarch64-unknown-linux-gnu", "ok": true, "file": "files/wasmer-7.6.0-aarch64"}]}\' > "$dir/azci-out/ingest.json" ;;\n'
        '  333) echo bytes-x86 > "$dir/azci-out/files/wasmer-7.6.0-x86_64"\n'
        '       echo \'{"tools": [{"name": "wasmer", "version": "7.6.0", "target": "x86_64-unknown-linux-gnu", "ok": true, "file": "files/wasmer-7.6.0-x86_64"}]}\' > "$dir/azci-out/ingest.json" ;;\n'
        "esac\n"
    )
    (pbin / "gh").chmod(0o755)
    # the pinned engine of x86 comes from no run: the join stops and names the run (333) that built it
    code, out = run(ptree / "libs" / "azci-tools" / "experiments" / "store-publish.sh", ["prepare"], env_extra={"ARTIFACT_RUN": "111", "INGEST_RUNS": "222"}, path_front=pbin, cwd=ptree)
    check("prepare: a pinned engine that no run brings stops the job and names its run", code == 1 and "no patched Wasmer for x86_64-unknown-linux-gnu" in out and "pins the engine of run 333" in out, "%d %s" % (code, out))
    code, out = run(ptree / "libs" / "azci-tools" / "experiments" / "store-publish.sh", ["prepare"], env_extra={"ARTIFACT_RUN": "111", "INGEST_RUNS": "222 333"}, path_front=pbin, cwd=ptree)
    check("prepare: ingest.sh is asked for every tool but wasmer and the ones that are not got", (ptree / "ingest-args.txt").read_text().split() == ["own", "foo"], (ptree / "ingest-args.txt").read_text() if (ptree / "ingest-args.txt").exists() else out)
    check("prepare: both engines come from their runs", (ptree / "azci-out" / "files" / "wasmer-7.6.0-x86_64").exists() and "from another run: wasmer 7.6.0 x86_64-unknown-linux-gnu" in out and "no patched Wasmer" not in out, out)
    check("prepare: the artifact of the run 111 is copied (a glob is off in the script)", (ptree / "azci-out" / "artifacts" / "rustc.x86-64-v3.llvm.wasmu").read_text().strip() == "bytes-x86" if (ptree / "azci-out" / "artifacts" / "rustc.x86-64-v3.llvm.wasmu").exists() else False, out)
    check("prepare: the tool file of the run 222 is copied", (ptree / "azci-out" / "files" / "wasmer-7.6.0-aarch64").exists(), out)
    check("prepare: the tool of the other run is in ingest.json, the own tool stays", sorted(t["name"] for t in json.loads((ptree / "azci-out" / "ingest.json").read_text())["tools"]) == ["own", "wasmer", "wasmer"], out)
    check("prepare: artifacts.json lists the artifact", [a["name"] for a in json.loads((ptree / "azci-out" / "artifacts.json").read_text())["artifacts"]] == ["rustc"], out)
    check("prepare: the record of a tool that failed is printed with the lines before it", "error: a compile error" in out and '"ok": false' in out and "ingest.sh exit 1" in out, out)

    # 6. store-join.py
    join = HERE / "store-join.py"
    jd = work / "join" / "azci-out"
    for rid, arts in {
        "11": [("rustc", "x86-64-v3", "llvm-23.1.8", "sha384:aa"), ("gunzip", "x86-64-v3", "llvm-23.1.8", "sha384:bb"), ("zcat", "x86-64-v3", "llvm-23.1.8", "sha384:bb")],
        "22": [("rustc", "armv8-neon", "llvm-23.1.8", "sha384:aa"), ("gunzip", "armv8-neon", "llvm-23.1.8", "sha384:bb"), ("gunzip", "armv8-neon", "cranelift-1", "sha384:bb")],
    }.items():
        d = jd / "from-runs" / rid / "azci-out"
        d.mkdir(parents=True)
        (d / "artifacts.json").write_text(
            json.dumps({"artifacts": [{"module": m, "engine": "7.6.0", "patch_set": "sha384:ps", "compiler": c, "settings": "a=b", "target": "t-" + cpu, "cpu": cpu,
                                       "file": "artifacts/%s.%s.wasmu" % (n, cpu), "name": n} for n, cpu, c, m in arts]})
        )
    rules = work / "join" / "rules.json"
    rules.write_text(json.dumps({"exclude": [{"match": {"cpu": "armv8-neon", "compiler": "llvm-"}, "reason": "slow on Arm"}]}))
    plain = work / "join" / "tools.json"  # no pinned engine: the engine check of the join has nothing to ask
    plain.write_text(json.dumps({"tools": [{"name": "wasmer", "patches": []}]}))
    code, out = runpy(join, ["--exclusions", str(rules), "--tools-json", str(plain), str(jd)])
    listed = json.loads((jd / "artifacts.json").read_text())["artifacts"]
    names = sorted((a["name"], a["cpu"], a["compiler"]) for a in listed)
    check("store-join: two lists are one, a repeated key is listed once, the Arm LLVM entries are out",
          code == 0 and names == [("gunzip", "armv8-neon", "cranelift-1"), ("gunzip", "x86-64-v3", "llvm-23.1.8"), ("rustc", "x86-64-v3", "llvm-23.1.8")], "%d %s %s" % (code, out, names))
    check("store-join: a repeated key is said", "same key as gunzip, not listed again: zcat" in out, out)
    excluded = json.loads((jd / "excluded.json").read_text())["excluded"]
    check("store-join: excluded.json names the two Arm LLVM artifacts with the reason", sorted(e["name"] for e in excluded) == ["gunzip", "rustc"] and all(e["reason"] == "slow on Arm" for e in excluded), str(excluded))
    code, out = runpy(join, [str(jd), "--show"])
    check("store-join --show: the exclusions are printed by name with the reason", code == 0 and "NOT IN THIS UPLOAD" in out and "excluded: rustc" in out and "reason: slow on Arm" in out, out)
    code, out = runpy(join, ["--exclusions", str(work / "join" / "no-such-file.json"), "--tools-json", str(plain), str(jd)])
    check("store-join: without rules nothing is excluded", code == 0 and len(json.loads((jd / "artifacts.json").read_text())["artifacts"]) == 5, out)
    pinned = work / "join" / "pinned.json"
    pin = lambda run: {"size": 1, "sha384": "0" * 96, "built_in_run": run, "regress_run": 1000000001}
    pinned.write_text(json.dumps({"tools": [{"name": "wasmer", "patches": [], "engines": {"x86_64-unknown-linux-gnu": pin(7), "aarch64-unknown-linux-gnu": pin(8)}}]}))
    eng = work / "join" / "engines" / "azci-out"
    (eng / "from-runs" / "7" / "azci-out").mkdir(parents=True)
    (eng / "from-runs" / "7" / "azci-out" / "ingest.json").write_text(json.dumps({"tools": [{"name": "wasmer", "version": "7.6.0", "target": "x86_64-unknown-linux-gnu", "ok": True}]}))
    code, out = runpy(join, ["--tools-json", str(pinned), str(eng)])
    check("store-join: one pinned engine has no wasmer row: status 1, the run that built the other one is named", code == 1 and "no patched Wasmer for aarch64-unknown-linux-gnu" in out and "run 8" in out and "x86_64-unknown-linux-gnu: " not in out, "%d %s" % (code, out))
    (eng / "from-runs" / "8" / "azci-out").mkdir(parents=True)
    (eng / "from-runs" / "8" / "azci-out" / "ingest.json").write_text(json.dumps({"tools": [{"name": "wasmer", "version": "7.6.0", "target": "aarch64-unknown-linux-gnu", "ok": False}]}))
    code, out = runpy(join, ["--tools-json", str(pinned), str(eng)])
    check("store-join: a wasmer row that is not ok does not count as the engine", code == 1 and "no patched Wasmer for aarch64-unknown-linux-gnu" in out, "%d %s" % (code, out))
    (eng / "from-runs" / "8" / "azci-out" / "ingest.json").write_text(json.dumps({"tools": [{"name": "wasmer", "version": "7.6.0", "target": "aarch64-unknown-linux-gnu", "ok": True}]}))
    code, out = runpy(join, ["--tools-json", str(pinned), str(eng)])
    check("store-join: both pinned engines are there: the join goes on", code == 0 and len(json.loads((eng / "ingest.json").read_text())["tools"]) == 2, "%d %s" % (code, out))
    # the re-key rules: an artifact of the old patch set gets the key of tools.json now, per target, only when the rule's "to" is that key
    import hashlib
    rk = work / "rekey"
    shas = ["aa" * 48, "bb" * 48]
    (rk).mkdir()
    (rk / "tools.json").write_text(json.dumps({"tools": [{"name": "wasmer", "patches": [{"sha384": h} for h in shas]}, {"name": "other", "patches": [{"sha384": "cc" * 48}]}]}))
    now = "sha384:" + hashlib.sha384("".join(h + "\n" for h in shas).encode()).hexdigest()
    old = "sha384:" + "00" * 48

    def rk_folder(name, patch_sets):
        d = rk / name / "from-runs" / "1" / "azci-out"
        d.mkdir(parents=True)
        (d / "artifacts.json").write_text(json.dumps({"artifacts": [
            {"module": "sha384:m%d" % i, "engine": "7.6.0", "patch_set": ps, "compiler": "llvm-23.1.8", "settings": "a=b", "target": tg, "cpu": cpu,
             "file": "artifacts/m%d.wasmu" % i, "name": "m%d" % i} for i, (ps, tg, cpu) in enumerate(patch_sets)]}))
        return rk / name

    folder = rk_folder("ok", [(old, "x86_64-unknown-linux-gnu", "x86-64-v3"), (old, "aarch64-unknown-linux-gnu", "armv8-neon"), ("sha384:other", "x86_64-unknown-linux-gnu", "x86-64-v3"),
                              (old, "x86_64-unknown-linux-gnu", "x86-64-v3"), (old, "x86_64-unknown-linux-gnu", "x86-64-v3")])
    fa = json.loads((folder / "from-runs" / "1" / "azci-out" / "artifacts.json").read_text())
    fa["artifacts"][4]["module"] = fa["artifacts"][3]["module"]  # m4 is the same wasm file as m3: one artifact, as gzip, gunzip and zcat
    (folder / "from-runs" / "1" / "azci-out" / "artifacts.json").write_text(json.dumps(fa))
    rule = {"rekey": [{"from": old, "to": now, "target": "x86_64-unknown-linux-gnu", "proof": "run 1: the bytes are the same",
                       "measured": {"names": ["m0"], "text": "m0 in run 1, sha256 equal"},
                       "not_compared": [{"patches": ["a.patch"], "text": "a.patch only touches lib/wasix"}]}]}
    (rk / "rule.json").write_text(json.dumps(rule))
    code, out = runpy(join, ["--rekey", str(rk / "rule.json"), "--tools-json", str(rk / "tools.json"), str(folder)])
    got = {a["name"]: a["patch_set"] for a in json.loads((folder / "artifacts.json").read_text())["artifacts"]}
    check("store-join --rekey: the x86 artifact of the old set gets the key of tools.json, the Arm one and the unknown one stay",
          code == 0 and got == {"m0": now, "m1": old, "m2": "sha384:other", "m3": now} and "re-keyed: 2 artifacts (x86_64-unknown-linux-gnu)" in out, "%d %s %s" % (code, out, got))
    code, out = runpy(join, [str(folder), "--show"])
    check("store-join --show: the re-key says what was compared, how many modules were not and which hop rests on an argument (a repeated module is not counted twice)",
          code == 0 and "RE-KEYED" in out and "2 artifacts for x86_64-unknown-linux-gnu" in out and "re-keyed by rule, compared on 1 modules: m0 in run 1, sha256 equal" in out
          and "the other 1 modules: re-keyed by rule, not compared" in out and "hop not compared (argued), patch files a.patch: a.patch only touches lib/wasix" in out
          and "proof: run 1: the bytes are the same" in out, out)
    stale = rk_folder("stale", [(old, "x86_64-unknown-linux-gnu", "x86-64-v3")])
    (rk / "stale.json").write_text(json.dumps({"rekey": [{"from": old, "to": "sha384:" + "11" * 48, "target": "x86_64-unknown-linux-gnu", "proof": "run 1"}]}))
    code, out = runpy(join, ["--rekey", str(rk / "stale.json"), "--tools-json", str(rk / "tools.json"), str(stale)])
    check("store-join --rekey: a rule whose key is not the key of tools.json stops the join (status 1) and changes nothing",
          code == 1 and "re-key refused" in out and not (stale / "artifacts.json").exists(), "%d %s" % (code, out))
    nomatch = rk_folder("nomatch", [("sha384:" + "22" * 48, "x86_64-unknown-linux-gnu", "x86-64-v3")])
    code, out = runpy(join, ["--rekey", str(rk / "rule.json"), "--tools-json", str(rk / "tools.json"), str(nomatch)])
    check("store-join --rekey: an artifact that no rule names keeps its key", code == 0 and json.loads((nomatch / "artifacts.json").read_text())["artifacts"][0]["patch_set"] == "sha384:" + "22" * 48, out)
    code, out = runpy(join, ["--rekey", str(rk / "no-such-rules.json"), "--tools-json", str(rk / "tools.json"), str(rk_folder("norule", [(old, "x86_64-unknown-linux-gnu", "x86-64-v3")]))])
    check("store-join --rekey: without a rule file nothing is changed", code == 0 and "re-keyed" not in out, out)
    realrk = json.loads((HERE.parent / "store-rekey.json").read_text())["rekey"]
    tj = json.loads((HERE.parent / "tools.json").read_text())
    real_now = "sha384:" + hashlib.sha384("".join(p["sha384"] + "\n" for t in tj["tools"] if t["name"] == "wasmer" for p in t["patches"]).encode()).hexdigest()
    # The crates of lib/ whose code cannot change what a compiled module holds. A hop of a rule that rests on an argument (not_compared) may only change these.
    allowed_crates = {"virtual-fs", "wasix"}
    also_ok = {"cli"}  # one more crate, accepted only for a hop that names it in also_crates and argues it in its text
    repo = HERE.parent.parent.parent
    row_files = {p["file"] for t in tj["tools"] if t["name"] == "wasmer" for p in t["patches"]}

    def crates_of(patch_file):
        """The crates a patch file touches, read from its `diff --git a/lib/<crate>/` headers, and the paths that are not under lib/<crate>/."""
        found, outside = set(), []
        for line in patch_file.read_text().splitlines():
            if line.startswith("diff --git a/"):
                path = line.split(" ")[2][2:].split("/")
                if path[0] == "lib" and len(path) > 2:
                    found.add(path[1])
                else:
                    outside.append("/".join(path))
        return found, outside

    def rule_problem(r):
        if not (r.get("from", "").startswith("sha384:") and r.get("target") and len(r.get("proof", "")) > 40 and r.get("to") == real_now):
            return "from, target, proof or a `to` that is not the patch_set of tools.json"
        measured, hops = r.get("measured", {}), r.get("not_compared", [])
        if not measured.get("names") and not hops:
            return "no compared module and no argued hop"
        if len(measured.get("text", "")) < 40:
            return "measured.text is too short"
        for hop in hops:
            if not hop.get("patches") or len(hop.get("text", "")) < 40:
                return "a not_compared hop needs patch files and a text"
            for name in hop["patches"]:
                if name not in row_files:
                    return "%s is not a patch of the wasmer row" % name
                found, outside = crates_of(repo / name)
                hop_ok = allowed_crates | (set(hop.get("also_crates", [])) & also_ok)
                if outside or not found or not found <= hop_ok:
                    return "%s touches %s outside the allowed crates %s" % (name, sorted(found | set(outside)), sorted(hop_ok))
        return None

    problems = [(r.get("from", "")[:15], r.get("target"), rule_problem(r)) for r in realrk if rule_problem(r)]
    check("store-rekey.json: every rule has from, to, target and a proof, every `to` is the patch_set of tools.json now (a changed patch file needs a new proof), and a rule with "
          "an argued hop names the patch files of it, which touch only the crates virtual-fs and wasix",
          not problems, "%s; now %s" % (problems, real_now))
    compiler_patch = work / "compiler-hop.patch"
    compiler_patch.write_text("diff --git a/lib/compiler/src/engine/link.rs b/lib/compiler/src/engine/link.rs\n--- a/lib/compiler/src/engine/link.rs\n")
    found, outside = crates_of(compiler_patch)
    check("store-rekey.json: a patch file that touches lib/compiler is outside the allowed crates", found == {"compiler"} and not found <= allowed_crates, str(found))
    cli_patch = work / "cli-hop.patch"
    cli_patch.write_text("diff --git a/lib/cli/src/commands/run/mod.rs b/lib/cli/src/commands/run/mod.rs\n--- a/lib/cli/src/commands/run/mod.rs\n")
    found, outside = crates_of(cli_patch)
    check("store-rekey.json: a patch file that touches lib/cli is outside the allowed crates unless its hop lists also_crates", found == {"cli"} and not found <= allowed_crates and found <= (allowed_crates | also_ok), str(found))
    toplevel_patch = work / "toplevel-hop.patch"
    toplevel_patch.write_text("diff --git a/Cargo.lock b/Cargo.lock\n")
    check("store-rekey.json: a patch file that touches a path outside lib/<crate>/ is outside the allowed crates", crates_of(toplevel_patch)[1] == ["Cargo.lock"], "")
    real = json.loads((HERE.parent / "store-exclusions.json").read_text())["exclude"]
    check("store-exclusions.json: no rule now (the Arm LLVM artifacts are in), and every rule that is added has a match and a reason",
          isinstance(real, list) and all(r.get("match") and len(r.get("reason", "")) > 40 for r in real) and real == [], str(real))

    # 4b. make-folder: needs azci-out, and writes nothing when it is not there
    tree2 = work / "tree2"
    exp2 = tree2 / "libs" / "azci-tools" / "experiments"
    exp2.mkdir(parents=True)
    for name in ("store-publish.sh", "store-folder.sh"):
        shutil.copy(HERE / name, exp2 / name)
    code, out = run(exp2 / "store-publish.sh", ["make-folder"], path_front=fake, cwd=tree2)
    check("make-folder: without azci-out/ingest.json it stops and builds nothing", code == 1 and "ingest.json is missing" in out and not (tree2 / "azci-store").exists() and not (tree2 / "azci-build.log").exists(), "%d %s" % (code, out))

    # 4c. the dry run and the upload that takes its files. The real upload.py and store-join.py, a fake `gh` that serves the files of a run from a folder.
    import hashlib
    import sqlite3
    ident = work / "policy-identity.json"
    ident.write_text(json.dumps({"default": "identity", "kinds": {}}))
    dtree = work / "dtree"
    dlib = dtree / "libs" / "azci-tools"
    (dlib / "experiments").mkdir(parents=True)
    for name in ("store-publish.sh", "store-join.py", "store-status.py"):
        shutil.copy(HERE / name, dlib / "experiments" / name)
    for name in ("upload.py", "tools.json", "store-encoding.json", "store-exclusions.json", "store-rekey.json"):
        shutil.copy(HERE.parent / name, dlib / name)
    (dtree / "scripts").mkdir()
    shutil.copy(HERE.parents[2] / "scripts" / "check_no_test_hooks.py", dtree / "scripts")  # upload.py asks it
    held_row = lambda n, v, d: {"key": ["tools", n, v, "wasm32-wasix"], "label": "%s %s" % (n, v), "target": "wasm32-wasix", "digest": "sha384:" + d * 96, "size": 5, "stored": 5, "encoding": "identity"}
    (dlib / "store-held.json").write_text(json.dumps({"format": 1, "upload_run": "49", "objects": [held_row("grep", "3.12.0", "1"), held_row("older", "1", "2")]}))
    contents = {"grep.webc": b"a module that compresses well " * 3000, "sed.wasm": os.urandom(70_000), "rustc.wasmu": b"compiled code of a function " * 4000}
    (dtree / "azci-out" / "files").mkdir(parents=True)
    for name, data in contents.items():
        (dtree / "azci-out" / "files" / name).write_bytes(data)
    (dtree / "azci-out" / "ingest.json").write_text(json.dumps({"tools": [
        {"name": n, "version": v, "target": "wasm32-wasix", "ok": True, "file": "files/" + f, "source": "package", "smoke": "{}", "sha256": hashlib.sha256(contents[f]).hexdigest(),
         "provenance": {"base": {"repo": "x", "ref": "y", "commit": None}, "patches": []}} for n, v, f in (("grep", "3.12.0", "grep.webc"), ("sed", "4.9.0", "sed.wasm"))]}))
    # upload.py takes no tool without its record of the conformance suite
    (dtree / "azci-out" / "conformance.json").write_text(json.dumps({"all_cases_of_a_tool": True, "tools": {n: {"sha384": "sha384:" + hashlib.sha384(contents[f]).hexdigest(), "proven": True, "cases": {}}
                                                                               for n, f in (("grep", "grep.webc"), ("sed", "sed.wasm"))}}))
    (dtree / "azci-out" / "artifacts.json").write_text(json.dumps({"artifacts": [
        {"module": "sha384:" + "ab" * 48, "engine": "7.6.0", "patch_set": "sha384:" + "cd" * 48, "compiler": "llvm-23.1", "settings": "a=b",
         "target": "x86_64-unknown-linux-gnu", "cpu": "x86-64-v3", "file": "files/rustc.wasmu"}]}))
    dry_env = {"AZCI_POLICY": str(ident), "GITHUB_RUN_ID": "555", "GITHUB_REF_NAME": "master", "ARTIFACT_RUN": "111", "INGEST_RUNS": "222 333"}
    code, out = run(dlib / "experiments" / "store-publish.sh", ["list"], env_extra=dry_env, cwd=dtree)
    check("list: the dry run lists the objects, says that nothing is uploaded, and names its run id for the upload",
          code == 0 and "Nothing is uploaded before the owner's go" in out and "This dry run is run 555" in out and "input dry_run" in out and "7 days" in out, "%d %s" % (code, out))
    check("list: the log says for every row whether it is new, replaced or unchanged against the record of the store, before the line with the run id",
          "STORE STATUS: this list of 3 objects against the store after upload 49 (2 rows)" in out
          and "RESULT | store status | 2 new, 1 replaced, 0 unchanged, 0 failed, 1 kept" in out and "NEW        tools      sed 4.9.0" in out and "REPLACED   tools      grep 3.12.0" in out
          and out.index("RESULT | store status") < out.index("This dry run is run 555"), "%d %s" % (code, out))
    listing = json.loads((dtree / "azci-out" / "dry-run-list.json").read_text())
    meta = json.loads((dtree / "azci-out" / "dry-run-meta.json").read_text())
    check("list: dry-run-list.json has the three objects, each with its key, the sha384 of its plain bytes and its size",
          len(listing["objects"]) == 3 and all(o["digest"].startswith("sha384:") and o["size"] > 0 and o["key"] for o in listing["objects"]), str(listing)[:300])
    check("list: dry-run-meta.json names the run, the mode and the six files that decide what is written, with their blob ids",
          meta["mode"] == "dry-run" and meta["run_id"] == "555" and meta["artifact_run"] == "111" and meta["ingest_runs"] == "222 333" and len(meta["inputs"]) == 6
          and all(len(v) == 40 for k, v in meta["inputs"].items() if v != "-") and "libs/azci-tools/upload.py" in meta["inputs"], str(meta))
    dry_files = work / "dry-files"
    shutil.move(str(dtree / "azci-out"), str(dry_files))

    ghdir = work / "fetch-gh"
    ghdir.mkdir()
    (ghdir / "gh").write_text(
        "#!/usr/bin/env bash\n"
        'echo "$*" >> "$GHDATA/calls.txt"\n'
        'case "$1 $2" in\n'
        '  "run view") f="$GHDATA/view-$3.json"; if [ -f "$f" ]; then cat "$f"; else echo "HTTP 404: Not Found" >&2; exit 1; fi ;;\n'
        '  "run download") id="$3"; dir=""; while [ $# -gt 0 ]; do [ "$1" = -D ] && dir="$2"; shift; done\n'
        '    [ -d "$GHDATA/files-$id" ] || { echo "no artifact" >&2; exit 1; }\n'
        '    mkdir -p "$dir/nested" && cp -R "$GHDATA/files-$id/." "$dir/nested/" ;;\n'
        '  api*) id="${2#*runs/}"; id="${id%%/*}"; f="$GHDATA/art-$id.txt"; [ -f "$f" ] && cat "$f" ;;\n'
        '  *) echo "unexpected: $*" >&2; exit 1 ;;\n'
        "esac\n"
    )
    (ghdir / "gh").chmod(0o755)
    good_view = {"conclusion": "success", "event": "workflow_dispatch", "headBranch": "master", "headSha": "abc", "workflowName": "tools store"}

    def scenario(name, view=None, art="false\t2026-12-21T00:00:00Z\n", files=True, edit=None, tree_edit=None, run_id="555"):
        """A work tree with the scripts and a fake gh for the run `run_id`. edit(folder) changes the files that the artifact holds, tree_edit(tree) the files of the checkout."""
        base = work / ("fetch-" + name)
        data = base / "data"
        data.mkdir(parents=True)
        tree_n = base / "tree"
        shutil.copytree(dtree, tree_n)
        if view is not False:
            (data / ("view-%s.json" % run_id)).write_text(json.dumps(dict(good_view, **(view or {}))))
        if art is not None:
            (data / ("art-%s.txt" % run_id)).write_text(art)
        if files:
            shutil.copytree(dry_files, data / ("files-%s" % run_id))
            if edit:
                edit(data / ("files-%s" % run_id))
        if tree_edit:
            tree_edit(tree_n)
        env = dict(dry_env, GHDATA=str(data))
        code, out = run(tree_n / "libs" / "azci-tools" / "experiments" / "store-publish.sh", ["fetch-dry-run", run_id], env_extra=env, path_front=ghdir, cwd=tree_n)
        calls = (data / "calls.txt").read_text() if (data / "calls.txt").exists() else ""
        return code, out, tree_n, calls

    code, out, ok_tree, calls = scenario("ok")
    check("fetch-dry-run: a successful dry run of this workflow on master, its files not expired: the files are downloaded (a nested folder is found) and are the list",
          code == 0 and (ok_tree / "azci-out" / "ingest.json").is_file() and (ok_tree / "azci-out" / "dry-run-list.json").is_file() and "the list is the files: 3 objects" in out
          and "dry run 555: commit" in out and "are those of the dry run" in out, "%d %s" % (code, out))
    check("fetch-dry-run: it asks gh for the run, the artifacts and the download, and runs no ingest.sh", "run view 555" in calls and "api repos/fschutt/azul/actions/runs/555/artifacts" in calls and "run download 555" in calls
          and not (ok_tree / "libs" / "azci-tools" / "ingest.sh").exists(), calls)

    # a bad id stops before any call of gh
    badtree = work / "fetch-bad"
    (badtree / "data").mkdir(parents=True)
    shutil.copytree(dtree, badtree / "tree")
    for bad in ["../x", "*", "12 3", "5x5", "$(id)"]:
        code, out = run(badtree / "tree" / "libs" / "azci-tools" / "experiments" / "store-publish.sh", ["fetch-dry-run", bad], env_extra={"GHDATA": str(badtree / "data")}, path_front=ghdir, cwd=badtree / "tree")
        check("fetch-dry-run: %r is not a run id (status 2), and gh is not called" % bad, code == 2 and "not a run id" in out and not (badtree / "data" / "calls.txt").exists(), "%d %s" % (code, out))
    code, out = run(badtree / "tree" / "libs" / "azci-tools" / "experiments" / "store-publish.sh", ["fetch-dry-run"], env_extra={"GHDATA": str(badtree / "data")}, path_front=ghdir, cwd=badtree / "tree")
    check("fetch-dry-run: no id says what an upload needs, and gh is not called", code == 2 and "needs the run id of the dry run" in out and "Nothing was uploaded" in out and not (badtree / "data" / "calls.txt").exists(), "%d %s" % (code, out))
    code, out = run(badtree / "tree" / "libs" / "azci-tools" / "experiments" / "store-publish.sh", ["fetch-dry-run", "555"], env_extra={"GHDATA": str(badtree / "data"), "AZCI_TURSO_TOKEN": "x"}, path_front=ghdir, cwd=badtree / "tree")
    check("fetch-dry-run: it runs without the secrets and refuses to start with one", code == 3 and "secrets" in out, "%d %s" % (code, out))

    # the run is not a dry run that can be used
    for label, change, said in [
        ("another-branch", {"headBranch": "ci-wip/x"}, "its headBranch is 'ci-wip/x', it must be 'master'"),
        ("failed", {"conclusion": "failure"}, "its conclusion is 'failure', it must be 'success'"),
        ("running", {"conclusion": ""}, "its conclusion is ''"),
        ("other-workflow", {"workflowName": "remote"}, "its workflowName is 'remote', it must be 'tools store'"),
        ("pushed", {"event": "push"}, "its event is 'push', it must be 'workflow_dispatch'"),
    ]:
        code, out, _, calls = scenario(label, view=change)
        check("fetch-dry-run: a run whose %s: refused, nothing downloaded" % label.replace("-", " "),
              code == 1 and said in out and "Nothing was uploaded" in out and "run download" not in calls, "%d %s" % (code, out))
    code, out, _, calls = scenario("unknown", view=False)
    check("fetch-dry-run: a run that does not exist is refused", code == 1 and "gh run view failed" in out and "run download" not in calls, "%d %s" % (code, out))
    code, out, _, calls = scenario("no-artifact", art="")
    check("fetch-dry-run: a run with no artifact azci-out says to run the dry run again", code == 1 and "has no artifact azci-out" in out and "Run the dry run again" in out and "Nothing was uploaded" in out and "run download" not in calls, "%d %s" % (code, out))
    code, out, _, calls = scenario("expired", art="true\t2026-12-01T10:00:00Z\n")
    check("fetch-dry-run: expired files: the run and the day are named, the dry run is to be run again, nothing is downloaded",
          code == 1 and "The files of run 555 expired on 2026-12-01T10:00:00Z" in out and "keeps them 7 days" in out and "Run the dry run again" in out and "Nothing was uploaded" in out and "run download" not in calls, "%d %s" % (code, out))
    code, out, _, calls = scenario("download-fails", files=False)
    check("fetch-dry-run: a download that fails is an error, nothing is uploaded", code == 1 and "cannot be downloaded" in out and "Nothing was uploaded" in out, "%d %s" % (code, out))
    code, out, _, calls = scenario("no-ingest", edit=lambda d: (d / "ingest.json").rename(d / "ingest.txt"))
    check("fetch-dry-run: an artifact without ingest.json is refused", code == 1 and "holds no ingest.json" in out and "Nothing was uploaded" in out, "%d %s" % (code, out))
    code, out, _, calls = scenario("no-list", edit=lambda d: (d / "dry-run-list.json").rename(d / "list.txt"))
    check("fetch-dry-run: an artifact without the list is refused", code == 1 and "has no dry-run-list.json" in out and "Nothing was uploaded" in out, "%d %s" % (code, out))

    def set_meta(**kv):
        def edit(d):
            m = json.loads((d / "dry-run-meta.json").read_text())
            m.update(kv)
            (d / "dry-run-meta.json").write_text(json.dumps(m))
        return edit
    code, out, _, _ = scenario("other-run", edit=set_meta(run_id="556"))
    check("fetch-dry-run: files that another run made are refused", code == 1 and "are those of run 556" in out and "Nothing was uploaded" in out, "%d %s" % (code, out))
    code, out, _, _ = scenario("not-a-dry-run", edit=set_meta(mode="folder"))
    check("fetch-dry-run: files of another mode are refused", code == 1 and "(mode folder)" in out, "%d %s" % (code, out))
    # master has moved: another commit is fine while the deciding files are the same, and refused when one of them changed
    code, out, _, _ = scenario("moved", edit=set_meta(sha="0" * 40))
    check("fetch-dry-run: another commit of master is fine when the deciding files are the same", code == 0 and "are those of the dry run" in out, "%d %s" % (code, out))
    for name in ("store-encoding.json", "upload.py", "tools.json"):
        code, out, _, _ = scenario("changed-" + name.replace(".", "-"), tree_edit=lambda t, n=name: (t / "libs" / "azci-tools" / n).write_text((t / "libs" / "azci-tools" / n).read_text() + "\n"))
        check("fetch-dry-run: %s is not the file of the dry run: refused, named, nothing sent on" % name,
              code == 1 and "does not have the files of dry run 555: libs/azci-tools/%s" % name in out and "Nothing was uploaded" in out, "%d %s" % (code, out))
    code, out, _, _ = scenario("no-inputs", edit=set_meta(inputs={}))
    check("fetch-dry-run: a meta file that records no deciding file is refused", code == 1 and "recorded none of the files that decide what is written" in out, "%d %s" % (code, out))

    # the files are not the list
    def edit_list(change):
        def edit(d):
            spec = json.loads((d / "dry-run-list.json").read_text())
            change(spec["objects"])
            (d / "dry-run-list.json").write_text(json.dumps(spec))
        return edit

    def wrong_digest(o):
        o[0]["digest"] = "sha384:" + "00" * 48

    def wrong_size(o):
        o[1]["size"] += 1
    code, out, t_digest, _ = scenario("wrong-digest", edit=edit_list(wrong_digest))
    check("fetch-dry-run: one wrong digest: refused, named, nothing uploaded", code == 1 and "the list has sha384:0000" in out and "1 difference." in out and "Nothing was uploaded" in out, "%d %s" % (code, out))
    code, out, _, _ = scenario("wrong-size", edit=edit_list(wrong_size))
    check("fetch-dry-run: one wrong size: refused, named, nothing uploaded", code == 1 and "bytes, the list has" in out and "1 difference." in out and "Nothing was uploaded" in out, "%d %s" % (code, out))
    code, out, _, _ = scenario("wrong-both", edit=edit_list(lambda o: (wrong_digest(o), wrong_size(o))))
    check("fetch-dry-run: a wrong digest and a wrong size together: both are named", code == 1 and "2 differences" in out and "the list has sha384:0000" in out and "bytes, the list has" in out, "%d %s" % (code, out))
    code, out, _, _ = scenario("missing-in-list", edit=edit_list(lambda o: o.pop()))
    check("fetch-dry-run: an object that the list does not name: refused", code == 1 and "this object is not in the list" in out and "Nothing was uploaded" in out, "%d %s" % (code, out))
    code, out, _, _ = scenario("missing-in-files", edit=edit_list(lambda o: o.append({**o[0], "key": ["tools", "gone", "1", "wasm32-wasix"], "label": "gone 1"})))
    check("fetch-dry-run: an object of the list that the files do not have: refused", code == 1 and "gone 1: it is in the list and not in the files" in out and "Nothing was uploaded" in out, "%d %s" % (code, out))
    code, out, _, _ = scenario("other-bytes", edit=lambda d: (d / "files" / "grep.webc").write_bytes(contents["grep.webc"] + b"x"))
    check("fetch-dry-run: a tool file with other bytes than ingest.json says was tested is refused", code != 0 and "not the bytes that were tested" in out, "%d %s" % (code, out))
    (ok_tree / "azci-out").rename(ok_tree / "azci-out-again")
    code, out = run(ok_tree / "libs" / "azci-tools" / "experiments" / "store-publish.sh", ["fetch-dry-run", "555"], env_extra=dict(dry_env, GHDATA=str(work / "fetch-ok" / "data")), path_front=ghdir, cwd=ok_tree)
    check("fetch-dry-run: it is fine to fetch again once azci-out is out of the way", code == 0, "%d %s" % (code, out))
    code, out = run(ok_tree / "libs" / "azci-tools" / "experiments" / "store-publish.sh", ["fetch-dry-run", "555"], env_extra=dict(dry_env, GHDATA=str(work / "fetch-ok" / "data")), path_front=ghdir, cwd=ok_tree)
    check("fetch-dry-run: an azci-out that exists already stops it (an upload takes the files of the dry run and nothing else)", code == 1 and "azci-out exists already" in out, "%d %s" % (code, out))

    # the job write on the files that fetch-dry-run handed over: the real upload.py into a local store
    store = work / "write-store.sqlite"
    wenv = dict(secrets, GO=GO, AZCI_POLICY=str(ident), AZCI_SQLITE=str(store))
    wscript = ok_tree / "libs" / "azci-tools" / "experiments" / "store-publish.sh"
    spec = json.loads((ok_tree / "azci-out" / "dry-run-list.json").read_text())
    spec["objects"][0]["digest"] = "sha384:" + "00" * 48
    (ok_tree / "azci-out" / "dry-run-list.json").write_text(json.dumps(spec))
    code, out = run(wscript, ["write", "upload"], env_extra=wenv, path_front=fake, cwd=ok_tree)
    check("write upload: a list with one wrong digest stops upload.py before the store is touched", code != 0 and "Nothing was uploaded" in out and (not store.exists() or sqlite3.connect(store).execute("select count(*) from sqlite_master").fetchone()[0] == 0), "%d %s" % (code, out))
    spec["objects"][0]["digest"] = json.loads((dry_files / "dry-run-list.json").read_text())["objects"][0]["digest"]
    (ok_tree / "azci-out" / "dry-run-list.json").write_text(json.dumps(spec))
    code, out = run(wscript, ["write", "upload"], env_extra=wenv, path_front=fake, cwd=ok_tree)
    rows_in = sqlite3.connect(store).execute("select count(*) from tools").fetchone()[0] if store.exists() else -1
    check("write upload: the list that matches sends the two tools and the artifact", code == 0 and out.count("sent ") == 3 and rows_in == 2, "%d rows %d %s" % (code, rows_in, out))

    # 5. the workflow
    wf = HERE.parent.parent.parent / ".github" / "workflows" / "tools-store.yml"
    if wf.is_file():
        text = wf.read_text()
        lines = text.splitlines()
        jobs = [i for i, l in enumerate(lines) if l.startswith("  ") and not l.startswith("   ") and l.strip().endswith(":") and i > lines.index("jobs:")]
        names = [lines[i].strip().rstrip(":") for i in jobs]
        check("workflow: the jobs are ingest and write", names == ["ingest", "write"], str(names))
        if names == ["ingest", "write"]:
            ingest = "\n".join(lines[jobs[0]:jobs[1]])
            write = "\n".join(lines[jobs[1]:])
            head = "\n".join(lines[: jobs[0]])
            code_lines = [l for l in lines if not l.lstrip().startswith("#")]
            used = [l for l in code_lines if "secrets." in l]
            check("workflow: the two secrets are named once each", len(used) == 2 and any("WASIX_TOOL_STORE_URL" in l for l in used) and any("WASIX_TOOL_STORE_APIKEY" in l for l in used), str(used))
            check("workflow: no secret in the job ingest, nor in the head", "secrets." not in "\n".join(l for l in ingest.splitlines() if not l.lstrip().startswith("#")) and "secrets." not in "\n".join(l for l in head.splitlines() if not l.lstrip().startswith("#")))
            last_step = write[write.rindex("      - name:"):]
            check("workflow: the secrets are in the last step of write, whose run line is store-publish.sh write", last_step.count("secrets.") == 2 and 'store-publish.sh write "$MODE"' in last_step, last_step)
            check("workflow: nothing but that step names a secret", write.count("secrets.") == 2)
            check("workflow: write has the environment tools-store", "    environment: tools-store" in write and "environment:" not in ingest)
            check("workflow: write needs ingest and does not run for dry-run", "    needs: ingest" in write and "if: inputs.mode != 'dry-run'" in write)
            check("workflow: the mode folder is a choice, runs in ingest only, and hands over azci-store unpacked for seven days",
                  "          - folder\n" in head and "name: azci-store" in ingest and "retention-days: 7" in ingest and "compression-level: 0" in ingest.split("name: azci-store")[1]
                  and "inputs.mode != 'folder'" in write and "make-folder" in ingest)
            check("workflow: the mode folder does not ask for the word go (it writes to no store)", "inputs.mode != 'dry-run' && inputs.mode != 'folder'" in ingest)
            check("workflow: concurrency, one at a time, no cancel", "group: tools-store" in head and "cancel-in-progress: false" in head)
            check("workflow: ingest and write do not interpolate inputs into a script", not any(("${{ inputs." in l and "run:" in l) for l in lines))
            for l in lines:
                if "uses:" in l:
                    ref = l.split("uses:")[1].split("#")[0].strip()
                    check("workflow: pinned to a commit: " + ref.split("@")[0], len(ref.split("@")[-1]) == 40, ref)
            check("workflow: no gh and no ingest.sh in the job write", "gh " not in write.replace("github.", "") and "ingest.sh" not in "\n".join(l for l in write.splitlines() if not l.lstrip().startswith("#")))


            def step(text, name):
                """The lines of the step `- name: <name>` up to the next step."""
                start = text.index("      - name: " + name)
                rest = text[start + 10:]
                end = rest.find("\n      - ")
                return text[start:] if end < 0 else text[start:start + 10 + end]
            fetch = step(ingest, "The files of the dry run, checked against its list")
            check("workflow: dry_run is an input of type string", "      dry_run:" in head and "For upload: the run id of the dry run" in head)
            check("workflow: the job ingest fetches the dry run for the mode upload only, with the run id from an env variable and not from the script text",
                  "if: inputs.mode == 'upload'" in fetch and "DRY_RUN: ${{ inputs.dry_run }}" in fetch and 'store-publish.sh fetch-dry-run "$DRY_RUN"' in fetch and "GH_TOKEN: ${{ github.token }}" in fetch, fetch)
            check("workflow: the fetch comes after the word go and before the hand-over to the job write, so it fails before the owner is asked to approve write",
                  ingest.index("- name: The word go") < ingest.index("The files of the dry run, checked against its list") < ingest.index("- name: Hand azci-out to the job write")
                  and "environment" not in ingest and "    needs: ingest" in write)
            check("workflow: the mode upload does not ingest and does not list again", "inputs.mode == 'upload'" not in step(ingest, "Ingest and the files of the runs").split("run:")[0]
                  and "inputs.mode == 'upload'" not in step(ingest, "The list").split("run:")[0], step(ingest, "Ingest and the files of the runs"))
            check("workflow: the list is the dry run's", "if: inputs.mode == 'dry-run'" in step(ingest, "The list") and "ARTIFACT_RUN" in step(ingest, "The list"))
            keep = step(ingest, "Keep the files of the dry run for the upload")
            check("workflow: a dry run keeps azci-out as an artifact for 7 days, without the work folders", "if: inputs.mode == 'dry-run'" in keep and "name: azci-out" in keep and "retention-days: 7" in keep
                  and "!azci-out/from-runs" in keep and "!azci-out/pack-work" in keep and "if-no-files-found: error" in keep, keep)
            hand = step(ingest, "Hand azci-out to the job write")
            check("workflow: the upload hands the checked files to write for 1 day", "if: inputs.mode == 'upload'" in hand and "name: azci-out" in hand and "retention-days: 1" in hand, hand)
            check("workflow: the job write has no dry_run input, no fetch and no list of its own", "dry_run" not in write and "fetch-dry-run" not in write and "dry-run-list" not in "\n".join(l for l in write.splitlines() if not l.lstrip().startswith("#")))
    else:
        print("skip  the workflow is not in this checkout: " + str(wf))

    print()
    if failures:
        print("store-publish-test: %d failed: %s" % (len(failures), ", ".join(failures)))
        return 1
    print("store-publish-test: all passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
