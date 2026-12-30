#!/usr/bin/env python3
"""Starts an image in a virtual machine that has a screen and no serial port, and reads what is on the screen.

    python3 scripts/read_screen.py --work ~/.cache/azlin/build/work out/images/generic-x86-v1 out/images/generic-arm64-v80

A server showed a dark screen to its owner, while every test read the serial port and was green. So this test
has no serial port to look at: it takes a picture of the screen, turns it back into letters and looks for the
sentences a person needs. "Not black" is not enough: a boot menu that stays for ever is not black either.

Each image folder is started from its disk image and from its ISO, with every firmware its processor has (a PC:
BIOS and UEFI; ARM64: UEFI), with and without a network. None of the machines has settings, so the page must
say that. The disk image waits for a file with them, and without a network it must say that there is no address.
The ISO is no node: it says that AzCtl makes one for this server, and looks for no address without its settings.

    x86-64  disk  BIOS  std         the text screen's letters, out of the machine's memory
    x86-64  disk  UEFI  std         a picture, read with the kernel's own font
    ARM64   disk  UEFI  virtio-gpu  the same, with ACPI tables and with a device tree only

It needs qemu, the UEFI firmware (Debian: ovmf, qemu-efi-aarch64) and zstd, and no rights beyond a normal
user's. The fonts come from the sources that the image was built from (--work). The pictures of a machine that
fails stay in --out. Python 3.9 or later, standard library only.
"""
import argparse
import collections
import dataclasses
import json
import os
import pathlib
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time

# What is on the page of a server without settings, whatever else is there (crates/azinit/src/init/page.rs).
ALWAYS = ["Azlin Storage", "Name: not set up yet"]
DISK = ["Now: waiting for its settings, for", "Set this server up in AzCtl"]
ISO = ["Address: no address", "Now: started from an ISO without settings, for", "Make the ISO for this server in AzCtl"]
NO_NETWORK = ["Address: no address yet, trying", "Check the network cable"]
# QEMU's own network gives every machine this address.
NETWORK = ["Address: 10.0.2.15"]
# The boot loader's sentence, with the release (image/menu.sh).
STARTING = re.compile(r"Azlin Storage [0-9A-Za-z.+-]+ is starting")

CELL_ROWS = 16
TEXT_MEMORY = 0xB8000
TEXT_COLS, TEXT_ROWS = 80, 25


# ---------------------------------------------------------------------------------------------------
# From a picture to letters
# ---------------------------------------------------------------------------------------------------
def font_of(source, array):
    """The 8 by 16 font in the C file `source`: a letter for each picture of one, 16 bytes with a bit for each
    dot. `array` is the start of its table in the file."""
    text = re.sub(r"/\*.*?\*/", "", pathlib.Path(source).read_text(encoding="latin-1"), flags=re.S)
    if array not in text:
        raise ValueError(f"{source}: no {array!r}")
    dots = [int(b, 16) for b in re.findall(r"0x([0-9a-fA-F]{2})\b", text.split(array, 1)[1])[: 256 * CELL_ROWS]]
    if len(dots) != 256 * CELL_ROWS:
        raise ValueError(f"{source}: a font of {len(dots)} bytes")
    letters = {}
    for code in range(0x20, 0x7F):
        letters.setdefault(bytes(dots[code * CELL_ROWS : (code + 1) * CELL_ROWS]), chr(code))
    return letters


