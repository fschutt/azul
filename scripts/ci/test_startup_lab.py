#!/usr/bin/env python3
"""Tests of scripts/ci/startup_lab.py: the pure analysis of the cold-start lab (python3 -I scripts/ci/test_startup_lab.py)."""
import sys
import unittest
import unittest.mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import mobile_qa as q  # noqa: E402
import startup_lab as lab  # noqa: E402
import startup_strip_pair as pair  # noqa: E402


def sig(colour, bar=None):
    """A 40 x 80 signature of one colour; `bar` = (r, g, b) paints the middle third of the rows."""
    rows = []
    for y in range(q.ROWS):
        c = bar if bar and q.ROWS // 3 <= y < 2 * q.ROWS // 3 else colour
        rows.append(bytes(c) * q.COLS)
    return b"".join(rows)


LAUNCHER = sig((90, 120, 160), (200, 60, 60))
SPLASH = sig((255, 255, 255))
BLACK = sig((0, 0, 0))
FIRST = sig((238, 233, 220), (31, 90, 107))
SETTLED = sig((238, 233, 220), (200, 60, 120))


class LabelTests(unittest.TestCase):
    def test_a_cold_start_is_launcher_then_starting_window_then_black_then_the_pictures(self):
        sigs = [LAUNCHER] * 3 + [SPLASH] * 4 + [BLACK] * 5 + [FIRST] * 2 + [SETTLED] * 6
        labels = lab.label_frames(sigs)
        self.assertEqual("".join(labels), "LLL" + "SSSS" + "BBBBB" + "11" + "222222")
        self.assertEqual(lab.runs_text(labels), "L3 S4 B5 1x2 2x6")

    def test_the_summary_counts_the_black_after_the_starting_window_and_whether_the_page_moved(self):
        labels = list("LLSSSBBBB11222")
        s = lab.summarize_start(labels)
        self.assertEqual((s["splash"], s["black"], s["first"], s["settled"], s["jump"]), (3, 4, 2, 3, True))

    def test_a_start_with_no_black_and_one_picture_did_not_flicker(self):
        labels = lab.label_frames([LAUNCHER] * 2 + [SPLASH] * 6 + [SETTLED] * 8)
        s = lab.summarize_start(labels)
        self.assertEqual((s["black"], s["jump"], s["splash"]), (0, False, 6))

    def test_a_recording_with_no_flat_frame_is_all_before_the_app(self):
        self.assertEqual(set(lab.label_frames([LAUNCHER, FIRST, SETTLED])), {"L"})

    def test_black_before_the_starting_window_is_not_counted_after_it(self):
        self.assertEqual(lab.count_after_first(list("BBSSB"), "B"), 1)
        self.assertEqual(lab.count_after_first(list("LLL"), "B"), 0)

    def test_a_flat_first_frame_after_the_starting_window_is_the_same_letter_as_the_window(self):
        labels = lab.label_frames([LAUNCHER] + [SPLASH] * 3 + [sig((250, 250, 250))] * 3 + [SETTLED] * 3)
        self.assertEqual(lab.runs_text(labels), "L1 S6 2x3")


DARK_SPLASH = sig((0, 0, 0))
# a black window with a small icon on it: the dark starting window (a few percent of the samples, not one colour)
ICON = bytearray(sig((0, 0, 0)))
for row in range(36, 42):
    for col in range(18, 22):
        at = (row * q.COLS + col) * 3
        ICON[at:at + 3] = bytes((31, 90, 107))
DARK_SPLASH_WITH_ICON = bytes(ICON)
DARK_PAGE = sig((18, 20, 22), (36, 40, 44))
# the same window with the icon of Android 16: a plate about a tenth of the samples (run 47889673393, lab36/AzWidgets-dark/strip.png)
BIG_ICON = bytearray(sig((0, 0, 0)))
for row in range(32, 52):
    for col in range(12, 28):
        at = (row * q.COLS + col) * 3
        BIG_ICON[at:at + 3] = bytes((250, 250, 250))
DARK_SPLASH_WITH_BIG_ICON = bytes(BIG_ICON)
LIGHT_PAGE = sig((238, 233, 220), (255, 255, 255))


