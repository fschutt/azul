#!/usr/bin/env python3
"""Tests of the pure parts of scripts/azmeet_call_proof.py: what counts as hearing the right person, as
decoding a camera, how the delay and the rates are read from two reports. The processes are not started.

    python3 -I scripts/test_azmeet_call_proof.py
"""

import math
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import azmeet_call_proof as proof  # noqa: E402


def peer(name, pictures, now_picture, hz, samples, active=300, onsets=(), muted=False, cam=True, direct=True, sent=0, got=0):
    return {
        "name": name, "connected_ms": 900, "direct": direct, "rtt_ms": 0.4, "bytes_sent": sent, "bytes_received": got,
        "lost_packets": 0, "muted": muted, "sends_camera": cam, "first_audio_ms": 1200,
        "audio": {"tone_hz": hz, "level_db": -17.0, "samples": samples, "active_packets": active, "onsets_wall_ms": list(onsets),
                  "late": 0, "silent": 0, "overflow": 0},
        "video": [{"track": "camera", "rendition": 360, "codec": "JPEG", "pictures": pictures, "frames": pictures, "bytes": pictures * 9_000,
                   "width": 640, "rows": 360, "last_picture_ms": now_picture, "first_picture_ms": 1500, "dropped": 0, "gaps": 0,
                   "late": 0, "keyframe_requests": 0}],
    }


def report(now_ms, peers):
    return {"now_ms": now_ms, "in_call": True, "room": "r", "peers": peers}


class Reading(unittest.TestCase):
    def setUp(self):
        proof.RESULTS["checks"].clear()

    def failed(self):
        return [c["name"] for c in proof.RESULTS["checks"] if not c["ok"]]

    def test_the_right_pitch_and_a_full_stream_of_samples_pass(self):
        a = report(10_000, [peer("Ben", 100, 9_000, 660.0, 480_000)])
        b = report(20_000, [peer("Ben", 250, 19_900, 661.5, 960_000)])
        proof.check_hears("Ada", "Ben", a, b, "t")
        proof.check_sees("Ada", "Ben", a, b, "t")
        self.assertEqual(self.failed(), [])

    def test_the_other_persons_pitch_fails(self):
        a = report(10_000, [peer("Ben", 100, 9_000, 440.0, 480_000)])
        b = report(20_000, [peer("Ben", 250, 19_900, 440.0, 960_000)])
        proof.check_hears("Ada", "Ben", a, b, "t")
        self.assertTrue(any("pitch" in n for n in self.failed()), self.failed())

    def test_a_stalled_camera_fails_the_rate_and_the_time(self):
        a = report(10_000, [peer("Ben", 100, 9_000, 660.0, 480_000)])
        b = report(20_000, [peer("Ben", 101, 9_000, 660.0, 960_000)])
        proof.check_sees("Ada", "Ben", a, b, "t")
        self.assertEqual(len(self.failed()), 2, self.failed())

    def test_half_the_samples_fail(self):
        a = report(10_000, [peer("Ben", 100, 9_000, 660.0, 480_000)])
        b = report(20_000, [peer("Ben", 250, 19_900, 660.0, 720_000)])
        proof.check_hears("Ada", "Ben", a, b, "t")
        self.assertTrue(any("sample rate" in n for n in self.failed()), self.failed())

    def test_the_delay_is_the_onset_clock_modulo_a_second(self):
        entry = peer("Ben", 1, 1, 660.0, 1, onsets=[10_040, 11_060, 12_040, 13_080])
        d = proof.delay_ms(entry)
        self.assertEqual((d["median_ms"], d["max_ms"], d["min_ms"], d["n"]), (50.0, 80, 40, 4))

    def test_too_few_onsets_give_no_delay(self):
        self.assertIsNone(proof.delay_ms(peer("Ben", 1, 1, 660.0, 1, onsets=[1_040, 2_040])))

    def test_the_service_holds_nothing_readable(self):
        import base64
        import meet_standin
        service = meet_standin.Service()
        room = meet_standin.Room("0" * 26, "abc-def-ghj", "a" * 64, "meeting", None, None, 0)
        room.messages.append({"seq": 1, "id": "i", "sender": "s", "key_id": "k", "body": base64.b64encode(b"nonsense 123").decode(), "sig": "x", "created": 0})
        service.rooms[room.id] = room
        found, held = proof.sealed_on_service(service, ["Hello Ben", "nonsense"])
        self.assertEqual(found, {"Hello Ben": False, "nonsense": True})
        self.assertGreaterEqual(held, 1)


class Clocks(unittest.TestCase):
    def test_the_cpu_time_of_ps_is_minutes_and_seconds_not_seconds_and_hundredths(self):
        self.assertAlmostEqual(proof.parse_cputime("0:12.34"), 12.34)
        self.assertAlmostEqual(proof.parse_cputime("2:05.50"), 125.5)
        self.assertAlmostEqual(proof.parse_cputime("1:02:03"), 3723.0)
        self.assertAlmostEqual(proof.parse_cputime("1-00:00:30"), 86430.0)


