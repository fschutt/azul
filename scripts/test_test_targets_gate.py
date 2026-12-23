#!/usr/bin/env python3
"""The tests of scripts/ci/test_targets_gate.py and of the commands beside the big workspace."""

import contextlib
import io
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent / "ci"))
import own_ci  # noqa: E402
import test_targets_gate as gate  # noqa: E402


def package(name, targets, features=None):
    return {"name": name, "features": features or {}, "targets": targets}


def target(kind, name, needs=()):
    return {"kind": [kind], "name": name, "src_path": f"/r/{name}.rs", "required-features": list(needs)}


class Targets(unittest.TestCase):
    PACKAGES = [package("a", [target("lib", "a"), target("test", "plain"), target("test", "gated", ["extra"])], {"extra": [], "most": ["extra"], "default": []})]

    def bad(self, *commands, folder=".", packages=None):
        return gate.judge(".", packages or self.PACKAGES, [gate.Command(folder, one.split()) for one in commands], lambda _: True)

    def test_a_target_that_needs_a_feature_is_not_run_by_the_command_of_its_package(self):
        self.assertEqual(self.bad("-p a"), {"a/test gated": gate.Cover.FEATURE})
        self.assertEqual(self.bad("-p a", "-p a --features extra --test gated"), {})
        self.assertEqual(self.bad("-p a --features a/most"), {})
        self.assertEqual(self.bad("-p a --all-features"), {})

    def test_a_filter_is_a_part_and_what_is_skipped_by_name_is_not(self):
        self.assertEqual(self.bad("-p a --all-features one"), {name: gate.Cover.PART for name in ("a/lib", "a/test plain", "a/test gated")})
        self.assertEqual(self.bad("-p a --all-features -- one"), {name: gate.Cover.PART for name in ("a/lib", "a/test plain", "a/test gated")})
        self.assertEqual(self.bad("-p a --all-features -- --skip one --test-threads 1"), {})

    def test_a_command_counts_only_in_its_own_folder(self):
        self.assertEqual(set(self.bad("-p a --all-features", folder="iso").values()), {gate.Cover.NONE})

    def test_a_workspace_without_the_excluded(self):
        two = [package("a", [target("lib", "a")]), package("b", [target("lib", "b")])]
        self.assertEqual(self.bad("--workspace --exclude b", packages=two), {"b/lib": gate.Cover.NONE})

    def test_a_target_without_tests_needs_no_command(self):
        self.assertEqual(gate.judge(".", self.PACKAGES, [], lambda _: False), {})

    def test_the_files_of_a_target_are_found_along_its_modules(self):
        with tempfile.TemporaryDirectory() as top:
            top = pathlib.Path(top).resolve()
            for name, text in {"lib.rs": 'mod one;\n#[cfg(test)]\n#[path = "x_test.rs"]\nmod tests;\n', "one.rs": "mod two;", "one/two.rs": "", "x_test.rs": "#[test]\nfn a() {}", "lost_test.rs": "#[test]\nfn b() {}"}.items():
                (top / name).parent.mkdir(exist_ok=True)
                (top / name).write_text(text)
            self.assertEqual({file.relative_to(top).as_posix() for file in gate.files_of(top / "lib.rs")}, {"lib.rs", "one.rs", "one/two.rs", "x_test.rs"})
            self.assertTrue(gate.tests_below({"src_path": str(top / "lib.rs")}))
            self.assertFalse(gate.tests_below({"src_path": str(top / "one.rs")}))

    def test_a_line_without_a_reason_cannot_be_judged(self):
        self.assertEqual(gate.left_out("# x\na/lib | it needs a Mac\n"), {"a/lib": "it needs a Mac"})
        with self.assertRaises(ValueError):
            gate.left_out("a/lib | later\n")