class MovedTests(unittest.TestCase):
    def test_a_first_picture_that_stood_before_the_page_moved_is_a_jump(self):
        sigs = [SPLASH] * 4 + [FIRST] * 6 + [SETTLED] * 6
        labels = lab.label_frames(sigs)
        s = lab.summarize_start(labels, sigs)
        self.assertEqual(s["moved"], 6)
        self.assertTrue(s["jump"])

    def test_the_frames_of_a_fade_are_no_picture_that_stood(self):
        fade = [sig((int(255 - 17 * k), int(255 - 12 * k), int(255 - 5 * k)), (31, 90, 107)) for k in range(6)]
        sigs = [SPLASH] * 4 + fade + [SETTLED] * 8
        labels = lab.label_frames(sigs)
        s = lab.summarize_start(labels, sigs)
        self.assertLess(s["moved"], lab.MOVED_FRAMES)
        self.assertFalse(s["jump"], "a cross-fade into the settled page is not a page that moved")


def mix(a, b, share):
    """`share` of signature `a` over `b` (what a step of a cross-fade looks like)."""
    return bytes(int(round(share * x + (1 - share) * y)) for x, y in zip(a, b))


class BlendTests(unittest.TestCase):
    def test_a_step_of_the_fade_the_recording_shows_for_many_frames_is_no_page_that_moved(self):
        # a slow compositor: ONE step of the system's cross-fade (the starting window half over the page) is in six recorded frames
        step = mix(SPLASH, SETTLED, 0.54)
        sigs = [SPLASH] * 4 + [step] * 6 + [SETTLED] * 8
        labels = lab.label_frames(sigs)
        self.assertEqual(labels.count("1"), 6, "the frames are pictures that are not the settled one")
        s = lab.summarize_start(labels, sigs)
        self.assertFalse(s["jump"], "a mix of the starting window and the page is the fade, however long it stood")
        self.assertEqual(s["moved"], 0)

    def test_a_picture_with_a_layout_of_its_own_that_stood_is_still_a_page_that_moved(self):
        sigs = [SPLASH] * 4 + [FIRST] * 6 + [SETTLED] * 8
        s = lab.summarize_start(lab.label_frames(sigs), sigs)
        self.assertTrue(s["jump"])
        self.assertGreater(lab.blend_residual(FIRST, SPLASH, SETTLED), lab.BLEND_RESIDUAL)

    def test_the_systems_opening_animation_before_the_starting_window_is_no_picture_that_stood(self):
        # the launcher turning into the starting window: pictures that are not the settled one, still, between two frames of the window
        sigs = [LAUNCHER] * 3 + [SPLASH] * 2 + [FIRST] * 4 + [SPLASH] * 10 + [SETTLED] * 8
        labels = lab.label_frames(sigs)
        s = lab.summarize_start(labels, sigs)
        self.assertEqual(s["moved"], 0)
        self.assertFalse(s["jump"])

    def test_the_residual_of_a_mix_is_nothing_and_of_the_two_ends_too(self):
        self.assertLess(lab.blend_residual(mix(SPLASH, SETTLED, 0.3), SPLASH, SETTLED), 0.005)
        self.assertLess(lab.blend_residual(SPLASH, SPLASH, SETTLED), 0.005)
        self.assertLess(lab.blend_residual(SETTLED, SPLASH, SETTLED), 0.005)

    def test_signatures_of_another_size_are_never_a_mix(self):
        self.assertEqual(lab.blend_residual(b"\x00\x01", SPLASH, SETTLED), 1.0)


MOSTLY_DARK_PAGE = bytearray(sig((12, 12, 14)))
for row in range(30, 33):
    for col in range(10, 30):
        at = (row * q.COLS + col) * 3
        MOSTLY_DARK_PAGE[at:at + 3] = bytes((90, 90, 96))     # a line of text: a few percent of the samples, as bright as an icon
MOSTLY_DARK_PAGE = bytes(MOSTLY_DARK_PAGE)


class SettledFirstTests(unittest.TestCase):
    def test_a_mostly_dark_page_the_recording_ends_with_is_the_settled_picture_not_the_starting_window(self):
        sigs = [LAUNCHER] * 2 + [DARK_SPLASH_WITH_ICON] * 5 + [DARK_SPLASH] * 3 + [MOSTLY_DARK_PAGE] * 6
        labels = lab.label_frames(sigs, night=True)
        self.assertEqual(lab.runs_text(labels), "L2 S5 B3 2x6")

    def test_a_recording_that_ends_on_the_starting_window_has_no_app_phase(self):
        self.assertEqual(set(lab.label_frames([LAUNCHER, SPLASH, SPLASH, SPLASH])), {"L"})


