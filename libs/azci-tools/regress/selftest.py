#!/usr/bin/env python3
"""The checks of the regress suite itself, which need no engine and no network:  python3 -I regress/selftest.py <work folder>

1. the verdict words of run_case.verdict for every role and kind of case,
2. wasmcargo.cargo puts every --config pair in front of the subcommand (the fault of run 49018135578),
3. wasmcargo.failed_command prints the failed compiler call without the --extern and -L pairs,
4. the relabel of regress-run.sh: a case that fails on both engines gets FAILS-ON-BOTH on both lines, nothing else changes,
5. every case.toml loads and names a script or command that exists.
<work folder> is where the helper makes its folders (nothing is made outside of it)."""
import os, pathlib, re, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
if len(sys.argv) != 2:
    sys.exit(__doc__)
WORK = pathlib.Path(sys.argv[1]).resolve()
WORK.mkdir(parents=True, exist_ok=True)
os.environ.update(AZCI_TOOL_RUSTC=str(WORK / "rust"), AZCI_TOOL_CARGO=str(WORK / "cargo"), AZCI_WORK=str(WORK), AZCI_WASMER="wasmer")
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / "lib"))
import run_case
import wasmcargo

failed = []


def expect(name, got, want):
    if got != want:
        failed.append(name)
        print(f"FAIL {name}: got {got!r}, wanted {want!r}")


# 1. the verdict words
plain = {}
patch = {"engine_patch": True, "stock": {"result": "fails", "seen": "a run"}}
gap = {"known_gap": "known"}
expect("verdict patched ok", run_case.verdict(plain, "patched", True)[0], "ok")
expect("verdict patched fails", run_case.verdict(plain, "patched", False)[0], "REGRESSION")
expect("verdict stock ok", run_case.verdict(plain, "stock", True)[0], "ok")
expect("verdict stock fails (not a patch case)", run_case.verdict(plain, "stock", False)[0], "FAIL")
expect("verdict stock fails (patch case)", run_case.verdict(patch, "stock", False)[0], "STILL-NEEDED")
expect("verdict stock passes (patch case)", run_case.verdict(patch, "stock", True)[0], "DROPPABLE")
expect("verdict candidate fails (not a patch case)", run_case.verdict(plain, "candidate", False)[0], "REGRESSION")
expect("verdict known gap fails", run_case.verdict(gap, "patched", False)[0], "known-gap")
expect("verdict known gap passes", run_case.verdict(gap, "patched", True)[0], "NEWS")

# 2. --config in front of the subcommand
seen = {}


def fake_wrun(module, args, **kw):
    seen["args"] = list(args)
    return 0, "", 0.0


wasmcargo.wrun = fake_wrun
wasmcargo.build(["--config", "/work/.cargo/config.toml", "-p", "app"])
args = seen["args"]
sub = args.index("build")
configs = [i for i, a in enumerate(args) if a == "--config"]
expect("every --config is in front of build", all(i < sub for i in configs), True)
expect("the config of the caller is kept", "/work/.cargo/config.toml" in args[:sub], True)
expect("the flags of the helper are kept", 'host.rustflags=["--target","wasm32-wasip1"]' in args[:sub] and "target-applies-to-host=false" in args[:sub], True)
expect("the other arguments stay after build", args[sub:].count("-p") == 1 and "--manifest-path" in args[sub:], True)
wasmcargo.cargo(["build", "--config"])
expect("a --config without a value stays where it is", seen["args"][-2:], ["build", "--config"])

# 3. the failed command
text = ("error: could not compile `x`\nCaused by:\n  process didn't exit successfully: `/rust/bin/rustc.wasm --crate-name a --edition=2021 "
        "--extern serde=/work/t/libserde.rlib -L dependency=/work/t --target wasm32-wasip1 -C opt-level=3` (exit status: 1)\n")
expect("failed_command", wasmcargo.failed_command(text), "/rust/bin/rustc.wasm --crate-name a --edition=2021 --target wasm32-wasip1 -C opt-level=3")
expect("failed_command without such a line", wasmcargo.failed_command("nothing here\n"), "")
long = "process didn't exit successfully: `" + " ".join(f"--flag{i}=value{i}" for i in range(60)) + "` (exit status: 1)"
expect("failed_command lines are at most 200 characters", max(len(l) for l in wasmcargo.failed_command(long).splitlines()) <= 200, True)

# 4. the relabel of regress-run.sh (the python block between the PYX marks that reads verdicts.txt)
script = (HERE.parent / "experiments" / "regress-run.sh").read_text()
m = re.search(r"python3 -I - \"\$T/verdicts.txt\" <<'PYX'\n(.*?)\nPYX\n", script, re.S)
expect("regress-run.sh has the relabel block", bool(m), True)
if m:
    lines = [
        "VERDICT | a | patched | REGRESSION | 1.0 s | x",
        "VERDICT | a | stock | STILL-NEEDED | 1.0 s | y",
        "VERDICT | b | patched | REGRESSION | 1.0 s | x",
        "VERDICT | b | stock | ok | 1.0 s | passes",
        "VERDICT | c | patched | ok | 1.0 s | passes",
        "VERDICT | c | stock | FAIL | 1.0 s | z",
        "VERDICT | d | patched | REGRESSION | 1.0 s | x",
        "VERDICT | d | stock | FAIL | 1.0 s | z",
        "VERDICT | e | patched | REGRESSION | 1.0 s | x",
    ]
    f = WORK / "verdicts.txt"
    f.write_text("\n".join(lines) + "\n")
    subprocess.run([sys.executable, "-I", "-c", m.group(1), str(f)], check=True)
    got = [l.split("|")[3].strip() for l in f.read_text().splitlines()]
    expect("relabel", got, ["FAILS-ON-BOTH", "FAILS-ON-BOTH", "REGRESSION", "ok", "ok", "FAIL", "FAILS-ON-BOTH", "FAILS-ON-BOTH", "REGRESSION"])
    expect("the exit code line counts FAILS-ON-BOTH", "FAILS-ON-BOTH)( |$)" in script, True)

# 5. the cases
for d in sorted((HERE / "cases").iterdir()):
    try:
        case = run_case.load_case(d.name)
    except Exception as e:
        failed.append("case " + d.name)
        print(f"FAIL case {d.name}: {e}")
        continue
    cmd = case["run"]["command"]
    for script_name in re.findall(r"\{case\}/([A-Za-z0-9_.\-]+)", cmd):
        if not (d / script_name).exists():
            failed.append("case " + d.name)
            print(f"FAIL case {d.name}: the command names {script_name}, which is not in the folder")

print("selftest: %s" % ("FAILED: " + ", ".join(failed) if failed else "all passed"))
sys.exit(1 if failed else 0)