@dataclasses.dataclass
class Picture:
    """A picture as rows of dots: each row is one number, with a bit for each dot that is not background. The
    first dot is the highest bit."""

    width: int
    rows: list

    @staticmethod
    def of_ppm(data):
        """Reads QEMU's screendump (a binary PPM). The background is the colour that is there most."""
        head = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", data)
        if not head:
            raise ValueError("not a PPM picture")
        width, height = int(head[1]), int(head[2])
        dots = data[head.end() :]
        colours = collections.Counter(dots[i : i + 3] for i in range(0, len(dots) - 2, 3 * 7))
        background = colours.most_common(1)[0][0]
        rows = []
        for y in range(height):
            row = dots[y * width * 3 : (y + 1) * width * 3]
            bits = 0
            if row != background * width:
                bits = int("".join("0" if row[x : x + 3] == background else "1" for x in range(0, len(row), 3)), 2)
            rows.append(bits)
        return Picture(width, rows)

    def smaller(self, times):
        """The picture with one dot for each square of `times` by `times`: large screens show large letters."""
        width = self.width // times
        rows = []
        for bits in self.rows[::times]:
            text = format(bits, f"0{self.width}b")[::times][:width]
            rows.append(int(text, 2) if text else 0)
        return Picture(width, rows)

    def read(self, font, cell, x0, y0):
        """The lines of text of a grid of cells `cell` dots wide that begins at (x0, y0). A letter that is in no
        cell of the font is a blank."""
        lines = []
        columns = (self.width - x0) // cell
        for top in range(y0, len(self.rows) - CELL_ROWS + 1, CELL_ROWS):
            rows = self.rows[top : top + CELL_ROWS]
            if not any(rows):
                lines.append("")
                continue
            line = []
            for column in range(columns):
                shift = self.width - x0 - column * cell - 8
                dots = bytes((bits >> shift) & 0xFF for bits in rows) if shift >= 0 else bytes(CELL_ROWS)
                # a row of dark letters on a light bar is the other way round
                letter = font.get(dots) or font.get(bytes(255 - d for d in dots)) or " "
                line.append(letter)
            lines.append("".join(line).rstrip())
        return lines

    def text(self, fonts):
        """The text on the picture: the grid and the font with the most letters. The kernel's letters begin in
        the corner and stand side by side; the boot loader's are in the middle, one dot apart."""
        best = []
        for times in (1, 2):
            picture = self if times == 1 else self.smaller(times)
            if picture.width < 320:
                continue
            for font, cells in fonts:
                for cell in cells:
                    for x0 in range(cell):
                        for y0 in range(CELL_ROWS):
                            if (x0, y0) != (0, 0) and cell == 8:
                                continue
                            lines = picture.read(font, cell, x0, y0)
                            score = sum(len(line.replace(" ", "")) for line in lines)
                            best = max(best, [score, lines], key=lambda b: b[0] if b else -1)
        return "\n".join(best[1]) if best else ""


def text_screen(memory):
    """The letters of a PC's text screen: two bytes for each place, the letter and its colour."""
    letters = "".join(chr(b) if 0x20 <= b < 0x7F else " " for b in memory[0 : TEXT_COLS * TEXT_ROWS * 2 : 2])
    return "\n".join(letters[i : i + TEXT_COLS].rstrip() for i in range(0, len(letters), TEXT_COLS))


def flat(text):
    """`text` with every run of blanks and line breaks as one blank, so a sentence is found across rows."""
    return " ".join(text.split())


def missing(text, wanted):
    """The sentences of `wanted` that are not in `text`."""
    text = flat(text)
    return [w for w in wanted if w not in text]


# ---------------------------------------------------------------------------------------------------
# The machines
# ---------------------------------------------------------------------------------------------------
@dataclasses.dataclass(frozen=True)
class Machine:
    processor: str  # x86 | arm64
    firmware: str  # bios | uefi | uefi-devicetree: without ACPI tables
    medium: str  # disk | iso
    screen: str  # the screen's device in QEMU
    network: bool

    def __str__(self):
        network = "network" if self.network else "no network"
        return f"{self.processor} {self.medium} {self.firmware} {self.screen} {network}"

    def wanted(self):
        if self.medium == "iso":
            return ALWAYS + ISO
        return ALWAYS + DISK + (NETWORK if self.network else NO_NETWORK)


def machines(processor, media):
    """Every machine an image of `processor` is started in."""
    starts = {
        # the last two: rented servers have virtio's card, in the form that is a PC's screen as well
        "x86": [("bios", "VGA"), ("uefi", "VGA"), ("bios", "virtio-vga"), ("uefi", "virtio-vga")],
        # QEMU's firmware tells the kernel by ACPI what is there; a rented server had a device tree only
        "arm64": [("uefi", "virtio-gpu-pci"), ("uefi-devicetree", "virtio-gpu-pci")],
    }[processor]
    return [
        Machine(processor, firmware, medium, screen, network)
        for medium in media
        for firmware, screen in starts
        # the network makes no difference to the screen's driver: one machine without is enough for each medium
        for network in ((True, False) if (firmware, screen) == starts[0] else (True,))
    ]


FIRMWARE = {
    "x86": [("/usr/share/OVMF/OVMF_CODE_4M.fd", "/usr/share/OVMF/OVMF_VARS_4M.fd")],
    "arm64": [("/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd", "/usr/share/AAVMF/AAVMF_VARS.fd"),
              ("/usr/share/AAVMF/AAVMF_CODE.fd", "/usr/share/AAVMF/AAVMF_VARS.fd")],
}