class Keys(unittest.TestCase):
    @staticmethod
    def peer(printed):
        import types
        return types.SimpleNamespace(app=types.SimpleNamespace(printed=lambda key: printed.get(key, [])))

    def test_a_key_of_the_calls_room_for_two_members_counts_and_another_room_or_one_member_does_not(self):
        room = ["r1"]
        other_room = {"AZMEET_ROOM": room, "AZMEET_KEY": ["r0 epoch=1 key=aa members=2 by=Ada"]}
        one_member = {"AZMEET_ROOM": room, "AZMEET_KEY": ["r1 epoch=1 key=aa members=1 by=me"]}
        two_members = {"AZMEET_ROOM": room, "AZMEET_KEY": ["r1 epoch=1 key=aa members=1 by=me", "r1 epoch=2 key=bb members=2 by=me"]}
        self.assertFalse(proof.holds_room_key(self.peer({}), 2))
        self.assertFalse(proof.holds_room_key(self.peer(other_room), 2))
        self.assertFalse(proof.holds_room_key(self.peer(one_member), 2))
        self.assertTrue(proof.holds_room_key(self.peer(two_members), 2))
        self.assertFalse(proof.holds_room_key(self.peer({"AZMEET_ROOM": room, "AZMEET_KEY": ["r1 epoch=1 key=aa members=22 by=me"]}), 2))


class TimingChecks(unittest.TestCase):
    def setUp(self):
        proof.RESULTS["checks"].clear()
        proof.SOFT_TIMING[0] = False

    def tearDown(self):
        proof.SOFT_TIMING[0] = False

    def test_a_missed_timing_check_fails_where_the_timing_is_hard(self):
        self.assertFalse(proof.timing_check("rate", False, "2 of 8"))
        self.assertEqual([c["ok"] for c in proof.RESULTS["checks"]], [False])
        self.assertIn("1 failed", proof.summary_line())

    def test_a_missed_timing_check_only_warns_where_the_timing_is_soft_and_says_what_it_measured(self):
        proof.SOFT_TIMING[0] = True
        self.assertTrue(proof.timing_check("rate", False, "2 of 8"))
        self.assertEqual(proof.RESULTS["checks"], [{"name": "rate", "ok": True, "warn": True, "detail": "2 of 8"}])
        line = proof.summary_line()
        self.assertIn("0 failed", line)
        self.assertIn("1 warned", line)
        self.assertIn("rate", line)

    def test_a_met_timing_check_passes_in_both_modes_and_a_check_that_is_no_timing_stays_hard(self):
        for soft in (False, True):
            proof.RESULTS["checks"].clear()
            proof.SOFT_TIMING[0] = soft
            self.assertTrue(proof.timing_check("rate", True, "9 of 8"))
            self.assertFalse(proof.check("in the call", False))
            self.assertEqual([c["ok"] for c in proof.RESULTS["checks"]], [True, False])
            self.assertNotIn("warned", proof.summary_line())

    def test_the_sample_rate_and_the_picture_rate_of_a_stream_warn_where_the_timing_is_soft(self):
        proof.SOFT_TIMING[0] = True
        slow = report(10_000, [peer("Ben", 100, 9_000, 660.0, 480_000)])
        later = report(20_000, [peer("Ben", 120, 19_000, 660.0, 480_000 + 5 * 48_000)])
        proof.check_hears("Ada", "Ben", slow, later, "call")
        proof.check_sees("Ada", "Ben", slow, later, "call")
        warned = [c["name"] for c in proof.RESULTS["checks"] if c.get("warn")]
        self.assertTrue(any("at the sample rate" in n for n in warned), warned)
        self.assertTrue(any("pictures/s" in n for n in warned), warned)
        self.assertEqual([c["name"] for c in proof.RESULTS["checks"] if not c["ok"]], [])

    def test_who_is_on_a_tape_is_read_by_their_pitch(self):
        def tone(hz, loud, seconds=1.0):
            return [loud * 32767 * math.sin(2 * math.pi * hz * n / proof.SAMPLE_RATE) for n in range(int(seconds * proof.SAMPLE_RATE))]
        ada, ben = tone(proof.PITCH["Ada"], 0.2), tone(proof.PITCH["Ben"] + 0.3, 0.1)
        both = [int(a + b) for a, b in zip(ada, ben)]
        self.assertEqual(proof.on_tape(both, ["Ada", "Ben", "Cleo"])[0], ["Ada", "Ben"])
        self.assertAlmostEqual(proof.loudness_at(both, proof.PITCH["Ben"]), 0.1, places=2)
        self.assertEqual(proof.on_tape([0] * 48_000, ["Ada", "Ben", "Cleo"])[0], [])
        self.assertEqual(proof.on_tape([], ["Ada"])[0], [])


if __name__ == "__main__":
    unittest.main()
