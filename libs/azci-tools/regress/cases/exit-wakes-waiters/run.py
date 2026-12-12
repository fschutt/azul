#!/usr/bin/env python3
"""Two checks of the same patch.
1. exit-with-waiting-thread.c: a parent starts 24 children; each fills 64 MB, starts a thread that waits on an atomic, and returns.
   Prints MEASURE rss_mb and MEASURE threads of the engine process after the 24 children, read from /proc.
2. The Rust test exit_atomics.rs (from the branch wip/exit-atomics-test, e92e352) on the source of Wasmer: three tests, one for the waits that
   end with the process, two for a vfork child that runs on the memory of its parent (its end must not close the waits of the parent).
   It needs the source: v7.6.0 (the base of tools.json) plus our patch file for the role patched, v7.6.0 as it is for stock, and for a candidate
   the ref in AZCI_WASMER_REF (without it this check is not run and a NOTE says so). Without the patch only the first test can compile.
   Prints RESULT rust test passed or RESULT rust test failed. The C fixture atomic-wait-after-child-exit does not tell the first version of
   the patch from the fixed one (run 48981755656), so it is not a witness here."""
import json, os, pathlib, re, shutil, subprocess, sys, time

case, work, wasmer = pathlib.Path(os.environ["AZCI_CASE"]), pathlib.Path(os.environ["AZCI_WORK"]), os.environ["AZCI_WASMER"]
subprocess.run(["wasixcc", "-pthread", str(case / "exit-with-waiting-thread.c"), "-o", str(work / "exit-with-waiting-thread.wasm")], check=True)
out = work / "waiters.out"
with open(out, "wb") as f:
    p = subprocess.Popen([wasmer, "run", str(work / "exit-with-waiting-thread.wasm"), "--volume", f"{work}:/app"], stdout=f, stderr=subprocess.STDOUT)
    for _ in range(480):
        if b"children done" in out.read_bytes() or p.poll() is not None:
            break
        time.sleep(0.5)
    status = pathlib.Path(f"/proc/{p.pid}/status").read_text() if p.poll() is None else ""
    code = p.wait(timeout=120)
rss = re.search(r"VmRSS:\s+(\d+) kB", status)
threads = re.search(r"Threads:\s+(\d+)", status)
print(out.read_text().strip()[-200:])
if not rss or not threads:
    print("the engine process was gone before it could be measured (exit %s)" % code)
    sys.exit(1)
print("MEASURE rss_mb %d" % (int(rss.group(1)) // 1024))
print("MEASURE threads %s" % threads.group(1))


def rust_test():
    role = os.environ.get("AZCI_ROLE", "patched")
    tools = json.loads((case.parents[2] / "tools.json").read_text())
    base = next(t for t in tools["tools"] if t["name"] == "wasmer")["base"]
    ref = base["ref"]
    if role == "candidate":
        ref = os.environ.get("AZCI_WASMER_REF", "")
        if not ref:
            return "NOTE rust test not run: a candidate is a binary, set AZCI_WASMER_REF to the tag or branch of its source"
    for tool in ("git", "cargo"):
        if not shutil.which(tool):
            return f"NOTE rust test not run: {tool} is not on the PATH"
    src = work / "wasmer-src"
    r = subprocess.run(["git", "clone", "-q", "--depth", "1", "--recurse-submodules", "--shallow-submodules", "--branch", ref, base["repo"] + ".git", str(src)],
                       capture_output=True, text=True)
    if r.returncode:
        return "NOTE rust test not run: the clone of %s at %s failed: %s" % (base["repo"], ref, (r.stderr.strip().splitlines() or ["no output"])[-1][:160])
    if role == "patched":
        patch = case.parents[2] / "wasmer-bugs" / "exit-wakes-waiters.patch"
        r = subprocess.run(["git", "apply", str(patch)], cwd=src, capture_output=True, text=True)
        if r.returncode:
            print("RESULT rust test failed: the patch file does not apply to %s: %s" % (ref, r.stderr.strip()[:300]))
            return None
    test = (case / "exit_atomics.rs").read_text()
    if role != "patched":
        cut = test.index("#[test]", test.index("#[test]") + 1)  # without inherit_memory only the first test compiles
        test = test[:cut].rstrip() + "\n"
    (src / "lib" / "wasix" / "tests" / "exit_atomics.rs").write_text(test)
    env = dict(os.environ, CARGO_TARGET_DIR=str(work / "wasmer-target"))
    t0 = time.time()
    r = subprocess.run(["cargo", "test", "-p", "wasmer-wasix", "--test", "exit_atomics", "--", "--test-threads=1"], cwd=src, env=env,
                       capture_output=True, text=True, timeout=1500)
    lines = [l for l in (r.stdout + r.stderr).splitlines() if l.startswith("test ") or "test result" in l or "panicked" in l or l.startswith("error")]
    print("\n".join(lines[-14:]))
    n = len(re.findall(r"^test .* ok$", r.stdout, re.M))
    word = "passed" if r.returncode == 0 else "failed"
    print("RESULT rust test %s (%d tests ok, %d s)" % (word, n, time.time() - t0))
    return None


note = rust_test()
if note:
    print(note)
sys.exit(code)
