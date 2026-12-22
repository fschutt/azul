#!/usr/bin/env python3
"""Tests of scripts/ci/own_ci.py: what makes a run red, which commands it finds, and what changes the print of a command."""

import pathlib
import sys
import tempfile
import time
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent / "ci"))
import own_ci  # noqa: E402

GREEN = "running 2 tests\ntest a ... ok\ntest b ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured\n"
RED = "test b::c ... FAILED\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured\nerror: test failed, to rerun pass `-p x`\n"


class Judge(unittest.TestCase):
    def setUp(self):
        self.unit = own_ci.Unit(["-p", "x"], 2)

    def why(self, code, output, known=()):
        return own_ci.judge(self.unit, code, output, dict.fromkeys(known, "why"))[0]

    def test_green_needs_tests_that_ran_and_as_many_as_before(self):
        self.assertEqual(self.why(0, GREEN), "")
        self.assertIn("no test ran", self.why(0, "test result: ok. 0 passed; 0 failed; 0 ignored;\n"))
        self.assertIn("no test ran", self.why(0, ""))
        self.unit.least = 3
        self.assertIn("3 are expected", self.why(0, GREEN))

    def test_a_failed_test_is_red_until_it_is_known(self):
        self.unit.least = 0
        self.assertIn("b::c", self.why(101, RED))
        self.assertEqual(self.why(101, RED, ["x::b::c"]), "")
        self.assertIn("b::c", self.why(101, RED, ["y::b::c", "b::c"]))
        self.assertIn("1 failed: x::d", self.why(101, RED + "test d ... FAILED\n", ["x::b::c"]))

    def test_what_is_no_test_result_stays_red_beside_a_known_test(self):
        self.unit.least = 0
        self.assertIn("could not compile", self.why(101, RED + "error: could not compile `x` (lib test)\n", ["x::b::c"]))
        self.assertIn("signal", self.why(101, RED + "  process didn't exit successfully: `/t/x` (signal: 11, SIGSEGV)\n", ["x::b::c"]))
        self.assertIn("exit 101", self.why(101, GREEN))
        # a second program that failed and named no test, and a command that was ended at its limit
        self.assertIn("no test says why", self.why(101, RED + "running 1 test\nerror: test failed, to rerun pass `-p x --test y`\n", ["x::b::c"]))
        self.assertIn("ended after", self.why(124, RED + "error: ended after 5 s\n", ["x::b::c"]))
        self.assertEqual(self.why(101, RED + "error: 1 target failed:\n    `-p x --lib`\n", ["x::b::c"]), "")

    def test_a_test_of_one_package_is_not_taken_for_the_same_name_in_another(self):
        self.unit = own_ci.Unit(["-p", "x", "-p", "y"])
        both = RED.replace("`-p x`", "`-p x --lib`") + RED.replace("`-p x`", "`-p y --lib`")
        self.assertEqual(self.why(101, both, ["x::b::c", "y::b::c"]), "")
        self.assertIn("y::b::c", self.why(101, both, ["x::b::c"]))


class Limit(unittest.TestCase):
    def test_a_command_over_its_limit_ends_with_what_it_started(self):
        began = time.monotonic()
        code, output = own_ci.run(["bash", "-c", "echo begin; sleep 60 & sleep 60"], 1)
        self.assertLess(time.monotonic() - began, 20)
        self.assertNotEqual(code, 0)
        self.assertIn("begin", output)
        self.assertIn("error: ended after 1 s", output)


