#!/usr/bin/env python3
"""The tests of scripts/ci/tests_run_gate.py."""

import datetime
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent / "ci"))
import tests_run_gate as gate  # noqa: E402

WINDOWS = "x86_64-pc-windows-msvc"


def test(name, *conditions, ignored=()):
    return gate.Test(name, tuple(gate.condition(one) for one in conditions), tuple(gate.condition(one) for one in ignored))


def target(kind="lib", name="a", needs=()):
    return {"kind": [kind], "name": name, "src_path": f"/r/{name}.rs", "required-features": list(needs)}


def line(name, features=(), optional=False, kind=None, target=None, defaults=True):
    return {"name": name, "rename": None, "features": list(features), "optional": optional, "kind": kind, "target": target,
            "uses_default_features": defaults, "path": f"/r/{name}"}


def package(name, features=None, takes=(), targets=None):
    return {"name": name, "features": features or {}, "dependencies": list(takes), "targets": targets or [target(name=name)]}


def on(packages, words):
    command = gate.Command(".", words.split())
    return gate.Features({one["name"]: one for one in packages}, [one for one in packages if command.has_package(one["name"], packages)], command).on


class Conditions(unittest.TestCase):
    def holds(self, text, *features):
        return gate.holds(gate.condition(text), frozenset(features))

    def test_a_condition_reads_as_rustc_reads_it(self):
        self.assertTrue(self.holds('all(test, not(feature = "a"), any(windows, target_os = "linux"))'))
        self.assertFalse(self.holds('all(test, not(feature = "a"))', "a"))
        self.assertTrue(self.holds("any(unix,)"))
        self.assertTrue(self.holds("all()"))
        self.assertFalse(self.holds("any()"))
        self.assertFalse(self.holds("set_by_a_build_script"))

    def test_without_a_choice_of_features_only_the_system_decides(self):
        self.assertIsNone(gate.holds(gate.condition('all(unix, feature = "a")'), None))
        self.assertIs(gate.holds(gate.condition('all(windows, feature = "a")'), None), False)
        self.assertIs(gate.holds(gate.condition('any(unix, feature = "a")'), None), True)

    def test_a_cut_condition_is_an_error(self):
        with self.assertRaises(ValueError):
            gate.condition("any(")

    def lacking(self, text, *features):
        change = gate.lacking(gate.condition(text), frozenset(features))
        return change and tuple("".join(sorted(part)) for part in change)

    def test_the_smallest_change_is_named(self):
        self.assertEqual(self.lacking('all(feature = "a", feature = "b")', "a"), ("b", ""))
        self.assertEqual(self.lacking('any(all(feature = "a", feature = "b"), feature = "c")'), ("c", ""))
        self.assertEqual(self.lacking('not(any(feature = "a", feature = "b"))', "a", "b"), ("", "ab"))
        self.assertEqual(self.lacking('all(feature = "a", not(feature = "b"))', "b"), ("a", "b"))

    def test_conditions_that_exclude_each_other_have_no_change(self):
        self.assertIsNone(self.lacking('all(feature = "a", not(feature = "a"))'))
        self.assertIsNone(self.lacking('all(windows, feature = "a")'))