class Night(unittest.TestCase):
    UNITS = [own_ci.Unit(["-p", "a"]), own_ci.Unit(["-p", "slow"])]

    def lost(self, *lines):
        return gate.not_at_night(self.UNITS, "\n".join(f"        run: python3 scripts/ci/own_ci.py tests {line}" for line in lines))

    def test_a_missing_part_and_a_missing_side_are_red(self):
        side = "--only-with no-libazul --part {}/2 $([ x ] || echo --all)"
        library = '--only-with libazul --library "$PWD/target/e2e-dll"'
        self.assertEqual(self.lost(side.format(1), side.format(2), library), [])
        self.assertEqual(self.lost(side.format(1), library), ["-p a", "-p slow"])
        self.assertEqual(self.lost(side.format(1), side.format(2)), ["-p a", "-p slow"])

    def test_what_is_left_out_of_one_line_needs_another(self):
        self.assertEqual(self.lost("--without slow --part 1/1"), ["-p slow"])
        self.assertEqual(self.lost("--without slow --part 1/1", "slow"), [])
        # what reads less, and the other list, do not stand for these
        self.assertEqual(self.lost("--near"), ["-p a", "-p slow"])
        self.assertEqual(self.lost("--apart"), ["-p a", "-p slow"])

    def test_a_word_stands_before_or_behind_the_options(self):
        for line in ("slow --apart --part 1/2", "--apart --part 1/2 slow", "--apart slow --part 1/2"):
            said = own_ci.arguments(["tests", *line.split()])
            self.assertEqual((said.words, said.apart, said.part), (["slow"], True, "1/2"), line)
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(ValueError):
            self.lost("--no-such-word")

    def test_our_night_runs_every_command(self):
        self.assertEqual(gate.not_at_night(own_ci.units() + own_ci.apart(), gate.NIGHT.read_text()), [])


class Apart(unittest.TestCase):
    def test_the_list_gives_a_folder_and_a_least_number(self):
        units = own_ci.apart()
        self.assertTrue(all(unit.least > 0 and (own_ci.ROOT / unit.folder).parts for unit in units))
        self.assertEqual(len({unit.name for unit in units}), len(units))
        self.assertIn("(in iso)", next(unit.name for unit in units if unit.folder == "iso"))

    def test_a_command_without_a_package_names_the_members(self):
        unit = own_ci.Unit(["--workspace", "--exclude", "b"], folder="iso")
        unit.named_by(["a", "b", "c"])
        self.assertEqual(unit.packages, ["a", "c"])
        one = own_ci.Unit(["-p", "b"])
        one.named_by(["a", "b", "c"])
        self.assertEqual(one.packages, ["b"])

    def test_near_is_blind_to_the_engine_and_to_what_is_built_on_it(self):
        def there(name, source=None):
            return {"id": name, "name": name, "source": source, "manifest_path": str(own_ci.ROOT / name / "Cargo.toml")}

        takes = {"window": ["azul-dll", "kit", "tool"], "kit": ["azul-dll"], "tool": ["proto"], "proto": [], "azul-dll": ["azul-core"], "azul-core": []}
        crates = own_ci.Crates({
            "packages": [there(name) for name in takes], "workspace_members": ["window"],
            "resolve": {"nodes": [{"id": name, "dependencies": below} for name, below in takes.items()]},
        })
        unit = own_ci.Unit(["-p", "window"], folder="window")
        changed = lambda *names: self.near(crates, unit, set(names))  # noqa: E731
        same = changed()
        self.assertEqual([name for name in takes if changed(name) != same], ["window", "tool", "proto"])
        self.assertNotEqual(changed("window/Cargo.lock"), same)

    @staticmethod
    def near(crates, unit, changed):
        prints = own_ci.Prints.__new__(own_ci.Prints)
        prints.crates, prints.shared, prints.compiler = crates, "", ""
        prints.object = lambda path: "new" if str(path) in changed else "old"
        return prints.near(unit)


class Whole(unittest.TestCase):
    def test_what_cannot_be_judged_is_never_green(self):
        before, gate.LEFT = gate.LEFT, pathlib.Path(__file__)
        try:
            with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(ValueError):
                gate.left_out(gate.LEFT.read_text())
        finally:
            gate.LEFT = before


if __name__ == "__main__":
    unittest.main()
