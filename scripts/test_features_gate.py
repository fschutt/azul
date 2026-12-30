#!/usr/bin/env python3
"""The gate of the cargo features (scripts/ci/features_gate.py), on small repositories that are a table of files."""
import pathlib, sys, unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent / "ci"))
import features_gate  # noqa: E402

PROGRAM = '[package]\nname = "a"\n[features]\ntest-roots = ["l/testing"]\nmore = ["test-roots"]\n[dependencies]\nl = { path = "../l" }\n'
LIBRARY = '[package]\nname = "l"\n[features]\ndefault = []\ntesting = []\n'
MARKED = 'fn a() {\n    azlin_build_marker::weakened!("testing", "it-believes-everything");\n}\n'
ROWS = "a | test-roots more | weakens | it trusts a test bed\nl | testing | weakens | it trusts a test bed\nl | default | harmless | turns nothing on\n"


def found(rows=ROWS, **files):
    tree = {"a/Cargo.toml": PROGRAM, "l/Cargo.toml": LIBRARY, "l/src/trust/list.rs": MARKED, features_gate.LIST: rows}
    tree.update({name.replace("__", "/").replace("_toml", ".toml").replace("_rs", ".rs"): text for name, text in files.items()})
    return features_gate.judge(tree)[1]


class Features(unittest.TestCase):
    def one(self, words, sentences):
        self.assertEqual(len(sentences), 1, sentences)
        self.assertIn(words, sentences[0])

    def test_a_mark_counts_for_all_that_turn_the_feature_on(self):
        self.assertEqual(found(), [])

    def test_a_new_feature_has_to_be_judged(self):
        self.one("extra stands nowhere", found(l__Cargo_toml=LIBRARY + "extra = []\n"))
        self.one("has no feature gone", found(ROWS + "l | gone | harmless | turns nothing on\n"))

    def test_a_feature_that_weakens_gives_a_mark(self):
        without = found(l__src__trust__list_rs="fn a() {}\n")
        self.assertEqual(len(without), 3, without)
        self.assertTrue(all("gives no mark" in line for line in without))
        # the mark of another feature is none for this one
        self.assertEqual(len(found(l__src__trust__list_rs=MARKED.replace("testing", "other"))), 3)
        # a text that a crate wrote itself counts too
        self.assertEqual(found(l__src__trust__list_rs='const M: &str = "AZLIN-BUILD-MARKER:testing:why";'), [])

    def test_harmless_cannot_reach_one_that_weakens(self):
        self.one("more is called harmless and turns on test-roots", [line for line in found(ROWS.replace("test-roots more | weakens", "test-roots | weakens")
                 + "a | more | harmless | parts of the program\n") if "test-roots" in line])
        self.one("default is called harmless and turns on testing", [line for line in found(l__Cargo_toml=LIBRARY.replace("default = []", 'default = ["testing"]')) if "default" in line])

    def test_a_normal_dependency_cannot_turn_it_on(self):
        on = PROGRAM.replace('path = "../l"', 'path = "../l", features = ["testing"]')
        self.one("every build of it turns on testing of l", found(a__Cargo_toml=on))
        self.one("every build of it turns on testing of l", found(a__Cargo_toml=on.replace("[dependencies]", "[target.'cfg(unix)'.dependencies]")))
        # the tests of a crate may
        self.assertEqual(found(a__Cargo_toml=PROGRAM + '[dev-dependencies]\nl = { path = "../l", features = ["testing"] }\n'), [])

    def test_a_dependency_of_the_workspace_is_followed(self):
        shared = {"Cargo_toml": '[workspace]\nmembers = ["a", "l"]\n[workspace.dependencies]\nl = { path = "l", features = ["testing"] }\n'}
        self.one("every build of it turns on testing of l", found(a__Cargo_toml=PROGRAM.replace('{ path = "../l" }', "{ workspace = true }"), **shared))

    def test_unmarked_names_a_row_and_ends_with_the_mark(self):
        rows = ROWS.replace("l | testing | weakens | it trusts a test bed", "l | testing | unmarked | S1234: it trusts a test bed")
        self.one("has its mark now", found(rows))
        with self.assertRaises(ValueError):
            found(rows.replace("S1234: ", ""))
        for wrong in ("l | testing | weakens\n", "l | testing | perhaps | it trusts a test bed\n", ROWS + "l | testing | weakens | it trusts a test bed\n"):
            with self.assertRaises(ValueError):
                found(wrong)


if __name__ == "__main__":
    unittest.main()