class NightTests(unittest.TestCase):
    def test_a_dark_window_with_an_icon_is_the_starting_window_and_one_without_is_the_gap(self):
        self.assertEqual(lab.dark_kind(DARK_SPLASH_WITH_ICON), "S")
        self.assertEqual(lab.dark_kind(DARK_SPLASH), "B")
        self.assertIsNone(lab.dark_kind(DARK_PAGE), "a page of cards is a picture")
        self.assertIsNone(lab.dark_kind(LIGHT_PAGE))

    def test_the_big_icon_of_a_newer_android_is_still_the_starting_window(self):
        self.assertEqual(lab.dark_kind(DARK_SPLASH_WITH_BIG_ICON), "S")
        labels = lab.label_frames([LAUNCHER] * 2 + [DARK_SPLASH_WITH_BIG_ICON] * 8 + [DARK_PAGE] * 4, night=True)
        self.assertEqual(lab.runs_text(labels), "L2 S8 2x4")

    def test_a_night_start_with_the_window_held_has_no_black(self):
        labels = lab.label_frames([LAUNCHER] * 2 + [DARK_SPLASH_WITH_ICON] * 8 + [DARK_PAGE] * 4, night=True)
        s = lab.summarize_start(labels)
        self.assertEqual((s["splash"], s["black"], s["wrong"]), (8, 0, 0))

    def test_a_night_start_that_shows_black_after_the_icon_and_then_a_light_picture_is_flagged_twice(self):
        labels = lab.label_frames([LAUNCHER] * 2 + [DARK_SPLASH_WITH_ICON] * 4 + [DARK_SPLASH] * 9 + [LIGHT_PAGE] * 3 + [DARK_PAGE] * 6, night=True)
        s = lab.summarize_start(labels)
        self.assertEqual((s["splash"], s["black"], s["wrong"]), (4, 9, 3))
        self.assertIn("W3", lab.runs_text(labels))


class LogTests(unittest.TestCase):
    LOG = "\n".join([
        "11-28 03:12:26.410   525  2222 I ActivityTaskManager: START u0 {flg=0x10000000 cmp=com.azul.startctl.before/com.azul.app.AzulActivity} with LAUNCH_SINGLE_TOP",
        "11-28 03:12:26.424   832   882 D SplashScreenView: Build android.window.SplashScreenView{477ef55}",
        "11-28 03:12:26.780  2691  2716 I azctl   : [azctl] InitWindow 1080x2400 format 4 gen 1 at 1234.5 ms",
        "11-28 03:12:26.830   525   545 I ActivityTaskManager: Displayed com.azul.startctl.before/com.azul.app.AzulActivity for user 0: +415ms",
        "11-28 03:12:26.850   525  2222 D CoreBackPreview: Window{fab7be5 u0 Splash Screen com.azul.startctl.before EXITING}: Setting back callback null",
        "11-28 03:12:27.257  2691  2716 I azctl   : [azctl] POSTED page1 at 1900.0 ms (frame 1080x2400)",
        "11-28 03:12:27.700  2691  2716 I azctl   : [azctl] POSTED page2 at 2300.0 ms (frame 1080x2400)",
    ])

    def test_the_events_are_told_relative_to_the_systems_start(self):
        ev = {label: ms for label, ms, _ in lab.log_events(self.LOG)}
        self.assertEqual(ev["START"], 0)
        self.assertEqual(ev["starting window"], 14)
        self.assertEqual(ev["surface"], 370)
        self.assertEqual(ev["Displayed"], 420)
        self.assertEqual(ev["splash exiting"], 440)
        self.assertEqual(ev["page1 posted"], 847)
        self.assertEqual(ev["page2 posted"], 1290)

    def test_the_events_come_in_the_order_they_happened(self):
        labels = [label for label, _ms, _l in lab.log_events(self.LOG)]
        self.assertEqual(labels, ["START", "starting window", "surface", "Displayed", "splash exiting", "page1 posted", "page2 posted"])

    def test_displayed_is_read_from_the_system_line(self):
        self.assertEqual(lab.displayed_ms(self.LOG), 415)
        self.assertIsNone(lab.displayed_ms("nothing"))

    def test_displayed_of_a_second_or_more_is_read_too(self):
        self.assertEqual(lab.displayed_ms("ActivityTaskManager: Displayed com.azul.AzWidgets/com.azul.app.AzulActivity for user 0: +1s259ms"), 1259)
        self.assertEqual(lab.displayed_ms("ActivityTaskManager: Displayed com.azul.floor/.FloorActivity for user 0: +2s136ms"), 2136)

    def test_a_line_that_is_no_threadtime_line_has_no_time(self):
        self.assertIsNone(lab.logcat_ms("--------- beginning of main"))