class Sources(unittest.TestCase):
    def found(self, files, first="src/lib.rs"):
        """name -> the features that the tests below a folder with these files name"""
        with tempfile.TemporaryDirectory() as top:
            top = pathlib.Path(top).resolve()
            for name, text in files.items():
                (top / name).parent.mkdir(parents=True, exist_ok=True)
                (top / name).write_text(text)
            return {found.name: "".join(sorted(gate.names_in(("all", *found.conditions)))) for found in gate.tests_of(str(top / first))}

    def test_the_conditions_of_a_file_a_module_and_a_test_come_together(self):
        self.assertEqual(self.found({
            "src/lib.rs": '#[cfg(feature = "a")]\nmod one;\nmod two;\n#[cfg(test)]\n#[path = "far_test.rs"]\nmod far;\n',
            "src/one.rs": '#[cfg(feature = "b")]\nmod inner {\n    #[test]\n    #[cfg(feature = "c")]\n    fn deep() {}\n}\n#[test]\nfn plain() {}\n',
            "src/two/mod.rs": '#![cfg(feature = "d")]\nmod below;\n',
            "src/two/below.rs": "#[tokio::test(flavor = \"multi_thread\")]\nasync fn waits() {}\n",
            "src/far_test.rs": "mod beside;\n#[test]\nfn far() {}\n",
            "src/beside.rs": "#[test]\nfn beside() {}\n",
        }), {"one::inner::deep": "abc", "one::plain": "a", "two::below::waits": "d", "far::far": "", "far::beside::beside": ""})

    def test_an_included_file_stands_where_it_is_included(self):
        self.assertEqual(self.found({"src/lib.rs": 'include!("more.rs");\n#[test]\nfn a() {}', "src/more.rs": "#[test]\nfn b() {}"}), {"a": "", "b": ""})

    def test_a_module_in_a_module_lies_in_its_folder(self):
        self.assertEqual(self.found({"src/lib.rs": "mod outer { mod inner; }", "src/outer/inner.rs": "#[test]\nfn a() {}"}), {"outer::inner::a": ""})

    def test_a_comment_a_text_and_a_macro_hold_no_test(self):
        self.assertEqual(self.found({"src/lib.rs": r'''
// #[test] fn a() {}
/* #[test] /* fn b() {} */ #[cfg(feature = "x")] */
const TEXT: &str = "#[cfg(feature = \"x\")] { \" #[test] fn c() {}";
const RAW: &str = r#"#[test] fn d() { " }"#;
const BRACES: [char; 4] = ['{', '\'', '"', '\u{7b}'];
macro_rules! make { ($feature: literal, $name: ident) => { #[cfg(feature = $feature)] mod $name { #[test] fn e() {} } } }
#[doc = "[ #[test] ]"]
#[test]
fn real<'a>() { let x = [1]; }
fn helper() {}
'''}), {"real": ""})

    def test_an_attribute_belongs_to_the_next_item_only(self):
        self.assertEqual(self.found({"src/lib.rs": '#[cfg(feature = "a")]\nuse x::y;\n#[cfg(feature = "b")]\nfn z() {}\n#[test]\nfn t() {}\n'
                                     '#[test]\n#[cfg(feature = "c")]\nfn u() {}'}), {"t": "", "u": "c"})

    def test_an_ignored_test_is_known_as_one(self):
        with tempfile.TemporaryDirectory() as top:
            file = pathlib.Path(top).resolve() / "lib.rs"
            file.write_text('#[test]\n#[ignore = "slow"]\nfn a() {}\n#[test]\n#[cfg_attr(not(feature = "real"), ignore = "needs a server")]\nfn b() {}')
            self.assertEqual([found.ignored for found in gate.tests_of(str(file))], [(("all",),), (("not", ("is", "feature", "real")),)])


class Switched(unittest.TestCase):
    def test_a_feature_brings_others_and_an_optional_dependency(self):
        packages = [
            package("a", {"default": ["base"], "base": [], "more": ["dep:b", "b?/x"], "far": ["b/y"], "b": ["dep:b"]}, [line("b", optional=True, defaults=False)]),
            package("b", {"default": ["z"], "x": [], "y": [], "z": []}),
        ]
        self.assertEqual(on(packages, "-p a"), {"a": {"default", "base"}})
        self.assertEqual(on(packages, "-p a --no-default-features --features more"), {"a": {"more"}, "b": {"x"}})
        self.assertEqual(on(packages, "-p a --no-default-features --features far"), {"a": {"far", "b"}, "b": {"y"}})
        self.assertEqual(on(packages, "-p a --no-default-features --features a/base"), {"a": {"base"}})
        self.assertEqual(on(packages, "-p b --all-features"), {"b": {"default", "x", "y", "z"}})

    def test_packages_of_one_command_share_their_features(self):
        packages = [package("a", {"x": []}), package("b", takes=[line("a", ["x"], kind="dev")]), package("c", takes=[line("b")])]
        self.assertEqual(on(packages, "-p a")["a"], set())
        self.assertEqual(on(packages, "-p a -p b")["a"], {"x"})
        # the dev-dependencies of a package count only when its own tests are built
        self.assertNotIn("a", on(packages, "-p c"))

    def test_another_system_a_build_script_and_a_macro_switch_nothing_on(self):
        packages = [package("a", {"x": [], "y": [], "z": []}), package("m", takes=[line("a", ["z"])], targets=[target("proc-macro", "m")]),
                    package("b", takes=[line("a", ["x"], target=WINDOWS), line("a", ["y"], kind="build"), line("m")])]
        self.assertEqual(on(packages, "-p a -p b")["a"], set())
        packages = [packages[0], package("b", takes=[line("a", ["x"], target="cfg(unix)"), line("a", ["y"], target="cfg(windows)")])]
        self.assertEqual(on(packages, "-p a -p b")["a"], {"x"})


