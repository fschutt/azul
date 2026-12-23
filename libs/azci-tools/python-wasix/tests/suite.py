#!/usr/bin/env python3
"""suite.py <wasmer> <folder Lib of the release> <folder with azci-bash.webc> <new folder> <ours.webc> <other.webc> TEST...: the official tests of CPython in
the guest, with two programs. Prints for each test file what passed, and every test that passes with the other program and not with ours.
Each file runs in a guest of its own. A test that ends the program or gives no answer for 300 s is written down, and the rest of its file goes on in a new guest."""
import collections, concurrent.futures as cf, os, pathlib, subprocess as sp, sys, time

SILENCE = 300


def guest(name, results):
    "inside: runs one test file, one line for each test that starts and one for its result"
    import unittest
    known = {line.split("\t")[0] for line in open(results)}
    out = open(results, "a", buffering=1)

    class Result(unittest.TextTestResult):
        def tell(self, test, what):
            print(test.id(), what, sep="\t", file=out)

        def startTest(self, test):
            super().startTest(test)
            self.tell(test, "start")

        def addSuccess(self, test): super().addSuccess(test), self.tell(test, "ok")
        def addSkip(self, test, why): super().addSkip(test, why), self.tell(test, "skip")
        def addFailure(self, test, e): super().addFailure(test, e), self.tell(test, "FAIL")
        def addError(self, test, e): super().addError(test, e), self.tell(test, "ERROR")
        def addExpectedFailure(self, test, e): super().addExpectedFailure(test, e), self.tell(test, "ok")
        def addUnexpectedSuccess(self, test): super().addUnexpectedSuccess(test), self.tell(test, "ok")
        def addSubTest(self, test, sub, e): super().addSubTest(test, sub, e), e and self.tell(test, "FAIL")

    def flat(suite):
        for t in suite:
            yield from flat(t) if isinstance(t, unittest.TestSuite) else [t]
    from test import support
    support.verbose = False
    support.use_resources = ["network", "subprocess", "cpu", "walltime"]
    try:
        suite = unittest.defaultTestLoader.loadTestsFromName("test." + name)
    except unittest.SkipTest as e:
        print(name, "skip", sep="\t", file=out)
        print(e)
        return
    # the module's own setUpModule and the classes stay as they are: only what already ran is taken out
    suite = unittest.TestSuite(t for t in flat(suite) if t.id() not in known)
    unittest.TextTestRunner(sys.stdout, verbosity=2, resultclass=Result).run(suite)
    print("END", "ok", sep="\t", file=out)


def run(wasmer, lib, tools, work, label, webc, name):
    here = work / label / name
    here.mkdir(parents=True)
    results, log = here / "results.txt", here / "log.txt"
    results.touch()
    command = [wasmer, "run", "--cranelift", "--stack-size", "33554432", "--net", webc, "--entrypoint", "python3.13", "--use", tools / "azci-bash.webc", "--env", "PATH=/usr/local/bin:/usr/bin:/bin",
               "--env", "HOME=/tmp", "--env", "PYTHONPATH=/suite", "--volume", f"{lib}:/suite-lib", "--volume", f"{work}/suite:/suite", "--volume", f"{here}:/work", "--cwd", "/work", "--", "/suite/suite.py", "--guest", name, "/work/results.txt"]
    for _ in range(40):  # so many tests of one file may end the program
        before = len(results.read_text().splitlines())
        with open(log, "a") as f:
            p, size, since = sp.Popen(command, stdout=f, stderr=sp.STDOUT, stdin=sp.DEVNULL), -1, time.monotonic()
            why = None
            while p.poll() is None:
                time.sleep(0.5)
                if (now := results.stat().st_size) != size:
                    size, since = now, time.monotonic()
                elif time.monotonic() - since > SILENCE:
                    why = "HANG"
                    p.kill(), p.wait()
        lines = [l.split("\t") for l in results.read_text().splitlines()]
        if lines and (lines[-1][0] in ("END", name)):
            break
        with open(results, "a") as f:
            if len(lines) == before:  # nothing started: the file itself fails
                f.write(f"{name}\t{why or 'CRASH'}\n")
                break
            f.write(f"{lines[-1][0]}\t{why or 'CRASH'}\n")
    found = {}
    for line in results.read_text().splitlines():
        test, what = line.split("\t")
        if test != "END" and not (what == "ok" and found.get(test) in ("FAIL", "ERROR")):
            found[test] = what
    return found


def main():
    wasmer, lib, tools, work, ours, other = (pathlib.Path(a).resolve() for a in sys.argv[1:7])
    (work / "suite").mkdir(parents=True)
    (work / "suite/suite.py").write_bytes(pathlib.Path(__file__).read_bytes())
    os.symlink("/suite-lib/test", work / "suite/test")
    names, worse = sys.argv[7:], 0
    with cf.ThreadPoolExecutor(int(os.environ.get("AZCI_JOBS", "2"))) as pool:
        jobs = {(label, n): pool.submit(run, wasmer, lib, tools, work, label, webc, n) for n in names for label, webc in (("ours", ours), ("other", other))}
        for n in names:
            a, b = jobs["ours", n].result(), jobs["other", n].result()
            count = lambda r: " ".join(f"{v} {k}" for k, v in sorted(collections.Counter(r.values()).items(), key=lambda i: i[0] != "ok"))
            print(f"{n}: ours {count(a)} | other {count(b)}", flush=True)
            for test, what in sorted(a.items()):
                if what not in ("ok", "skip") and b.get(test) == "ok" or what == "skip" and b.get(test) == "ok":
                    worse += 1
                    print(f"   WORSE {what} {test}", flush=True)
                elif what in ("CRASH", "HANG"):
                    print(f"   {what} {test} (other: {b.get(test)})", flush=True)
            for test in sorted(set(b) - set(a)):
                if b[test] == "ok":
                    worse += 1
                    print(f"   WORSE missing {test}", flush=True)
    print(f"{worse} tests pass with the other program and not with ours")
    sys.exit(bool(worse))


if __name__ == "__main__":
    guest(*sys.argv[2:]) if sys.argv[1] == "--guest" else main()
