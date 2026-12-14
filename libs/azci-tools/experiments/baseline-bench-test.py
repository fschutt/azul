#!/usr/bin/env python3
"""baseline-bench-test.py <work folder>: tests the speed step of baseline-bench.sh (baseline-bench.py) with an engine that is a shell script. No Wasmer, no network.

The engine finds the one .bin file under $WASMER_DIR and acts on its first bytes, as a real engine acts on an artifact it likes or does not like:
  OK    runs and leaves the file as it is
  BAD   refuses the artifact: exit 1 and "incompatible binary: Some CPU Features needed for the artifact are missing" (an engine that does not know a feature of the artifact)
  RWR   replaces the file with a compile of its own, exits 0 and prints the right output (what an engine does with an artifact that it cannot load from the cache)
  EXT   uses the artifact but starts a module that it does not cover: a second .bin file appears

What it checks:
  - an artifact that is refused, one that is replaced and one that does not cover the work are FAILED rows with the reason, and they get no time, no ratio and no verdict
  - the rows of the artifacts that were used keep their numbers, and the reference stays the reference
  - the exit code of baseline-bench.py is 1 when a row failed and 0 when none did
  - when the reference itself fails, no other row gets a verdict
  - baseline-bench.sh gives the speed step the engine that knows the scratch features, and not the engine of the store, when ARM_SCRATCH=1
"""
import pathlib, re, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
BENCH = str(HERE / "baseline-bench.py")
WORK = pathlib.Path(sys.argv[1]).resolve()
WORK.mkdir(parents=True, exist_ok=True)

ENGINE = """#!/bin/sh
bin=$(find "$WASMER_DIR" -name '*.bin' | head -n 1)
case "$(head -c 3 "$bin")" in
  BAD) echo "incompatible binary: Some CPU Features needed for the artifact are missing: EnumSet(LSE | DOTPROD)" >&2; exit 1 ;;
  RWR) printf 'compile of the engine itself' > "$bin" ;;
  EXT) mkdir -p "$WASMER_DIR/compiled/other" && printf 'x' > "$WASMER_DIR/compiled/other/OTHER.bin" ;;
esac
echo "T total 0.1"
echo "hello"
"""


def scenario(name, artifacts, reference="ref"):
    """Runs baseline-bench.py for one module (gzip) with these baselines: {baseline: first bytes of its artifact}. Returns (exit code, output)."""
    folder = WORK / name
    folder.mkdir(parents=True, exist_ok=True)
    engine = folder / "wasmer"
    engine.write_text(ENGINE)
    engine.chmod(0o755)
    (folder / "dl").mkdir(exist_ok=True)
    (folder / "data").mkdir(exist_ok=True)
    rows = []
    for baseline, head in artifacts.items():
        art = folder / ("art-" + baseline)
        art.write_text(head + " the bytes of a compiled module\n")
        rows.append("\t".join(["gzip", baseline, "1.0", "10", "0", str(art), str(art.stat().st_size)]))
    (folder / "compile.tsv").write_text("\n".join(rows) + "\n")
    (folder / "rel.tsv").write_text("gzip\tcompiled/cranelift/ABCDEF.bin\n")
    p = subprocess.run([sys.executable, "-I", BENCH, str(engine), str(folder / "dl"), str(folder / "data"), str(folder / "home"), str(folder / "compile.tsv"),
                        str(folder / "rel.tsv"), "3", "120", reference, *artifacts], capture_output=True, text=True)
    return p.returncode, p.stdout + p.stderr


def lines(out, *needles):
    return [l for l in out.splitlines() if l.startswith("RESULT | speed |") and all(n in l for n in needles)]


# 1. one reference, one artifact that is used, three that are not
code, out = scenario("mixed", {"ref": "OK", "good": "OK", "refused": "BAD", "replaced": "RWR", "uncovered": "EXT"})
assert code == 1, f"exit code {code} with failed rows\n{out}"
for baseline, why in (("refused", "exited 1: incompatible binary"), ("replaced", "rewrote the cache file"), ("uncovered", "2 .bin files")):
    failed = lines(out, f"| gzip | {baseline} | FAILED |")
    assert len(failed) == 1 and why in failed[0], f"{baseline}: {failed}\n{out}"
    assert not lines(out, f"| gzip | {baseline} | n="), f"{baseline} has a speed row\n{out}"
    table = [l for l in out.splitlines() if l.startswith(f"| gzip | {baseline} |")]
    assert len(table) == 1 and "FAILED" in table[0] and "faster" not in table[0] and "no measurable" not in table[0] and "slower" not in table[0], f"{baseline}: {table}"
for baseline in ("ref", "good"):
    assert len(lines(out, f"| gzip | {baseline} | n=3 |")) == 1, f"{baseline} has no speed row\n{out}"
    assert not lines(out, f"| gzip | {baseline} | FAILED |"), out
good = [l for l in out.splitlines() if l.startswith("| gzip | good |")]
assert len(good) == 1 and ("measurable" in good[0]), good
assert lines(out, "3 of 5 rows FAILED"), out

# 2. no row fails: the exit code is 0 and every row is a number
code, out = scenario("clean", {"ref": "OK", "good": "OK"})
assert code == 0 and "FAILED" not in out, f"exit code {code}\n{out}"
assert len(lines(out, "| n=3 |")) == 2, out

# 3. the reference fails: the others get no verdict
code, out = scenario("refbad", {"ref": "BAD", "good": "OK"})
assert code == 1, out
assert lines(out, "| gzip | ref | FAILED |"), out
other = [l for l in out.splitlines() if l.startswith("| gzip | good |")]
assert len(other) == 1 and "no valid reference" in other[0] and "faster" not in other[0], other

# 4. the script gives the speed step the engine that was built with the scratch change
script = (HERE / "baseline-bench.sh").read_text()
assert re.search(r'^if \[ "\$SCRATCH" = 1 \]; then SPEED_ENGINE="\$WL"; fi$', script, re.M), "SPEED_ENGINE is not the built engine with the scratch change"
speed = [l for l in script.splitlines() if "baseline-bench.py" in l and "python3" in l]
assert len(speed) == 1 and '"$SPEED_ENGINE"' in speed[0] and '"$PROD"' not in speed[0], speed
learn = [l for l in script.splitlines() if "learn-$m.log" in l and "run --cranelift" in l]
assert len(learn) == 1 and '"$SPEED_ENGINE"' in learn[0], learn
print("baseline-bench-test: ok")
