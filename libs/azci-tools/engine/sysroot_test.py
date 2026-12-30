#!/usr/bin/env python3
"""sysroot_test.py: which of the lists that Ubuntu signed sysroot.py takes. No network, no gpgv.

    python3 libs/azci-tools/engine/sysroot_test.py"""
import datetime
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import sysroot  # noqa: E402

NOW = datetime.datetime(2026, 12, 30, 12, tzinfo=datetime.timezone.utc)


def signed(suite, date):
    return f"Origin: Ubuntu\nLabel: Ubuntu\nSuite: {suite}\nVersion: 22.04\nCodename: jammy\nDate: {date}\nSHA256:\n {'a' * 64} 12 main/binary-amd64/Packages.gz\n"


class Lists(unittest.TestCase):
    def test_the_list_of_today_is_taken(self):
        self.assertIsNone(sysroot.fault_of_list(signed("jammy-updates", "Wed, 30 Dec 2026  9:14:05 UTC"), "jammy-updates", NOW))

    def test_the_first_list_of_a_system_is_never_signed_again(self):
        self.assertIsNone(sysroot.fault_of_list(signed("jammy", "Thu, 21 Apr 2022 17:16:08 UTC"), "jammy", NOW))

    def test_an_old_list_with_a_good_signature_is_refused(self):
        self.assertIn("2026-11-02", sysroot.fault_of_list(signed("jammy-updates", "Mon, 02 Nov 2026 09:14:05 UTC"), "jammy-updates", NOW))

    def test_the_list_of_another_suite_and_one_without_a_date_are_refused(self):
        self.assertIn("jammy", sysroot.fault_of_list(signed("jammy", "Thu, 21 Apr 2022 17:16:08 UTC"), "jammy-updates", NOW))
        for text in ("", "Suite: jammy-updates\n", signed("jammy-updates", "soon")):
            self.assertIsNotNone(sysroot.fault_of_list(text, "jammy-updates", NOW), text)


if __name__ == "__main__":
    unittest.main()
