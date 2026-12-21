#!/usr/bin/env python3
"""Writes cases/tool-<name>/case.toml for every tool of tools.json that has a smoke test and is a file the engine runs: a package (.webc), the npm
packages of rustc and cargo, and the tools that ingest.sh builds (git, awk, jq, diff; their files come from $AZCI_FILES).
    gen_tool_cases.py          write the cases
    gen_tool_cases.py --check  exit 1 when a case is missing or differs from what tools.json says (run it after every change of tools.json)
The cases that are written by hand stay: node (node-hello), wasmer (the engine cases), azul-srcgate (the source gates of azul)."""
import json, pathlib, re, shlex, sys

ROOT = pathlib.Path(__file__).resolve().parent
spec = json.loads((ROOT.parent / "tools.json").read_text())
BY_HAND = {"node", "wasmer", "azul-srcgate"}
BUILT = {"git", "awk", "jq", "diff", "lua5.4", "luac5.4", "luajit-syntax", "gpg-sign", "createrepo-c", "wasix-bash", "perl", "wasix-bison", "wasix-flex", "wasix-php", "wasix-valkey", "wasix-diffutils", "wasix-ruff", "wasix-coreutils", "ninja"}
SETUP = {"ninja": "printf 'rule say\\n  command = echo hi > $out\\n  description = SAY $out\\nbuild out.txt: say\\n' > build.ninja", "wasix-ruff": "mkdir -p py/pkg; printf 'import os\\nprint(os.sep)\\n' > py/a.py; printf 'x = 1\\n' > py/pkg/b.py", "diff": "printf 'one\\n' > a.txt; printf 'two\\n' > b.txt", "git": 'cp "$AZCI_TOOL_GIT" git', "wasix-flex": 'cp "$AZCI_TOOL_WASIX_FLEX" flex', "wasix-php": 'printf \'%s\\n\' \'<?php\' \'$db = new PDO("sqlite::memory:");\' \'$db->exec("PRAGMA temp_store = FILE");\' \'$db->exec("PRAGMA cache_size = 2");\' \'$db->exec("CREATE TABLE t(x)");\' \'$db->exec("WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM c WHERE i<20000) INSERT INTO t SELECT randomblob(200) FROM c");\' \'$db->query("SELECT x FROM t ORDER BY x")->fetchAll();\' \'echo "done\\n";\' > repro.php', "luac5.4": "printf 'local x = 6 * 7\\nprint(x)\\n' > a.lua", "luajit-syntax": "printf 'local x = 6 * 7\\nprint(x)\\n' > a.lua"}
# git takes its command from the name of the program and drops a leading "git-": the file git-2.51.0.wasm would be the command "2.51.0.wasm".
# flex prints the name it was started by in --version. The case runs a copy that is named git (flex), as the smoke test of ingest.sh does (run_as in tools.json).
RUN_AS = {"git": "{work}/git", "wasix-flex": "{work}/flex"}
OVERRIDE = {"git": ({"args": ["--version"], "expect": "git version"}, "the smoke of tools.json lists files of a checkout; this case only runs the program")}
SKIP = {}
ARGS = {"ninja": ["-C", "/w", "-n"], "wasix-ruff": ["check", "--isolated", "--no-cache", "--select", "E9", "/w/py"], "wasix-php": ["/w/repro.php"], "diff": ["-q", "/w/a.txt", "/w/b.txt"], "luac5.4": ["-l", "-p", "/w/a.lua"], "luajit-syntax": ["-bl", "/w/a.lua"]}
FLAGS = {"ninja": ["--volume", "{work}:/w"], "wasix-ruff": ["--volume", "{work}:/w"], "wasix-php": ["--volume", "{work}:/w"], "diff": ["--volume", "{work}:/w"], "luac5.4": ["--volume", "{work}:/w"], "luajit-syntax": ["--volume", "{work}:/w"]}


def q(s):
    return shlex.quote(s)


def toml_str(s):
    return json.dumps(s)


def case_for(t):
    name, s = t["name"], dict(t["smoke"])
    note = ""
    if name in OVERRIDE:
        s, note = {**s, **OVERRIDE[name][0]}, OVERRIDE[name][1]
    s.pop("mount_source", None)
    var = "AZCI_TOOL_" + re.sub(r"[^A-Za-z0-9]", "_", name).upper()
    flags = list(s.get("flags", [])) + FLAGS.get(name, [])
    args = ARGS.get(name, s["args"])
    setup = SETUP.get(name)
    if s.pop("mount_self", None):  # a program that starts itself: the case runs a copy in {work}, mounted as /w
        flags += ["--volume", "{work}:/w"]
        setup = f'cp "${var}" self.wasm'
        args = [a.replace("{self}", "/w/self.wasm") for a in args]
    if name in ("rustc", "cargo"):
        module = f'"${var}/bin/{name}.wasm"'
        flags += ["--volume", f"${var}:/rust" if name == "rustc" else f"${var}:/cargo"]
        if name == "rustc":
            flags += ["--env", "RUSTC_SYSROOT=/rust"]
        rest = ["--", *args]
    else:
        module = f'"{RUN_AS[name]}"' if name in RUN_AS else f'"${var}"'
        rest = (["--entrypoint", s["entrypoint"]] if "entrypoint" in s else []) + ["--", *args]
    parts = ['"{wasmer}" run'] + [(f'"{f}"' if f.startswith("$") or "$" in f else q(f)) for f in flags] + [module] + [q(a) if a != "--" else a for a in rest]
    command = " ".join(parts)
    needs = [f'tools = ["{name}"]']
    network = t.get("get") == "package" or "archive" in t
    out = [f'id = "tool-{name}"', f'title = "the smoke test of tools.json for {name} {t.get("version", "")} still gives what it expects"'.replace("  ", " ")]
    out += [f'guards = ["{name}"]', 'kind = "tool"', 'owner = "tools"', 'engine_patch = false', "",
            "[needs]", *needs, *([f"skip = {toml_str(SKIP[name])}"] if name in SKIP else []), f"network = {'true' if network else 'false'}", ""]
    out += ["[run]"]
    if setup:
        out += [f"setup = {toml_str(setup)}"]
    out += [f"command = {toml_str(command)}", "timeout = 180", "", "[pass]", f"exit = {s.get('exit', 0)}", f"stdout_has = [{toml_str(s['expect'])}]", "",
            "[stock]", 'result = "unknown"']
    if note:
        out += [f"note = {toml_str(note)}"]
    return "\n".join(out) + "\n"


def main(check):
    bad = 0
    for t in spec["tools"]:
        if "smoke" not in t or t["name"] in BY_HAND:
            continue
        if t.get("get") == "build" and "archive" not in t and t["name"] not in BUILT:
            continue
        d = ROOT / "cases" / f"tool-{t['name']}"
        want = case_for(t)
        f = d / "case.toml"
        if f.exists() and "\n[stock]\n" in f.read_text():
            # the [stock] section holds the results of runs (filled by hand from the logs): the generator keeps it
            want = want.split("\n[stock]\n")[0] + "\n[stock]\n" + f.read_text().split("\n[stock]\n", 1)[1]
        if check:
            if not f.exists() or f.read_text() != want:
                print(f"differs or missing: {f.relative_to(ROOT)}")
                bad = 1
        else:
            d.mkdir(parents=True, exist_ok=True)
            f.write_text(want)
            print("wrote", f.relative_to(ROOT))
    return bad


if __name__ == "__main__":
    sys.exit(main("--check" in sys.argv))