class Commands(unittest.TestCase):
    def test_it_reads_the_commands_as_the_workflow_has_them(self):
        text = """
      - run: |
          set -o pipefail
          cargo test -p a -p b \\
            --features x,y --no-fail-fast 2>&1 | tee a.txt
          # cargo test -p comment
          cd dll && cargo test
          cargo test -p c --features ${{ matrix.f }}
          cargo test -p d --no-run
          cargo test -p a -p b --features x,y
          cargo testing -p e
"""
        self.assertEqual(own_ci.commands_of(text), [["-p", "a", "-p", "b", "--features", "x,y"], ["-p", "azul-dll"]])

    def test_the_real_files_give_commands_and_names(self):
        units = own_ci.units()
        self.assertGreater(len(units), 60)
        names = [unit.name for unit in units]
        self.assertEqual(len(names), len(set(names)))
        self.assertTrue(any("azlin-storage" in unit.packages and unit.least > 0 for unit in units))
        self.assertTrue(own_ci.known_red(own_ci.KNOWN.read_text()))
        lines = [line for line in own_ci.GATES.read_text().splitlines() if line.strip() and not line.startswith("#")]
        self.assertTrue(all(" | " in line for line in lines))
        self.assertEqual(len({line.split(" | ")[0] for line in lines}), len(lines))

    def test_a_known_red_without_a_reason_is_refused(self):
        with self.assertRaises(SystemExit):
            own_ci.known_red("x::y | \n")
        with self.assertRaises(SystemExit):
            own_ci.known_red("x::y\n")


class Outside(unittest.TestCase):
    def test_it_finds_what_a_source_names_outside_of_its_package(self):
        with tempfile.TemporaryDirectory() as top:
            root = pathlib.Path(top).resolve()
            (root / "libs/a/src").mkdir(parents=True)
            (root / "doc").mkdir()
            (root / "api.json").write_text("{}")
            before, own_ci.ROOT = own_ci.ROOT, root
            try:
                source = root / "libs/a/src/x.rs"
                texts = [(source, 'include_str!("../../../api.json"); join("../../doc"); #[path = "../y.rs"] "../../../../etc/passwd"')]
                self.assertEqual(own_ci.outside(root / "libs/a", texts, True), {"api.json", "doc"})
                # of a package below only what the compiler reads counts, and nothing of its tests
                self.assertEqual(own_ci.outside(root / "libs/a", texts, False), {"api.json"})
                self.assertEqual(own_ci.outside(root / "libs/a", [(root / "libs/a/src/x_test.rs", texts[0][1])], False), set())
                self.assertEqual(own_ci.outside(root / "libs/a", [(source, 'join("../../target"); "doc"')], True), set())
                top = [(source, 'let root = dir.join("../.."); root.join("doc"); "libs/a/src"; "no/such"; "api.json"')]
                self.assertEqual(own_ci.outside(root / "libs/a", top, True), {"doc"})
                # a path behind the folder of the package, and one that is worked out
                behind = [(source, 'concat!(env!("CARGO_MANIFEST_DIR"), "/../../doc")')]
                self.assertEqual(own_ci.outside(root / "libs/a", behind, True), {"doc"})
                self.assertEqual(own_ci.outside(root / "libs/a", behind, False), {"doc"})
                for form in ("dir.parent()", "dir.ancestors()", 'dir.join("..")', 'dir.push("..")'):
                    self.assertEqual(own_ci.outside(root / "libs/a", [(source, 'env!("CARGO_MANIFEST_DIR"); ' + form)], True), {"."}, form)
            finally:
                own_ci.ROOT = before


class Closure(unittest.TestCase):
    def test_a_package_reads_what_it_takes_and_nothing_else(self):
        def package(name, source=None):
            return {"id": name, "name": name, "source": source, "manifest_path": f"/r/{name}/Cargo.toml"}

        crates = own_ci.Crates({
            "packages": [package("a"), package("b"), package("c"), package("serde", "registry")],
            "workspace_members": ["a", "b", "c"],
            "resolve": {"nodes": [{"id": "a", "dependencies": ["b"]}, {"id": "b", "dependencies": ["serde", "a"]}, {"id": "c", "dependencies": []}, {"id": "serde", "dependencies": []}]},
        })
        self.assertEqual(crates.below(["a"]), {"a", "b", "serde"})
        self.assertEqual(crates.below(["c"]), {"c"})
        self.assertIsNone(crates.folder("serde"))


if __name__ == "__main__":
    unittest.main()
