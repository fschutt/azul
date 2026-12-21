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


class Answers(unittest.TestCase):
    def test_no_error_is_ok_and_warnings_do_not_count(self):
        self.assertEqual(c.answer([]), "ok")
        self.assertEqual(c.answer([{"level": "warning", "message": "x", "code": None, "spans": []}]), "ok")

    def test_a_name_of_the_reader_is_a_fragment(self):
        self.assertEqual(c.answer([error("E0425"), error(None, message="aborting due to 1 previous error")]), "fragment")

    def test_a_method_or_an_import_the_api_lacks_is_broken(self):
        self.assertEqual(c.answer([error("E0599")]), "broken")
        self.assertEqual(c.answer([error("E0432", "use azul::misc::Pdf;")]), "broken")
        self.assertEqual(c.answer([error("E0433", "use azul::nothing::Pdf;")]), "broken")
        self.assertEqual(c.answer([error("E0425"), error("E0063")]), "broken")


if __name__ == "__main__":
    unittest.main()