def command(machine, medium, folder):
    """QEMU's command line for `machine`, started from the file `medium`. `folder` takes what it writes."""
    x86 = machine.processor == "x86"
    cmd = ["qemu-system-x86_64", "-machine", "q35"] if x86 else [
        "qemu-system-aarch64", "-cpu", "neoverse-n1", "-machine",
        "virt,gic-version=3" + (",acpi=off" if machine.firmware == "uefi-devicetree" else "")]
    native = {"x86": "x86_64", "arm64": "aarch64"}[machine.processor] == os.uname().machine
    if native and os.access("/dev/kvm", os.R_OK | os.W_OK):
        cmd += ["-accel", "kvm"]
    cmd += ["-accel", "tcg", "-smp", "2", "-m", "1536", "-nodefaults", "-no-reboot", "-display", "none",
            "-serial", "none", "-parallel", "none", "-rtc", "clock=vm", "-device", machine.screen,
            "-qmp", f"unix:{folder}/qmp,server=on,wait=off"]
    if machine.firmware != "bios":
        pair = next((p for p in FIRMWARE[machine.processor] if all(os.path.exists(f) for f in p)), None)
        if pair is None:
            raise FileNotFoundError(f"no UEFI firmware for {machine.processor}: {FIRMWARE[machine.processor]}")
        shutil.copy(pair[1], f"{folder}/vars.fd")
        cmd += ["-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={pair[0]}",
                "-drive", f"if=pflash,format=raw,unit=1,file={folder}/vars.fd"]
    if machine.medium == "disk":
        cmd += ["-drive", f"if=none,id=m,format=raw,snapshot=on,file={medium}", "-device", "virtio-blk-pci,drive=m,bootindex=0"]
    else:
        cmd += ["-drive", f"if=none,id=m,format=raw,media=cdrom,readonly=on,file={medium}",
                "-device", "virtio-scsi-pci,id=scsi", "-device", "scsi-cd,bus=scsi.0,drive=m,bootindex=0"]
    if machine.network:
        cmd += ["-netdev", "user,id=n,restrict=on", "-device", "virtio-net-pci,netdev=n,romfile="]
    return cmd


class Qemu:
    """A machine that runs, and its control connection (QMP)."""

    def __init__(self, cmd, folder):
        self.folder = folder
        env = dict(os.environ, TMPDIR=str(folder))
        self.said = open(f"{folder}/qemu.log", "wb")
        self.process = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=self.said, stderr=self.said, env=env)
        self.lines = None
        self.connect()

    def why_it_ended(self):
        return pathlib.Path(f"{self.folder}/qemu.log").read_text(errors="replace").strip()[-600:]

    def connect(self):
        end = time.monotonic() + 20
        while True:
            if self.process.poll() is not None:
                raise RuntimeError(f"qemu ended ({self.process.returncode}): {self.why_it_ended()}")
            try:
                self.socket = socket.socket(socket.AF_UNIX)
                self.socket.settimeout(30)
                self.socket.connect(f"{self.folder}/qmp")
                break
            except OSError:
                self.socket.close()
                if time.monotonic() > end:
                    raise
                time.sleep(0.2)
        self.lines = self.socket.makefile("rwb")
        self.lines.readline()
        self.ask("qmp_capabilities")

    def ask(self, what, **arguments):
        self.lines.write(json.dumps({"execute": what, "arguments": arguments}).encode() + b"\n")
        self.lines.flush()
        while True:
            line = self.lines.readline()
            if not line:
                raise RuntimeError(f"qemu ended: {self.why_it_ended()}")
            answer = json.loads(line)
            if "return" in answer:
                return answer["return"]
            if "error" in answer:
                raise RuntimeError(f"{what}: {answer['error']}")

    def picture(self):
        path = f"{self.folder}/screen.ppm"
        self.ask("screendump", filename=path)
        return pathlib.Path(path).read_bytes()

    def text_memory(self):
        path = f"{self.folder}/text"
        self.ask("pmemsave", val=TEXT_MEMORY, size=TEXT_COLS * TEXT_ROWS * 2, filename=path)
        return pathlib.Path(path).read_bytes()

    def stop(self):
        self.process.kill()
        self.process.wait()
        self.said.close()


