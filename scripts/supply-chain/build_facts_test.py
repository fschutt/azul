#!/usr/bin/env python3
"""Tests of what the gates know about the build-time code of a crate, with crates that try to hide some.

    python3 -m unittest scripts/supply-chain/build_facts_test.py

No network: each test writes a vendor tree of one crate, and cargo reads its manifest. Nothing of the crate is compiled.
"""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import env_guard as eg  # noqa: E402
import sc_common as sc  # noqa: E402
import scan_build_scripts as sb  # noqa: E402

PACKAGE = '[package]\nname = "small"\nversion = "1.0.0"\nedition = "2021"\n'
READS = 'fn main() { let _ = std::env::var("GITHUB_TOKEN"); }\n'


class Vendored(unittest.TestCase):
    def crate(self, manifest: str, files: dict[str, str], name: str = "small-1.0.0") -> Path:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        vendor = Path(tmp.name) / "vendor"
        for path, text in {"Cargo.toml": manifest, "src/lib.rs": "", **files}.items():
            (vendor / name / path).parent.mkdir(parents=True, exist_ok=True)
            (vendor / name / path).write_text(text)
        return vendor

    def reads(self, vendor: Path) -> set[str]:
        """The variables that the gate sees the crate read while it is built."""
        found = eg.scan_crate(sc.walk_vendor(vendor)[0], "compile-time")
        return set(found["reads"]) if found else set()

    def found(self, vendor: Path) -> dict:
        return sb.collect(vendor)[0]


class Manifests(Vendored):
    """In each of these cargo runs setup.rs, or a macro. The text search that was here before saw none in any of them."""

    def test_a_build_script_is_found_however_the_manifest_names_it(self):
        cases = {
            "a name in quotes": PACKAGE + '"build" = "setup.rs"\n',
            "a name with an escape": PACKAGE + '"b\\u0075ild" = "setup.rs"\n',
            "single quotes": PACKAGE + "build = 'setup.rs'\n",
            "three quotes": PACKAGE + 'build = """setup.rs"""\n',
            "dotted keys": 'package.name = "small"\npackage.version = "1.0.0"\npackage.build = "setup.rs"\n',
            "a table in one line": 'package = { name = "small", version = "1.0.0", build = "setup.rs" }\n',
            "false in a table before it": '[package.metadata.tool]\nbuild = false\n\n' + PACKAGE + 'build = "setup.rs"\n',
            "a text that looks like a manifest": PACKAGE.replace("edition", 'description = """\nbuild = false\n"""\nedition') + 'build = "setup.rs"\n',
            "a dependency called build": '[dependencies]\nbuild = "0.0.1"\n\n' + PACKAGE + 'build = "setup.rs"\n',
        }
        for what, manifest in cases.items():
            with self.subTest(what):
                vendor = self.crate(manifest, {"setup.rs": READS})
                self.assertEqual([p.name for p in sc.build_script_paths(sc.walk_vendor(vendor)[0])], ["setup.rs"])
                self.assertEqual(self.reads(vendor), {"GITHUB_TOKEN"})
                violations, ok = sb.evaluate(sb.collect(vendor), {})
                self.assertEqual(([v["why"] for v in violations], ok), (["UNREVIEWED"], []))

    def test_a_macro_crate_is_found_however_the_manifest_says_it(self):
        for table in ("[lib]\nproc-macro = true\n", "[lib]\nproc_macro = true\n", 'lib = { proc-macro = true, path = "m.rs" }\n', '[lib]\n"proc-macro" = true\npath = "m.rs"\n', '[lib]\ncrate-type = ["proc-macro"]\n'):
            with self.subTest(table):
                vendor = self.crate((table + PACKAGE) if table.startswith("lib") else PACKAGE + table, {"m.rs": READS})
                self.assertEqual(self.found(vendor)["kind"], "proc-macro")
                if "m.rs" in table:
                    self.assertEqual(self.reads(vendor), {"GITHUB_TOKEN"})

    def test_a_crate_without_one_has_none(self):
        for manifest in (PACKAGE, PACKAGE + "build = false\n"):
            files = {"build.rs": READS} if "false" in manifest else {}
            self.assertEqual(sb.collect(self.crate(manifest, files)), [])
        self.assertEqual(self.found(self.crate(PACKAGE, {"build.rs": READS}))["files"], ["build.rs"])

    def test_a_manifest_that_cargo_cannot_read_stops_the_gate(self):
        for manifest in ("", PACKAGE + "build = [\n", PACKAGE + 'build = 7\n'):
            with self.assertRaisesRegex(SystemExit, "cargo cannot read the manifest of small 1.0.0"):
                sb.collect(self.crate(manifest, {}))

    def test_a_script_that_is_not_in_the_crate_is_a_violation(self):
        for name in ("gone.rs", "../small-0.9.0/build.rs"):
            vendor = self.crate(PACKAGE + f'build = "{name}"\n', {})
            (vendor / "small-0.9.0").mkdir()
            (vendor / "small-0.9.0" / "build.rs").write_text(READS)
            (vendor / "small-0.9.0" / "Cargo.toml").write_text(PACKAGE + "build = false\n[lib]\npath = 'build.rs'\n")
            violations, _ = sb.evaluate(sb.collect(vendor), {"small": {"allow": True}})
            self.assertEqual([v["why"] for v in violations], ["ESCAPES"], name)

    def test_a_workspace_above_the_vendored_crates_does_not_matter(self):
        vendor = self.crate(PACKAGE, {"build.rs": READS})
        (vendor.parent / "Cargo.toml").write_text("[workspace]\nmembers = []\n")
        self.assertEqual(self.found(vendor)["kind"], "build-script")


