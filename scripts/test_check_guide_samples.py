#!/usr/bin/env python3
"""Tests of check_guide_samples.py: what is a sample, and which errors make it broken. No compiler runs."""
import unittest

import check_guide_samples as c


def error(code, text="let x = dom_id;", message="cannot find"):
    return {"level": "error", "message": message, "code": {"code": code} if code else None,
            "spans": [{"is_primary": True, "text": [{"text": text}]}]}


class Blocks(unittest.TestCase):
    def test_only_rust_fences_with_any_tag_are_samples(self):
        page = "a\n```rust,ignore\nlet a = 1;\n```\n```sh\nls\n```\n  ```rust\n  let b = 2;\n  ```\n```\nplain\n```\n"
        self.assertEqual(c.blocks(page), [(2, "let a = 1;"), (8, "let b = 2;")])

    def test_a_fence_in_another_block_is_no_sample(self):
        self.assertEqual(c.blocks("```text\n```rust\nx\n```\n"), [])

    def test_the_key_changes_with_the_code(self):
        self.assertNotEqual(c.key("p.md", "a"), c.key("p.md", "b"))


def verdict(*errors):
    return c.answer(list(errors))[0]


class Imports(unittest.TestCase):
    def test_every_module_is_imported_but_the_string_of_azul(self):
        text = "pub mod dom {\n}\npub mod str {\n}\npub mod prelude {\n}\n"
        self.assertEqual(c.every_import(text), "use azul::dom::*;\nuse azul::str::StringPair;\n")


class Answers(unittest.TestCase):
    def test_no_error_is_ok_and_warnings_do_not_count(self):
        self.assertEqual(verdict(), "ok")
        self.assertEqual(verdict({"level": "warning", "message": "x", "code": None, "spans": []}), "ok")

    def test_a_name_or_a_file_of_the_reader_is_a_fragment(self):
        self.assertEqual(verdict(error("E0425"), error(None, message="aborting due to 1 previous error")), "fragment")
        self.assertEqual(verdict(error(None, message="couldn't read `en.ftl`")), "fragment")

    def test_what_the_parser_refuses_is_a_listing(self):
        self.assertEqual(verdict(error(None, message="free function without a body"), error("E0425")), "listing")

    def test_a_block_of_signatures_is_a_listing_whatever_else_is_said(self):
        body = error(None, message="associated function in `impl` without body")
        self.assertEqual(verdict(body, error("E0116")), "listing")

    def test_an_unknown_macro_hides_no_wrong_method(self):
        macro = error(None, message="cannot find macro `my_macro` in this scope")
        self.assertEqual(verdict(macro), "fragment")
        self.assertEqual(verdict(macro, error("E0599")), "broken")

    def test_a_method_or_an_import_the_api_lacks_is_broken(self):
        self.assertEqual(verdict(error("E0599")), "broken")
        self.assertEqual(verdict(error("E0432", "use azul::misc::Pdf;")), "broken")
        self.assertEqual(verdict(error("E0433", "use azul::nothing::Pdf;")), "broken")
        self.assertEqual(c.answer([error("E0425"), error("E0063", message="missing field")]), ("broken", "missing field"))


if __name__ == "__main__":
    unittest.main()