class PairTests(unittest.TestCase):
    def test_the_picture_of_a_cold_start_runs_from_just_before_the_app_to_just_after_the_settled_picture(self):
        labels = list("L" * 10 + "S" * 8 + "B" * 6 + "1" * 4 + "2" * 20)
        picks = pair.pick_frames(labels)
        self.assertEqual(picks[0], 8, "two frames before the first frame of the app phase")
        self.assertEqual(picks[-1], 34, "six frames after the first settled picture (frame 28), every second frame")
        self.assertTrue(all(b - a == 2 for a, b in zip(picks, picks[1:])))

    def test_a_recording_with_no_settled_picture_runs_to_its_end_and_a_long_one_is_cut_short(self):
        self.assertEqual(pair.pick_frames(list("LLSSBB"))[-1], 4)
        self.assertEqual(len(pair.pick_frames(list("L" + "S" * 500))), 84)

    def test_the_rows_are_fourteen_wide_and_the_second_recording_follows_the_first_in_the_frame_list(self):
        rows = pair.rows_of(list(range(0, 36, 2)), offset=100)
        self.assertEqual([len(r) for r in rows], [14, 4])
        self.assertEqual(rows[0][0], 100)


class RealRowsTests(unittest.TestCase):
    def test_every_real_app_is_started_in_the_light_mode_and_in_the_night_mode(self):
        rows = lab.real_rows(["AzWidgets", "AzWriter"])
        self.assertEqual([r["name"] for r in rows], ["AzWidgets-light", "AzWidgets-dark", "AzWriter-light", "AzWriter-dark"])
        self.assertEqual([r["night"] for r in rows], [False, True, False, True])
        self.assertTrue(all(r["startup"] and r["env"] == "AZ_LOG=info" for r in rows), "the engine's timeline and its info log are on")

    def test_home_and_back_is_recorded_once_per_app_in_the_light_mode(self):
        rows = lab.real_rows(["AzWidgets"])
        self.assertEqual([r["resume"] for r in rows], [True, False])


class LauncherTests(unittest.TestCase):
    def test_the_home_screen_showing_through_after_the_starting_window_is_counted(self):
        sigs = [LAUNCHER] * 3 + [SPLASH] * 6 + [LAUNCHER] * 2 + [BLACK] * 3 + [SETTLED] * 6
        labels = lab.label_frames(sigs)
        s = lab.summarize_start(labels, sigs)
        self.assertEqual(s["launcher"], 2, "the two frames of the launcher between the window and the black (the E60 hold)")

    def test_the_opening_animation_before_the_window_is_no_show_through(self):
        sigs = [LAUNCHER] * 6 + [SPLASH] * 6 + [SETTLED] * 6
        self.assertEqual(lab.summarize_start(lab.label_frames(sigs), sigs)["launcher"], 0)

    def test_the_row_verdict_has_the_worst_show_through(self):
        starts = [{"summary": {"splash": 6, "black": 0, "first": 0, "settled": 9, "jump": False, "launcher": n}} for n in (0, 3, 1)]
        self.assertEqual(lab.row_verdict(starts)["launcher_max"], 3)


