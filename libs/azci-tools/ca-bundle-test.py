#!/usr/bin/env python3
"""ca-bundle-test.py: the recipe of the CA file and the check of it (ca-bundle/make.py), without a network.
    python3 libs/azci-tools/ca-bundle-test.py"""
import base64
import importlib.util
import json
import pathlib
import unittest

HERE = pathlib.Path(__file__).resolve().parent
found = importlib.util.spec_from_file_location("ca_bundle_make", HERE / "ca-bundle" / "make.py")
make = importlib.util.module_from_spec(found)
found.loader.exec_module(make)
DATA = (HERE / "ca-bundle" / "ca-bundle.pem").read_bytes()
G1 = "40f6af0346a99aa1cd1d555a4e9cce62c7f9634603ee406615833dc8c8d00367"


def entry(name, der):
    body = base64.encodebytes(der).decode()
    return f"\n{name}\n{'=' * len(name)}\n-----BEGIN CERTIFICATE-----\n{body}-----END CERTIFICATE-----\n".encode()


class File(unittest.TestCase):
    def test_the_file_of_now_is_good(self):
        row = next(t for t in json.loads((HERE / "tools.json").read_text())["tools"] if t["name"] == "ca-bundle")
        self.assertEqual(make.faults(DATA, make.dropped()), [])
        self.assertEqual(len(make.authorities(DATA.decode())), row["smoke"]["authorities"])

    def test_a_dropped_authority_is_found(self):
        """The same file with one entry more. dropped.json holds only digests, so the entry stands in for the certificate."""
        never = {make.digest_of(base64.b64encode(b"a dropped one").decode()): "a dropped one"}
        self.assertEqual(make.faults(DATA, never), [])
        wrong = make.faults(DATA + entry("a dropped one", b"a dropped one"), never)
        self.assertEqual(len(wrong), 1)
        self.assertIn("dropped.json rules out", wrong[0])

    def test_one_that_the_file_holds_is_found_once_it_is_dropped(self):
        self.assertIn("emSign Root CA - G1", make.faults(DATA, {G1: "emSign Root CA - G1"})[0])

    def test_dropped_names_the_roots_of_october(self):
        self.assertLessEqual({"86a1ecba089c4a8d3bbe2734c612ba341d813e043cf9e8a862cd5c57a36bbe6b", "125609aa301da0a249b97a8239cb6a34216f44dcac9f3954b14292f2e8c8608f",
                              "bc4d809b15189d78db3e1d8cf4f9726a795da1643ca5f1358e1ddb0edc0d7eb3"}, set(make.dropped()))
        self.assertNotIn(G1, make.dropped())

    def test_broken_files_are_refused(self):
        self.assertTrue(make.faults(b"", {}))
        self.assertTrue(make.faults(b"\xff\xfe", {}))
        self.assertTrue(make.faults(DATA[: len(DATA) // 2], {}))
        self.assertTrue(make.faults(DATA.replace(b"\n", b"\r\n"), {}))
        self.assertTrue(make.faults(DATA + entry("twice", b"x") + entry("twice", b"x"), {}))
        self.assertTrue(make.faults(DATA + entry("no name", b"x").split(b"=\n", 1)[1], {}), "a certificate without a name")


class Recipe(unittest.TestCase):
    def test_nothing_taken_out_is_the_source(self):
        self.assertEqual(make.make(DATA, []), DATA)

    def test_one_line_takes_one_out(self):
        less = make.make(DATA, [{"sha256": G1, "name": "emSign Root CA - G1", "why": "a test"}])
        self.assertEqual(set(make.authorities(DATA.decode())) - set(make.authorities(less.decode())), {G1})
        self.assertNotIn(b"emSign", less)
        self.assertEqual(make.faults(less, {G1: "G1"}), [])

    def test_one_that_is_not_there_is_an_error(self):
        with self.assertRaises(RuntimeError):
            make.make(DATA, [{"sha256": "0" * 64, "name": "gone", "why": "a test"}])


if __name__ == "__main__":
    unittest.main()
