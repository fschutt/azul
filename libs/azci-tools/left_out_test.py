#!/usr/bin/env python3
"""Unit tests for left_out.py: each rule once with a store that keeps it and once with one that breaks it. No network."""

import datetime
import json
import pathlib
import tempfile
import unittest

import left_out as mod

TODAY = datetime.date(2026, 12, 29)
ENTRY = {"what": "all commands in Perl", "setting": ["NO_PERL=1"], "kind": "Time", "since": "2026-12-22", "waits_for": None}


def entry(**changes):
    return {**ENTRY, **changes}


class Shop:
    """A folder like libs/azci-tools with one tool, git, whose recipe has the lines of the test."""

    def __init__(self, folder):
        self.folder = pathlib.Path(folder)
        self.rows = [
            {"name": "wasmer", "get": "build", "version": "7.6.0", "patches": [{"file": "libs/azci-tools/wasmer-bugs/file-locks.patch"}]},
            {"name": "wasix-sysroot-azlin9", "get": "build", "version": "9", "patches": [{"file": "libs/azci-tools/wasix-libc/patches/0001-old.patch"}]},
            {"name": "wasix-sysroot-azlin10", "get": "build", "version": "10", "patches": [{"file": "libs/azci-tools/wasix-libc/patches/0002-new.patch"}]},
            {"name": "perl", "get": "build", "version": "5.44.0"},
        ]
        self.write("wasmer-bugs/file-locks.patch", "")
        self.write("wasmer-bugs/huge-pages.patch", "")
        self.write("wasix-libc/patches/0001-old.patch", "")
        self.write("wasix-libc/patches/0002-new.patch", "")
        self.write("regress/cases/terminal/case.toml", 'known_gap = "no terminals; seen 2026-12-29"\n')
        self.write("regress/cases/works/case.toml", 'runs = "it"\n')
        self.build_only([])

    def write(self, name, text):
        file = self.folder / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text, encoding="utf-8")

    def build_only(self, switches):
        self.write("build-only-switches.json", json.dumps({"switches": switches}))

    def git(self, recipe, left_out, **row):
        self.write("git-wasix/build.sh", recipe)
        self.rows.append({"name": "git", "get": "build", "version": "2", "build": ['bash "$AZCI_TOOLS_DIR/git-wasix/build.sh"'], "left_out": left_out, **row})

    def faults(self, today=TODAY):
        return mod.check({"tools": self.rows}, self.folder, today)[0]


class LeftOutTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.shop = Shop(folder.name)

    def one_fault(self, *words, today=TODAY):
        faults = self.shop.faults(today)
        self.assertEqual(len(faults), 1, faults)
        for word in words:
            self.assertIn(word, faults[0])

    # ---- the switches and the entries

    def test_a_switch_with_an_entry_is_fine_and_one_without_is_red(self):
        self.shop.git("make NO_PERL=1\n", [entry()])
        self.assertEqual(self.shop.faults(), [])
        self.shop.write("git-wasix/build.sh", "make NO_PERL=1 NO_PYTHON=1\n")
        self.one_fault("NO_PYTHON=1 (git-wasix/build.sh:1)", "is in no entry")

    def test_an_entry_goes_with_its_switch(self):
        self.shop.git("make NO_PERL=1\n", [entry(), entry(setting=["NO_PYTHON=1"])])
        self.one_fault("NO_PYTHON=1", "the switch is out")

    def test_a_switch_that_only_shapes_the_build_stands_in_the_list_for_all(self):
        self.shop.git("./configure --disable-shared\n", [])
        self.shop.build_only([{"switch": "--disable-shared", "why": "it is linked in"}])
        self.assertEqual(self.shop.faults(), [])
        self.shop.build_only([{"switch": "--disable-shared", "why": "it is linked in", "in": ["php"]}])
        self.assertEqual(len(self.shop.faults()), 2)  # not said for git, and php has no such switch
        self.shop.build_only([{"switch": "--disable-shared", "why": "it is linked in"}, {"switch": "--disable-rpath", "why": "no path"}])
        self.one_fault("--disable-rpath", "not in the recipes")

    def test_a_patch_and_an_option_that_is_not_given_can_be_settings(self):
        patch = {"file": "libs/azci-tools/git-wasix/patches/0001-no-lock.patch"}
        self.shop.git("make\n", [entry(setting=["git-wasix/patches/0001-no-lock.patch"]), entry(setting=["not given: --with-ssh"])], patches=[patch])
        self.assertEqual(self.shop.faults(), [])
        self.shop.write("git-wasix/build.sh", "make --with-ssh\n")
        self.one_fault("--with-ssh is not given, and the recipe has it")

    def test_a_program_that_the_store_does_not_have_says_so_once(self):
        self.shop.rows.append({"name": "chrome", "get": "no"})
        self.one_fault("chrome", "get: no")
        self.shop.rows[-1]["left_out"] = [entry(setting=["get: no"])]
        self.assertEqual(self.shop.faults(), [])
        self.shop.rows[-1]["get"] = "build"
        self.assertTrue(any("get: no" in fault for fault in self.shop.faults()))

    def test_a_script_of_two_rows_is_explained_in_one_of_them(self):
        self.shop.write("curl-wasix/build.sh", "./configure --disable-ldap\n")
        line = 'bash "$AZCI_TOOLS_DIR/curl-wasix/build.sh"'
        self.shop.rows.append({"name": "curl", "get": "build", "version": "8", "build": [line], "left_out": [entry(setting=["--disable-ldap"])]})
        self.shop.git('bash "$HERE/../curl-wasix/build.sh" http2\n', [])
        self.assertEqual(self.shop.faults(), [])
        self.shop.rows[-2]["left_out"] = []
        self.assertEqual([fault.split(":")[0] for fault in self.shop.faults()], ["tools.json curl", "tools.json git"])

    def test_a_recipe_without_a_row_has_a_file_beside_it(self):
        self.shop.write("mariadb-wasix/build.sh", "cmake -DWITH_WSREP=OFF\n")
        self.one_fault("mariadb-wasix/build.sh", "-DWITH_WSREP=OFF")
        self.shop.write("mariadb-wasix/left_out.json", json.dumps({"left_out": [entry(setting=["-DWITH_WSREP=OFF"])]}))
        self.assertEqual(self.shop.faults(), [])

    # ---- the form of an entry

    def test_the_form_of_an_entry(self):
        for changes, word in [
            ({"kind": "Hard"}, "kind is one of"),
            ({"what": "perl"}, "plain words"),
            ({"setting": "NO_PERL=1"}, "`setting` is a list"),
            ({"since": "yesterday"}, "since is a day"),
            ({"since": "2027-01-01"}, "since is a day"),
            ({"kind": "RealLimit"}, "`why`"),
            ({"kind": "RealLimit", "why": "no screen", "waits_for": "case:terminal"}, "waits for nothing"),
            ({"kind": "EngineGap"}, "names the patch or the case"),
            ({"waits_for": "the engine"}, "waits_for is"),
            ({"waits_for": "no-such.patch"}, "there is no patch"),
            ({"waits_for": "case:no-such"}, "there is no case"),
            ({"waits_for": "row:no-such"}, "has no row"),
            ({"note": "x"}, "an entry has"),
        ]:
            with self.subTest(changes):
                self.shop.rows = self.shop.rows[:4]
                self.shop.git("make NO_PERL=1\n", [entry(**changes)])
                self.assertTrue(any(word in fault for fault in self.shop.faults()), self.shop.faults())

    # ---- the reason

    def test_a_gap_is_open_until_what_it_waits_for_is_there(self):
        for waits_for, is_open in [
            ("huge-pages.patch", True),  # a patch file that the row of the engine does not name
            ("file-locks.patch", False),
            ("0001-old.patch", True),  # only the older line of the C library names it here
            ("0002-new.patch", False),
            ("case:terminal", True),
            ("case:works", False),
            ("row:perl@6", True),
            ("row:perl@5.44", False),
            ("row:perl", False),
        ]:
            with self.subTest(waits_for):
                self.shop.rows = self.shop.rows[:4]
                self.shop.git("make NO_PERL=1\n", [entry(kind="EngineGap", waits_for=waits_for)])
                if is_open:
                    self.assertEqual(self.shop.faults(), [])
                else:
                    self.one_fault("the reason is over", "NO_PERL=1")

    def test_a_reason_that_is_over_may_wait_for_a_build_with_a_name_and_a_day(self):
        self.shop.git("make NO_PERL=1\n", [entry(waits_for="row:perl", out_by={"day": "2027-01-10", "who": "TOOLROWS"})])
        self.assertEqual(self.shop.faults(), [])
        self.assertEqual(self.shop.faults(datetime.date(2027, 1, 10)), [])
        self.one_fault("TOOLROWS was to take NO_PERL=1 out by 2027-01-10", today=datetime.date(2027, 1, 11))
        self.shop.rows[-1]["left_out"][0]["out_by"]["day"] = "2027-03-01"
        self.one_fault("at most 31 days")
        self.shop.rows[-1]["left_out"][0]["out_by"] = {"day": "2027-01-10"}
        self.one_fault("out_by: day, who")

    def test_out_by_belongs_to_a_reason_that_is_over(self):
        self.shop.git("make NO_PERL=1\n", [entry(waits_for="case:terminal", out_by={"day": "2027-01-10", "who": "TOOLROWS"})])
        self.one_fault("not there yet")

    def test_not_tried_stands_for_two_weeks(self):
        self.shop.git("make NO_PERL=1\n", [entry(kind="NotTried")])
        self.assertEqual(self.shop.faults(datetime.date(2027, 1, 5)), [])
        self.one_fault("more than 14 days", today=datetime.date(2027, 1, 6))

    # ---- reading a recipe

    def test_the_switches_of_a_line(self):
        for line, wanted in [
            ("./configure --disable-nls --without-guile --with-openssl=no --enable-static", ["--disable-nls", "--without-guile", "--with-openssl=no"]),
            ("make NO_PERL=1 NO_REGEX=NeedsStartEnd V=1", ["NO_PERL=1", "NO_REGEX=NeedsStartEnd"]),
            ('CFLAGS="-O2 -DNO_OUTPUT_SYNC -DHAVE_X"', ["-DNO_OUTPUT_SYNC"]),
            ("cmake -DBUILD_TESTING=OFF -DWITH_X=ON", ["-DBUILD_TESTING=OFF"]),
            ("cargo build --no-default-features --features a", ["--no-default-features"]),
            ("RUSTC_LLVM_ONLY_TARGETS=webassembly ./x.py", ["RUSTC_LLVM_ONLY_TARGETS=webassembly"]),
            ("./Configure linux-generic32 no-asm no-dso", ["no-asm", "no-dso"]),
            ("echo no-asm", []),
            ('for m in _dbm _tkinter; do SITE+=("py_cv_module_$m=n/a"); done', ["py_cv_module__dbm=n/a", "py_cv_module__tkinter=n/a"]),
            ("extended = false", ["extended = false"]),
            ("AZCI_NO_NET=1 bash x.sh", []),
        ]:
            with self.subTest(line):
                self.assertEqual(mod.switches_of_line(line), wanted)

    def test_only_the_arm_of_the_program_counts(self):
        self.shop.write("gnu-wasix/build.sh", 'case "$1" in\ntar) configured --without-xattrs ;;\nsed) configured --disable-acl ;;\nesac\nmake NO_X=1 # NO_COMMENT=1\n')
        row = {"build": ['bash "$AZCI_TOOLS_DIR/gnu-wasix/build.sh" tar']}
        self.assertEqual([f.switch for f in mod.switches_of_row(row, self.shop.folder)], ["--without-xattrs", "NO_X=1"])

    def test_the_value_of_a_variable_is_read_from_the_script(self):
        self.shop.write("clang/build.sh", 'TARGETS="X86;WebAssembly"\nCOMMON=("-DLLVM_TARGETS_TO_BUILD=$TARGETS")\n')
        row = {"build": ['bash "$AZCI_TOOLS_DIR/clang/build.sh"']}
        self.assertEqual([f.switch for f in mod.switches_of_row(row, self.shop.folder)], ["-DLLVM_TARGETS_TO_BUILD=X86;WebAssembly"])

    # ---- what a person reads

    def test_the_line_for_a_person(self):
        self.assertEqual(
            list(mod.shown({"left_out": [entry(waits_for="row:perl", why="git has to find it")]})),
            ["all commands in Perl: not built yet (NO_PERL=1, since 2026-12-22, waits for row:perl). git has to find it"],
        )

    def test_the_recipes_of_the_store_are_read(self):
        # Their faults are the gate left-out of scripts/ci/own_gates.txt, since some come with the days
        _, switches, entries = mod.check(json.loads((mod.HERE / "tools.json").read_text(encoding="utf-8")))
        self.assertGreater(switches, 400)
        self.assertGreater(entries, 100)


if __name__ == "__main__":
    unittest.main()