class WindowFlatTests(unittest.TestCase):
    def icon(self, share_of_width):
        """The white starting window with an icon in its middle, `share_of_width` wide (and a third of that high in the sample grid)."""
        rows = [bytearray(bytes((255, 255, 255)) * q.COLS) for _ in range(q.ROWS)]
        half = int(q.COLS * share_of_width / 2)
        mid, third = q.ROWS // 2, max(1, int(q.COLS * share_of_width / 3))
        for r in range(mid - third, mid + third):
            for c in range(q.COLS // 2 - half, q.COLS // 2 + half):
                rows[r][c * 3:c * 3 + 3] = bytes((60, 60, 190))
        return b"".join(bytes(r) for r in rows)

    def test_the_starting_window_is_flat_whatever_the_size_of_its_icon(self):
        for share in (0.15, 0.25, 0.4):
            self.assertTrue(lab.window_flat(self.icon(share)), f"an icon {share:.0%} wide is no page")

    def test_the_icon_larger_than_the_old_test_allowed_is_the_starting_window_not_a_launcher_frame(self):
        big = self.icon(0.4)
        self.assertFalse(fa_flat(big), "the whole-frame test of the flicker audit (98 % one colour) said no for it: the labels were all L on Android 15")
        sigs = [LAUNCHER] * 3 + [big] * 8 + [SETTLED] * 6
        self.assertEqual(lab.runs_text(lab.label_frames(sigs)), "L3 S8 2x6")

    def test_a_page_with_content_across_it_is_no_starting_window(self):
        self.assertFalse(lab.window_flat(FIRST))
        self.assertFalse(lab.window_flat(LAUNCHER))

    def test_black_is_still_black(self):
        self.assertTrue(lab.window_flat(BLACK))
        sigs = [LAUNCHER] * 3 + [SPLASH] * 4 + [BLACK] * 5 + [SETTLED] * 6
        self.assertEqual(lab.runs_text(lab.label_frames(sigs)), "L3 S4 B5 2x6")


def fa_flat(sig):
    return lab.fa.flat_frame(sig)


class BlackSplitTests(unittest.TestCase):
    """In the night mode the starting window is black itself: a dark frame without the icon is a gap (the window with nothing in it) or a fade (the
    system's exit animation lifting the black off a page that is nearly black too, the picture already posted)."""

    def test_a_window_with_its_icon_gone_is_a_gap_and_a_page_showing_through_is_a_fade(self):
        fade = [mix(DARK_SPLASH_WITH_ICON, DARK_PAGE, a) for a in (0.5, 0.5, 0.3, 0.15)]
        sigs = [LAUNCHER] * 3 + [DARK_SPLASH_WITH_ICON] * 5 + [DARK_SPLASH] + fade + [DARK_PAGE] * 6
        labels = lab.label_frames(sigs, night=True)
        s = lab.summarize_start(labels, sigs, night=True)
        self.assertEqual(s["black"], 4, "the lab's letter counts every dark frame without the icon (the last step of the fade is already the settled picture)")
        self.assertEqual((s["gap"], s["fade"]), (1, 3), "one frame of the window with nothing in it, three of the page showing through")

    def test_in_the_light_mode_every_black_frame_is_a_gap(self):
        sigs = [LAUNCHER] * 3 + [SPLASH] * 4 + [BLACK] * 5 + [SETTLED] * 6
        labels = lab.label_frames(sigs)
        s = lab.summarize_start(labels, sigs)
        self.assertEqual((s["black"], s["gap"], s["fade"]), (5, 5, 0))

    def test_a_night_start_that_never_showed_the_starting_window_counts_its_black_as_gap(self):
        sigs = [LAUNCHER] * 3 + [DARK_SPLASH] * 4 + [DARK_PAGE] * 6
        labels = lab.label_frames(sigs, night=True)
        s = lab.summarize_start(labels, sigs, night=True)
        self.assertEqual(s["gap"] + s["fade"], s["black"])

    def test_the_row_verdict_has_the_worst_gap(self):
        starts = [{"summary": {"splash": 40, "black": b, "gap": g, "fade": b - g, "first": 0, "settled": 20, "jump": False}} for b, g in ((8, 1), (11, 2), (6, 0))]
        v = lab.row_verdict(starts)
        self.assertEqual((v["black_median"], v["black_max"], v["gap_median"], v["gap_max"]), (8, 11, 1, 2))


class FakeDevice:
    """The commands of a start, in order, with the pid answers `pidof` gives."""

    def __init__(self, pids, fail_on=None):
        self.calls, self.pids, self.fail_on = [], list(pids), fail_on

    def sh(self, command, timeout=90):
        self.calls.append(command)
        return (self.pids.pop(0) + "\n") if command.startswith("pidof") else ""

    def adb(self, *args, timeout=90, binary=False):
        self.calls.append("adb " + " ".join(args))
        return ""

    def record_start(self, remote="/sdcard/lab.mp4"):
        self.calls.append("record_start")
        return None, remote

    def record_stop(self, proc, remote, local):
        self.calls.append("record_stop")

    def wait_front(self, package, timeout=25.0):
        self.calls.append("wait_front")
        if self.fail_on == "wait_front":
            raise RuntimeError("the device went away")
        return True


class RelaunchTests(unittest.TestCase):
    def setUp(self):
        self.no_sleep = unittest.mock.patch.object(lab.time, "sleep", lambda s: None)
        self.no_frames = unittest.mock.patch.object(lab.fa, "cut_frames", lambda v: None)
        self.no_sleep.start()
        self.no_frames.start()
        self.addCleanup(self.no_sleep.stop)
        self.addCleanup(self.no_frames.stop)

    def run_relaunch(self, dev):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            return lab.relaunch_start(dev, "com.azul.AzWidgets", "com.azul.app.AzulActivity", {"settle": 1.0}, Path(d))

    def test_the_app_is_sent_home_and_started_again_with_a_cleared_task(self):
        dev = FakeDevice(["4242", "4242"])
        record = self.run_relaunch(dev)
        calls = dev.calls
        start = "am start -n com.azul.AzWidgets/com.azul.app.AzulActivity -f 0x10008000"
        order = [calls.index(c) for c in ("input keyevent KEYCODE_HOME", "pidof com.azul.AzWidgets", "record_start", start, "record_stop")]
        self.assertEqual(order, sorted(order), "home, the pid, the recording, the start, the end of the recording")
        self.assertTrue(record["same_process"])
        self.assertFalse(any("always_finish_activities" in c for c in calls), "no developer setting: it did not destroy the activity on the emulator")

    def test_the_pids_before_and_after_are_told_apart(self):
        self.assertFalse(self.run_relaunch(FakeDevice(["4242", "5151"]))["same_process"], "another pid: a new process (what an Azul app always does)")
        self.assertFalse(self.run_relaunch(FakeDevice(["", "5151"]))["same_process"], "no process before the start")

    def test_a_start_the_system_delivered_to_the_running_activity_is_told_as_a_resume(self):
        class Delivered(FakeDevice):
            def adb(self, *args, timeout=90, binary=False):
                super().adb(*args, timeout=timeout, binary=binary)
                return "11-28 09:56:08.689   520  1749 I ActivityTaskManager: START u0 {cmp=com.azul.AzWidgets/com.azul.app.AzulActivity} result code=2" if "-d" in args else ""
        record = self.run_relaunch(Delivered(["4242", "4242"]))
        self.assertTrue(record["delivered_to_top"])
        self.assertIn("a resume, not a relaunch", lab.relaunch_text(record))

    def test_the_report_says_whether_it_was_the_same_process(self):
        text = lab.relaunch_text({"same_process": False, "runs": "L5 S3 2x9", "summary": {"black": 0, "splash": 3, "wrong": 0}})
        self.assertIn("a new process", text)
        self.assertIn("L5 S3 2x9", text)

    def test_every_real_row_also_asks_for_a_relaunch(self):
        self.assertTrue(all(r["relaunch"] for r in lab.real_rows(["AzWidgets", "AzWriter"])))


class RealLiveRowsTests(unittest.TestCase):
    def test_every_real_app_gets_a_night_row_and_a_contrast_row_that_put_the_setting_back(self):
        rows = lab.real_live_rows(["AzWidgets", "AzWriter"])
        self.assertEqual([r["name"] for r in rows], ["AzWidgets-live-night", "AzWidgets-live-contrast", "AzWriter-live-night", "AzWriter-live-contrast"])
        self.assertTrue(all(r["live"] and r["undo"] for r in rows))
        contrast = next(r for r in rows if r["name"] == "AzWidgets-live-contrast")
        self.assertIn("settings put secure contrast_level 1.0", contrast["live"])
        self.assertIn("settings put secure contrast_level 0.0", contrast["undo"])

    def test_a_live_row_is_not_a_relaunch_row(self):
        self.assertFalse(any(r.get("relaunch") for r in lab.real_live_rows(["AzWidgets"])))


class EngineEventsTests(unittest.TestCase):
    LOG = "\n".join([
        "11-28 03:12:26.410   525  2222 I ActivityTaskManager: START u0 {flg=0x10000000 cmp=com.azul.AzWidgets/com.azul.app.AzulActivity}",
        "11-28 03:12:26.800  2691  2716 I RustStdoutStderr: [startup]  24    67.251     0.625  ThreadId(7)            layout_begin #1 reason=Initial",
        "11-28 03:12:26.801  2691  2716 I RustStdoutStderr: [Android] the window's first insets are known at the surface: top=128 bottom=126 left=0 right=0",
        "11-28 03:12:27.257  2691  2716 I RustStdoutStderr: [startup]  28    529.225    51.772  ThreadId(7)            first_present android cpu full",
        "11-28 03:12:27.264  2691  2716 I RustStdoutStderr: [Android] insets top=128 bottom=126 left=0 right=0 ime=0 (physical px)",
        "11-28 03:12:27.265  2691  2716 I RustStdoutStderr: [startup] late: layout_begin at 532.119 ms (+0.006 ms, ThreadId(7)) #2 reason=Resize",
    ])

    def test_the_engines_own_marks_are_events_of_the_start(self):
        ev = {label: ms for label, ms, _ in lab.log_events(self.LOG)}
        self.assertEqual(ev["layout 1 begins"], 390)
        self.assertEqual(ev["insets known at the surface"], 391)
        self.assertEqual(ev["page1 posted"], 847)
        self.assertEqual(ev["insets applied"], 854)
        self.assertEqual(ev["layout 2 begins"], 855)

    def test_the_activitys_release_of_the_held_first_draw_is_an_event(self):
        log = "\n".join([
            "11-28 03:12:26.410   525  2222 I ActivityTaskManager: START u0 {flg=0x10000000 cmp=com.azul.AzWidgets/com.azul.app.AzulActivity}",
            "11-28 03:12:27.300  2691  2691 I azul    : AzulActivity: the window's first draw goes ahead after the engine's first picture, 612 ms after onCreate",
        ])
        ev = {label: ms for label, ms, _ in lab.log_events(log)}
        self.assertEqual(ev["first draw released"], 890)

    def test_a_second_layout_after_the_first_picture_is_the_jump(self):
        order = [label for label, _ms, _l in lab.log_events(self.LOG)]
        self.assertLess(order.index("page1 posted"), order.index("layout 2 begins"))


class VerdictTests(unittest.TestCase):
    def test_the_row_verdict_takes_medians_and_the_worst_black(self):
        starts = [{"summary": {"splash": 14, "black": b, "first": 3, "settled": 20, "jump": True}} for b in (10, 12, 30)]
        v = lab.row_verdict(starts)
        self.assertEqual((v["starts"], v["black_median"], v["black_max"], v["splash_median"]), (3, 12, 30, 14))
        self.assertTrue(v["jump"])

    def test_a_row_with_no_recording_has_no_numbers(self):
        v = lab.row_verdict([{}])
        self.assertEqual((v["starts"], v["black_median"], v["black_max"]), (0, None, None))

    def test_the_report_has_a_table_row_per_lab_row(self):
        results = [{"name": "before-450", "apk": "before", "props": {"p1": 450}, "night": False,
                    "starts": [{"runs": "L3 S4 B5 2x6", "displayed": 415, "events": [("START", 0, "x")]}],
                    "verdict": {"starts": 1, "splash_median": 4, "black_median": 5, "black_max": 5, "first_median": 0, "jump": False}}]
        text = lab.report_text(results)
        self.assertIn("| before-450 | before | p1=450 | 1 | 4 | 5 / 5 | 5 / 5 | 0 | no |", text, "an old record with no split has all its black as gap")
        self.assertIn("L3 S4 B5 2x6", text)



class LiveTests(unittest.TestCase):
    """A setting changed under the running app: did the system make the app again?"""

    def setUp(self):
        self.no_sleep = unittest.mock.patch.object(lab.time, "sleep", lambda s: None)
        self.no_frames = unittest.mock.patch.object(lab.fa, "cut_frames", lambda v: None)
        self.no_sleep.start()
        self.no_frames.start()
        self.addCleanup(self.no_sleep.stop)
        self.addCleanup(self.no_frames.stop)

    ROW = {"live": ["settings put secure contrast_level 1.0"], "undo": ["settings put secure contrast_level 0.0"], "night": False}

    def run_live(self, dev):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            return lab.live_start(dev, "com.azul.startctl.tree", "com.azul.app.AzulActivity", self.ROW, Path(d))

    def test_the_change_is_made_while_the_app_is_in_front_and_the_recording_runs(self):
        dev = FakeDevice(["4242", "4242"])
        self.run_live(dev)
        calls = dev.calls
        order = [calls.index(c) for c in ("am start -n com.azul.startctl.tree/com.azul.app.AzulActivity", "pidof com.azul.startctl.tree", "record_start",
                                          "settings put secure contrast_level 1.0", "record_stop")]
        self.assertEqual(order, sorted(order), "the app first, the pid, the recording, then the change, then the end of the recording")
        self.assertEqual(calls.count("settings put secure contrast_level 0.0"), 2, "the setting is neutral before the row and put back after it")

    def test_the_same_pid_is_an_app_that_lived_through_the_change(self):
        self.assertTrue(self.run_live(FakeDevice(["4242", "4242"]))["same_process"])
        self.assertFalse(self.run_live(FakeDevice(["4242", "5151"]))["same_process"], "another pid: the system made the app again")
        self.assertFalse(self.run_live(FakeDevice(["4242", ""]))["same_process"], "no process after the change")

    def test_the_systems_relaunch_lines_and_the_activitys_own_word_are_told(self):
        class Logged(FakeDevice):
            def adb(self, *args, timeout=90, binary=False):
                super().adb(*args, timeout=timeout, binary=binary)
                if "-d" not in args:
                    return ""
                return ("12-07 10:00:01.000  1  1 I wm_relaunch_activity: [0,1,2,com.azul.startctl.tree/com.azul.app.AzulActivity]\n"
                        "12-07 10:00:01.050  1  1 I wm_relaunch_activity: [0,1,3,com.android.launcher3/.uioverrides.QuickstepLauncher,200]\n"
                        "12-07 10:00:01.060  1  1 I am_proc_died: [0,1525,com.android.music,999,19]\n"
                        "12-07 10:00:01.100  1  1 I azul    : AzulActivity: the configuration changed in place: {1.0 ...}\n"
                        "12-07 10:00:01.200  1  1 I other: nothing\n")
        record = self.run_live(Logged(["4242", "4242"]))
        self.assertEqual(len(record["relaunch_lines"]), 1, "the launcher's and the other apps' lines are not this app's")
        self.assertTrue(record["in_place"])
        self.assertIn("lived through it", lab.live_text(record))

    def test_an_app_that_was_made_again_says_so_in_capitals(self):
        self.assertIn("MADE AGAIN", lab.live_text({"same_process": False, "commands": ["x"], "flat": "BLACK 30 frames at 4"}))

    def test_the_verdict_counts_the_changes_the_app_lived_through(self):
        starts = [{"live": {"same_process": True, "in_place": True, "relaunch_lines": []}}, {"live": {"same_process": False, "in_place": False, "relaunch_lines": ["a", "b"]}}]
        self.assertEqual(lab.live_verdict(starts), {"starts": 2, "lived": 1, "in_place": 1, "relaunch_lines": 2})

    def test_a_live_row_has_its_own_table_in_the_report(self):
        row = {"name": "live-contrast-old", "apk": "before", "props": {}, "live": ["settings put secure contrast_level 1.0"],
               "starts": [{"live": {"same_process": False, "in_place": False, "relaunch_lines": ["x"], "commands": ["c"], "flat": "BLACK 9 frames at 3"}, "runs": "live", "events": []}],
               "verdict": {"starts": 1, "lived": 0, "in_place": 0, "relaunch_lines": 1}}
        text = lab.report_text([row])
        self.assertIn("| live-contrast-old | before | settings put secure contrast_level 1.0 | 1 | 0 of 1 | 0 of 1 | 1 |", text)
        self.assertIn("MADE AGAIN", text)


if __name__ == "__main__":
    unittest.main()