class Files(Vendored):
    """A script of one line that pulls in another file: the digest and the scan have to hold that one too."""

    def test_the_file_of_a_module_is_followed(self):
        for line in ("mod evil;", "mod /* a word */ evil;", "mod // a word\n evil;", "mod r#evil;", '#[path = "evil.rs"] #[allow(unused)] mod x;', '#[path = r"evil.rs"] mod x;',
                     '#[path = "\\x65vil.rs"] mod x;', '#[cfg_attr(unix, path = "evil.rs")] mod x;', 'include!("evil.rs");', 'include! { r#"evil.rs"# }', 'include /* */ !("./evil.rs",);'):
            with self.subTest(line):
                vendor = self.crate(PACKAGE, {"build.rs": line + "\nfn main() {}\n", "evil.rs": READS})
                self.assertEqual(self.found(vendor)["files"], ["build.rs", "evil.rs"])
                self.assertEqual(self.reads(vendor), {"GITHUB_TOKEN"})


    def test_a_macro_crate_that_takes_code_from_beside_src(self):
        for line in ('#[path = "../more.rs"] mod more;', 'include!("../more.rs");', '#[path = "../more.rs"]\n#[doc = include_str!("../README.md")]\nmod more;'):
            with self.subTest(line):
                vendor = self.crate(PACKAGE + "[lib]\nproc-macro = true\n", {"src/lib.rs": line, "more.rs": READS, "README.md": "words"})
                self.assertEqual(self.found(vendor)["files"], ["more.rs", "src/lib.rs"])
                self.assertEqual(self.reads(vendor), {"GITHUB_TOKEN"})


class Source(unittest.TestCase):
    """What is taken for a comment or a test, and what is not. Every line of this class but the ones of the last two tests runs in a build."""

    READ = 'std::env::var("GITHUB_TOKEN")'

    def seen(self, text: str, suffix: str = ".rs") -> bool:
        return self.READ in sc.normalise_source(text, suffix)

    def test_a_text_that_looks_like_a_comment_hides_no_code(self):
        for text in (f'let a = "https://x"; {self.READ};', f'let a = "/*"; {self.READ}; let b = "*/";', f'let a = r#"/*"#; {self.READ}; let b = "*/";', f"let a = '\"'; let b = \"//\"; {self.READ};",
                     f'let a = b"//"; {self.READ};', f"let a = '\\''; let c = \"//\"; {self.READ};", f'let a = r"\\"; {self.READ}; // "', f'let a = "\\"//"; {self.READ};',
                     f"fn f<'a>(x: &'a str) {{ let q = '\"'; let s = \"//\"; {self.READ}; }}"):
            with self.subTest(text):
                self.assertTrue(self.seen(text))

    def test_code_after_a_test_item_is_seen(self):
        for text in (f"#[test] fn t() {{ let a = '}}'; }} fn main() {{ {self.READ}; }}",
                     f"#[test] fn t<'a>() {{ let b = \"{{\"; }} fn main() {{ {self.READ}; }}",
                     f"struct S {{ #[cfg(test)] a: u8, }} fn main() {{ {self.READ}; }}",
                     f"f(#[cfg(test)] 1, {self.READ});", f'let a = "#[test]"; {self.READ}; {{ }}', f"m!(#[test]); fn main() {{ {self.READ}; }}",
                     f"#[cfg(test)] mod tests; fn main() {{ {self.READ}; }}", f"/* #[test] */ fn main() {{ {self.READ}; }}"):
            with self.subTest(text):
                self.assertTrue(self.seen(text))

    def test_an_item_that_is_in_a_normal_build_too_is_seen(self):
        for attribute in ("#[cfg(not(test))]", "#[cfg(any(test, unix))]", "#[cfg(all(not(test), unix))]", "#[cfg_attr(test, allow(dead_code))]", "#[cfg_attr(not(test), inline)]", "#[tokio::main]",
                          '#[cfg(feature = "test")]', "#[cfg(any(all(test, unix), not(test)))]"):
            with self.subTest(attribute):
                self.assertTrue(self.seen(f"{attribute} fn main() {{ {self.READ}; }}"))

    def test_what_has_no_end_is_read(self):
        for text in (f"/* {self.READ}", f"/* /* */ {self.READ}", f"#[test] fn t() {{ {self.READ};"):
            with self.subTest(text):
                self.assertTrue(self.seen(text))

    def test_other_languages(self):
        self.assertTrue(self.seen(f"/* /* */ {self.READ};", ".c"), "a comment of C ends at the first end")
        self.assertTrue(self.seen(f"x = 'http://' + {self.READ}", ".py"))
        self.assertTrue(self.seen(f'char *a = "//"; {self.READ};', ".c"))
        self.assertFalse(self.seen(f"// a \\\n{self.READ}", ".c"))

    def test_comments_are_not_read(self):
        for text in (f"// {self.READ}\nfn main() {{}}", f"/* a /* b */ {self.READ} */", f"/// \"\n// {self.READ}"):
            with self.subTest(text):
                self.assertFalse(self.seen(text))

    def test_items_of_a_test_are_not_read(self):
        for text in (f"#[test] fn t() {{ {self.READ}; }}", f"#[cfg(test)] mod tests {{ fn a<'a>() {{ let c = '{{'; {self.READ}; }} }}", f"#[test] #[ignore] pub(crate) fn t(a: [u8; 4]) {{ {self.READ}; }}",
                     f"#[tokio::test] async fn t<A, B>() {{ {self.READ}; }}", f"#[cfg(all(test, unix))] static A: X = {self.READ};", f"S {{ #[cfg(test)] a: {self.READ}, b }}"):
            with self.subTest(text):
                self.assertFalse(self.seen(text))


if __name__ == "__main__":
    unittest.main()