def run(machine, medium, kernel, loader, limit, out):
    """Starts `machine` and reads its screen until everything is there that must be, or `limit` seconds are
    over. `kernel` and `loader` are their fonts, with the width of a cell. Returns the mistakes, as sentences."""
    with tempfile.TemporaryDirectory(prefix="read-screen-", dir=out) as folder:
        qemu = Qemu(command(machine, medium, folder), folder)
        began = time.monotonic()
        sentence, text, picture = None, "", b""
        try:
            while time.monotonic() - began < limit:
                if qemu.process.poll() is not None:
                    return [f"the machine ended by itself: {qemu.why_it_ended() or 'it restarted'}", f"last on its screen:\n{text}"]
                # The boot loader's sentence is there for two seconds, and reading a picture can take longer:
                # the machine stands still meanwhile, and its clock too (`clock=vm`).
                qemu.ask("stop")
                seen = qemu.picture()
                if seen != picture:
                    picture = seen
                    read = Picture.of_ppm(picture)
                    texts = [read.text([kernel])]
                    if machine.firmware == "bios":
                        texts.append(text_screen(qemu.text_memory()))
                    text = min(texts, key=lambda t: len(missing(t, machine.wanted())))
                    if sentence is None and missing(text, ALWAYS):
                        # a PC whose graphics have no mode for the boot loader shows its menu on the text screen
                        found = STARTING.search(flat("\n".join([read.text([loader])] + texts)))
                        if found:
                            sentence = found[0]
                            print(f"   {time.monotonic() - began:5.0f} s  {sentence}", flush=True)
                    if not missing(text, machine.wanted()):
                        print(f"   {time.monotonic() - began:5.0f} s  {flat(text)[:150]}", flush=True)
                        return [] if sentence else ["the boot loader's sentence, `Azlin Storage <version> is starting`, was not seen"]
                qemu.ask("cont")
                time.sleep(0.5)
        finally:
            qemu.stop()
        kept = pathlib.Path(out, re.sub(r"[^a-z0-9]+", "-", str(machine).lower()) + ".ppm")
        kept.write_bytes(picture)
        return [f"after {limit} s the screen does not say: {missing(text, machine.wanted())}", f"it says:\n{text}", f"the picture: {kept}"]


def unpacked(disk, out):
    """The disk image as qemu takes it."""
    raw = pathlib.Path(out, "disk.img")
    subprocess.run(["zstd", "-q", "-d", "-f", "--long=27", str(disk), "-o", str(raw)], check=True)
    return raw


def main():
    p = argparse.ArgumentParser(description="Reads the screen of an image in a machine without a serial port.")
    p.add_argument("images", nargs="+", type=pathlib.Path, help="out/images/<image>, with disk.img.zst and iso")
    p.add_argument("--work", required=True, type=pathlib.Path, help="the build's work folder: linux-* and limine*-src")
    p.add_argument("--out", type=pathlib.Path, default=pathlib.Path("read-screen"), help="where the pictures go")
    p.add_argument("--limit", type=int, default=600, help="seconds for each machine (without KVM a start takes minutes)")
    p.add_argument("--only", default="", help="only the machines whose name has these words, like `uefi iso`")
    a = p.parse_args()
    kernels = sorted(a.work.glob("linux-*/lib/fonts/font_8x16.c"))
    if not kernels:
        p.error(f"{a.work}: no linux-*/lib/fonts/font_8x16.c")
    # the boot loader is built once for each processor, from the same source
    loaders = sorted(a.work.glob("limine*-src/common/lib/gterm.c"))
    if not loaders:
        p.error(f"{a.work}: no limine*-src/common/lib/gterm.c")
    kernel = (font_of(kernels[-1], "fontdata_8x16 = {"), (8,))
    loader = (font_of(loaders[-1], "builtin_font[] = {"), (9,))
    a.out.mkdir(parents=True, exist_ok=True)
    failed = 0
    for image in a.images:
        media = [m for m, f in (("disk", "disk.img.zst"), ("iso", "iso")) if (image / f).exists()]
        if len(media) != 2:
            print(f"{image}: it has {media or 'neither a disk image nor an ISO'}, both are needed", file=sys.stderr)
            return 2
        processor = image.resolve().name.split("-")[1]
        disk = unpacked(image / "disk.img.zst", a.out)
        for machine in machines(processor, media):
            if not all(word in str(machine).split() for word in a.only.split()):
                continue
            print(f"== {machine}", flush=True)
            mistakes = run(machine, disk if machine.medium == "disk" else image / "iso", kernel, loader, a.limit, a.out)
            for m in mistakes:
                print(f"   FAILED {m}", flush=True)
            failed += bool(mistakes)
        disk.unlink()
    print("every screen says what it must" if not failed else f"{failed} machine(s) failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
