#!/usr/bin/env python3
"""Tests of the pure parts of scripts/ci/mobile_qa.py (no device needed): the picture signatures, the BMP and PNG
code, and the readers of what dumpsys / uiautomator / logcat print.   python3 -I scripts/ci/test_mobile_qa.py"""
import json
import struct
import sys
import unittest
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import mobile_qa as q  # noqa: E402


def solid(w, h, rgb):
    return bytes(rgb + (255,)) * (w * h)


def halves(w, h, top, bottom):
    return bytes(top + (255,)) * (w * (h // 2)) + bytes(bottom + (255,)) * (w * (h - h // 2))


def android_raw(w, h, pixels, header=16):
    head = struct.pack("<III", w, h, 1) + (b"\0\0\0\0" if header == 16 else b"")
    return head + pixels


def bmp32(w, h, rgba_rows_top_down):
    """A bottom-up 32-bit BMP of the given pixels (RGBA, row 0 on top)."""
    rows = []
    for y in range(h):
        row = rgba_rows_top_down[y * w * 4:(y + 1) * w * 4]
        bgra = bytearray(len(row))
        bgra[0::4], bgra[1::4], bgra[2::4], bgra[3::4] = row[2::4], row[1::4], row[0::4], row[3::4]
        rows.append(bytes(bgra))
    body = b"".join(reversed(rows))
    header = b"BM" + struct.pack("<IHHI", 54 + len(body), 0, 0, 54)
    dib = struct.pack("<IiiHHIIiiII", 40, w, h, 1, 32, 0, len(body), 2835, 2835, 0, 0)
    return header + dib + body


class SignatureTests(unittest.TestCase):
    def test_a_flat_screen_is_flat_and_a_split_one_is_not(self):
        w, h = 100, 200
        sig, *_ = q.signature_android_raw(android_raw(w, h, solid(w, h, (10, 20, 30))))
        self.assertTrue(q.is_flat(sig))
        sig2, *_ = q.signature_android_raw(android_raw(w, h, halves(w, h, (255, 255, 255), (0, 0, 0))))
        self.assertFalse(q.is_flat(sig2))
        self.assertGreater(q.sig_diff(sig, sig2), 0.2)

    def test_the_same_picture_differs_by_nothing(self):
        w, h = 64, 128
        px = halves(w, h, (200, 10, 10), (10, 200, 10))
        a, *_ = q.signature_android_raw(android_raw(w, h, px))
        b, *_ = q.signature_android_raw(android_raw(w, h, px, header=12))
        self.assertEqual(q.sig_diff(a, b), 0.0)

    def test_a_small_change_is_below_the_threshold_and_a_theme_switch_is_above(self):
        w, h = 120, 240
        light = halves(w, h, (250, 250, 250), (240, 240, 240))
        dark = halves(w, h, (20, 20, 20), (30, 30, 30))
        a, *_ = q.signature_android_raw(android_raw(w, h, light))
        b, *_ = q.signature_android_raw(android_raw(w, h, dark))
        self.assertGreater(q.sig_diff(a, b), q.SAME_BELOW)
        near = bytearray(light)
        near[0:4] = b"\x00\x00\x00\xff"          # one pixel of 28800
        c, *_ = q.signature_android_raw(android_raw(w, h, bytes(near)))
        self.assertLess(q.sig_diff(a, c), q.SAME_BELOW)

    def test_a_bad_screencap_layout_is_refused(self):
        with self.assertRaises(ValueError):
            q.signature_android_raw(b"\0" * 40)
        with self.assertRaises(ValueError):
            q.signature_android_raw(struct.pack("<III", 10, 10, 1) + b"\0" * 7)

    def test_bmp_and_raw_give_the_same_signature(self):
        w, h = 40, 80
        px = bytearray(halves(w, h, (255, 0, 0), (0, 0, 255)))
        for x in range(w):                        # a diagonal so row order matters
            px[(x % h * w + x) * 4:(x % h * w + x) * 4 + 3] = b"\x00\xff\x00"
        raw_sig, *_ = q.signature_android_raw(android_raw(w, h, bytes(px)))
        bmp_sig, bw, bh, rgba = q.parse_bmp(bmp32(w, h, bytes(px)))
        self.assertEqual((bw, bh), (w, h))
        self.assertEqual(raw_sig, bmp_sig)
        self.assertEqual(rgba, bytes(px))

    def test_the_png_writer_makes_a_png_that_inflates_to_the_pixels(self):
        w, h = 5, 3
        px = bytes(range(w * h * 4))
        import tempfile
        path = Path(tempfile.mkdtemp(prefix="azqa-test-")) / "out.png"     # a temp folder of its own: nothing is deleted
        q.write_png(path, w, h, px)
        data = path.read_bytes()
        self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
        width, height = struct.unpack(">II", data[16:24])
        self.assertEqual((width, height), (w, h))
        idat = data[data.index(b"IDAT") + 4:data.index(b"IEND") - 8]
        raw = zlib.decompress(idat)
        self.assertEqual(len(raw), h * (1 + w * 4))
        self.assertEqual(raw[1:1 + w * 4], px[:w * 4])


class ReaderTests(unittest.TestCase):
    def test_focus(self):
        dump = ("  mCurrentFocus=Window{4c3a1f2 u0 com.azul.AzWidgets/com.azul.app.AzulActivity}\n"
                "  mFocusedApp=ActivityRecord{1 u0 com.azul.AzWidgets/com.azul.app.AzulActivity t8}\n")
        self.assertEqual(q.parse_focus(dump), "com.azul.AzWidgets/com.azul.app.AzulActivity")
        self.assertEqual(q.parse_focus("  mCurrentFocus=null\n"), "")
        self.assertIn("Launcher", q.parse_focus("mCurrentFocus=Window{ab12 u0 com.android.launcher3/com.android.launcher3.uioverrides.QuickstepLauncher}"))

    def test_ime(self):
        self.assertTrue(q.parse_ime_shown("  mInputShown=true\n"))
        self.assertTrue(q.parse_ime_shown("    isInputViewShown=true\n"))
        self.assertFalse(q.parse_ime_shown("  mInputShown=false\n    isInputViewShown=false\n"))

    def test_uiautomator_bounds(self):
        xml = ('<hierarchy><node index="0" text="" bounds="[0,0][1080,2400]" />'
               '<node index="1" text="Dark" content-desc="" bounds="[500,200][700,300]" />'
               '<node index="2" text="" content-desc="Option A" bounds="[100,1800][300,1900]" /></hierarchy>')
        self.assertEqual(q.parse_bounds(xml), [("Dark", 600, 250), ("Option A", 200, 1850)])

    def test_fatal_lines_belong_to_the_app(self):
        log = ("11-26 06:35:55.1  2424  2456 F libc    : Fatal signal 11 (SIGSEGV), code 1 in tid 2456 (azul), pid 2424 (.azul.AzWidgets)\n"
               "11-26 06:35:56.1  900  900 E AndroidRuntime: FATAL EXCEPTION: main (com.other.app)\n"
               "11-26 06:35:57.1  2424  2456 I RustStdoutStderr: thread 'main' panicked at dll/src/x.rs:1\n"
               "11-26 06:35:58.1  900  900 I Something: ordinary line\n")
        got = q.fatal_lines(log, "com.azul.AzWidgets")
        self.assertEqual(len(got), 2)
        self.assertTrue(any("SIGSEGV" in g for g in got))
        self.assertTrue(any("panicked at" in g for g in got))


class RunRecordTests(unittest.TestCase):
    def test_an_exception_in_a_step_is_that_steps_failure_and_the_run_goes_on(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "android", {"label": "t"})

            def boom(_s):
                raise RuntimeError("no device")

            def fine(s):
                s.check("alive", True)

            run.step("a", "explodes", boom)
            run.step("b", "passes", fine)
            self.assertFalse(run.steps[0].ok)
            self.assertTrue(run.steps[1].ok)
            self.assertIn("no device", run.steps[0].error)
            self.assertTrue((Path(d) / "qa.json").exists())
            self.assertIn("| a | FAIL |", (Path(d) / "qa.md").read_text())

    def test_an_informational_check_does_not_fail_the_step(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "android", {})
            run.step("a", "x", lambda s: (s.check("must", True), s.check("nice", False, required=False)))
            self.assertTrue(run.steps[0].ok)

    def test_an_informational_check_that_failed_shows_in_the_table_of_the_passing_step(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "android", {})
            run.step("a", "x", lambda s: (s.check("must", True), s.check("the page reacts", False, "differs 0.000", required=False), s.note("a note")))
            row = next(l for l in (Path(d) / "qa.md").read_text().splitlines() if l.startswith("| a |"))
            self.assertIn("| PASS |", row)
            self.assertIn("INFO FAILED: the page reacts (differs 0.000); a note", row)

    def test_an_informational_check_that_passed_adds_nothing(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "android", {})
            run.step("a", "x", lambda s: (s.check("nice", True, required=False), s.note("a note")))
            row = next(l for l in (Path(d) / "qa.md").read_text().splitlines() if l.startswith("| a |"))
            self.assertNotIn("INFO FAILED", row)
            self.assertIn("a note", row)


class StartupMetricNoteTests(unittest.TestCase):
    """WP-S's startup fix moves the system's launch metric (Displayed, TotalTime) from the blank window to the first Azul picture: the QA says so
    under every table that shows it and keeps both metrics in the table, so that old and new runs stay comparable."""

    def test_the_note_stands_under_the_render_table_and_both_metrics_stay_in_it(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "android", {"label": "t"})
            run.render_table = [{"requested": "cpu", "ran": "cpu", "device": "software", "displayed": 1304, "first": 1.5,
                                 "median": "n/a", "p95": "n/a", "n": "n/a"}]
            run.write()
            text = (Path(d) / "qa.md").read_text()
        self.assertIn("| Displayed ms | first frame seen s |", text)
        self.assertIn(q.STARTUP_METRIC_NOTE, text)

    def test_the_note_names_the_metric_the_jump_and_what_to_compare_instead(self):
        for words in ("TotalTime", "Displayed", "first Azul picture", "blank window", "jumps by the first-layout time", "not a regression",
                      "first_present", "black frames after the starting window", "both metrics stay in the table"):
            self.assertIn(words, q.STARTUP_METRIC_NOTE)

    def test_the_cold_start_series_has_its_own_section_for_it(self):
        src = Path(q.__file__).read_text(encoding="utf-8")
        self.assertIn('"## How to read the startup numbers", "", STARTUP_METRIC_NOTE', src)
        self.assertIn("system Displayed", src)          # the series keeps the system's number next to the engine's first present
        self.assertIn("first full present of the engine", src)


def bmp_v5(w, h, rgba_rows_top_down, top_down=True):
    """The BMP `sips -s format bmp` writes: 32 bit, BITMAPV5HEADER, BI_BITFIELDS with B,G,R,A byte order, top-down."""
    body = bytearray()
    rows = [rgba_rows_top_down[y * w * 4:(y + 1) * w * 4] for y in range(h)]
    if not top_down:
        rows.reverse()
    for row in rows:
        bgra = bytearray(len(row))
        bgra[0::4], bgra[1::4], bgra[2::4], bgra[3::4] = row[2::4], row[1::4], row[0::4], row[3::4]
        body += bgra
    dib = struct.pack("<IiiHHIIiiII", 124, w, -h if top_down else h, 1, 32, 3, len(body), 2835, 2835, 0, 0)
    dib += struct.pack("<IIII", 0x00FF0000, 0x0000FF00, 0x000000FF, 0xFF000000) + b"\0" * (124 - 40 - 16)
    return b"BM" + struct.pack("<IHHI", 14 + len(dib) + len(body), 0, 0, 14 + len(dib)) + dib + bytes(body)


def bmp24(w, h, rgb_rows_top_down):
    """A 24-bit bottom-up BMP (rows padded to 4 bytes)."""
    stride = (w * 3 + 3) // 4 * 4
    rows = []
    for y in range(h):
        row = bytearray()
        for x in range(w):
            r, g, b = rgb_rows_top_down[(y * w + x) * 3:(y * w + x) * 3 + 3]
            row += bytes((b, g, r))
        rows.append(bytes(row) + b"\0" * (stride - w * 3))
    body = b"".join(reversed(rows))
    dib = struct.pack("<IiiHHIIiiII", 40, w, h, 1, 24, 0, len(body), 2835, 2835, 0, 0)
    return b"BM" + struct.pack("<IHHI", 14 + len(dib) + len(body), 0, 0, 14 + len(dib)) + dib + body


class BmpVariantTests(unittest.TestCase):
    def test_the_sips_bmp_gives_the_same_signature_as_the_raw_frame(self):
        w, h = 40, 80
        px = bytearray(halves(w, h, (250, 10, 10), (10, 10, 250)))
        px[(5 * w + 7) * 4:(5 * w + 7) * 4 + 3] = b"\x00\xff\x00"
        raw_sig, *_ = q.signature_android_raw(android_raw(w, h, bytes(px)))
        for top_down in (True, False):
            sig, bw, bh, rgba = q.parse_bmp(bmp_v5(w, h, bytes(px), top_down))
            self.assertEqual((bw, bh), (w, h))
            self.assertEqual(sig, raw_sig, f"top_down={top_down}")
            self.assertEqual(rgba, bytes(px))

    def test_a_24_bit_bmp_with_padded_rows(self):
        w, h = 5, 4           # 15 bytes a row: padded to 16
        rgb = bytes((x * 40 + y * 3) % 256 for y in range(h) for x in range(w) for _c in range(3))
        sig, bw, bh, rgba = q.parse_bmp(bmp24(w, h, rgb))
        self.assertEqual((bw, bh), (w, h))
        self.assertEqual(rgba[0:3], rgb[0:3])
        self.assertEqual(rgba[(h - 1) * w * 4:(h - 1) * w * 4 + 3], rgb[(h - 1) * w * 3:(h - 1) * w * 3 + 3])
        self.assertEqual(len(sig), q.COLS * q.ROWS * 3)

    def test_png_size_reads_the_header(self):
        import tempfile
        path = Path(tempfile.mkdtemp(prefix="azqa-test-")) / "size.png"     # a temp folder of its own: nothing is deleted
        q.write_png(path, 7, 9, bytes(7 * 9 * 4))
        self.assertEqual(q.png_size(path), (7, 9))


class ModeComparisonTests(unittest.TestCase):
    def test_identical_pictures_do_not_differ_and_the_image_is_dimmed(self):
        w, h = 20, 30
        a = halves(w, h, (200, 100, 50), (10, 20, 30))
        d = q.diff_pixels(a, a, w, h)
        self.assertEqual(d["differing"], 0)
        self.assertIsNone(d["bbox"])
        self.assertEqual(d["image"][0], 200 // 3)

    def test_a_block_of_differing_pixels_is_found_with_its_box_and_painted_red(self):
        w, h = 20, 30
        a = bytearray(solid(w, h, (100, 100, 100)))
        b = bytearray(a)
        for y in range(10, 14):
            for x in range(5, 9):
                b[(y * w + x) * 4:(y * w + x) * 4 + 3] = bytes((100 + 60, 100, 100))
        d = q.diff_pixels(bytes(a), bytes(b), w, h)
        self.assertEqual(d["differing"], 16)
        self.assertEqual(d["bbox"], (5, 10, 8, 13))
        self.assertEqual(d["max_abs"], 60)
        i = (10 * w + 5) * 4
        self.assertEqual(tuple(d["image"][i:i + 3]), (255, 0, 0))
        self.assertAlmostEqual(d["share"], 16 / 600.0)

    def test_anti_aliasing_noise_under_the_tolerance_is_not_a_difference(self):
        w, h = 10, 10
        a = solid(w, h, (100, 100, 100))
        b = solid(w, h, (100 + q.PIXEL_TOLERANCE, 100, 100))
        self.assertEqual(q.diff_pixels(a, b, w, h)["differing"], 0)
        c = solid(w, h, (100 + q.PIXEL_TOLERANCE + 1, 100, 100))
        self.assertEqual(q.diff_pixels(a, c, w, h)["differing"], 100)

    def test_the_backend_line(self):
        log = ("11-26 06:57:07.1  2528  2528 I RustStdoutStderr: [render] backend=cpu requested=gpu device=software\n"
               "other line\n")
        self.assertEqual(q.backend_ran(log), ("cpu", "gpu", "software"))
        self.assertEqual(q.backend_ran("[render] backend=gpu requested=auto device=Adreno (TM) 640"), ("gpu", "auto", "Adreno (TM) 640"))
        self.assertEqual(q.backend_ran("nothing here"), ("unknown", None, None))
        # the last line wins (a window recreated with another renderer)
        two = "[render] backend=gpu requested=gpu\n[render] backend=cpu requested=gpu\n"
        self.assertEqual(q.backend_ran(two)[0], "cpu")

    def test_frame_time_statistics(self):
        self.assertEqual(q.percentile([1, 2, 3, 4, 5], 50), 3)
        self.assertEqual(q.percentile([], 50), None)
        ns = [1_000_000_000 + i * 16_666_667 for i in range(10)] + [0, 9223372036854775807]
        iv = q.frame_intervals_ms(ns)
        self.assertEqual(len(iv), 9)
        self.assertAlmostEqual(q.percentile(iv, 50), 16.666667, places=3)
        text = "16666666\n1000000000 1010000000 1012000000\n1016000000 1026000000 1028000000\n0 9223372036854775807 0\n"
        refresh, times = q.parse_sf_latency(text)
        self.assertAlmostEqual(refresh, 16.666666)
        self.assertEqual(times, [1010000000, 1026000000, 9223372036854775807])
        self.assertEqual(q.frame_intervals_ms(times), [16.0])

    def test_displayed_time(self):
        log = "11-26 06:35:55.238 521 543 I ActivityTaskManager: Displayed com.azul.AzWidgets/com.azul.app.AzulActivity for user 0: +2s383ms"
        # the real line has `for user 0:` between: the reader takes the +NsNms after the last colon-plus
        self.assertEqual(q.displayed_ms(log, "com.azul.AzWidgets"), 2383)
        self.assertEqual(q.displayed_ms("Displayed com.azul.AzWidgets/.A: +850ms", "com.azul.AzWidgets"), 850)
        self.assertIsNone(q.displayed_ms("nothing", "com.azul.AzWidgets"))

    def test_a_gpu_request_that_ran_the_cpu_is_a_finding_that_fails_once_a_gpu_path_is_expected(self):
        import tempfile
        w, h = 12, 12
        px = solid(w, h, (90, 90, 90))
        res = {m: {"ran": "cpu", "requested": None, "device": None, "rgba": px, "dims": (w, h), "first_frame_s": 1.0, "displayed_ms": 1200,
                   "frames": {"median": 16.7, "p95": 33.3, "n": 40}} for m in ("cpu", "gpu", "auto")}
        for expect, ok in ((False, True), (True, False)):
            with tempfile.TemporaryDirectory() as d:
                run = q.Run(d, "android", {})
                run.step("modes", "x", lambda s: q.report_modes(run, s, res, expect, "android"))
                self.assertEqual(run.steps[0].ok, ok, f"expect_gpu={expect}")
                finding = [c for c in run.steps[0].checks if "GL renderer ran" in c["what"]]
                self.assertTrue(finding and not finding[0]["ok"])      # the finding is there in both cases
                self.assertIn("render_modes", run.meta)

    def test_auto_on_a_software_gl_runs_the_cpu_renderer_by_design(self):
        """The rule agreed for the GPU work: gpu FORCES GL (software GL included), auto takes GL only on a hardware GPU."""
        import tempfile
        w, h = 12, 12
        px = solid(w, h, (90, 90, 90))

        def row(ran, device):
            return {"ran": ran, "requested": None, "device": device, "rgba": px, "dims": (w, h), "first_frame_s": 1.0,
                    "displayed_ms": 1200, "frames": None}

        def verdict(res, hardware=False, expect_gpu=False):
            with tempfile.TemporaryDirectory() as d:
                run = q.Run(d, "android", {})
                run.step("modes", "x", lambda s: q.report_modes(run, s, res, expect_gpu, "android", hardware=hardware))
                return run.steps[0]

        # CI emulator, software GL: cpu -> cpu, gpu -> gpu (forced), auto -> cpu (by design): all pass
        ok = verdict({"cpu": row("cpu", "cpu raster"), "gpu": row("gpu", "Android Emulator OpenGL ES (SwiftShader)"),
                      "auto": row("cpu", "cpu raster")}, expect_gpu=True)
        self.assertTrue(ok.ok, [c for c in ok.checks if not c["ok"]])
        # auto that took the GL path on a software renderer is a failure, whatever --expect-gpu says
        bad = verdict({"cpu": row("cpu", None), "gpu": row("gpu", "SwiftShader"), "auto": row("gpu", "SwiftShader")})
        self.assertFalse(bad.ok)
        self.assertTrue(any("by design" in c["what"] and not c["ok"] for c in bad.checks))
        # a real phone (--hardware): auto must run GL when GPU is expected
        phone = verdict({"cpu": row("cpu", None), "gpu": row("gpu", "Adreno (TM) 640"), "auto": row("cpu", "cpu raster")}, hardware=True, expect_gpu=True)
        self.assertFalse(phone.ok)
        self.assertTrue(any("hardware GPU" in c["what"] for c in phone.checks))
        self.assertTrue(q.device_is_software("ANGLE (Apple, Apple Software Renderer)") and q.device_is_software("llvmpipe (LLVM 15)"))
        self.assertFalse(q.device_is_software("Mali-G78") or q.device_is_software(None))

    def test_a_gpu_request_waits_long_for_its_first_frame(self):
        # the first GL frame on a software renderer compiles every shader: two minutes are normal there, not a missing picture
        self.assertEqual(q.first_frame_timeout_for("gpu", 45), 240)
        self.assertEqual(q.first_frame_timeout_for("gpu", 300), 300)       # a longer wish stays
        self.assertEqual(q.first_frame_timeout_for("cpu", 45), 45)
        self.assertEqual(q.first_frame_timeout_for("auto", 45), 45)


class GpuConsoleTests(unittest.TestCase):
    """What the GPU path of the iOS shell writes to a console and the harness reads. The words are pinned on the Rust side
    (shell2/common/frame_stats_test.rs, gpu_select_test.rs, ios_gpu_invariants.rs); these are the same lines with the engine's log
    prefix (`[   <us>us][<level>][Rendering] `)."""

    FALLBACK = (
        "[  412031us][Warn][Rendering] [render] gpu unavailable at surface: injected by AZ_GPU_FAIL; drawing on the CPU\n"
        "[  412044us][Info][Rendering] [render] backend=cpu requested=gpu device=software\n")
    SWIPE = (
        "[ 9812031us][Info][Rendering] [render] frames n=64 over_ms=1008 interval_ms median=16.0 p95=16.0 max=16.0 draw_ms median=4.1 p95=4.1\n"
        "[10820113us][Info][Rendering] [render] frames n=60 over_ms=1003 interval_ms median=16.7 p95=33.4 max=50.1 draw_ms median=5.0 p95=9.8\n"
        "[11830650us][Info][Rendering] [render] frames n=58 over_ms=1002 interval_ms median=17.2 p95=21.0 max=33.4 draw_ms median=4.4 p95=7.9\n")

    def test_a_fallback_names_its_stage_and_the_contract_line_follows_it(self):
        self.assertEqual(q.gpu_fallbacks(self.FALLBACK), [("surface", "injected by AZ_GPU_FAIL")])
        self.assertEqual(q.backend_ran(self.FALLBACK), ("cpu", "gpu", "software"))
        self.assertEqual(q.gpu_fallbacks("[render] backend=gpu requested=gpu device=Apple Software Renderer\n"), [])
        self.assertEqual(q.gpu_fallbacks("nothing"), [])

    def test_the_stage_a_failure_spec_asks_for_is_the_stage_the_fallback_names(self):
        for spec, stage in (("library", "library"), ("make_current", "make_current"), ("probe", "probe"), ("surface:1", "surface"),
                            ("Shaders", "shaders"), ("make-current", "make_current"),
                            # a frame that cannot go out is a lost context; the second loss without a frame ends the GPU path at `lost`
                            ("frame", "lost"), ("lost", "lost"), ("lost:2", "lost")):
            self.assertEqual(q.gpu_fail_stage(spec), stage, spec)

    def test_a_swipe_is_the_median_of_the_medians_the_worst_p95_and_all_its_frames(self):
        lines = q.swipe_windows(self.SWIPE)
        self.assertEqual(len(lines), 3)
        got = q.summarize_frames(lines)
        self.assertEqual((got["median"], got["p95"], got["n"]), (16.7, 33.4, 64 + 60 + 58))
        self.assertEqual((got["draw_median"], got["draw_p95"]), (4.4, 9.8))
        self.assertIsNone(q.summarize_frames([]))

    def test_the_cpu_path_has_no_draw_time_and_the_numbers_still_come(self):
        cpu = "[ 9812031us][Info][Rendering] [render] frames n=20 over_ms=1010 interval_ms median=50.0 p95=60.0 max=60.0\n"
        got = q.summarize_frames(q.swipe_windows(cpu))
        self.assertEqual(got, {"median": 50.0, "p95": 60.0, "n": 20})

    def test_the_tail_of_a_burst_before_the_swipe_is_not_the_swipes(self):
        # the line the first frame of a swipe writes for the burst BEFORE it: under a second (a longer burst was reported at its second)
        tail = "[ 9000000us][Info][Rendering] [render] frames n=20 over_ms=280 interval_ms median=10.0 p95=40.0 max=40.0\n"
        self.assertEqual(q.swipe_windows(tail + self.SWIPE), q.engine_frames(self.SWIPE))
        self.assertEqual(q.swipe_windows(tail), [])
        self.assertEqual(q.swipe_windows("nothing here"), [])

    def test_the_summary_is_what_the_render_backends_table_reads(self):
        import tempfile
        w, h = 12, 12
        px = solid(w, h, (90, 90, 90))
        frames = q.summarize_frames(q.swipe_windows(self.SWIPE))
        res = {"cpu": {"ran": "cpu", "requested": "cpu", "device": "software", "rgba": px, "dims": (w, h), "first_frame_s": 4.0, "displayed_ms": None,
                       "frames": frames},
               "gpu": {"ran": "gpu", "requested": "gpu", "device": "Apple Software Renderer", "rgba": px, "dims": (w, h), "first_frame_s": 70.0,
                       "displayed_ms": None, "frames": frames}}
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "ios", {})
            run.step("modes", "x", lambda s: q.report_modes(run, s, res, True, "ios"))
            row = [r for r in run.render_table if r["requested"] == "gpu"][0]
            self.assertEqual((row["median"], row["p95"], row["n"]), ("16.7", "33.4", 182))
            self.assertTrue(run.steps[0].ok, [c for c in run.steps[0].checks if not c["ok"]])

    def test_a_frame_between_the_stop_and_the_return_is_a_gl_command_in_the_background(self):
        frame = "[render] frames n=9 over_ms=1000 interval_ms median=1.0 p95=2.0 max=3.0"
        clean = ["[Info][Rendering] [iOS GPU] GL commands stopped (Backgrounded)", "(nothing for ten seconds)",
                 "[Info][Rendering] [iOS GPU] GL commands allowed again (Resumed)", frame]
        self.assertEqual(q.gl_in_background(clean), {"stopped": 1, "allowed": 1, "inside": []})
        dirty = [clean[0], frame, "[Warn][Rendering] [iOS GPU] Present failed at frame: render: [...]", clean[2]]
        got = q.gl_in_background(dirty)
        self.assertEqual((got["stopped"], got["allowed"], len(got["inside"])), (1, 1, 2))
        # the app that never saw the background says so: no `stopped` line is a failed check, not a pass
        self.assertEqual(q.gl_in_background([frame]), {"stopped": 0, "allowed": 0, "inside": []})
        # frames before the stop belong to the foreground
        self.assertEqual(q.gl_in_background([frame, clean[0]])["inside"], [])
        # a stay that is not over yet counts what it has
        self.assertEqual(len(q.gl_in_background([clean[0], frame])["inside"]), 1)

    def test_the_memory_warning_line(self):
        self.assertTrue(q.MEMORY_RELEASED.search("[Info][Rendering] [iOS GPU] memory pressure: the renderer's caches are released"))
        self.assertFalse(q.MEMORY_RELEASED.search("[iOS GPU] frame 1179x2556: 10 draw calls, 4000 us"))

    def test_find_key_finds_the_first_value_anywhere_in_an_answer(self):
        answer = {"status": "ok", "data": {"window": {"dpi": 288.0, "size": [{"logical_width": 393.0}]}}}
        self.assertEqual(q.find_key(answer, "dpi"), 288.0)
        self.assertEqual(q.find_key(answer, "logical_width"), 393.0)
        self.assertIsNone(q.find_key(answer, "nope"))
        self.assertIsNone(q.find_key(None, "dpi"))


class EngineContractTests(unittest.TestCase):
    """The harness reads words the engine writes. The words are in the engine's source: when one side changes without the other,
    this fails (the Rust side pins the same words in its own tests)."""

    ROOT = Path(__file__).resolve().parents[2] / "dll" / "src" / "desktop" / "shell2"

    def source(self, relative):
        return (self.ROOT / relative).read_text(encoding="utf-8")

    def test_the_frames_line_the_harness_parses_is_the_one_the_engine_formats(self):
        text = self.source("common/frame_stats.rs")
        self.assertIn('"[render] frames n={frames} over_ms={} interval_ms median={} p95={} max={}"', text)
        self.assertIn('" draw_ms median={} p95={}"', text)
        # and the parser takes a line made the same way
        self.assertEqual(len(q.engine_frames("[render] frames n=3 over_ms=40 interval_ms median=1.0 p95=2.0 max=3.0")), 1)

    def test_the_contract_and_fallback_lines_the_harness_parses_are_the_ones_the_engine_formats(self):
        text = self.source("common/gpu_select.rs")
        self.assertIn('"[render] backend={backend} requested={} device={device}"', text)
        self.assertIn('"[render] gpu unavailable at {}: {}; drawing on the CPU"', text)

    def test_the_lines_that_prove_no_gl_in_the_background_are_the_ones_the_shell_writes(self):
        text = self.source("ios/gpu.rs")
        for needle in ("[iOS GPU] GL commands stopped (", "[iOS GPU] GL commands allowed again (",
                       "[iOS GPU] memory pressure: the renderer's caches are released"):
            self.assertIn(needle, text)
        self.assertTrue(q.GL_STOPPED.search("[iOS GPU] GL commands stopped (Backgrounded)"))
        self.assertTrue(q.GL_ALLOWED.search("[iOS GPU] GL commands allowed again (Resumed)"))

    def test_every_stage_the_failure_step_injects_is_a_stage_the_engine_knows(self):
        text = self.source("common/gpu_select.rs")
        for spec in ("library", "functions", "context", "make_current", "surface", "probe", "renderer", "document", "shaders", "frame", "lost"):
            self.assertIn(f'"{spec}"', text, spec)


class FakeIOS(q.IOS):
    """The iOS device of mobile_qa.py with nothing behind it: the steps run for real, the Simulator is a script. Its console is
    what an engine with (or without) the GPU path and its failure hooks writes, so the step functions of `ios_scenarios` are
    tested as they are: the checks they make, the launches they make, the words they read."""

    late = ()               # failure specs whose fallback line comes only after a few polls of the console (lost:2: two first frames later)
    never = ()              # failure specs that never fall back (the GPU path runs on)
    hooks = True            # the engine honours AZ_GPU_FAIL (a mobile-e2e build)
    gpu = True              # the engine has the GPU path at all
    gl_lines = True         # the engine writes the GL stop / allow lines around a stay in the background
    frame_in_background = False   # ... and a frame line between them (a GL command in the background)
    swipe = ("[render] frames n=60 over_ms=1003 interval_ms median=16.7 p95=33.4 max=50.1 draw_ms median=5.0 p95=9.8",
             "[render] frames n=58 over_ms=1002 interval_ms median=17.2 p95=21.0 max=33.4 draw_ms median=4.4 p95=7.9")

    def __init__(self, *a, **k):
        super().__init__(*a, **k)
        self.running = False
        self.launches = []
        self.pending = []       # lines the engine writes after the next few polls of its console
        self.polls = 0
        w, h = 40, 80
        top, bottom = (250, 250, 250, 255), (30, 60, 90, 255)
        app = bytes(top) * (w * (h // 2)) + bytes(bottom) * (w * (h - h // 2))
        home = bytes((200, 40, 40, 255)) * (w * (h // 2)) + bytes((40, 40, 200, 255)) * (w * (h - h // 2))
        other = bytes((20, 160, 20, 255)) * (w * h)
        sig = lambda px: q.signature_rgba(px, w, h)
        self.sigs = {"home": sig(home), "app": sig(app), "other": sig(other)}
        self.dims = (w, h)

    # -- the Simulator: nothing runs
    def x(self, *cmd, timeout=120, env=None):
        return 0, "", ""

    def simctl(self, *args, timeout=120, env=None):
        if args[:1] == ("list",):
            return 0, json.dumps({"devices": {"com.apple.CoreSimulator.SimRuntime.iOS-26-2": [{"udid": self.udid, "name": "azul-qa"}]}}), ""
        return 0, "", ""

    def to_file(self, log_name, *cmd, timeout=600):
        return 0, ""

    def fire(self, *args, wait=25):
        return ""

    def pid(self):
        return "4242" if self.running else ""

    def crash_reports(self, since_stamp=None):
        return []

    def settle(self, seconds=2.0):
        pass

    def wait_for_front(self, timeout=45):
        return 1.0

    def wait_for_console(self, done, timeout, every=1.0):
        """The scripted Simulator: a poll of the console is a step of the script (the pending lines arrive at the third), no clock."""
        for _ in range(int(timeout / every) + 1):
            if done(self.process_console()):
                return 0.0
            self.polls += 1
            if self.polls == 3 and self.pending:
                self.append_to_process_console(*self.pending)
                self.pending = []
        return None

    def rss_mb(self):
        return 250.0

    def capture(self, name, keep=True):
        key = "home" if name.startswith("home") else ("other" if "other-app" in name else "app")
        fname = ""
        if keep:
            self.shot_count += 1
            fname = f"{self.shot_count:02d}-{name}.png"
        return self.sigs[key], self.dims[0], self.dims[1], fname

    def last_rgba_full(self):
        w, h = 12, 12
        return bytes((90, 90, 90, 255)) * (w * h), w, h

    def gui_keystroke(self, char_code):
        return False, "the Simulator GUI steps are off"

    def gui_menu(self, menu, item):
        return False, "the Simulator GUI steps are off"

    # -- the debug server and the engine's lines
    def server_up(self, port, seconds=8):
        return {"data": {"window": {"dpi": 288.0, "logical_width": 402.0, "logical_height": 874.0}}}

    def swipe_frame_stats(self, port, state, seconds=4.0):
        return q.summarize_frames(q.swipe_windows("\n".join(self.swipe))), 90, seconds

    def idle_windows(self, seconds=4.0):
        return []

    def console_for(self, env):
        mode = env.get("AZ_BACKEND", "")
        spec = env.get("AZ_GPU_FAIL")
        lines = ["[iOS] application:didFinishLaunching: ok"]
        if mode in ("gpu", "auto") and self.gpu:
            if spec and self.hooks and spec in self.never:
                lines += ["[render] backend=gpu requested=gpu device=Apple Software Renderer",
                          "[iOS GPU] first frame 1206x2622: 41 draw calls, drawn in 900 ms, 9000 ms after the GPU path began"]
            elif spec and self.hooks and spec in self.late:
                lines += ["[render] backend=gpu requested=gpu device=Apple Software Renderer",
                          "[iOS GPU] first frame 1206x2622: 41 draw calls, drawn in 900 ms, 9000 ms after the GPU path began"]
                self.pending = [f"[render] gpu unavailable at {q.gpu_fail_stage(spec)}: injected by AZ_GPU_FAIL; drawing on the CPU",
                                f"[render] backend=cpu requested={mode} device=software"]
                self.polls = 0
            elif spec and self.hooks:
                lines += [f"[render] gpu unavailable at {q.gpu_fail_stage(spec)}: injected by AZ_GPU_FAIL; drawing on the CPU",
                          f"[render] backend=cpu requested={mode} device=software"]
            elif mode == "auto":
                lines += ["[render] gpu unavailable at probe: auto takes only a hardware renderer; drawing on the CPU",
                          "[render] backend=cpu requested=auto device=software"]
            else:
                lines += ["[render] backend=gpu requested=gpu device=Apple Software Renderer",
                          "[iOS GPU] first frame 1206x2622: 41 draw calls, drawn in 900 ms, 70000 ms after the GPU path began",
                          *self.swipe]
        else:
            lines.append(f"[render] backend=cpu requested={mode or 'cpu'} device=software")
        return "\n".join(lines) + "\n"

    def launch(self, extra_env=None, cold=True):
        self.launch_count += 1
        env = dict(self.base_env)
        env.update(extra_env or {})
        out_f = self.run.logs_dir / f"console-{self.launch_count}.out.txt"
        err_f = self.run.logs_dir / f"console-{self.launch_count}.err.txt"
        out_f.write_text("", encoding="utf-8")
        if cold:
            self.process_launch = self.launch_count
            self.running = True
            err_f.write_text(self.console_for(env), encoding="utf-8")
        else:
            err_f.write_text("", encoding="utf-8")
            if self.gpu and self.base_env.get("AZ_BACKEND") == "gpu" and self.gl_lines:
                self.append_to_process_console("[iOS GPU] GL commands allowed again (Resumed)")
        self.launches.append((dict(env), cold))
        return {"rc": 0, "pid": "4242", "out": "x: 4242", "err": "", "console": (out_f, err_f)}

    def append_to_process_console(self, *lines):
        path = self.run.logs_dir / f"console-{self.process_launch}.err.txt"
        path.write_text(path.read_text(encoding="utf-8") + "\n".join(lines) + "\n", encoding="utf-8")

    def open_other_app(self, bundle="com.apple.Preferences"):
        if self.gpu and self.base_env.get("AZ_BACKEND") == "gpu" and self.gl_lines:
            self.append_to_process_console("[iOS GPU] GL commands stopped (Backgrounded)")
            if self.frame_in_background:
                self.append_to_process_console("[render] frames n=9 over_ms=1000 interval_ms median=1.0 p95=2.0 max=3.0")
        return ""


class IosScenarioTests(unittest.TestCase):
    """`ios_scenarios` run against a fake Simulator: what the iOS GPU steps check, launch and conclude."""

    def run_steps(self, only, device=None, **opts):
        import argparse
        import tempfile
        from unittest import mock
        args = argparse.Namespace(out="", udid="U", bundle="com.azul.AzWidgets", exe="AzWidgets", app="", label="t", first_frame_timeout=45,
                                  expect_gpu=True, hardware=False, only=only, backend="", expect_hooks=False, debug_port=0)
        for k, v in opts.items():
            setattr(args, k, v)
        holder = {}
        factory = device or FakeIOS

        def make(*a, **k):
            holder["dev"] = factory(*a, **k)
            return holder["dev"]

        with tempfile.TemporaryDirectory() as d, mock.patch.object(q, "IOS", make):
            args.out = d
            run = q.ios_scenarios(args)
            steps = {s.name: s for s in run.steps}
            return steps, holder["dev"], run

    def failed(self, step):
        return [f"{c['what']}: {c['detail']}" for c in step.checks if not c["ok"] and c["required"]] + ([step.error] if step.error else [])

    def test_a_working_gpu_build_passes_the_render_modes_and_every_injected_failure(self):
        steps, dev, run = self.run_steps("03,04", expect_hooks=True, debug_port=8795)
        for name in ("04-render-modes", "04b-gpu-fallback"):
            self.assertTrue(steps[name].ok, (name, self.failed(steps[name])))
        # one cold launch per stage of the failure plan, each with a console file of its own, and the default start again
        injected = [env for env, cold in dev.launches if "AZ_GPU_FAIL" in env]
        self.assertEqual([e["AZ_GPU_FAIL"] for e in injected],
                         ["library", "functions", "context", "make_current", "surface", "probe", "renderer", "document", "shaders", "frame", "lost:2"])
        self.assertIn("11 of 11 failures were injected", " ".join(steps["04b-gpu-fallback"].notes))
        # the frame times of the scripted swipe reach the standing table, with the keys it reads
        row = [r for r in run.render_table if r["requested"] == "gpu"][0]
        self.assertEqual((row["median"], row["p95"], row["n"]), ("16.9", "33.4", 118))
        self.assertEqual(run.meta["rss_mb_gpu"], 250)

    def test_a_gpu_window_that_draws_while_nothing_touches_it_fails_the_idle_check(self):
        class Busy(FakeIOS):
            def idle_windows(self, seconds=4.0):
                return q.swipe_windows(self.swipe[0] + "\n")       # a frames line of a full second, written with nothing touching the app

        steps, _dev, _run = self.run_steps("04", device=Busy, expect_hooks=True, debug_port=8795)
        bad = self.failed(steps["04-render-modes"])
        self.assertTrue(any("AZ_BACKEND=gpu: an idle window draws no frames" in f for f in bad), bad)
        # only the GPU run is required to be idle (the CPU and auto runs say it as information)
        self.assertEqual(len([f for f in bad if "an idle window draws no frames" in f]), 1, bad)

    def test_a_fallback_that_comes_after_a_first_frame_is_waited_for_not_missed(self):
        class Late(FakeIOS):
            late = ("lost:2",)

        steps, _dev, _run = self.run_steps("04", device=Late, expect_hooks=True)
        self.assertTrue(steps["04b-gpu-fallback"].ok, self.failed(steps["04b-gpu-fallback"]))
        self.assertTrue(any("AZ_GPU_FAIL=lost:2: the fallback line names the stage lost" in c["what"] and c["ok"] for c in steps["04b-gpu-fallback"].checks))

    def test_a_gpu_path_that_does_not_fall_back_when_the_failure_is_injected_fails_the_stage(self):
        class Never(FakeIOS):
            never = ("lost:2",)

        steps, _dev, _run = self.run_steps("04", device=Never, expect_hooks=True)
        self.assertFalse(steps["04b-gpu-fallback"].ok)
        bad = self.failed(steps["04b-gpu-fallback"])
        self.assertTrue(any("lost:2" in f and "the fallback line names the stage lost" in f for f in bad), bad)

    def test_a_build_without_the_failure_hook_is_probed_once_and_fails_only_when_the_hook_is_expected(self):
        class NoHook(FakeIOS):
            hooks = False

        steps, dev, _run = self.run_steps("04", device=NoHook)
        self.assertTrue(steps["04b-gpu-fallback"].ok, self.failed(steps["04b-gpu-fallback"]))
        self.assertIn("hook not built in", " ".join(steps["04b-gpu-fallback"].notes))
        self.assertEqual(len([1 for env, _ in dev.launches if "AZ_GPU_FAIL" in env]), 1, "the other ten stages are skipped")
        steps, _dev, _run = self.run_steps("04", device=NoHook, expect_hooks=True)
        self.assertFalse(steps["04b-gpu-fallback"].ok)
        self.assertTrue(any("failure hook" in f for f in self.failed(steps["04b-gpu-fallback"])))

    def test_a_build_with_no_gpu_path_says_so_in_the_failure_step(self):
        class CpuOnly(FakeIOS):
            gpu = False

        steps, dev, _run = self.run_steps("04", device=CpuOnly, expect_gpu=False)
        note = " ".join(steps["04b-gpu-fallback"].notes)
        self.assertIn("without a fallback line", note)
        self.assertEqual(len([1 for env, _ in dev.launches if "AZ_GPU_FAIL" in env]), 1)

    def test_a_gpu_run_requires_the_lines_that_prove_no_gl_command_in_the_background(self):
        steps, dev, _run = self.run_steps("07", backend="gpu")
        self.assertTrue(steps["07-background-10s"].ok, self.failed(steps["07-background-10s"]))
        self.assertTrue(any("GL commands" in c["what"] or "GL command" in c["what"] for c in steps["07-background-10s"].checks))
        # every launch of the run asked for the GPU, and a first frame is waited for as long as a software GL needs
        self.assertTrue(all(env.get("AZ_BACKEND") == "gpu" for env, _cold in dev.launches))

        class Silent(FakeIOS):
            gl_lines = False

        steps, _dev, _run = self.run_steps("07", device=Silent, backend="gpu")
        self.assertFalse(steps["07-background-10s"].ok)
        self.assertTrue(any("stopped its GL commands" in f for f in self.failed(steps["07-background-10s"])))

        class Frames(FakeIOS):
            frame_in_background = True

        steps, _dev, _run = self.run_steps("07", device=Frames, backend="gpu")
        self.assertFalse(steps["07-background-10s"].ok)
        self.assertTrue(any("no GL command between" in f for f in self.failed(steps["07-background-10s"])))

    def test_a_memory_warning_on_the_gpu_is_answered_with_the_renderer_caches_released(self):
        class Warned(FakeIOS):
            released = True

            def gui_menu(self, menu, item):
                if self.released:
                    self.append_to_process_console("[iOS GPU] memory pressure: the renderer's caches are released")
                return True, ""

        steps, _dev, _run = self.run_steps("09", device=Warned, backend="gpu")
        self.assertTrue(steps["09-memory-warning"].ok, self.failed(steps["09-memory-warning"]))

        class Deaf(Warned):
            released = False

        steps, _dev, _run = self.run_steps("09", device=Deaf, backend="gpu")
        self.assertFalse(steps["09-memory-warning"].ok)
        self.assertTrue(any("released the renderer's caches" in f for f in self.failed(steps["09-memory-warning"])))
        # the menu item that could not be pressed (the runner refused osascript) is no failure of the engine
        steps, _dev, _run = self.run_steps("09", backend="gpu")
        self.assertTrue(steps["09-memory-warning"].ok, self.failed(steps["09-memory-warning"]))

    def test_the_default_run_makes_no_gl_check_and_asks_the_app_for_nothing(self):
        steps, dev, _run = self.run_steps("07")
        self.assertTrue(steps["07-background-10s"].ok, self.failed(steps["07-background-10s"]))
        self.assertFalse(any("GL" in c["what"] for c in steps["07-background-10s"].checks))
        self.assertTrue(all("AZ_BACKEND" not in env for env, _cold in dev.launches))

    def test_the_lines_after_a_marker_are_exactly_the_new_lines_of_both_files(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "ios", {})
            dev = q.IOS(run, "U", "b", "e")
            dev.launch_count = dev.process_launch = 3
            out, err = run.logs_dir / "console-3.out.txt", run.logs_dir / "console-3.err.txt"
            out.write_text("o1\no2\n", encoding="utf-8")
            err.write_text("e1\n", encoding="utf-8")
            marker = dev.process_marker()
            self.assertEqual(marker, (2, 1))
            self.assertEqual(dev.process_since(marker), [])
            err.write_text("e1\ne2\ne3\n", encoding="utf-8")        # the process writes on: the FIRST new line must not be lost
            out.write_text("o1\no2\no3\n", encoding="utf-8")
            self.assertEqual(dev.process_since(marker), ["o3", "e2", "e3"])
            self.assertEqual(dev.process_since((0, 0)), ["o1", "o2", "o3", "e1", "e2", "e3"])
            # a console that does not exist yet has nothing
            dev.launch_count = dev.process_launch = 9
            self.assertEqual(dev.process_marker(), (0, 0))
            self.assertEqual(dev.process_since((0, 0)), [])

    def test_a_gpu_lifecycle_run_waits_for_the_first_frame_as_long_as_the_modes_step(self):
        import argparse
        steps, dev, _run = self.run_steps("07", backend="gpu", first_frame_timeout=45)
        self.assertEqual(_run.meta["backend"], "gpu")


class FakeClock:
    """A clock that moves only when somebody sleeps."""

    def __init__(self):
        self.now = 1000.0

    def time(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class FakeTime:
    """The `time` module of mobile_qa.py, with the fake clock for `time()` and `sleep()`."""

    def __init__(self, clock):
        self._clock = clock

    def time(self):
        return self._clock.time()

    def sleep(self, seconds):
        self._clock.sleep(seconds)

    def __getattr__(self, name):
        import time as real
        return getattr(real, name)


class ScriptedScreen(q.IOS):
    """A real IOS (the wait of `wait_for_front` is the code under test) on a scripted screen and a scripted console."""

    def __init__(self, *a, clock, events, page_at, **k):
        super().__init__(*a, **k)
        self.clock, self.events, self.page_at = clock, events, page_at
        self.t_launch = clock.now
        w, h = 40, 80
        # a black window with the status bar on it: the one white row makes it "not flat" to the picture test (the real one: 99.56 %)
        black = bytes((0, 0, 0, 255)) * (w * (h - 1)) + bytes((255, 255, 255, 255)) * w
        page = bytes((250, 250, 250, 255)) * (w * (h // 2)) + bytes((30, 60, 90, 255)) * (w * (h - h // 2))
        home = bytes((200, 40, 40, 255)) * (w * (h // 2)) + bytes((40, 40, 200, 255)) * (w * (h - h // 2))
        self.sigs = {n: q.signature_rgba(px, w, h) for n, px in (("black", black), ("page", page), ("home", home))}
        self.home_sig = self.sigs["home"]
        self.dims = (w, h)

    def alive(self):
        return True

    def process_console(self):
        age = self.clock.now - self.t_launch
        return "".join(line + "\n" for at, line in self.events if at <= age)

    def capture(self, name, keep=True):
        age = self.clock.now - self.t_launch
        return self.sigs["page" if age >= self.page_at else "black"], self.dims[0], self.dims[1], ""


class GpuWaitTests(unittest.TestCase):
    """The wait for the first picture of a GPU start: the first GPU frame comes ten seconds late on a software GL and the black
    window before it must not be taken for the page (the third macOS run took the picture of the GPU window at 3 s: black)."""

    FRAME = "[iOS GPU] first frame 1206x2622: 21 draw calls, drawn in 1285 ms, 9653 ms after the GPU path began"

    def wait(self, backend, events, page_at, timeout=120):
        import tempfile
        from unittest import mock
        clock = FakeClock()
        with tempfile.TemporaryDirectory() as d, mock.patch.object(q, "time", FakeTime(clock)):
            run = q.Run(d, "ios", {})
            dev = ScriptedScreen(run, "U", "b", "e", clock=clock, events=events, page_at=page_at)
            dev.process_backend = backend
            return dev.wait_for_front(timeout=timeout)

    def test_a_gpu_start_waits_for_the_engines_first_frame_not_for_a_non_flat_black_window(self):
        events = [(0.2, "[render] backend=gpu requested=gpu device=Apple Software Renderer"), (9.6, self.FRAME)]
        t = self.wait("gpu", events, page_at=9.7)
        self.assertIsNotNone(t)
        self.assertGreaterEqual(t, 9.6)       # a picture test alone would have said 'a first frame' at the first poll
        self.assertLess(t, 14.0)

    def test_a_cpu_start_is_judged_by_the_picture_alone(self):
        for backend in ("", "cpu"):
            t = self.wait(backend, [(0.1, "[render] backend=cpu requested=cpu device=software")], page_at=0.0)
            self.assertLess(t, 2.0, backend)

    def test_a_fallback_ends_the_wait_for_a_gpu_frame_that_will_never_come(self):
        events = [(0.2, "[render] gpu unavailable at surface: injected by AZ_GPU_FAIL; drawing on the CPU"),
                  (0.25, "[render] backend=cpu requested=gpu device=software")]
        t = self.wait("gpu", events, page_at=2.5)
        self.assertIsNotNone(t)
        self.assertLess(t, 6.0)       # not the two minutes of a first GPU frame: the CPU renderer draws

    def test_auto_on_a_software_gl_is_the_cpu_renderer_at_once(self):
        events = [(0.1, "[render] gpu unavailable at probe: auto does not take the software renderer; drawing on the CPU"),
                  (0.1, "[render] backend=cpu requested=auto device=software")]
        self.assertLess(self.wait("auto", events, page_at=0.5), 4.0)

    def test_a_build_with_no_gpu_path_says_nothing_and_the_picture_decides_after_a_moment(self):
        t = self.wait("gpu", [], page_at=1.0)
        self.assertIsNotNone(t)
        self.assertGreaterEqual(t, q.GPU_SILENCE_SECONDS)
        self.assertLess(t, q.GPU_SILENCE_SECONDS + 6.0)

    def test_a_gpu_path_whose_first_frame_never_comes_is_no_first_frame(self):
        events = [(0.2, "[render] backend=gpu requested=gpu device=Apple Software Renderer")]
        self.assertIsNone(self.wait("gpu", events, page_at=1e9, timeout=60))

    def test_the_console_wait_returns_when_the_line_comes_and_gives_up_at_the_timeout(self):
        import tempfile
        from unittest import mock
        fallback = "[render] gpu unavailable at lost: the context was lost twice without a frame in between; drawing on the CPU"
        clock = FakeClock()
        with tempfile.TemporaryDirectory() as d, mock.patch.object(q, "time", FakeTime(clock)):
            dev = ScriptedScreen(q.Run(d, "ios", {}), "U", "b", "e", clock=clock, events=[(31.0, fallback)], page_at=0.0)
            took = dev.wait_for_console(lambda text: bool(q.gpu_fallbacks(text)), q.GPU_FALLBACK_SECONDS, every=2.0)
            self.assertTrue(31.0 <= took <= 33.0, took)
            dev.events = []
            self.assertIsNone(dev.wait_for_console(lambda text: bool(q.gpu_fallbacks(text)), 10, every=2.0))


LOGCAT_START = """\
11-26 07:41:11.070   517   886 I ActivityTaskManager: START u0 {flg=0x10000000 cmp=com.azul.AzWidgets/com.azul.app.AzulActivity} with LAUNCH_SINGLE_TOP from uid 2000 (BAL_ALLOW_PERMISSION) result code=0
11-26 07:41:11.083   517   546 I ActivityManager: Start proc 2878:com.azul.AzWidgets/u0a141 for next-top-activity {com.azul.AzWidgets/com.azul.app.AzulActivity}
11-26 07:41:11.426  2878  2904 I RustStdoutStderr: [           0us][Info][EventLoop] [Android] android_main entered
11-26 07:41:11.933   517   534 I ActivityTaskManager: Displayed com.azul.AzWidgets/com.azul.app.AzulActivity for user 0: +872ms
11-26 07:41:12.224  2878  2904 I RustStdoutStderr: [      798868us][Info][Rendering] [Android] present full - 2400 of 2400 rows
11-26 07:41:12.342  2878  2904 I RustStdoutStderr: [      916085us][Info][Rendering] [Android] present full - 2400 of 2400 rows
11-26 07:41:20.043   517   576 I ActivityTaskManager: START u0 {flg=0x10000000 cmp=com.azul.AzWidgets/com.azul.app.AzulActivity} with LAUNCH_SINGLE_TOP from uid 2000 (BAL_ALLOW_PERMISSION) result code=0
11-26 07:41:20.055   517   546 I ActivityManager: Start proc 2984:com.azul.AzWidgets/u0a141 for next-top-activity {com.azul.AzWidgets/com.azul.app.AzulActivity}
11-26 07:41:20.378  2984  3010 I RustStdoutStderr: [           0us][Info][EventLoop] [Android] android_main entered
11-26 07:41:20.930   517   534 I ActivityTaskManager: Displayed com.azul.AzWidgets/com.azul.app.AzulActivity for user 0: +1s897ms
11-26 07:41:21.204  2984  3010 I RustStdoutStderr: [      826074us][Info][Rendering] [Android] present full - 2400 of 2400 rows
11-26 07:41:25.000   517   576 I ActivityTaskManager: START u0 {flg=0x10000000 cmp=com.azul.floor/.FloorActivity} with LAUNCH_SINGLE_TOP
11-26 07:41:25.030   517   546 I ActivityManager: Start proc 3999:com.azul.floor/u0a150 for next-top-activity {com.azul.floor/.FloorActivity}
11-26 07:41:25.400   517   534 I ActivityTaskManager: Displayed com.azul.floor/.FloorActivity for user 0: +402ms
"""


class StartTimelineTests(unittest.TestCase):
    def test_a_start_is_followed_from_the_system_to_the_first_picture(self):
        recs = q.start_timelines(LOGCAT_START, "com.azul.AzWidgets")
        self.assertEqual(len(recs), 2)                       # the floor app's start is another package
        self.assertEqual(recs[0], {"proc": 13, "main": 356, "displayed": 872, "present": 1154})
        # the second start: 1 s 897 ms is one second and 897 ms; its engine lines belong to its own process
        self.assertEqual(recs[1], {"proc": 12, "main": 335, "displayed": 1897, "present": 1161})

    def test_the_floor_app_has_no_engine_lines(self):
        recs = q.start_timelines(LOGCAT_START, "com.azul.floor")
        self.assertEqual(recs, [{"proc": 30, "displayed": 402}])

    def test_the_summary_is_a_median_per_mark_and_the_engine_share(self):
        out = q.summarize_timelines([{"proc": 10, "main": 300, "displayed": 800, "present": 1000},
                                     {"proc": 12, "main": 340, "displayed": 900, "present": 1100},
                                     {"proc": 14, "main": 320, "present": 1040}])
        self.assertEqual(out["main"], {"median": 320, "min": 300, "max": 340, "n": 3})
        self.assertEqual(out["displayed"]["n"], 2)
        self.assertEqual(out["main_to_present"]["median"], 720)      # 700, 760, 720
        self.assertEqual(q.summarize_timelines([]), {})


STARTUP_LOG = """\
11-26 09:00:01.000  1  2 I RustStdoutStderr: [startup] mark                    ms
11-26 09:00:01.001  1  2 I RustStdoutStderr: [startup] first_present        612.0
11-26 09:00:01.002  1  2 I RustStdoutStderr: [startup-json] {"first_present_ms": 612.0, "before_library_ms": 310.0, "layout_passes": 2}
11-26 09:00:01.003  1  2 I RustStdoutStderr: [startup-marks] [{"mark": "first_present", "ms": 612.0}]
11-26 09:00:01.004  1  2 I RustStdoutStderr: [startup-json] {broken
11-26 09:00:02.000  1  2 I RustStdoutStderr: [CPU] === layout pass 1: 41.2 ms
11-26 09:00:02.001  1  2 I RustStdoutStderr: AZPAINT_STROKES 0
"""


class StartupLinesTests(unittest.TestCase):
    def test_the_table_the_headline_and_the_marks_are_told_apart(self):
        table, headline, marks = q.startup_lines(STARTUP_LOG)
        self.assertEqual(table, ["[startup] mark                    ms", "[startup] first_present        612.0"])
        self.assertEqual(headline, {"first_present_ms": 612.0, "before_library_ms": 310.0, "layout_passes": 2})     # the broken one is skipped
        self.assertEqual(marks, [{"mark": "first_present", "ms": 612.0}])

    def test_a_log_without_a_timeline_gives_nothing(self):
        self.assertEqual(q.startup_lines("11-26 09:00:01.000  1  2 I RustStdoutStderr: hello"), ([], None, None))

    def test_the_cpu_profile_keeps_its_tables_and_the_startup_lines_in_order(self):
        self.assertEqual(q.cpu_profile_lines(STARTUP_LOG)[-1], "[CPU] === layout pass 1: 41.2 ms")
        self.assertEqual(len(q.cpu_profile_lines(STARTUP_LOG)), 3)        # two [startup] table lines and the [CPU] one; the json and marks lines are other tags

    def test_the_median_start_is_the_one_in_the_middle_of_the_first_presents(self):
        starts = [STARTUP_LOG, STARTUP_LOG.replace("612.0", "700.0"), STARTUP_LOG.replace("612.0", "650.0"), "no timeline here"]
        self.assertEqual(q.median_start(starts), 2)           # 612, 650, 700 -> 650 is the start number 2
        self.assertIsNone(q.median_start(["nothing"]))


class PermissionDialogTests(unittest.TestCase):
    APP = "com.azul.AzMeet"
    CLEAN = ('<hierarchy><node package="com.azul.AzMeet" class="android.widget.Button" text="Mute" resource-id="" bounds="[0,0][10,10]"/></hierarchy>')
    DIALOG = ('<hierarchy><node package="com.google.android.permissioncontroller" class="android.widget.Button" text="While using the app" '
              'resource-id="com.android.permissioncontroller:id/permission_allow_foreground_only_button" bounds="[0,0][10,10]"/></hierarchy>')

    def test_a_clean_screen_has_no_dialog(self):
        self.assertIsNone(q.detect_permission_dialog("  mCurrentFocus=Window{1 u0 com.azul.AzMeet/com.azul.app.AzulActivity}", self.CLEAN, self.APP))

    def test_the_permission_controller_in_front_is_a_dialog(self):
        focus = "  mCurrentFocus=Window{9 u0 com.google.android.permissioncontroller/com.android.permissioncontroller.permission.ui.GrantPermissionsActivity}"
        self.assertIn("focused window", q.detect_permission_dialog(focus, "", self.APP))

    def test_its_buttons_in_the_dump_are_a_dialog_even_when_the_focus_line_is_missing(self):
        self.assertIn("permission controller", q.detect_permission_dialog("", self.DIALOG, self.APP))

    def test_an_allow_button_of_another_package_is_a_dialog_but_the_apps_own_is_not(self):
        other = '<node package="com.android.systemui" class="android.widget.Button" text="Allow" resource-id="" />'
        own = '<node package="com.azul.AzMeet" class="android.widget.Button" text="Allow" resource-id="" />'
        self.assertIn("allow", q.detect_permission_dialog("", other, self.APP))          # the text is compared in lower case
        self.assertIsNone(q.detect_permission_dialog("", own, self.APP))

    def test_tccd_prompt_lines_of_the_app_are_found(self):
        log = ("2026-11-28 01:00:00 tccd: AUTHREQ_PROMPTING: msgID=1.2, service=kTCCServiceCamera, subject=com.azul.AzMeet\n"
               "2026-11-28 01:00:01 tccd: AUTHREQ_PROMPTING: msgID=1.3, service=kTCCServiceMicrophone, subject=com.other.app\n"
               "2026-11-28 01:00:02 tccd: something else\n")
        self.assertEqual(len(q.ios_permission_prompts(log, "com.azul.AzMeet")), 1)
        self.assertEqual(len(q.ios_permission_prompts(log)), 2)
        self.assertEqual(q.ios_permission_prompts("", "x"), [])


class PickTargetTests(unittest.TestCase):
    # AzWidgets' real dump: the label above the field and the field carry the same name
    DUMP = ("<hierarchy>"
            '<node index="0" text="" class="android.widget.TextView" content-desc="TextInput" clickable="false" focusable="false" bounds="[110,813][970,850]">'
            '<node index="0" text="" class="android.widget.TextView" content-desc="TextInput" clickable="false" focusable="false" bounds="[0,0][0,0]" /></node>'
            '<node index="1" text="" class="android.widget.EditText" content-desc="TextInput" clickable="false" focusable="true" bounds="[118,871][962,986]">'
            "</node>"
            '<node index="2" text="" class="android.widget.RadioButton" content-desc="Dark" clickable="true" focusable="true" bounds="[519,251][588,291]" />'
            '<node index="3" text="" class="android.widget.TextView" content-desc="Dark" clickable="false" focusable="false" bounds="[519,251][588,291]" />'
            "</hierarchy>")

    def test_the_field_is_picked_before_the_label_with_the_same_name(self):
        self.assertEqual(q.pick_target(self.DUMP, "TextInput"), (540, 928))

    def test_an_interactive_node_is_picked_before_a_plain_one(self):
        self.assertEqual(q.pick_target(self.DUMP, "Dark"), (553, 271))

    def test_a_name_that_is_not_there_or_has_no_box_is_none(self):
        self.assertIsNone(q.pick_target(self.DUMP, "Nothing"))
        self.assertIsNone(q.pick_target('<node content-desc="Zero" bounds="[0,0][0,0]" />', "Zero"))


class CheckedTests(unittest.TestCase):
    XML = ('''<hierarchy><node index="2" text="" class="android.widget.RadioButton" content-desc="Dark" checkable="true" checked="true" clickable="true" bounds="[519,251][588,291]">'''
           '''<node index="0" text="" class="android.widget.TextView" content-desc="Dark" checkable="false" checked="false" bounds="[519,251][588,291]" />'''
           '''<node index="1" text="" class="android.widget.RadioButton" content-desc="System" checkable="true" checked="false" bounds="[1,2][3,4]" /></hierarchy>''')

    def test_the_checkable_node_of_that_name_tells_if_it_is_checked(self):
        self.assertTrue(q.node_checked(self.XML, "Dark"))
        self.assertFalse(q.node_checked(self.XML, "System"))

    def test_a_name_that_is_not_checkable_or_not_there_is_none(self):
        self.assertIsNone(q.node_checked(self.XML, "Nothing"))
        self.assertIsNone(q.node_checked('<node content-desc="Label" checkable="false" checked="false" />', "Label"))


class GpuFrameWaitTests(unittest.TestCase):
    CONTRACT = "[       400us][Info][Rendering] [render] backend=gpu requested=gpu device=Apple Software Renderer"
    FIRST = "[  9685704us][Info][Rendering] [iOS GPU] first frame 1206x2622: 21 draw calls, drawn in 1285 ms, 9653 ms after the GPU path began"
    FRAMES = "[ 13049292us][Info][Rendering] [render] frames n=10 over_ms=1087 interval_ms median=110.3 p95=229.6 max=229.6 draw_ms median=99.2 p95=884.6"

    def test_the_first_frame_line_of_either_phone_or_a_frames_line_says_a_frame_went_out(self):
        self.assertTrue(q.gpu_frame_presented(self.CONTRACT + "\n" + self.FIRST))
        self.assertTrue(q.gpu_frame_presented(self.FRAMES))
        self.assertTrue(q.gpu_frame_presented("I RustStdoutStderr: [Android GPU] first frame 1080x2400: 20 draw calls"))
        # the shared GPU code's own line (common/gles_gpu.rs), the one an Android GPU run writes
        self.assertTrue(q.gpu_frame_presented("I RustStdoutStderr: [ 5123us][Info][Rendering] [render] first GPU frame: 1285.4 ms (WebRender compiles its programs in it)"))
        self.assertFalse(q.gpu_frame_presented("[render] drawing the first frame at 1080x2400 px: WebRender compiles the programs it needs in it"))
        self.assertFalse(q.gpu_frame_presented(self.CONTRACT))
        self.assertFalse(q.gpu_frame_presented(""))

    def test_the_wait_ends_at_the_first_frame_line(self):
        logs = iter([self.CONTRACT, self.CONTRACT, self.CONTRACT + "\n" + self.FIRST])
        clock = iter(range(0, 100))
        waited = q.wait_for_gpu_frame(lambda: next(logs), 120, sleep=lambda _s: None, clock=lambda: next(clock))
        self.assertIsNotNone(waited)
        self.assertGreater(waited, 0)

    def test_a_request_that_fell_back_to_the_cpu_is_not_waited_for(self):
        fell_back = "[render] gpu unavailable at probe: x; drawing on the CPU\n[render] backend=cpu requested=gpu device=software"
        self.assertEqual(q.wait_for_gpu_frame(lambda: fell_back, 120, sleep=lambda _s: None), 0.0)

    def test_a_build_without_a_gpu_path_is_not_waited_for(self):
        # the Android CPU present path writing its frames: nothing to wait for
        cpu_frames = "I RustStdoutStderr: [      900000us][Info][Rendering] [Android] present full - rows 0..2400 of 2400"
        self.assertEqual(q.wait_for_gpu_frame(lambda: cpu_frames, 240, sleep=lambda _s: None), 0.0)
        # an engine that names no renderer and says nothing for 20 s
        clock = iter(range(0, 1000))
        self.assertEqual(q.wait_for_gpu_frame(lambda: "[azul] logging enabled", 240, sleep=lambda _s: None, clock=lambda: next(clock)), 0.0)

    def test_an_engine_that_keeps_talking_without_naming_a_renderer_is_waited_for(self):
        count = iter(range(0, 1000))
        clock = iter(range(0, 1000))
        waited = q.wait_for_gpu_frame(lambda: "[azul] line " + "x" * next(count), 30, sleep=lambda _s: None, clock=lambda: next(clock))
        self.assertIsNone(waited)

    def test_the_wait_gives_up_after_the_time_and_says_so(self):
        clock = iter(range(0, 1000))
        self.assertIsNone(q.wait_for_gpu_frame(lambda: self.CONTRACT, 5, sleep=lambda _s: None, clock=lambda: next(clock)))


class FlatTests(unittest.TestCase):
    def sig(self, fill, paint=()):
        """A 40 x 80 signature of one colour with rectangles of another: paint = [(row0, row1, col0, col1, (r, g, b)), ...]."""
        rows = [[fill] * q.COLS for _ in range(q.ROWS)]
        for r0, r1, c0, c1, colour in paint:
            for r in range(r0, r1):
                for c in range(c0, c1):
                    rows[r][c] = colour
        return bytes(v for row in rows for px in row for v in px)

    def test_a_black_window_with_a_clock_is_flat(self):
        clock = [(1, 3, 3, 9, (255, 255, 255)), (1, 3, 30, 38, (255, 255, 255)), (76, 78, 14, 26, (255, 255, 255))]    # the status bar and the home indicator
        self.assertTrue(q.is_flat(self.sig((0, 0, 0), clock)))

    def test_content_between_the_bars_is_not_flat(self):
        self.assertFalse(q.is_flat(self.sig((0, 0, 0), [(20, 30, 4, 36, (240, 240, 240))])))

    def test_a_signature_of_another_size_is_counted_whole(self):
        self.assertTrue(q.is_flat(bytes([9, 9, 9]) * 100))
        self.assertFalse(q.is_flat(bytes([0, 0, 0]) * 50 + bytes([255, 255, 255]) * 50))


class RunFolderTests(unittest.TestCase):
    def test_the_run_folder_is_absolute_even_when_it_was_given_relative(self):
        # `simctl launch --stdout=<path>` is opened by the Simulator's own launchd, whose root is not the runner's folder
        import os
        import tempfile
        old = os.getcwd()
        with tempfile.TemporaryDirectory() as tmp:
            os.chdir(tmp)
            try:
                run = q.Run("demo-out/qa", "ios", {})
                self.assertTrue(run.out.is_absolute() and run.logs_dir.is_absolute() and run.shots_dir.is_absolute())
                self.assertTrue(str(run.logs_dir).endswith("demo-out/qa/logs"))
            finally:
                os.chdir(old)


class TextSizeNoteTests(unittest.TestCase):
    """An informational check that fails (the page does not follow the system text size) must show in qa.md: as a step note, because the step still passes."""

    TEXT = (Path(__file__).resolve().parent / "mobile_qa.py").read_text(encoding="utf-8")

    def test_both_text_size_steps_note_a_page_that_did_not_change(self):
        self.assertEqual(self.TEXT.count("s.note(TEXT_SIZE_IGNORED.format("), 2)
        self.assertIn("THE PAGE DID NOT CHANGE", q.TEXT_SIZE_IGNORED)
        self.assertIn("ignores the system text size", q.TEXT_SIZE_IGNORED)

    def test_the_note_lands_in_the_table_of_a_passing_step(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "ios", {"label": "t"})

            def step(s):
                s.check("the page reacts to the text size", False, "differs 0.000", required=False)
                s.note(q.TEXT_SIZE_IGNORED.format(what="the largest accessibility text size", diff=0.0))
            run.step("06-text-size", "x", step)
            self.assertTrue(run.steps[0].ok)
            self.assertIn("THE PAGE DID NOT CHANGE", (Path(d) / "qa.md").read_text())


class MapsScriptTests(unittest.TestCase):
    """The audit script of AzMaps (mobile_e2e.py s_script_maps) drives the refactored app (WP-E2: the layers key, the style popover, the chips, the search
    field and its keyboard, the pin of a double tap) and still the sidebar app before it."""

    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")
    LOG = """\
11-28 09:10:07.400  3000  3020 I RustStdoutStderr: AZMAPS_VIEW 48.5216 9.0576 14
11-28 09:10:08.500  3000  3020 I RustStdoutStderr: AZMAPS_STYLE satellite
11-28 09:10:09.600  3000  3020 I RustStdoutStderr: AZMAPS_CHIP 0 restaurants cafes
11-28 09:10:10.700  3000  3020 I RustStdoutStderr: AZMAPS_PLACE 3
11-28 09:10:10.800  3000  3020 I RustStdoutStderr: AZMAPS_PANEL open
"""

    def test_the_new_markers_are_read_as_values(self):
        self.assertEqual(q.marker_values(self.LOG, "AZMAPS_STYLE"), ["satellite"])
        self.assertEqual(q.marker_values(self.LOG, "AZMAPS_CHIP"), ["0 restaurants cafes"])
        self.assertEqual(q.marker_values(self.LOG, "AZMAPS_PLACE"), ["3"])
        self.assertEqual(q.marker_values(self.LOG, "AZMAPS_PANEL"), ["open"])

    def test_the_script_presses_the_keys_of_the_refactored_app(self):
        for needle in ("#__azmaps_layers", "#__azmaps_style-1", "#__azmaps_chip-0", "#__azmaps_search", '"AZMAPS_STYLE"', '"AZMAPS_CHIP"', '"AZMAPS_PLACE"', "dev.ime_shown()"):
            self.assertIn(needle, self.TEXT)

    def test_the_map_is_tapped_above_the_sheet_and_a_single_tap_asks_for_the_pin(self):
        self.assertIn("dev.tap(int(w * 0.5), int(h * 0.30))", self.TEXT)
        self.assertIn("a single tap on the visible map drops a pin and opens its place", self.TEXT)

    def test_there_is_no_double_tap_zoom_to_check_in_the_refactored_app(self):
        """WP-E2 (2026-11-28): AzMaps drops a pin on a single tap, so a double tap is two taps (the second closes the card the first opened): the check is gone; only the app before
        the refactor still gets its double tap that drops a pin"""
        self.assertNotIn("a double tap on the map zooms in", self.TEXT)
        self.assertIn("a double tap on the map drops a pin and opens its place", self.TEXT)
        self.assertNotIn("AZMAPS_VIEW before the double tap", self.TEXT)

    def test_the_popover_checks_stay_informational_until_wp_e2_answers_and_do_not_fail_the_step(self):
        text = self.TEXT
        for check in ("the layers key opens something (the picture changes)", "a style pick in the popover changes the map (AZMAPS_STYLE, and the picture)"):
            at = text.index(check)
            self.assertIn("required=False", text[at:at + 400], check)
        # 2 Dec 2026 (main): WP-P's inline popups are on master since 964f022e73, so a layers key that opens nothing is an open question for WP-E2, not a missing popover
        self.assertIn("an open question for WP-E2: WP-P's inline popups are on master", text)
        self.assertNotIn("the popover of a phone is WP-P's", text)

    def test_the_keyboard_step_takes_the_apps_own_field_when_there_is_no_field_named_textinput(self):
        self.assertIn("def first_field_name", self.TEXT)
        self.assertIn('field_name = first_field_name() or "TextInput"', self.TEXT)
        self.assertIn("dev.tap_label(field_name)", self.TEXT)
        self.assertNotIn('dev.tap_label("TextInput")', self.TEXT)

    def test_the_sidebar_app_before_the_refactor_is_still_driven(self):
        self.assertIn("#__azmaps_sidebar-toggle", self.TEXT)
        self.assertIn('"AZMAPS_SIDEBAR"', self.TEXT)

    def test_the_new_keys_come_first_and_decide_which_app_it_is(self):
        self.assertLess(self.TEXT.index('tap_node(s, "#__azmaps_layers")'), self.TEXT.index('for selector in ("#__azmaps_sidebar-toggle"'))


class MarkerTests(unittest.TestCase):
    LOG = """\
11-26 08:10:01.100  3000  3020 I RustStdoutStderr: AZPAINT_STROKES 0
11-26 08:10:05.200  3000  3020 I RustStdoutStderr: [      900000us][Info][Rendering] [Android] present full - 2400 of 2400 rows
11-26 08:10:06.300  3000  3020 I RustStdoutStderr: AZPAINT_STROKES 1
11-26 08:10:07.400  3000  3020 I RustStdoutStderr: AZMAPS_VIEW 48.5216 9.0576 14
11-26 08:10:08.500  3000  3020 I RustStdoutStderr: AZMAPS_SIDEBAR open
11-26 08:10:09.600  3000  3020 I RustStdoutStderr: AZWRITER_READY
11-26 08:10:10.700  3000  3020 I RustStdoutStderr: AZPAINT_STROKES 0
"""

    def test_the_values_come_in_the_order_the_app_printed_them(self):
        self.assertEqual(q.marker_values(self.LOG, "AZPAINT_STROKES"), ["0", "1", "0"])
        self.assertEqual(q.marker_values(self.LOG, "AZMAPS_VIEW"), ["48.5216 9.0576 14"])
        self.assertEqual(q.marker_values(self.LOG, "AZMAPS_SIDEBAR"), ["open"])
        self.assertEqual(q.marker_values(self.LOG, "AZWRITER_READY"), [""])         # a marker without a value
        self.assertEqual(q.marker_values(self.LOG, "AZPAINT_STROKE"), [])           # a longer name is another marker

    def test_since_keeps_only_the_lines_of_this_step(self):
        self.assertEqual(q.marker_values(self.LOG, "AZPAINT_STROKES", since="11-26 08:10:06"), ["1", "0"])
        self.assertEqual(q.marker_values(self.LOG, "AZPAINT_STROKES", since="11-26 08:10:10"), ["0"])


class ImeAndTableTests(unittest.TestCase):
    def test_the_ime_inset_says_whether_the_keyboard_is_up(self):
        shown = "      InsetsSource type=ime frame=[0,1364][1080,2400] visible=true flags= \n"
        hidden = "      InsetsSource type=ime frame=[0,2400][1080,2400] visible=false flags= \n"
        older = "    InsetsSource: mType=ITYPE_IME mFrame=[0,1400][1080,2400] mVisible=true\n"
        self.assertTrue(q.parse_ime_inset(shown))
        self.assertFalse(q.parse_ime_inset(hidden))
        self.assertTrue(q.parse_ime_inset(older))
        self.assertFalse(q.parse_ime_inset(hidden + "  InsetsSource type=statusBars frame=[0,0][1080,128] visible=true\n"))
        self.assertIsNone(q.parse_ime_inset("nothing about the keyboard here\n"))

    def test_the_standing_render_section_is_in_qa_md_and_qa_json(self):
        import tempfile
        w, h = 12, 12
        px = solid(w, h, (90, 90, 90))
        res = {m: {"ran": "cpu", "requested": None, "device": "software", "rgba": px, "dims": (w, h), "first_frame_s": 0.5,
                   "displayed_ms": 944, "frames": {"median": 25.2, "p95": 47.2, "n": 117}} for m in ("cpu", "gpu", "auto")}
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "android", {"label": "t"})
            run.step("modes", "x", lambda s: q.report_modes(run, s, res, False, "android"))
            md = (Path(d) / "qa.md").read_text()
            self.assertIn("## Render backends: requested against ran", md)
            self.assertIn("| gpu | cpu | software | 944 | 0.5 | 25.2 | 47.2 | 117 |", md)
            self.assertIn("cpu against gpu, pixel by pixel", md)
            doc = json.loads((Path(d) / "qa.json").read_text())
            self.assertEqual(len(doc["render"]["table"]), 3)
            self.assertTrue(doc["render"]["cpu_against_gpu"]["ok"])


class ScenarioApplicabilityTests(unittest.TestCase):
    def test_a_test_that_names_other_platforms_is_not_applicable_here(self):
        import mobile_e2e as e
        self.assertTrue(e.not_applicable_here({"name": "x", "only_on": ["linux", "windows", "macos"]}, "android"))
        self.assertFalse(e.not_applicable_here({"name": "x", "only_on": ["linux", "android"]}, "android"))
        self.assertFalse(e.not_applicable_here({"name": "x"}, "android"))
        self.assertFalse(e.not_applicable_here({"name": "x", "only_on": []}, "ios"))
        self.assertFalse(e.not_applicable_here(None, "ios"))


class LayoutOverflowTests(unittest.TestCase):
    def test_nodes_crossing_the_right_edge_are_found_widest_first_without_their_children(self):
        import mobile_e2e as e
        nodes = [
            {"node_id": 0, "tag": "body", "id": None, "classes": [], "rect": {"x": 0.0, "y": 0.0, "width": 411.4, "height": 817.5}},
            {"node_id": 1, "tag": "div", "id": None, "classes": [], "rect": {"x": 42.0, "y": 1970.0, "width": 480.0, "height": 270.0}},
            {"node_id": 2, "tag": "button", "id": "video-overlay", "classes": ["b"], "rect": {"x": 42.0, "y": 2000.0, "width": 480.0, "height": 40.0}},
            {"node_id": 3, "tag": "p", "id": None, "classes": [], "rect": {"x": 85.0, "y": 2094.0, "width": 394.0, "height": 42.0}},
            {"node_id": 4, "tag": "span", "id": None, "classes": [], "rect": None},
            {"node_id": 5, "tag": "div", "id": None, "classes": [], "rect": {"x": 500.0, "y": 10.0, "width": 50.0, "height": 10.0}},   # entirely off to the right: not 'crossing'
        ]
        answer = {"status": "ok", "data": {"type": "all_nodes_layout", "value": {"dom_id": 0, "node_count": 6, "nodes": nodes}}}
        count, top = e.layout_overflow(answer, 411.4)
        self.assertEqual(count, 3)                       # the video box, the button inside it, the paragraph
        self.assertEqual(top[0][:2], ("div", None))      # the widest first
        self.assertTrue(all(t[1] != "video-overlay" for t in top))   # the button starts at the same x inside the box: not listed again
        self.assertEqual(e.layout_overflow({"data": {}}, 411.4), (0, []))

    def test_the_content_of_a_sideways_scroller_that_fits_the_window_is_not_an_overflow(self):
        import mobile_e2e as e
        nodes = [
            {"node_id": 0, "tag": "body", "id": None, "classes": [], "rect": {"x": 0.0, "y": 0.0, "width": 411.4, "height": 900.0}},
            {"node_id": 26, "tag": "div", "id": "__azmaps_chips", "classes": [], "rect": {"x": 12.0, "y": 120.0, "width": 387.4, "height": 52.0}},
            {"node_id": 30, "tag": "button", "id": None, "classes": [], "rect": {"x": 378.5, "y": 122.8, "width": 89.4, "height": 48.0}},
            {"node_id": 31, "tag": "p", "id": None, "classes": [], "rect": {"x": 407.5, "y": 139.8, "width": 47.4, "height": 14.0}},        # starts past the scroller's edge, inside the button
            {"node_id": 40, "tag": "div", "id": "wide-card", "classes": [], "rect": {"x": 20.0, "y": 400.0, "width": 480.0, "height": 100.0}},   # a real overflow, elsewhere
        ]
        answer = {"status": "ok", "data": {"type": "all_nodes_layout", "value": {"nodes": nodes}}}
        scroll = {"status": "ok", "data": {"value": {"scroll_states": [{"node_id": 26, "max_scroll_x": 68.5}]}}}
        count, top = e.layout_overflow(answer, 411.4, scroll)
        self.assertEqual((count, [t[1] for t in top]), (1, ["wide-card"]))
        count, top = e.layout_overflow(answer, 411.4)                      # without the scroll states the old answer: the chip, its text and the card
        self.assertEqual(count, 3)

    def test_a_scroller_as_tall_as_the_page_that_scrolls_sideways_is_the_finding_not_an_excuse(self):
        import mobile_e2e as e
        # 2 Dec 2026: the AzWidgets page scroller (x 0..411, 704 dp tall in a 914 dp window) scrolls sideways by 195 dp: what is inside it that crosses the edge is the overflow
        nodes = [
            {"node_id": 27, "tag": "div", "id": None, "classes": [], "rect": {"x": 0.0, "y": 0.0, "width": 411.4, "height": 704.5}},
            {"node_id": 40, "tag": "div", "id": "dialog", "classes": [], "rect": {"x": 43.0, "y": 100.0, "width": 400.0, "height": 231.0}},
        ]
        answer = {"status": "ok", "data": {"type": "all_nodes_layout", "value": {"nodes": nodes}}}
        scroll = {"status": "ok", "data": {"value": {"scroll_states": [{"node_id": 27, "max_scroll_x": 195.3}]}}}
        self.assertEqual(e.layout_overflow(answer, 411.4, scroll)[0], 0)                        # without a height: the geometric rule alone excuses what starts inside the scroller's box (the old behaviour)
        self.assertEqual(e.layout_overflow(answer, 411.4, scroll, 914.3)[0], 1)                 # with the window's height only a row excuses: the page does not
        row = [dict(nodes[0], rect={"x": 0.0, "y": 0.0, "width": 411.4, "height": 48.0}), nodes[1]]
        row[1] = dict(nodes[1], rect={"x": 43.0, "y": 10.0, "width": 400.0, "height": 30.0})
        answer_row = {"status": "ok", "data": {"type": "all_nodes_layout", "value": {"nodes": row}}}
        self.assertEqual(e.layout_overflow(answer_row, 411.4, scroll, 914.3)[0], 0)             # a 48 dp strip that scrolls sideways does excuse what is inside it


    def test_a_tab_that_stands_past_its_rows_box_is_inside_the_scroller_when_the_dom_says_so(self):
        import mobile_e2e as e
        # 2 Dec 2026, AzWidgets 'wide-ribbon': the tab row (node 771, x 52..359, 28 dp tall, scrolls sideways by 353 dp) holds a tab at x 376..424: past the row's
        # box, so the geometry alone cannot tell it from a page overflow; the DOM (get_html_string) says it is the row's child
        nodes = [
            {"node_id": 0, "tag": "body", "id": None, "classes": [], "rect": {"x": 0.0, "y": 49.0, "width": 411.4, "height": 818.0}},
            {"node_id": 771, "tag": "div", "id": None, "classes": ["__azul-native-ribbon-tab-scroll"], "rect": {"x": 52.0, "y": 6599.0, "width": 307.4, "height": 28.0}},
            {"node_id": 791, "tag": "div", "id": None, "classes": ["__azul-native-ribbon-tab"], "rect": {"x": 376.0, "y": 6601.9, "width": 48.0, "height": 22.0}},
            {"node_id": 792, "tag": "p", "id": None, "classes": [], "rect": {"x": 378.3, "y": 6602.9, "width": 44.3, "height": 20.0}},
            {"node_id": 900, "tag": "button", "id": "next-to-the-row", "classes": [], "rect": {"x": 390.0, "y": 6601.9, "width": 60.0, "height": 22.0}},
        ]
        answer = {"status": "ok", "data": {"type": "all_nodes_layout", "value": {"nodes": nodes}}}
        scroll = {"status": "ok", "data": {"value": {"scroll_states": [{"node_id": 771, "max_scroll_x": 353.2}]}}}
        dom = "\n".join([
            '<body data-az-node-id="0"  style="display: flex;">',
            '    <div data-az-node-id="770"  class="__azul-native-ribbon-tabbar"  style="display: flex;">',
            '        <div data-az-node-id="771"  class="__azul-native-ribbon-tab-scroll"  style="overflow-x: auto;">',
            '            <div data-az-node-id="791"  class="__azul-native-ribbon-tab"  style="display: flex;">',
            '                <p data-az-node-id="792"  style="font-size: 11.5px;">',
            '                    <text data-az-node-id="793"  style="font-size: 11.5px;">',
            '                    </text>',
            '                </p>',
            '            </div>',
            '        </div>',
            '        <button data-az-node-id="900"  id="next-to-the-row"  style="display: block;">',
            '        </button>',
            '    </div>',
            '</body>'])
        html = {"status": "ok", "data": {"type": "html", "value": {"html": dom}}}
        self.assertEqual(e.layout_overflow(answer, 411.4, scroll, 914.3)[0], 3)                         # the geometry alone: the tab, its text and the button (the tab starts at 376, past the row's right edge, 359)
        count, top = e.layout_overflow(answer, 411.4, scroll, 914.3, html)
        self.assertEqual((count, [t[1] for t in top]), (1, ["next-to-the-row"]))                         # with the DOM: what is inside the row is excused, the button next to it is not

    def test_the_parent_of_every_node_comes_from_the_indentation_of_the_dom_dump(self):
        import layout_audit as la
        dom = "\n".join(['<body data-az-node-id="0" style="a: b;">', '    <div data-az-node-id="1"  class="x">', '        <p data-az-node-id="2" >', '            <text data-az-node-id="3"  style="c: d;">',
                         '            </text>', '        </p>', '        <span data-az-node-id="4"></span>', '    </div>', '    <div data-az-node-id="5">', '    </div>', '</body>'])
        parents = la.html_parents({"data": {"value": {"html": dom}}})
        self.assertEqual(parents, {0: None, 1: 0, 2: 1, 3: 2, 4: 1, 5: 0})
        self.assertEqual(la.html_parents(None), {})
        self.assertEqual(la.html_parents({"data": {"value": {}}}), {})


class ExitReasonTests(unittest.TestCase):
    EXIT = """ACTIVITY MANAGER PROCESS EXIT INFO (dumpsys activity exit-info)
  package: com.azul.AzWidgets
    Historical Process Exit for uid=10141
        ApplicationExitInfo #0:
          timestamp=2026-11-26 07:02:04.972 pid=3889 realUid=10141 packageUid=10141 definingUid=10141 user=0
          process=com.azul.AzWidgets reason=4 (APP CRASH(EXCEPTION)) subreason=0 (UNKNOWN) status=0
          importance=100 pss=0.00 rss=0.00 description=crash state=empty trace=null
        ApplicationExitInfo #1:
          timestamp=2026-11-26 07:01:58.140 pid=3791 realUid=10141 packageUid=10141 definingUid=10141 user=0
          process=com.azul.AzWidgets reason=10 (USER REQUESTED) subreason=24 (KILL BACKGROUND) status=0
        ApplicationExitInfo #2:
          timestamp=2026-11-26 07:01:50.767 pid=3095 realUid=10141 packageUid=10141 definingUid=10141 user=0
          process=com.azul.AzWidgets reason=2 (SIGNALED) subreason=0 (UNKNOWN) status=9
"""

    def test_the_exit_reasons_are_read_and_only_crashes_count(self):
        got = q.parse_exit_reasons(self.EXIT)
        self.assertEqual([g[2] for g in got], [4, 10, 2])
        self.assertEqual(got[0][3], "APP CRASH(EXCEPTION)")
        self.assertEqual([g for g in got if g[2] in q.CRASH_EXIT_REASONS], [got[0]])   # a self-kill (SIGNALED) is not a crash

    def test_has_died_is_not_a_fatal_line_but_a_crash_is(self):
        died = "11-26 06:57:07.897 516 1880 I ActivityManager: Process com.azul.AzWidgets (pid 2528) has died: fg  TOP"
        self.assertEqual(q.fatal_lines(died, "com.azul.AzWidgets"), [])
        crash = "11-26 06:57:07.858 2528 2528 E AndroidRuntime: FATAL EXCEPTION: main (com.azul.AzWidgets)"
        self.assertEqual(len(q.fatal_lines(crash, "com.azul.AzWidgets")), 1)

    def test_activity_creations_are_found_in_the_events_buffer(self):
        ev = ("11-26 06:57:55.100   516  1234 I wm_create_activity: [0,12345,8,com.azul.AzWidgets/com.azul.app.AzulActivity,android.intent.action.MAIN,NULL,NULL,268435456]\n"
              "11-26 06:57:56.100   516  1234 I wm_create_activity: [0,12346,9,com.other.app/.Main,android.intent.action.MAIN,NULL,NULL,0]\n"
              "11-26 06:57:57.100   516  1234 I am_proc_start: [0,1,2,3]\n")
        got = q.create_activity_lines(ev, "com.azul.AzWidgets")
        self.assertEqual(len(got), 1)
        self.assertTrue(got[0][:18] >= "11-26 06:57:55")


class GpuPathTests(unittest.TestCase):
    """The reads the GPU path's QA steps make: the fallback line, the stage a failure spec names, the memory dump, the env."""

    def test_the_fallback_line_names_stage_and_cause(self):
        log = ("11-26 09:01:07.1  2528  2528 W RustStdoutStderr: [render] gpu unavailable at surface: eglCreateWindowSurface failed "
               "(EGL_BAD_NATIVE_WINDOW 0x300b); drawing on the CPU\n"
               "11-26 09:01:07.2  2528  2528 I RustStdoutStderr: [render] backend=cpu requested=gpu device=software\n")
        self.assertEqual(q.gpu_fallbacks(log), [("surface", "eglCreateWindowSurface failed (EGL_BAD_NATIVE_WINDOW 0x300b)")])
        # the fallback line carries no backend=, so the contract line is the only one backend_ran reads
        self.assertEqual(q.backend_ran(log), ("cpu", "gpu", "software"))
        self.assertEqual(q.gpu_fallbacks("[render] backend=gpu requested=gpu device=Mali-G78\n"), [])
        two = ("[render] gpu unavailable at renderer: injected by AZ_GPU_FAIL; drawing on the CPU\n"
               "[render] gpu unavailable at lost: the context was lost twice without a frame in between; drawing on the CPU\n")
        self.assertEqual([stage for stage, _ in q.gpu_fallbacks(two)], ["renderer", "lost"])

    def test_a_failure_spec_names_the_stage_the_fallback_will_carry(self):
        for spec, stage in (("library", "library"), ("context", "context"), ("surface", "surface"), ("make_current", "make_current"),
                            ("functions", "functions"), ("probe", "probe"), ("renderer", "renderer"), ("document", "document"),
                            ("shaders", "shaders"), ("renderer:2", "renderer"), ("make-current", "make_current"),
                            # a frame that cannot go out is a lost context; twice in a row it ends the GPU path at `lost`
                            ("frame", "lost"), ("lost:2", "lost"), ("lost", "lost")):
            self.assertEqual(q.gpu_fail_stage(spec), stage, spec)

    def test_the_memory_dump_gives_pss_rss_and_graphics(self):
        dump = ("** MEMINFO in pid 2528 [com.azul.AzWidgets] **\n"
                "                   Pss  Private  Private  SwapPss      Rss     Heap     Heap     Heap\n"
                "                 Total    Dirty    Clean    Dirty    Total     Size    Alloc     Free\n"
                "  Native Heap   104512   104400        0        0   110000   150000   120000    30000\n"
                "     Graphics    38208    38208        0        0    38208\n"
                "        TOTAL PSS:   251332            TOTAL RSS:   310200       TOTAL SWAP PSS:        0\n")
        self.assertEqual(q.parse_meminfo(dump), {"pss_kb": 251332, "rss_kb": 310200, "graphics_kb": 38208})
        self.assertEqual(q.parse_meminfo("nothing"), {"pss_kb": None, "rss_kb": None, "graphics_kb": None})

    def test_the_engine_env_is_one_property_that_keeps_the_steps_own_keys(self):
        self.assertEqual(q.render_env(), "AZ_LOG=info;AZ_DUMP_PRESENT=1")
        self.assertEqual(q.render_env("AZ_BACKEND=gpu"), "AZ_LOG=info;AZ_DUMP_PRESENT=1;AZ_BACKEND=gpu")
        # setprop replaces the whole value: the log keys stay when a failure is added
        self.assertEqual(q.render_env("AZ_BACKEND=gpu;AZ_GPU_FAIL=renderer:2"),
                         "AZ_LOG=info;AZ_DUMP_PRESENT=1;AZ_BACKEND=gpu;AZ_GPU_FAIL=renderer:2")
        self.assertEqual(q.render_env(";"), "AZ_LOG=info;AZ_DUMP_PRESENT=1")

    def test_a_step_that_needs_the_app_is_followed_by_the_after_hook(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            run = q.Run(d, "android", {})
            seen = []
            run.after = lambda s: seen.append(s.name)
            run.step("a-needs", "x", lambda s: None, needs_app=True)
            run.step("b-plain", "x", lambda s: None)
            self.assertEqual(seen, ["a-needs"])


class EngineLinesTests(unittest.TestCase):
    DUMP = "\n".join([
        "11-26 10:00:01.000  100  100 I ActivityManager: Start proc 2492:com.azul.AzWidgets/u0a141",
        "11-26 10:00:02.100  2492  2492 I RustStdoutStderr: [render] backend=gpu requested=gpu device=Mali-G78",
        "11-26 10:00:02.200  2492  2492 I Choreographer: Skipped 3 frames",
        "11-26 10:00:03.300  2492  2530 E RustStdoutStderr: thread 'WRRenderBackend#0' panicked at render_backend.rs:463",
        "11-26 10:00:04.400  2492  2492 W libEGL  : EGL_BAD_SURFACE",
    ])

    def test_only_what_the_renderer_said_is_kept(self):
        kept = q.engine_lines(self.DUMP).splitlines()
        self.assertEqual(len(kept), 3)
        self.assertTrue(all("ActivityManager" not in l and "Choreographer" not in l for l in kept))
        self.assertIn("[render] backend=gpu", kept[0])

    def test_the_last_lines_win_and_long_lines_are_cut(self):
        many = "\n".join(f"11-26 10:00:00.000  1  1 I x: [render] line {i} " + "y" * 500 for i in range(50))
        kept = q.engine_lines(many, limit=10).splitlines()
        self.assertEqual(len(kept), 10)
        self.assertIn("line 49", kept[-1])
        self.assertTrue(all(len(l) <= 300 for l in kept))




class IosPermissionPromptsTests(unittest.TestCase):
    TCC = "2026-11-28 02:10:01.123 Df tccd[88] AUTHREQ_PROMPTING: msgID=1.1, service=kTCCServiceCamera, subject=Sub:{com.azul.AzMeet}\n2026-11-28 02:10:02.000 Df tccd[88] other line\n"

    def test_the_three_values_of_simctl_are_unpacked(self):
        """IOS.simctl returns (rc, stdout, stderr): two names for it raised a ValueError after the seven checks of every cold start"""
        found = q.ios_permission_prompts_of((0, self.TCC, ""), "com.azul.AzMeet")
        self.assertEqual(len(found), 1)
        self.assertIn("AUTHREQ_PROMPTING", found[0])
        self.assertEqual(q.ios_permission_prompts_of((0, self.TCC, ""), "com.azul.AzPaint"), [])

    def test_a_failed_read_finds_nothing_instead_of_guessing(self):
        self.assertEqual(q.ios_permission_prompts_of((1, self.TCC, "no such process"), "com.azul.AzMeet"), [])

    def test_the_step_calls_the_helper_with_the_whole_result(self):
        source = (Path(__file__).resolve().parent / "mobile_qa.py").read_text(encoding="utf-8")
        self.assertIn("ios_permission_prompts_of(dev.simctl(", source)
        self.assertNotIn("rc, tcc = dev.simctl", source)

class FreshAppTests(unittest.TestCase):
    """e2e_job.sh gives every scenario file after the first a fresh process: tab_touch_phone.json before tab_label_frames.json left Pixel 8 selected (46141792219, 46141066963: the label
    scenario's click changed nothing, 0 transitions, equal display lists)"""
    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")
    JOB = (Path(__file__).resolve().parent / "e2e_job.sh").read_text(encoding="utf-8")

    def test_the_switch_reads_the_environment(self):
        import os
        import mobile_e2e as e
        old = os.environ.get("AZ_QA_FRESH_APP")
        try:
            os.environ.pop("AZ_QA_FRESH_APP", None)
            self.assertFalse(e.fresh_app_per_scenario())
            os.environ["AZ_QA_FRESH_APP"] = "0"
            self.assertFalse(e.fresh_app_per_scenario())
            os.environ["AZ_QA_FRESH_APP"] = "1"
            self.assertTrue(e.fresh_app_per_scenario())
        finally:
            if old is None:
                os.environ.pop("AZ_QA_FRESH_APP", None)
            else:
                os.environ["AZ_QA_FRESH_APP"] = old

    def test_the_first_file_keeps_the_session_app_and_the_later_ones_restart_it(self):
        body = self.TEXT[self.TEXT.index("def s_scenario(s, path=path, name=name, i=i):"):self.TEXT.index("tests = json.loads(Path(path).read_text")]
        self.assertIn("if i > 0 and fresh_app_per_scenario():", body)
        self.assertIn("launch_app()", body)
        self.assertIn("srv.ready(args.server_timeout)", body)
        self.assertIn("am force-stop", body)

    def test_the_start_step_and_the_restart_share_one_launch_function(self):
        self.assertIn("def launch_app():", self.TEXT)
        start = self.TEXT[self.TEXT.index("def s_start(s):"):self.TEXT.index("def s_start(s):") + 200]
        self.assertIn("launch_app()", start)

    def test_the_job_turns_it_on_by_default(self):
        self.assertIn('export AZ_QA_FRESH_APP="${AZ_QA_FRESH_APP:-1}"', self.JOB)


class TextSizeHardTests(unittest.TestCase):
    """The text size checks become REQUIRED when AZ_QA_TEXT_SIZE_HARD=1 (the job scripts of a SHA with WP-A11Y's text scale set it); until then they are informational and say so in a note"""
    PLAIN = (Path(__file__).resolve().parent / "mobile_qa.py").read_text(encoding="utf-8")
    E2E = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_the_switch_reads_the_environment(self):
        import os
        old = os.environ.get("AZ_QA_TEXT_SIZE_HARD")
        try:
            os.environ.pop("AZ_QA_TEXT_SIZE_HARD", None)
            self.assertTrue(q.text_size_hard())               # the default since WP-A11Y is on master
            os.environ["AZ_QA_TEXT_SIZE_HARD"] = "0"
            self.assertFalse(q.text_size_hard())
            os.environ["AZ_QA_TEXT_SIZE_HARD"] = "1"
            self.assertTrue(q.text_size_hard())
        finally:
            if old is None:
                os.environ.pop("AZ_QA_TEXT_SIZE_HARD", None)
            else:
                os.environ["AZ_QA_TEXT_SIZE_HARD"] = old

    def test_both_plain_session_checks_follow_the_switch(self):
        self.assertIn('"the page reacts to the font scale", sig_diff(big, base) > SAME_BELOW, f"differs {sig_diff(big, base):.3f}", required=text_size_hard())', self.PLAIN)
        self.assertIn('"the page reacts to the text size", sig_diff(big, base) > SAME_BELOW, f"differs {sig_diff(big, base):.3f}", required=text_size_hard())', self.PLAIN)

    def test_the_e2e_step_asks_the_engine_and_follows_the_switch(self):
        body = self.E2E[self.E2E.index("def s_text_size(s):"):self.E2E.index('run.step("e31-system-text-size"')]
        self.assertIn('srv.op("get_system_accessibility")', body)
        self.assertIn("effective_text_scale", self.E2E)
        self.assertEqual(body.count("required=hard"), 2)
        self.assertIn("settings put system font_scale 2.0", body)
        self.assertIn("settings put system font_scale 1.0", body)          # put back

    def test_the_threshold_is_the_nonlinear_android_14_scale_not_2_0(self):
        import mobile_e2e as e
        self.assertEqual(e.TEXT_SCALE_AT_FONT_SCALE_2, 1.5)        # the WP-A11Y branch reports 1.75 at font scale 2.0
        body = self.E2E[self.E2E.index("def s_text_size(s):"):self.E2E.index('run.step("e31-system-text-size"')]
        self.assertNotIn(">= 1.9", body)
        self.assertEqual(body.count("TEXT_SCALE_AT_FONT_SCALE_2"), 4)      # the wait loop, the two checks, and the audit at font scale 2.0 (only when the engine followed the size)

    def test_the_step_is_an_android_audit_step_like_the_dark_mode_one(self):
        self.assertIn('if args.platform == "android" and args.audit_only:\n        run.step("e31-system-text-size"', self.E2E)


class LiveLanguageTests(unittest.TestCase):
    """e35 with WP-A11Y's live language (E11): the running switch must equal the cold start, English must come back without a restart; both required while the system settings are followed"""
    E2E = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_the_running_switch_the_cold_start_and_the_way_back_are_checked_and_required(self):
        body = self.E2E[self.E2E.index("def s_locale(s):"):self.E2E.index('if args.platform == "android" and args.audit_only:\n        run.step("e35-language-de-and-back"')]
        self.assertIn("locale_running equals locale_cold", body)
        self.assertIn("setting English again while the app runs gives the English words again, without a restart", body)
        self.assertIn('"the words changed with the language (texts of the same nodes differ)"', body)
        self.assertGreaterEqual(body.count("required=q.text_size_hard()"), 3)

    def test_the_restart_in_english_is_only_the_fallback_of_a_language_that_did_not_come_back(self):
        body = self.E2E[self.E2E.index("def s_locale(s):"):self.E2E.index('if args.platform == "android" and args.audit_only:\n        run.step("e35-language-de-and-back"')]
        self.assertLess(body.index("if lb[\"changed\"] == 0:\n            return"), body.index("a cold start back in English"))


class LayersKeyVerdictTests(unittest.TestCase):
    """WP-E2 / main, 2 Dec 2026: the layers key of AzMaps opens nothing with a REAL tap on a phone and opens on the host: A (the tap never reaches the click), B (opens and closes in the same pass),
    C (open in the engine, not painted on the screen)"""
    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")
    WINDOW = (411.4, 914.3)

    def test_an_open_popup_whose_menu_has_a_box_is_ok(self):
        import mobile_e2e as e
        # run 46978704115 (WP-P's ff44dcee30): the overlay's box and the menu node's box, both inside the 411 x 914 dp window
        now = {"popup_count": 1, "popups": [{"rect": {"x": 213.4, "y": 412.3, "width": 198.0, "height": 222.0}}], "menu_box": {"x": 222.4, "y": 421.3, "width": 180.0, "height": 204.0}}
        code, sentence = e.layers_key_verdict(now, dict(now), self.WINDOW)
        self.assertEqual(code, "ok")
        self.assertIn("laid out", sentence)

    def test_an_open_popup_whose_menu_has_no_box_is_candidate_c_the_unlaid_content(self):
        import mobile_e2e as e
        # run 46970788738 (before the fix): popup_count 1, the overlay's box computed, every node of the menu without a rect
        now = {"popup_count": 1, "popups": [{"rect": {"x": 213.4, "y": 412.3, "width": 198.0, "height": 222.0}}], "menu_box": None}
        code, sentence = e.layers_key_verdict(now, dict(now), self.WINDOW)
        self.assertEqual(code, "C")
        self.assertIn("no layout rect", sentence)

    def test_an_open_popup_whose_box_is_outside_the_window_is_a_placement_problem(self):
        import mobile_e2e as e
        now = {"popup_count": 1, "popups": [{"rect": {"x": 500.0, "y": 120.0, "width": 100.0, "height": 160.0}}], "menu_box": {"x": 500.0, "y": 120.0, "width": 100.0, "height": 160.0}}
        self.assertEqual(e.layers_key_verdict(now, dict(now), self.WINDOW)[0], "offscreen")

    def test_open_then_closed_is_b_late_and_never_open_is_a_or_b(self):
        import mobile_e2e as e
        opened, closed = {"popup_count": 1, "popups": [{}], "menu_box": None}, {"popup_count": 0, "popups": [], "menu_box": None}
        self.assertEqual(e.layers_key_verdict(opened, closed, self.WINDOW)[0], "B-late")
        self.assertEqual(e.layers_key_verdict(closed, dict(closed), self.WINDOW)[0], "A/B")
        self.assertEqual(e.layers_key_verdict(closed, opened, self.WINDOW)[0], "late")
        self.assertEqual(e.layers_key_verdict({"error": "timeout"}, closed, self.WINDOW)[0], "?")

    def test_the_maps_script_asks_the_engine_right_after_the_real_tap_before_the_first_settle(self):
        body = self.TEXT[self.TEXT.index("def s_script_maps(s):"):self.TEXT.index("# the app before the refactor: a double tap on the map")]
        self.assertLess(body.index('layers = tap_node(s, "#__azmaps_layers")'), body.index('now = popup_state("right after the real tap")'))
        self.assertLess(body.index('now = popup_state("right after the real tap")'), body.index("dev.settle(2.0)"))
        self.assertLess(body.index("dev.settle(2.0)"), body.index('later = popup_state("2 s after the real tap")'))
        self.assertIn('engine_frame(s, "maps-layers-engine-frame")', body)
        self.assertIn("maps-layers-popups.json", body)
        self.assertIn("maps-layers-nodes-layout.json", body)
        self.assertIn('menu_selector="#__azmaps_layers-menu"', self.TEXT)
        self.assertIn('"the engine has the layers popup open right after a real tap (list_popups popup_count 1)"', body)

    def test_the_maps_script_records_the_focus_and_tries_one_forced_relayout(self):
        body = self.TEXT[self.TEXT.index("def s_script_maps(s):"):self.TEXT.index("# the app before the refactor: a double tap on the map")]
        self.assertLess(body.index('state_before = popup_state("before the tap")'), body.index('layers = tap_node(s, "#__azmaps_layers")'))
        self.assertIn('get_focus_state', self.TEXT[self.TEXT.index("def popup_state("):self.TEXT.index("def find_named(")])
        self.assertLess(body.index('later = popup_state("2 s after the real tap")'), body.index('srv.op("relayout", timeout=30)'))
        self.assertLess(body.index('srv.op("relayout", timeout=30)'), body.index('relaid = popup_state("after one forced relayout")'))
        self.assertIn('"after_relayout": relaid', body)
        self.assertIn('"the engine has the layers popup open right after a real tap (list_popups popup_count 1)"', body)


class FoldedTabContentAuditTests(unittest.TestCase):
    """TABS, 2 Dec 2026: a compact-height window starts with the tab content folded; the landscape audit is taken folded (the start) and, when it was folded, unfolded too"""
    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_the_landscape_audit_is_taken_folded_and_again_after_the_unfold(self):
        body = self.TEXT[self.TEXT.index("def s_audit_landscape(s):"):self.TEXT.index('if args.platform == "android":\n        run.step("e03-layout-audit-portrait"')]
        self.assertLess(body.index('audit_moment(s, "landscape")'), body.index('srv.op("get_tab_content"'))
        self.assertLess(body.index('srv.op("get_tab_content"'), body.index('srv.op("toggle_tab_content", hidden=False'))
        self.assertLess(body.index('srv.op("toggle_tab_content", hidden=False'), body.index('audit_moment(s, "landscape-unfolded")'))
        self.assertLess(body.index('audit_moment(s, "landscape-unfolded")'), body.index("dev.rotate(0)"))                 # the rotation back comes last
        self.assertIn('find_key(srv.op("get_tab_content", timeout=30), "hidden") is True', body)                          # only a folded window gets the second audit

    def test_the_offline_reader_knows_the_unfolded_dumps(self):
        import tempfile
        import layout_audit as la
        with tempfile.TemporaryDirectory() as td:
            self.assertIsNone(la.load_dir(td, "landscape-unfolded"))                                                      # no dump: no audit, no error
            self.assertIsNone(la.load_dir(td, "portrait-text-2.0"))


class TextSizeAuditTests(unittest.TestCase):
    """2 Dec 2026: the widgets' sweeps for large text sizes (InfoBar, Avatar, DatePicker, ribbon, sidebar) show in the lower sections of the AzWidgets page: e31 audits the whole page at font scale 2.0"""
    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_the_page_is_audited_at_font_scale_2_before_the_scale_goes_back(self):
        body = self.TEXT[self.TEXT.index("def s_text_size(s):"):self.TEXT.index('run.step("e31-system-text-size"')]
        self.assertLess(body.index('settings put system font_scale 2.0'), body.index('audit_moment(s, "portrait-text-2.0")'))
        self.assertLess(body.index('audit_moment(s, "portrait-text-2.0")'), body.index('settings put system font_scale 1.0'))
        self.assertIn("scale is not None and scale >= TEXT_SCALE_AT_FONT_SCALE_2", body)                                  # only when the engine followed the size


class CodePanTests(unittest.TestCase):
    """AzCode, 2 Dec 2026: one finger pans rows AND columns; the app's marker gets the first column from its next commit on"""
    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_the_column_is_the_second_number_of_the_last_value_that_has_one(self):
        import mobile_e2e as e
        self.assertIsNone(e.scrolled_column([]))
        self.assertIsNone(e.scrolled_column(["1", "2"]))                      # the app prints only the line so far
        self.assertEqual(e.scrolled_column(["1 0", "1 12"]), 12)
        self.assertEqual(e.scrolled_column(["1 12", "3"]), 12)                # a value without a column does not hide the earlier one
        self.assertEqual(e.scrolled_column(["4 0"]), 0)
        self.assertIsNone(e.scrolled_column(["4 x"]))

    def test_the_sideways_pan_column_is_required_and_its_picture_is_the_second_witness(self):
        body = self.TEXT[self.TEXT.index("def s_script_code(s):"):self.TEXT.index('scripts = {"paint"')]
        self.assertIn('"code-before-pan-left"', body)
        self.assertIn('"code-after-pan-left"', body)
        self.assertIn("scrolled_column(panned)", body)
        pan = body[body.index("a swipe LEFT over the code pans it sideways"):]
        column_check = pan[:pan.index("s.check(\"the picture of the code changed after the sideways pan\"")]
        self.assertNotIn("required=False", column_check)                                                   # master 48e1448dae prints the column: the check is required now
        picture_check = pan[pan.index("s.check(\"the picture of the code changed after the sideways pan\""):]
        self.assertIn("required=False", picture_check[:300])                                               # the picture stays informational
        self.assertLess(body.index("dev.swipe(int(w * 0.85)"), body.index("dev.swipe(int(w * 0.25)"))       # left, then back right

    def test_the_generic_adb_swipe_checks_of_e05_are_informational_for_the_short_code_sample(self):
        body = self.TEXT[self.TEXT.index("def s_touch(s):"):self.TEXT.index('full_step("e05-touch"')]
        self.assertIn('short_sample = args.script == "code" or', body)
        self.assertIn('endswith("AzCode")', body)
        self.assertEqual(body.count("required=not short_sample"), 2)                                       # the swipe up and the swipe back; every other app keeps them required


class SwipeDistanceTests(unittest.TestCase):
    """The distance checks of e05-touch (10 Dec 2026): a finger's swipe must carry the page its whole path, not "more than 20 dp".
    Run 48514837254: `input swipe` of the emulator injected two moves and then the lift at the END of the path (it waits for the app after
    every event, and the app took a second a frame): the page went 222 dp up and 3 dp back, and the check passed or failed by luck."""
    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_the_path_allows_the_path_less_the_slop_or_the_room(self):
        import mobile_e2e as e
        self.assertAlmostEqual(e.path_allowed(366.0, 24000.0), 358.0)
        self.assertAlmostEqual(e.path_allowed(366.0, 100.0), 100.0)
        self.assertEqual(e.path_allowed(5.0, 100.0), 0.0)                       # a path inside the slop moves nothing
        self.assertEqual(e.path_allowed(366.0, -3.0), 0.0)                      # no room, never negative

    def test_a_swipe_that_lost_the_end_of_its_path_does_not_pass(self):
        import mobile_e2e as e
        self.assertFalse(e.followed_the_path(221.9, 366.0, 24000.0))             # swipe up of run 48514837254: 222 of 358 dp
        self.assertFalse(e.followed_the_path(2.9, 366.0, 221.9))                 # its swipe back: 3 dp
        self.assertTrue(e.followed_the_path(357.7, 366.0, 24000.0))              # with the lift fed to the pan
        self.assertTrue(e.followed_the_path(357.7, 366.0, 357.7))
        self.assertTrue(e.followed_the_path(0.0, 366.0, 0.0))                    # a page at its end has nothing to follow

    def test_the_swipes_of_e05_are_asked_for_their_distance_and_paced_once_more(self):
        body = self.TEXT[self.TEXT.index("def s_touch(s):"):self.TEXT.index('full_step("e05-touch"')]
        for name in ("the adb swipe up carries the page the whole path of the finger", "the adb swipe down carries it back the whole path",
                     "a paced finger drag up (every move its own event) carries the page the whole path", "a paced finger drag down brings it back the whole path"):
            self.assertIn(name, body)
        self.assertEqual(body.count("required=path_required"), 4)
        self.assertIn('endswith(("AzWidgets", "AzCalendar"))', body)
        paced = body[body.index("def paced_swipe("):body.index("def paced_swipe(") + 1500]
        self.assertLess(paced.index("dev.touch_down("), paced.index("dev.touch_move("))
        self.assertLess(paced.index("dev.touch_move("), paced.index("dev.touch_up("))

    def test_the_install_wizard_has_no_keyboard_step(self):
        body = self.TEXT[self.TEXT.index("def s_keyboard(s):"):self.TEXT.index('full_step("e60-keyboard"')]
        self.assertIn('package.endswith("AzWorkspace") and not first_field_name()', body)


class HeldPullProbeTests(unittest.TestCase):
    """AZ_QA_PROBES=heldpull: TABS' flip chip (2 Dec 2026): one finger pulls on the tab panel of AzWidgets and holds, pictures at rest / held short / released / held past the flip / released"""
    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_a_pull_up_starts_low_in_the_panel_and_stays_inside_it(self):
        import mobile_e2e as e
        box = {"x": 24.0, "y": 500.0, "width": 363.0, "height": 120.0}
        plan = e.held_pull_plan(box, 2.625)
        self.assertEqual(plan["down"], (539, 1606))                                      # x: the middle of the box, y: 8 dp above its bottom edge
        self.assertEqual([y for _x, y in plan["short"]], [1586, 1566, 1546, 1526, 1506])  # 100 px of travel, up
        self.assertEqual([y for _x, y in plan["past"]], [1486, 1466, 1446, 1426, 1406])   # to 200 px: past the 168 px of the flip
        self.assertTrue(plan["inside"])

    def test_a_pull_down_starts_high_in_the_panel_and_a_box_too_small_for_the_way_is_said(self):
        import mobile_e2e as e
        box = {"x": 24.0, "y": 500.0, "width": 363.0, "height": 120.0}
        plan = e.held_pull_plan(box, 2.625, direction="down")
        self.assertEqual(plan["down"][1], 1333)
        self.assertEqual(plan["past"][-1][1], 1533)
        self.assertTrue(plan["inside"])
        self.assertFalse(e.held_pull_plan({"x": 24.0, "y": 500.0, "width": 363.0, "height": 60.0}, 2.625)["inside"])   # the finger would leave the panel

    def test_the_device_holds_a_finger_with_motionevents(self):
        import mobile_qa as q2
        said = []
        dev = q2.Android.__new__(q2.Android)
        dev.sh = lambda command, timeout=90: said.append(command)
        dev.touch_down(539.7, 1606.2)
        dev.touch_move(539, 1586)
        dev.touch_up(539, 1506)
        self.assertEqual(said, ["input motionevent DOWN 539 1606", "input motionevent MOVE 539 1586", "input motionevent UP 539 1506"])

    def test_the_probe_pulls_twice_with_one_finger_and_keeps_five_pictures(self):
        body = self.TEXT[self.TEXT.index("def s_probe_heldpull(s):"):self.TEXT.index("# ---- the server survives the lifecycle")]
        self.assertIn('caption, selector = "A vertical swipe on the panel flips to the next / previous tab", "#touch-panel-text"', body)
        self.assertEqual(body.count("dev.touch_down("), 2)
        self.assertEqual(body.count("dev.touch_up("), 2)
        for name in ("heldpull-rest", "heldpull-short-held", "heldpull-short-released", "heldpull-past-held", "heldpull-past-released"):
            self.assertIn(f'"{name}"', body)
        for text in ("Home panel", "Share panel"):
            self.assertIn(f'shows("{text}")', body)
        self.assertIn("heldpull-probe.json", body)
        self.assertIn('if "heldpull" in qa_probes() and args.platform == "android":', body)

    def test_every_check_of_the_probe_is_informational_until_the_fix_is_on_master(self):
        body = self.TEXT[self.TEXT.index("def s_probe_heldpull(s):"):self.TEXT.index("# ---- the server survives the lifecycle")]
        checks = [l for l in body.split("\n") if "s.check(" in l]
        self.assertGreaterEqual(len(checks), 7)
        optional = [l for l in checks if "required=False" in l]
        self.assertEqual(len(checks) - len(optional), 1)                                 # only the fresh start is required

    def test_the_probe_runs_before_the_lifecycle_and_is_a_full_session_step(self):
        self.assertLess(self.TEXT.index('full_step("e21-probe-held-pull-on-the-tab-panel"'), self.TEXT.index("def s_lifecycle(s):"))


class HoverProbeTests(unittest.TestCase):
    """AZ_QA_PROBES=hover: touch has no hover (TABS 4cd461bdf9): a finger tap and a mouse click through adb on a plain button, three pictures, compared offline"""
    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_the_probe_list_is_read_from_the_environment(self):
        import os
        import mobile_e2e as e
        old = os.environ.get("AZ_QA_PROBES")
        try:
            os.environ["AZ_QA_PROBES"] = "hover, other ,"
            self.assertEqual(e.qa_probes(), {"hover", "other"})
            os.environ.pop("AZ_QA_PROBES")
            self.assertEqual(e.qa_probes(), set())
        finally:
            if old is not None:
                os.environ["AZ_QA_PROBES"] = old

    def test_the_probe_taps_with_a_finger_and_with_a_mouse_and_keeps_three_pictures(self):
        body = self.TEXT[self.TEXT.index("def s_probe_hover(s):"):self.TEXT.index("# ---- the server survives the lifecycle")]
        self.assertIn('selector = "#form-reset"', body)                # an element with a screen box (a text node has none)
        self.assertIn("dev.tap(cx, cy)", body)                         # the touchscreen source: a finger
        self.assertIn('input mouse tap', body)                        # the mouse source: its tool type is a mouse
        for name in ("hover-rest", "hover-after-finger-tap", "hover-after-mouse-tap"):
            self.assertIn(f'device_shot(s, "{name}")', body)
        self.assertIn("hover-probe.json", body)
        self.assertIn('if "hover" in qa_probes() and args.platform == "android":', body)

    def test_the_probe_runs_before_the_lifecycle_and_is_a_full_session_step(self):
        self.assertLess(self.TEXT.index('full_step("e20-probe-touch-has-no-hover"'), self.TEXT.index("def s_lifecycle(s):"))


class CodeScriptTests(unittest.TestCase):
    """The audit script of AzCode (mobile_e2e.py s_script_code, from the AzCode fork, taken over by QA 2026-11-28): real taps, a real swipe, the input method, the key row, the drawer, the
    Problems sheet; it reads the app's AZCODE_* stdout lines"""

    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")
    SHELL = (Path(__file__).resolve().parent / "android_qa.sh").read_text(encoding="utf-8")

    def test_the_script_is_registered_and_selectable(self):
        import re
        self.assertIn('"code": s_script_code', self.TEXT)
        # one of the choices, whoever else adds a script (the list is not a literal to compare: AzClock, AzCalculator and AzReader have theirs)
        choices = re.search(r'choices=\[("", (?:"[a-z]+"(?:, )?)+)\]', self.TEXT).group(1)
        self.assertIn('"code"', choices.split(", "))

    def test_the_audit_names_the_script_after_the_apk(self):
        self.assertIn("AzCode-*) ascript=code", self.SHELL)

    def test_the_script_reads_the_markers_the_app_prints_and_presses_the_keys_by_their_ids(self):
        body = self.TEXT[self.TEXT.index("def s_script_code(s):"):self.TEXT.index('scripts = {"paint"')]
        for marker in ("AZCODE_OPENED", "AZCODE_CARET", "AZCODE_SCROLLED", "AZCODE_EDITED", "AZCODE_KEY", "AZCODE_DRAWER", "AZCODE_PANEL_TAB"):
            self.assertIn(f'"{marker}"', body, marker)
        for selector in ("#__azcode_editor", "#__azcode_key-row", "#__azcode_key-2", "#__azcode_drawer-button", "#__azcode_status-problems"):
            self.assertIn(selector, body, selector)

    def test_the_swipe_and_the_typing_use_the_device_not_the_server(self):
        body = self.TEXT[self.TEXT.index("def s_script_code(s):"):self.TEXT.index('scripts = {"paint"')]
        self.assertIn("dev.swipe(", body)
        self.assertIn('dev.sh("input text hello")', body)

    def test_every_script_of_the_choices_has_a_function(self):
        import re
        choices = re.search(r'choices=\[("", (?:"[a-z]+"(?:, )?)+)\]', self.TEXT).group(1)
        names = [c.strip('"') for c in choices.split(", ") if c.strip('"')]
        table = self.TEXT[self.TEXT.index('scripts = {"paint"'):].split("\n", 1)[0]
        for name in names:
            self.assertIn(f'"{name}": s_script_{name}', table, name)



class NotesScriptTests(unittest.TestCase):
    """The audit script of AzNotes (mobile_e2e.py s_script_notes, WP-B 2026-12-02): the sample op, a real tap into the page raises the keyboard, the frame ends
    where the keyboard begins, the input method types, the rail's last button, the drawer, a page row"""

    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")
    SHELL = (Path(__file__).resolve().parent / "android_qa.sh").read_text(encoding="utf-8")

    def test_the_script_is_registered_and_selectable(self):
        self.assertIn('"notes": s_script_notes', self.TEXT)
        start = self.TEXT.index('choices=["", "paint"')
        self.assertIn('"notes"', self.TEXT[start:start + 140])

    def test_the_audit_names_the_script_after_the_apk(self):
        self.assertIn("AzNotes-*) ascript=notes", self.SHELL)

    def test_the_script_loads_the_sample_through_the_apps_op_and_uses_the_apps_ids(self):
        body = self.TEXT[self.TEXT.index("def s_script_notes(s):"):self.TEXT.index("def s_script_tasks(s):")]
        self.assertIn('srv.op("aznotes_load_sample"', body)
        for selector in ("#__aznotes_note-body", ".__azul-native-app-frame-body", ".__azul-native-sidebar-quick-button:last-child", ".__azul-native-sidebar-toggle"):
            self.assertIn(selector, body, selector)

    def test_the_keyboard_and_the_typing_use_the_device_not_the_server(self):
        body = self.TEXT[self.TEXT.index("def s_script_notes(s):"):self.TEXT.index("def s_script_tasks(s):")]
        self.assertIn("dev.ime_shown()", body)
        self.assertIn('dev.sh("input text hello")', body)


class TasksScriptTests(unittest.TestCase):
    """The audit script of AzTasks (mobile_e2e.py s_script_tasks, WP-B 2026-12-02): the sample op, the layout op for the planned month and the board (a phone's ribbon
    has icons and no words), a REAL tap on a busy day, REAL swipes through Android's input that step the month and the board's column"""

    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")
    SHELL = (Path(__file__).resolve().parent / "android_qa.sh").read_text(encoding="utf-8")

    def body(self):
        return self.TEXT[self.TEXT.index("def s_script_tasks(s):"):self.TEXT.index("def s_script_contacts(s):")]

    def test_the_script_is_registered_and_selectable_and_named_after_the_apk(self):
        self.assertIn('"tasks": s_script_tasks', self.TEXT)
        start = self.TEXT.index('choices=["", "paint"')
        self.assertIn('"tasks"', self.TEXT[start:start + 160])
        self.assertIn("AzTasks-*) ascript=tasks", self.SHELL)

    def test_the_script_uses_the_apps_ops_and_ids(self):
        body = self.body()
        self.assertIn('srv.op("aztasks_load_sample"', body)
        self.assertIn('srv.op("aztasks_show_layout", layout="month"', body)
        self.assertIn('srv.op("aztasks_show_layout", layout="board"', body)
        self.assertIn(".__aztasks_month-busy", body)

    def test_the_taps_and_the_swipes_are_the_devices_own(self):
        body = self.body()
        self.assertIn("tap_node(s,", body)
        self.assertGreaterEqual(body.count("dev.swipe("), 3, "the month once, the board's columns twice")

    def test_the_export_is_handed_to_the_share_sheet_and_the_app_says_so(self):
        body = self.body()
        self.assertIn('"Export as iCalendar"', body)
        self.assertIn('"AZTASKS_SHARED"', body)
        self.assertIn('device_shot(s, "tasks-share-sheet")', body)


class ContactsScriptTests(unittest.TestCase):
    """The audit script of AzContacts (mobile_e2e.py s_script_contacts, WP-B 2026-12-03): the sample op, the A-Z strip with a REAL finger (down, dragged, lifted through
    `input motionevent`), a contact's sheet with its Share row and the card handed to the system's share sheet"""

    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")
    SHELL = (Path(__file__).resolve().parent / "android_qa.sh").read_text(encoding="utf-8")

    def body(self):
        return self.TEXT[self.TEXT.index("def s_script_contacts(s):"):self.TEXT.index('scripts = {"paint"')]

    def test_the_script_is_registered_and_selectable_and_named_after_the_apk(self):
        self.assertIn('"contacts": s_script_contacts', self.TEXT)
        start = self.TEXT.index('choices=["", "paint"')
        self.assertIn('"contacts"', self.TEXT[start:start + 180])
        self.assertIn("AzContacts-*) ascript=contacts", self.SHELL)

    def test_the_script_uses_the_apps_ops_and_ids(self):
        body = self.body()
        self.assertIn('srv.op("azcontacts_load_sample"', body)
        self.assertIn('srv.op("azcontacts_open_sheet"', body)
        self.assertIn("#__azcontacts_contacts-jump", body)
        self.assertIn('"AZCONTACTS_SHARED"', body)

    def test_the_finger_on_the_strip_is_a_real_one_that_stays_down(self):
        body = self.body()
        for call in ("dev.touch_down(", "dev.touch_move(", "dev.touch_up("):
            self.assertIn(call, body)
        self.assertLess(body.index("dev.touch_down("), body.index("dev.touch_move("))
        self.assertLess(body.index("dev.touch_move("), body.index("dev.touch_up("))


class NotesShareStepTests(unittest.TestCase):
    """AzNotes' script ends with the page leaving the app: File's ..., Export as Markdown, the system's share sheet"""

    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_the_page_is_exported_through_the_files_sheet_and_the_app_says_it_was_shared(self):
        body = self.TEXT[self.TEXT.index("def s_script_notes(s):"):self.TEXT.index("def s_script_tasks(s):")]
        self.assertIn('".__azul-native-location-more"', body)
        self.assertIn('"Export as Markdown"', body)
        self.assertIn('"AZNOTES_SHARED"', body)
        self.assertIn('srv.op("toggle_tab_content", hidden=False)', body, "a writing app's phone starts with the ribbon folded")


class LocaleStepTests(unittest.TestCase):
    """The language step of the audit ends with a cold start back in English: the engine does not read the language while it runs, so without it every step after the
    step (the AzMaps script of run 46136628553) ran in German"""
    TEXT = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")

    def test_the_language_is_set_back_and_the_app_started_again_before_the_step_ends(self):
        back = self.TEXT.index('set-app-locales {pkg} --locales en-US')
        relaunch = self.TEXT.index('wait_server("a cold start back in English")')
        self.assertLess(back, relaunch)
        self.assertIn("am force-stop {pkg}", self.TEXT[back:relaunch])
        self.assertIn("dev.launch(cold=True)", self.TEXT[back:relaunch])
        self.assertLess(relaunch, self.TEXT.index('run.step("e35-language-de-and-back"'))     # still inside s_locale


class ExtraEnvTests(unittest.TestCase):
    """AZ_QA_EXTRA_ENV: the knobs a job hands to the app under test (TABS: AZ_RECONCILE_DEBUG=1 for the [reconcile] lines), and the pictures of an answer"""

    def test_the_knobs_are_read_in_order_and_junk_is_dropped(self):
        import mobile_e2e as e
        self.assertEqual(e.qa_extra_env("AZ_RECONCILE_DEBUG=1;AZ_X= 2 ;;nothing;=7"), {"AZ_RECONCILE_DEBUG": "1", "AZ_X": "2"})
        self.assertEqual(e.qa_extra_env(""), {})

    def test_the_environment_variable_is_the_default_source(self):
        import os
        import mobile_e2e as e
        old = os.environ.get("AZ_QA_EXTRA_ENV")
        try:
            os.environ["AZ_QA_EXTRA_ENV"] = "A=1;B=2"
            self.assertEqual(e.qa_extra_env(), {"A": "1", "B": "2"})
            del os.environ["AZ_QA_EXTRA_ENV"]
            self.assertEqual(e.qa_extra_env(), {})
        finally:
            if old is not None:
                os.environ["AZ_QA_EXTRA_ENV"] = old

    def test_the_android_property_keeps_the_old_value_without_extras(self):
        import mobile_e2e as e
        self.assertEqual(e.android_env_property(8795), "AZ_DEBUG=8795;AZ_LOG=info;AZ_DUMP_PRESENT=1")
        self.assertEqual(e.android_env_property(8795, {"AZ_RECONCILE_DEBUG": "1"}), "AZ_DEBUG=8795;AZ_LOG=info;AZ_DUMP_PRESENT=1;AZ_RECONCILE_DEBUG=1")

    def test_a_property_over_91_characters_is_refused_not_cut(self):
        import mobile_e2e as e
        self.assertLessEqual(len(e.android_env_property(8795, {"AZ_RECONCILE_DEBUG": "1"})), 91)
        with self.assertRaises(ValueError):
            e.android_env_property(8795, {"AZ_SOME_VERY_LONG_KNOB_NAME": "x" * 40})

    def test_the_pictures_of_an_answer_are_found_in_order_wherever_they_are(self):
        import mobile_e2e as e
        a, b = "iVBORw0KGgo" + "AAAA", "iVBORw0KGgo" + "BBBB"
        answer = {"status": "ok", "data": {"results": [{"steps": [{"response": {"data": {"value": a}}}, {"response": {"data": [{"png": b}, "plain text"]}}]}]}}
        self.assertEqual(e.png_strings(answer), [a, b])
        self.assertEqual(e.png_strings({"x": "iVBOR"}), [])
        self.assertEqual(e.png_strings(None), [])

    def test_a_data_uri_is_a_picture_too_and_comes_back_without_its_prefix(self):
        import mobile_e2e as e
        a = "iVBORw0KGgo" + "AAAA"
        self.assertEqual(e.png_strings({"screenshot": "data:image/png;base64," + a}), [a])
        self.assertEqual(e.png_strings("data:image/png;base64,notapng"), [])

    def test_one_picture_per_step_even_when_the_step_carries_it_twice(self):
        import mobile_e2e as e
        a, b, c = ("iVBORw0KGgo" + x * 4 for x in "ABC")
        uri = lambda x: "data:image/png;base64," + x     # noqa: E731
        steps = [{"op": "wait_frame", "status": "pass"},
                 {"op": "take_screenshot", "status": "pass", "screenshot": uri(a), "response": {"data": {"data": uri(a)}}},
                 {"op": "get_animations", "status": "pass", "response": {"data": {"active": 0}}},
                 {"op": "take_screenshot", "status": "pass", "response": {"data": {"value": {"data": uri(b)}}}},
                 {"op": "take_screenshot", "status": "pass", "screenshot": uri(c)}]
        answer = {"status": "ok", "data": {"results": [{"name": "t", "status": "pass", "steps": steps}]}}
        self.assertEqual(e.scenario_pictures(answer), [a, b, c])
        self.assertEqual(e.scenario_pictures({"data": {"value": {"results": [{"steps": steps[3:4]}]}}}), [b])      # the answer wrapped in value
        self.assertEqual(e.scenario_pictures({"odd": [uri(a), uri(b)]}), [a, b])                                     # not the usual shape: every PNG in order

    def test_the_session_uses_the_helpers_on_both_platforms(self):
        source = (Path(__file__).resolve().parent / "mobile_e2e.py").read_text(encoding="utf-8")
        self.assertIn("android_env_property(args.port, qa_extra_env())", source)
        self.assertIn('extra_env=dict({"AZ_DEBUG": str(args.port), "AZ_DUMP_PRESENT": "1"}, **qa_extra_env())', source)
        self.assertIn("scenario-{name}-shot-{k:03d}.png", source)
        self.assertIn("enumerate(scenario_pictures(answer))", source)


if __name__ == "__main__":
    unittest.main()
