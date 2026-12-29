#!/usr/bin/env python3
"""Tests of read_screen.py without a machine: pictures that are drawn here, with a font that is made up here.

    python3 -m unittest scripts/test_read_screen.py      (from iso/)
"""
import os
import random
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import read_screen as rs  # noqa: E402

DARK, LIGHT = b"\x00\x00\x00", b"\xaa\xaa\xaa"


def a_font(seed):
    """A font in which every letter but the blank has dots of its own, as the C text of one."""
    dice = random.Random(seed)
    dots = [[dice.randrange(1, 255) for _ in range(16)] for _ in range(256)]
    dots[0x20] = [0] * 16
    return dots


def as_c(dots, name):
    rows = "\n".join(f"/* {i} 0x{i:02x} */\n" + "\n".join(f"0x{b:02x}, /* {b:08b} */" for b in d) for i, d in enumerate(dots))
    return f"static const unsigned char other[] = {{ 0x11, 0x22 }};\nstatic const {name} = {{\n{{ 0, 0, 4096, 0 }}, {{\n{rows}\n}} }};\n"


def draw(lines, dots, width=640, height=400, cell=8, at=(0, 0), times=1, reversed_rows=()):
    """`lines` as QEMU's screendump would have them."""
    colour = [[DARK] * width for _ in range(height)]
    for r, line in enumerate(lines):
        for c, letter in enumerate(line):
            for y in range(16):
                for x in range(8):
                    lit = bool(dots[ord(letter)][y] >> (7 - x) & 1) != (r in reversed_rows)
                    for dy in range(times):
                        for dx in range(times):
                            colour[at[1] + (r * 16 + y) * times + dy][at[0] + (c * cell + x) * times + dx] = LIGHT if lit else DARK
    return b"P6\n%d %d\n255\n" % (width, height) + b"".join(b"".join(row) for row in colour)


class ReadScreen(unittest.TestCase):
    def setUp(self):
        self.dots = a_font(1)
        with tempfile.NamedTemporaryFile("w", suffix=".c") as f:
            f.write(as_c(self.dots, "fontdata[]"))
            f.flush()
            self.font = rs.font_of(f.name, "fontdata[] = {")

    def test_a_font_is_read_without_its_comments_and_other_tables(self):
        self.assertEqual(self.font[bytes(self.dots[ord("A")])], "A")
        self.assertEqual(len(self.font), 95)

    def test_the_kernels_letters_are_read_also_on_a_light_bar(self):
        lines = [" Azlin Storage 0.3.2 (ARM64)".ljust(80), " Name:     not set up yet", "", "x" * 80]
        picture = rs.Picture.of_ppm(draw(lines, self.dots, reversed_rows=(0,)))
        text = picture.text([(self.font, (8,))])
        self.assertEqual([line.rstrip() for line in lines], text.split("\n")[:4])
        self.assertEqual(rs.missing(text, ["Azlin Storage", "Name: not set up yet"]), [])

    def test_the_boot_loaders_letters_stand_apart_and_begin_anywhere(self):
        lines = ["Azlin Storage 0.3.2 is starting", "Azlin slot A"]
        for times, at, width, height in ((1, (5, 7), 640, 400), (2, (14, 10), 1280, 400)):
            data = draw(lines, self.dots, width, height, cell=9, at=at, times=times)
            text = rs.Picture.of_ppm(data).text([(self.font, (9,))])
            self.assertEqual(rs.STARTING.search(rs.flat(text))[0], lines[0], (times, text))

    def test_a_dark_screen_and_noise_say_nothing(self):
        dark = rs.Picture.of_ppm(draw([], self.dots))
        self.assertEqual(rs.missing(dark.text([(self.font, (8,))]), rs.ALWAYS), rs.ALWAYS)
        noise = draw(["K" * 80] * 25, a_font(2))
        self.assertEqual(rs.missing(rs.Picture.of_ppm(noise).text([(self.font, (8,))]), rs.ALWAYS), rs.ALWAYS)

    def test_the_text_screen_is_read_out_of_the_memory(self):
        memory = b"".join(bytes((c, 7)) for c in b"Name: not set up yet".ljust(80) + b"second row".ljust(80 * 24))
        self.assertEqual(rs.text_screen(memory).split("\n")[:2], ["Name: not set up yet", "second row"])

    def test_no_machine_has_a_serial_port_and_every_medium_is_started_with_every_firmware(self):
        with tempfile.TemporaryDirectory() as folder:
            rs.FIRMWARE = {p: [(__file__, __file__)] for p in ("x86", "arm64")}
            for processor, firmwares in (("x86", {"bios", "uefi"}), ("arm64", {"uefi", "uefi-devicetree"})):
                seen = rs.machines(processor, ["disk", "iso"])
                for medium in ("disk", "iso"):
                    self.assertEqual({m.firmware for m in seen if m.medium == medium}, firmwares)
                    self.assertEqual({m.network for m in seen if m.medium == medium}, {True, False})
                for m in seen:
                    cmd = rs.command(m, "medium", folder)
                    self.assertEqual(cmd[cmd.index("-serial") + 1], "none", m)
                    self.assertIn("-nodefaults", cmd)
                    self.assertEqual("-netdev" in cmd, m.network, m)


if __name__ == "__main__":
    unittest.main()