class Judgement(unittest.TestCase):
    PACKAGE = package("a", {"sql": [], "dev": [], "default": []}, targets=[target(), target("test", "t", ["dev"])])

    def lost(self, found, *commands, kind="lib"):
        """[(name, why)] of the tests of one target that these commands leave out"""
        commands = [gate.Command(".", one.split()) for one in commands]
        lost, self.counts, self.runs = gate.judge(".", [self.PACKAGE], commands, tests=lambda one: found if one["kind"] == [kind] else [])
        return [(name, why) for _, _, name, why in lost]

    def test_a_feature_that_no_command_switches_on_is_red(self):
        found = [test("plain"), test("base::rows", 'feature = "sql"')]
        self.assertEqual(self.lost(found, "-p a"), [("base::rows", "feature sql")])
        self.assertEqual(self.lost(found, "-p a", "-p a --features sql -- base"), [])
        self.assertEqual(self.lost(found, "-p a --features sql -- other"), [("plain", "name"), ("base::rows", "name")])
        self.assertEqual(self.lost(found, "-p b"), [("plain", "command"), ("base::rows", "command")])

    def test_a_test_for_a_build_without_a_feature_needs_a_command_without_it(self):
        found = [test("bare", 'not(feature = "sql")')]
        self.assertEqual(self.lost(found, "-p a --all-features"), [("bare", "without feature sql")])
        self.assertEqual(self.lost(found, "-p a --all-features", "-p a"), [])

    def test_a_test_that_no_build_has_is_red_whatever_the_commands_are(self):
        found = [test("never", 'feature = "sql"', 'not(feature = "sql")')]
        self.assertEqual(self.lost(found, "-p a", "-p a --all-features", "-p a --test t"), [("never", "no build")])

    def test_a_target_that_needs_a_feature(self):
        found = [test("one")]
        self.assertEqual(self.lost(found, "-p a", kind="test"), [("one", "feature dev")])
        self.assertEqual(self.lost(found, "-p a --lib --features dev", kind="test"), [("one", "target t")])
        self.assertEqual(self.lost(found, "-p a --test t --features dev", kind="test"), [])

    def test_the_release_profile_has_no_debug_assertions(self):
        found = [test("checked", "debug_assertions")]
        self.assertEqual(self.lost(found, "-p a --release"), [("checked", "no build")])
        self.assertEqual(self.lost(found, "-p a"), [])

    def test_names_with_skip_and_exact(self):
        found = [test("one"), test("one_more")]
        self.assertEqual(self.lost(found, "-p a -- one --exact"), [("one_more", "name")])
        self.assertEqual(self.lost(found, "-p a -- --skip more"), [("one_more", "name")])

    def test_ignored_tests_and_those_of_another_system_are_counted_and_not_judged(self):
        found = [test("a", ignored=["all()"]), test("b", ignored=['not(feature = "sql")']), test("c", "windows"), test("d")]
        self.assertEqual(self.lost(found, "-p a"), [])
        self.assertEqual(dict(self.counts), {"tests": 3, "with #[ignore]": 2, "for another system": 1})
        self.assertEqual(dict(self.runs), {"-p a": 1})
        self.lost(found, "-p a --features sql")
        self.assertEqual(self.counts["with #[ignore]"], 1)

    def test_each_reason_has_a_sentence(self):
        for why in ("command", "name", "no build", "target t", "feature a+b", "without feature a"):
            self.assertGreater(len(gate.sentence(why).split()), 4)
        self.assertIn("a and b", gate.sentence("feature a+b"))


class LeftOut(unittest.TestCase):
    LOST = [("a", "lib", "tpm::seals", "feature tpm"), ("a", "lib", "tpm::opens", "feature tpm"), ("a", "lib", "other", "feature x")]
    WHO = " | it needs a real chip | GREEN on the laptop, before each release"

    def test_a_line_takes_the_tests_of_its_reason_or_name(self):
        self.assertEqual(gate.compare(self.LOST, gate.left_out(f"# x\n\na | feature tpm{self.WHO}\n")), ([self.LOST[2]], []))
        self.assertEqual(gate.compare(self.LOST, gate.left_out(f"a | test tpm::s{self.WHO}\n")), (self.LOST[1:], []))
        self.assertEqual(gate.compare(self.LOST, [])[0], self.LOST)

    def test_a_line_that_fits_no_test_is_red(self):
        for idle in ("a | feature gone", "b | feature tpm", "a | test gone"):
            self.assertEqual(gate.compare(self.LOST, gate.left_out(idle + self.WHO))[1], [tuple(idle.split(" | "))])

    def test_a_line_for_a_while_is_red_when_its_last_day_is_over(self):
        left = gate.left_out(f"a | feature x | it does not compile | GREEN rewrites it, until 2027-01-31\na | feature tpm{self.WHO}\n")
        self.assertEqual(gate.overdue(left, datetime.date(2027, 1, 31)), [])
        self.assertEqual(gate.overdue(left, datetime.date(2027, 2, 1)), [("a", "feature x")])
        with self.assertRaises(ValueError):
            gate.left_out("a | feature x | it does not compile | GREEN rewrites it, until 2027-13-01")

    def test_a_line_names_a_reason_and_who_runs_it(self):
        for text in ("a | feature tpm", "a | feature tpm | allowed | later", "a | feature tpm | it needs a chip | ", f"a | feature tpm{self.WHO}\na | feature tpm{self.WHO}"):
            with self.assertRaises(ValueError):
                gate.left_out(text)


if __name__ == "__main__":
    unittest.main()
