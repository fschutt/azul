#!/usr/bin/env python3
"""Tests of the pure parts of scripts/azmeet_phone_proof.py (no phone, no AzMeet): python3 -I scripts/test_azmeet_phone_proof.py"""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import azmeet_phone_proof as phone  # noqa: E402


def entry(name, pictures, bytes_in, bytes_out, direct=True, video_bytes=0):
    return {"name": name, "direct": direct, "rtt_ms": 1.0, "connected_ms": 1000, "bytes_received": bytes_in, "bytes_sent": bytes_out,
            "video": [{"track": "camera", "pictures": pictures, "bytes": video_bytes, "codec": "JPEG", "width": 320, "rows": 180, "first_picture_ms": 2000}],
            "audio": {"onsets_wall_ms": [100, 1100, 2100, 3100]}}


class Reading(unittest.TestCase):
    def test_a_connection_in_two_reports_gives_its_rates(self):
        a = {"peers": [entry("Ada", 10, 1000, 2000)]}
        b = {"peers": [entry("Ada", 40, 11000, 7000, video_bytes=30000)]}
        stats = phone.link_stats(a, b, 10.0)["Ada"]
        self.assertEqual(stats["pictures_per_s"], 3.0)
        self.assertEqual(stats["link_kbit_per_s_in"], 8.0)
        self.assertEqual(stats["link_kbit_per_s_out"], 4.0)
        self.assertEqual(stats["video_kbit_per_s"], 24.0)
        self.assertEqual(stats["size"], "320x180")
        self.assertEqual(stats["audio_delay"]["median_ms"], 100)

    def test_a_peer_that_was_not_in_the_first_report_gets_no_rates(self):
        stats = phone.link_stats({"peers": []}, {"peers": [entry("Ben", 5, 100, 100)]}, 10.0)["Ben"]
        self.assertNotIn("pictures_per_s", stats)
        self.assertEqual(stats["codec"], "JPEG")

    def test_the_time_of_ps_is_read_in_the_forms_android_and_macos_print(self):
        self.assertAlmostEqual(phone.parse_ps_time("0:12.50"), 12.5)
        self.assertAlmostEqual(phone.parse_ps_time("00:01:23"), 83.0)
        self.assertIsNone(phone.parse_ps_time("busy"))


class Fake:
    """What `state_of` and `pictures_of` read: an observer whose report is a fixed dict."""

    def __init__(self, report):
        self._report = report

    def report(self):
        return self._report


class Reports(unittest.TestCase):
    def setUp(self):
        self.observer = Fake({"peers": [entry("Pia", 7, 0, 0), dict(entry("Ada", 3, 0, 0), muted=True, audio={"active_packets": 12})]})

    def test_a_field_of_a_peer_is_found_and_a_missing_peer_gives_none(self):
        self.assertTrue(phone.state_of(self.observer, "Ada", "muted"))
        self.assertIsNone(phone.state_of(self.observer, "Dan", "muted"))

    def test_pictures_and_audio_packets_of_a_peer_count_from_its_entry(self):
        self.assertEqual(phone.pictures_of(self.observer, "Pia"), 7)
        self.assertEqual(phone.pictures_of(self.observer, "Dan"), 0)
        self.assertEqual(phone.packets_of(self.observer, "Ada"), 12)
        self.assertEqual(phone.packets_of(self.observer, "Pia"), 0)


class Devices(unittest.TestCase):
    def test_the_device_that_stands_in_has_no_picture_of_its_own_and_cannot_leave_the_app(self):
        device = phone.Device(None, "/nowhere", "/nowhere")
        self.assertFalse(device.device_picture("/nowhere/x.png"))
        self.assertFalse(device.background_and_back())
        self.assertIsNone(device.use())
        self.assertIsNone(device.keyboard_shown())

    def test_the_keyboard_is_down_when_the_system_says_so_even_if_the_keyboard_app_keeps_its_own_flag(self):
        down = "  mInputShown=false\n  mDecorViewVisible=false\n  mIsInputViewShown=true mStatusIcon=0\n"
        up = "  mInputShown=true\n  mIsInputViewShown=true mStatusIcon=0\n"
        self.assertIs(phone.ime_shown(down), False)
        self.assertIs(phone.ime_shown(up), True)

    def test_the_keyboard_apps_flag_counts_only_when_the_system_flag_is_missing(self):
        self.assertIs(phone.ime_shown("  mIsInputViewShown=true mStatusIcon=0\n"), True)
        self.assertIs(phone.ime_shown("  mIsInputViewShown=false\n"), False)
        self.assertIsNone(phone.ime_shown("nothing about a keyboard\n"))
        self.assertIsNone(phone.ime_shown(""))

    def test_an_android_phone_shares_no_clock_with_the_runner_and_a_simulator_does(self):
        self.assertFalse(phone.AndroidPhone.shares_clock)
        self.assertTrue(phone.IosPhone.shares_clock)

    def test_only_the_ios_simulator_of_a_runner_with_fewer_than_four_cores_has_soft_timing(self):
        from unittest import mock

        for cores, expected in ((3, True), (2, True), (4, False), (8, False)):
            with mock.patch.object(phone.os, "cpu_count", return_value=cores):
                self.assertEqual(phone.soft_timing_runner("ios"), expected, "ios with %d cores" % cores)
                self.assertFalse(phone.soft_timing_runner("android"), "android is hard with %d cores" % cores)
                self.assertFalse(phone.soft_timing_runner("desktop"), "the desktop stand-in is hard with %d cores" % cores)


if __name__ == "__main__":
    unittest.main()
