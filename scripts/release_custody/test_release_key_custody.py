"""Tests of release_key_custody.py. They make keys of their own and never touch the release key or the login keychain.

    /usr/bin/python3 -I -B scripts/release_custody/test_release_key_custody.py [--bin FOLDER] [test names]

FOLDER holds azlin_sign and azlin_verify (default: where the program looks for them). Needs macOS: the tests run the real
`security` on a keychain file made here, the real RAM disk, a virtual printer (ippeveprinter) and a pseudo terminal.
"""

import contextlib
import fcntl
import hashlib
import importlib.util
import io
import os
import pty
import re
import select
import shutil
import signal
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
import types
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("release_key_custody", os.path.join(HERE, "release_key_custody.py"))
rk = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rk)

BIN = None
ID = "439c71e6e2f854e1f4354a41a7560f9a"
DATE = "2026-12-21"


def stream(seed):
    """A reproducible source of bytes in the place of os.urandom."""
    count = [0]

    def draw(n):
        out = b""
        while len(out) < n:
            out += hashlib.sha256(seed.encode() + count[0].to_bytes(8, "big")).digest()
            count[0] += 1
        return out[:n]

    return draw


def made(seed="a", key_id=ID, secret=None):
    draw = stream(seed)
    secret = bytearray(secret or draw(64))
    set_id = draw(4)
    return secret, [rk.Part(n, key_id, set_id, y) for n, y in enumerate(rk.split_secret(secret, draw), 1)]


def joined(a, b):
    return rk.join_shares(a.number, a.share, b.number, b.share)


class Sharing(unittest.TestCase):
    def test_the_field_is_the_field_of_fips_197(self):
        self.assertEqual(rk.gf_mul(0x57, 0x83), 0xC1)
        self.assertEqual(rk.gf_mul(0x57, 0x13), 0xFE)
        for a in range(256):
            for b in range(256):
                long = 0
                for i in range(8):
                    long ^= (a << i) if b >> i & 1 else 0
                for i in range(14, 7, -1):
                    long ^= (0x11B << (i - 8)) if long >> i & 1 else 0
                self.assertEqual(rk.gf_mul(a, b), long)
        self.assertEqual(rk.gf_inv(0x53), 0xCA)
        self.assertEqual([rk.gf_mul(a, rk.gf_inv(a)) for a in range(256)], [0] + [1] * 255)

    def test_the_known_splits_of_libs_crypto_come_out(self):
        def counter(n):
            value, out = 7, []
            for _ in range(n):
                out.append(value)
                value = (value * 5 + 1) % 256
            return bytes(out)

        self.assertEqual([y.hex() for y in rk.split_secret(b"Azlin", counter)], ["465ed9e3dd", "4f321d6613", "4816a8eca0"])
        rising = lambda n: bytes(range(0x80, 0x80 + n))
        self.assertEqual(
            [y.hex() for y in rk.split_secret(bytes.fromhex("303132333435363738393a3b3c3d3e3f"), rising)],
            ["b0" * 16, "2b282d2e27242122333035363f3c393a", "aba9afada3a1a7a5bbb9bfbdb3b1b7b5"],
        )

    def test_every_pair_gives_the_secret_in_both_orders(self):
        for seed in range(50):
            secret, parts = made(str(seed))
            for a in parts:
                for b in parts:
                    if a is not b:
                        self.assertEqual(joined(a, b), secret)

    def test_one_share_fits_every_secret_equally(self):
        # exact: over the 256 values of the coefficient, the byte of a share takes every value once, whatever the secret
        for secret in range(256):
            columns = list(zip(*(tuple(y[0] for y in rk.split_secret(bytes([secret]), lambda n, c=c: bytes([c]))) for c in range(256))))
            for column in columns:
                self.assertEqual(sorted(column), list(range(256)))

    def test_one_share_says_nothing_in_the_statistics(self):
        # chi-square of the bytes of each share for two extreme secrets, drawn from the source of the system
        for secret in (bytes(64), b"\xff" * 64):
            counts = [[0] * 256 for _ in range(3)]
            rounds = 600
            for _ in range(rounds):
                for n, y in enumerate(rk.split_secret(secret)):
                    for value in y:
                        counts[n][value] += 1
            for row in counts:
                expected = rounds * 64 / 256
                chi = sum((c - expected) ** 2 / expected for c in row)
                self.assertLess(abs(chi - 255), 6 * (2 * 255) ** 0.5, "255 degrees of freedom, six standard deviations")

    def test_the_text_of_a_part_shows_nothing_of_the_secret_but_the_share(self):
        # two secrets, the same draws: the parts differ in the share and its checksum only
        _, one = made("same", secret=bytes(64))
        _, two = made("same", secret=b"\x01" * 64)
        for a, b in zip(one, two):
            x, y = rk.from_base32(a.text()), rk.from_base32(b.text())
            self.assertEqual(x[:22], y[:22])
            self.assertEqual(rk.part_checksum(x[:-4]), x[-4:])
        # and a part alone can be completed to any secret at all
        _, parts = made("any")
        wanted = bytes(range(64))
        coefficient = bytes(rk.gf_mul(y ^ w, rk.gf_inv(2)) for y, w in zip(parts[1].share, wanted))
        self.assertEqual(rk.split_secret(wanted, lambda n: coefficient)[1], parts[1].share)

    def test_a_short_draw_makes_nothing(self):
        with self.assertRaises(rk.Stop):
            rk.split_secret(bytes(64), lambda n: b"\x01" * (n - 1))

    def test_two_splits_of_one_secret_differ(self):
        secret = bytes(range(64))
        self.assertNotEqual(rk.split_secret(secret), rk.split_secret(secret))


class Text(unittest.TestCase):
    def setUp(self):
        self.secret, self.parts = made()

    def typed(self, lines):
        data = ""
        for n, line in enumerate(lines, 1):
            data += rk.line_data(n, line, data)
        return rk.part_from_text(data)

    def test_a_part_goes_through_text_page_and_qr(self):
        for part in self.parts:
            page = rk.page_text(part, DATE)
            self.assertTrue(all(len(row) < 80 for row in page.splitlines()))
            for back in (self.typed(part.lines()), rk.part_from_page(page), rk.part_from_qr(rk.QR_PREFIX + part.text())):
                self.assertEqual((back.number, back.key_id, back.set_id, back.share), (part.number, ID, part.set_id, part.share))

    def test_how_a_person_types_does_not_matter(self):
        lines = [rk.grouped(line).lower().replace("0", "o").replace("1", "l") for line in self.parts[0].lines()]
        self.assertEqual(self.typed(lines).share, self.parts[0].share)
        self.assertEqual(self.typed(["%d %s" % (n, line) for n, line in enumerate(self.parts[0].lines(), 1)]).share, self.parts[0].share)

    def test_every_wrong_character_and_every_swap_is_found_on_its_line(self):
        for part in self.parts[:2]:
            lines, data = part.lines(), ""
            for n, line in enumerate(lines, 1):
                wrong = [line[:i] + c + line[i + 1:] for i in range(20) for c in rk.ALPHABET if c != line[i]]
                wrong += [line[:i] + line[i + 1] + line[i] + line[i + 2:] for i in range(19) if line[i] != line[i + 1]]
                wrong += [line[4:8] + line[:4] + line[8:], line[:-1], line + "0"]
                for text in wrong:
                    with self.assertRaises(rk.PartError):
                        rk.line_data(n, text, data)
                data += line[:16]

    def test_a_line_of_another_part_or_place_is_refused(self):
        one, two = self.parts[0].lines(), self.parts[1].lines()
        for n in range(2, 10):
            before = "".join(line[:16] for line in one[: n - 1])
            with self.assertRaises(rk.PartError):
                rk.line_data(n, two[n - 1], before)
            with self.assertRaises(rk.PartError):
                rk.line_data(n, one[n - 2], before)

    def test_a_damaged_qr_text_or_page_is_refused(self):
        text = self.parts[0].text()
        for i in range(144):
            other = "0" if text[i] != "0" else "1"
            with self.assertRaises(rk.PartError):
                rk.part_from_qr(rk.QR_PREFIX + text[:i] + other + text[i + 1:])
        page = rk.page_text(self.parts[0], DATE)
        rows = page.splitlines()
        for bad in (rows[:8] + rows[9:], rows[:5] + [rows[6], rows[5]] + rows[7:], ["x"] * 9, []):
            with self.assertRaises(rk.PartError):
                rk.part_from_page("\n".join(bad))
        for payload in ("", "AZPART1:", "HTTPS://AZLIN.IO", "AZPART1:" + "U" * 144, "AZPART1:" + text + "0"):
            with self.assertRaises(rk.PartError):
                rk.part_from_qr(payload)

    def test_parts_that_do_not_belong_together_are_refused(self):
        _, other_run = made("b", secret=self.secret)
        _, other_key = made("c", key_id="00" * 16)
        rk.check_member(self.parts[1], [self.parts[0]], ID)
        for part, others in ((self.parts[0], self.parts[:1]), (other_run[1], self.parts[:1]), (other_key[1], self.parts[:1]), (other_key[0], [])):
            with self.assertRaises(rk.PartError):
                rk.check_member(part, others, ID)

    def test_another_version_and_another_number_are_refused(self):
        raw = rk.from_base32(self.parts[0].text())
        for at, value in ((0, 2), (1, 0), (1, 4)):
            body = bytearray(raw[:-4])
            body[at] = value
            with self.assertRaises(rk.PartError):
                rk.part_from_text(rk.to_base32(bytes(body) + rk.part_checksum(bytes(body))))


class Paper(unittest.TestCase):
    def test_the_qr_code_of_the_page_is_read_from_its_picture(self):
        for seed in "pqrstu":
            part = made(seed)[1][ord(seed) % 3]
            code, jpeg = rk.helper("page", rk.page_pdf(part, DATE))
            self.assertEqual(code, 0)
            code, text = rk.helper("read", jpeg)
            self.assertEqual(code, 0)
            self.assertEqual(rk.part_from_qr(text.decode()).share, part.share)

    def test_a_picture_without_a_part_gives_nothing(self):
        self.assertEqual(rk.helper("read", b"no picture")[0], 3)

    def test_every_mask_is_a_qr_code(self):
        # the mask with the lowest penalty is taken; the reader must not depend on which one that is
        part, kept = made("mask")[1][0], rk.qr_penalty
        for wanted in range(8):
            turn = iter(range(8))
            rk.qr_penalty = lambda m: 0 if next(turn) == wanted else 1
            try:
                pdf = rk.page_pdf(part, DATE)
            finally:
                rk.qr_penalty = kept
            self.assertEqual(rk.part_from_qr(rk.helper("read", rk.helper("page", pdf)[1])[1].decode()).share, part.share)


class Stick(unittest.TestCase):
    def setUp(self):
        self.folder = os.path.realpath(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)
        self.part = made()[1][1]

    def facts(self, folder, **changed):
        about = {"MountPoint": folder, "Internal": False, "BusProtocol": "USB", "FilesystemType": "exfat", "WritableVolume": True, "ParentWholeDisk": "disk999"}
        about.update(changed)
        return about

    def test_a_part_goes_to_the_stick_and_back_and_no_second_one_does(self):
        rk.write_to_stick(self.folder, self.part, DATE, self.facts)
        self.assertEqual(rk.read_from_stick(self.folder).share, self.part.share)
        for number in (0, 1):
            with self.assertRaisesRegex(rk.PartError, "already"):
                rk.write_to_stick(self.folder, made()[1][number], DATE, self.facts)
        os.mkdir(os.path.join(self.folder, "old"))
        os.rename(rk.part_files(self.folder)[0], os.path.join(self.folder, "old", "x" + rk.STICK_SUFFIX))
        with self.assertRaisesRegex(rk.PartError, "already"):
            rk.write_to_stick(self.folder, self.part, DATE, self.facts)

    def test_what_is_no_stick_is_refused(self):
        for changed in ({"Internal": True}, {"Internal": None}, {"BusProtocol": "Disk Image"}, {"BusProtocol": "Apple Fabric"}, {"FilesystemType": "apfs"},
                        {"WritableVolume": False}, {"MountPoint": "/"}):
            with self.assertRaises(rk.PartError):
                rk.write_to_stick(self.folder, self.part, DATE, lambda f: self.facts(f, **changed))
        os.mkdir(os.path.join(self.folder, "Backups.backupdb"))
        with self.assertRaises(rk.PartError):
            rk.write_to_stick(self.folder, self.part, DATE, self.facts)
        self.assertEqual(rk.part_files(self.folder), [])

    def test_the_disk_of_the_mac_a_cloud_folder_and_a_disk_image_are_refused_for_real(self):
        home = os.path.expanduser("~")
        for folder in ("/", home, os.path.join(home, "Library/Mobile Documents"), "/Volumes/Macintosh HD", self.folder, "/Volumes/not there"):
            with self.assertRaises(rk.PartError):
                rk.write_to_stick(folder, self.part, DATE)
        with rk.RamDisk() as folder:
            with self.assertRaises(rk.PartError):
                rk.write_to_stick(folder, self.part, DATE)
            self.assertEqual(rk.part_files(folder), [])


class Printing(unittest.TestCase):
    def printer(self, formats):
        folder = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, folder)
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        process = subprocess.Popen(["/usr/bin/ippeveprinter", "-r", "off", "-k", "-n", "localhost", "-d", folder, "-p", str(port), "-f", formats, "custody test"],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(process.wait)
        self.addCleanup(process.terminate)
        for _ in range(50):
            with contextlib.suppress(OSError):
                socket.create_connection(("127.0.0.1", port), 1).close()
                break
            time.sleep(0.1)
        return port, folder

    def one_file(self, folder):
        files = [os.path.join(where, name) for where, _, names in os.walk(folder) for name in names]
        self.assertEqual(len(files), 1, files)
        with open(files[0], "rb") as file:
            return file.read()

    def test_a_printer_that_takes_pdf_gets_the_page(self):
        port, folder = self.printer("application/pdf,image/jpeg")
        pdf = rk.page_pdf(made()[1][0], DATE)
        rk.Printer("ipp://127.0.0.1:%d/ipp/print" % port).print_page(pdf)
        self.assertEqual(self.one_file(folder), pdf)

    def test_a_printer_that_takes_jpeg_only_gets_a_picture(self):
        port, folder = self.printer("image/jpeg")
        part = made()[1][2]
        rk.Printer("ipp://127.0.0.1:%d/ipp/print" % port).print_page(rk.page_pdf(part, DATE))
        self.assertEqual(rk.part_from_qr(rk.helper("read", self.one_file(folder))[1].decode()).share, part.share)

    def test_the_page_goes_over_tls(self):
        port, folder = self.printer("application/pdf")
        pem = os.path.join(folder, "..", os.path.basename(folder) + ".pem")
        subprocess.run(["/usr/bin/openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=printer", "-keyout", pem, "-out", pem + ".crt"],
                       check=True, stderr=subprocess.DEVNULL)
        self.addCleanup(os.unlink, pem)
        self.addCleanup(os.unlink, pem + ".crt")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(pem + ".crt", pem)
        server = socket.create_server(("127.0.0.1", 0))
        self.addCleanup(server.close)

        def pump(a, b):
            with contextlib.suppress(OSError, ValueError):
                for data in iter(lambda: a.recv(65536), b""):
                    b.sendall(data)
            with contextlib.suppress(OSError):
                b.shutdown(socket.SHUT_WR)
            a.close()

        def serve():
            with contextlib.suppress(OSError):
                while True:
                    outside = context.wrap_socket(server.accept()[0], server_side=True)
                    inside = socket.create_connection(("127.0.0.1", port))
                    for pair in ((outside, inside), (inside, outside)):
                        threading.Thread(target=pump, args=pair, daemon=True).start()

        threading.Thread(target=serve, daemon=True).start()
        pdf = rk.page_pdf(made()[1][1], DATE)
        rk.Printer("ipps://127.0.0.1:%d/ipp/print" % server.getsockname()[1]).print_page(pdf)
        self.assertEqual(self.one_file(folder), pdf)

    def test_a_print_queue_and_an_open_line_are_refused(self):
        for address in ("ipp://printer.local/ipp/print", "ipps://mac.local:631/printers/Office", "ipps://mac.local/classes/All", "http://x/", "lp0", "", "ipps://h:99999/", "/tmp/x"):
            with self.assertRaises(rk.PartError):
                rk.Printer(address)
        rk.Printer("ipps://printer.local/ipp/print")
        rk.Printer("ipps://192.168.1.20:631/ipp/print")

    def test_a_printer_that_is_off_is_said(self):
        with self.assertRaisesRegex(rk.PartError, "reached"):
            rk.Printer("ipps://127.0.0.1:9/ipp/print").print_page(b"")


class Place(unittest.TestCase):
    def check(self, names, environment, account=rk.ACCOUNT, key_id=ID):
        kept = os.isatty
        os.isatty = lambda _: True
        try:
            rk.check_place(types.SimpleNamespace(account=account, key_id=key_id), lambda: names, environment)
        finally:
            os.isatty = kept

    def test_the_release_key_needs_a_window_of_terminal_with_nothing_in_between(self):
        good = {"TERM_PROGRAM": "Apple_Terminal"}
        self.check(["zsh", "login", "Terminal"], good)
        self.check(["bash", "zsh", "login", "Terminal"], good)
        for names, environment in ((["zsh", "claude", "zsh", "login", "Terminal"], good), (["zsh", "tmux"], good), (["zsh", "script", "zsh", "login", "Terminal"], good),
                                   (["zsh", "login"], good), ([], good), (["zsh", "login", "Terminal"], {}), (["zsh", "sshd"], good)):
            for account, key_id in ((rk.ACCOUNT, ID), ("custody-test", rk.KEY_ID), (rk.ACCOUNT, rk.KEY_ID)):
                with self.assertRaises(rk.Stop):
                    self.check(names, environment, account, key_id)
        self.check([], {}, "custody-test", ID)

    def test_the_programs_above_are_found(self):
        self.assertTrue(rk.ancestors())


class Terminal:
    """The program in a pseudo terminal of 80 x 24, and what a person sees there."""

    def __init__(self, arguments):
        self.main, self.second, self.on_second, self.ever = [""], [""] * 25, False, set()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execv("/usr/bin/python3", ["/usr/bin/python3", "-I", "-B", os.path.join(HERE, "release_key_custody.py")] + arguments)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        self.status = None

    def feed(self, text):
        for piece in re.findall(r"\x1b\[[?0-9;]*[A-Za-z]|[^\x1b]+", text):
            if piece == "\x1b[?1049h":
                self.on_second = True
            elif piece == "\x1b[?1049l":
                assert not any(self.second), "the second screen is not cleared"
                self.on_second = False
            elif piece == "\x1b[2J":
                self.second = [""] * 25
            elif piece.endswith("H") and piece.startswith("\x1b"):
                self.row = int(piece[2:-1].split(";")[0] or 1)
            elif piece == "\x1b[K":
                self.second[self.row] = ""
            elif self.on_second:
                assert "\n" not in piece and "\r" not in piece, "a line feed can scroll the second screen"
                assert self.row <= 24 and len(piece) < 80, "outside of the screen"
                self.second[self.row] = piece
                self.ever.add(piece)
            else:
                self.main[-1] += piece

    def read(self, wait):
        if select.select([self.fd], [], [], wait)[0]:
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                data = b""
            if not data:
                self.status = os.waitstatus_to_exitcode(os.waitpid(self.pid, 0)[1])
                return
            self.feed(data.decode())

    def wait(self, text, seconds=60):
        end = time.monotonic() + seconds
        while time.monotonic() < end and self.status is None:
            if any(text in row for row in self.second):
                return self
            self.read(0.2)
        raise AssertionError("%r did not come. Second screen:\n%s\nMain screen:\n%s" % (text, "\n".join(self.second), "".join(self.main)))

    def type(self, text):
        os.write(self.fd, text.encode())
        return self

    def end(self, seconds=60):
        end = time.monotonic() + seconds
        while self.status is None and time.monotonic() < end:
            self.read(0.2)
        return self.status, "".join(self.main)


class WithKey(unittest.TestCase):
    """A key made by azlin_sign and two keychain files, one with the key, one empty."""

    @classmethod
    def setUpClass(cls):
        cls.folder = os.path.realpath(tempfile.mkdtemp())
        cls.addClassCleanup(shutil.rmtree, cls.folder)
        cls.signer = rk.find_signer(BIN)[0]
        cls.keys = [cls.new_key(name) for name in ("one", "two")]
        cls.full, cls.empty = (cls.new_keychain(name) for name in ("full", "empty"))
        cls.options = cls.make_options(cls.keys[0], cls.full)
        rk.keychain_store(cls.options, bytearray(cls.keys[0][0]))

    @classmethod
    def new_key(cls, name):
        secret, public = os.path.join(cls.folder, name + ".secret"), os.path.join(cls.folder, name + ".pub")
        said = subprocess.run([cls.signer, "keygen", secret, public], check=True, stdout=subprocess.PIPE).stdout.decode()
        with open(secret, "rb") as file:
            return file.read(), public, said.split()[-1]

    @classmethod
    def new_keychain(cls, name):
        path = os.path.join(cls.folder, name + ".keychain-db")
        subprocess.run([rk.SECURITY, "create-keychain", "-p", "test", path], check=True)
        subprocess.run([rk.SECURITY, "set-keychain-settings", path], check=True)
        cls.addClassCleanup(subprocess.run, [rk.SECURITY, "delete-keychain", path])
        return path

    @classmethod
    def make_options(cls, key, keychain):
        return types.SimpleNamespace(bin=BIN, public=key[1], key_id=key[2], account="custody-test", service="custody-test-key", keychain=keychain, printer=None)

    def arguments(self, command, keychain=None):
        options = self.options
        given = ["--public", options.public, "--key-id", options.key_id, "--account", options.account, "--service", options.service]
        return [command] + given + (["--bin", BIN] if BIN else []) + ["--keychain", keychain or self.full]

    def test_the_keychain_gives_the_key_back(self):
        self.assertEqual(rk.keychain_read(self.options), self.keys[0][0])

    def test_a_damaged_keychain_item_is_refused(self):
        keychain = self.new_keychain("damaged")
        options = self.make_options(self.keys[0], keychain)
        rk.keychain_store(options, bytearray(self.keys[0][0]))
        subprocess.run([rk.SECURITY, "add-generic-password", "-U", "-a", options.account, "-s", options.service + "-part1", "-w", "00" * 64, keychain], check=True)
        with self.assertRaisesRegex(rk.Stop, "damaged"):
            rk.keychain_read(options)

    def test_the_proof_takes_the_right_key_only(self):
        disks = lambda: subprocess.run([rk.HDIUTIL, "info"], stdout=subprocess.PIPE).stdout.count(b"ram://")
        before = disks()
        self.assertTrue(rk.prove(bytearray(self.keys[0][0]), self.options))
        self.assertFalse(rk.prove(bytearray(self.keys[1][0]), self.options))
        self.assertFalse(rk.prove(bytearray(63), self.options))
        swapped = self.make_options(self.keys[1], self.full)
        swapped.key_id = self.keys[0][2]
        self.assertFalse(rk.prove(bytearray(self.keys[1][0]), swapped), "another public key under the id of the first")
        self.assertEqual(disks(), before, "a RAM disk stayed behind")

    def test_no_program_gets_the_secret_in_its_arguments_or_environment(self):
        seen, kept = [], subprocess.run

        def spy(arguments, **more):
            seen.append(" ".join(arguments) + str(more["env"]))
            return kept(arguments, **more)

        keychain = self.new_keychain("spy")
        subprocess.run = spy
        try:
            options = self.make_options(self.keys[0], keychain)
            rk.keychain_store(options, bytearray(self.keys[0][0]))
            self.assertTrue(rk.prove(rk.keychain_read(options), options))
        finally:
            subprocess.run = kept
        self.assertGreater(len(seen), 8)
        digits = self.keys[0][0].hex()
        for call in seen:
            self.assertNotIn(digits[:16], call)
            self.assertNotIn(hashlib.sha256(digits.encode()).hexdigest()[:16], call)

    def type_part(self, screen, lines):
        screen.wait("1, 2 or 3").type("1\r")
        for n, line in enumerate(lines, 1):
            screen.wait("%d  " % n).type(line)
            screen.wait(line[-4:]).type("\r")

    def test_split_by_hand_then_check_then_restore(self):
        screen = Terminal(self.arguments("split"))
        screen.wait("Enter to read the key").type("\r")
        written = []
        for number in (1, 2, 3):
            screen.wait("PART %d OF 3" % number).wait("1, 2 or 3").type("2\r")
            screen.wait("part %d of 3" % number).wait("Enter when it is written")
            written.append([re.sub(r"\s", "", row)[1:] for row in screen.second if re.match(r"^     [1-9]   ", row)])
            self.assertEqual(len(written[-1]), 9)
            screen.type("\r").wait("Done. Put it into its envelope: part %d" % number).wait("next part").type("\r")
        # the test at the end of the split: parts 3 and 1, a wrong line, the same part twice, then the third part
        screen.wait("Enter to test").type("\r")
        screen.wait("FIRST PART").wait("1, 2 or 3").type("1\r")
        screen.wait("1  ").type("0" * 20 + "\r").wait("line 1 is not right")
        for n, line in enumerate(written[2], 1):
            screen.wait("%d  " % n).type(line.lower())
            screen.wait(line[-4:]).type("\r")
        screen.wait("SECOND PART (part 3 is read)")
        self.type_part(screen, written[2])
        screen.wait("part 3 again")
        self.type_part(screen, written[0])
        screen.wait("GIVE THE RELEASE KEY", 90)
        self.type_part(screen, written[1])
        status, said = screen.end()
        self.assertEqual(status, 0, said)
        self.assertIn("GOOD: parts 1 and 2 and 3", said)
        self.assertEqual(said.count("\n"), 1)

        for pair in ((0, 1), (0, 2), (2, 1)):
            keychain = self.new_keychain("restore%d%d" % pair)
            screen = Terminal(self.arguments("restore", keychain))
            for number in pair:
                self.type_part(screen, written[number])
                screen.wait("SECOND PART") if number == pair[0] else None
            status, said = screen.end(90)
            self.assertEqual(status, 0, said)
            self.assertIn("is in the keychain again", said)
            self.assertEqual(rk.keychain_read(self.make_options(self.keys[0], keychain)), self.keys[0][0])

        secret = self.keys[0][0].hex()
        self.assertFalse([row for row in screen.ever if secret[:12] in row.lower().replace(" ", "")])

    def test_restore_leaves_a_keychain_with_the_key_alone(self):
        status, said = Terminal(self.arguments("restore")).end()
        self.assertEqual(status, 1)
        self.assertIn("already", said)

    def test_parts_of_another_key_do_not_pass_the_proof(self):
        # intact parts, the right key id written on them, but the secret of another key
        _, parts = made("forged", key_id=self.options.key_id, secret=self.keys[1][0])
        screen = Terminal(self.arguments("check"))
        self.type_part(screen, parts[0].lines())
        screen.wait("SECOND PART")
        self.type_part(screen, parts[1].lines())
        status, said = screen.end()
        self.assertEqual(status, 1)
        self.assertIn("do not give the release key", said)

    def test_a_stop_in_the_middle_clears_the_screen_and_says_what_to_destroy(self):
        for ending in ("\x03", signal.SIGTERM, signal.SIGHUP):
            screen = Terminal(self.arguments("split"))
            screen.wait("Enter to read the key").type("\r")
            screen.wait("PART 1 OF 3").wait("1, 2 or 3").type("2\r").wait("Enter when it is written").type("\r")
            screen.wait("next part").type("\r").wait("PART 2 OF 3").wait("1, 2 or 3").type("2\r").wait("Enter when it is written")
            screen.type(ending) if isinstance(ending, str) else os.kill(screen.pid, ending)
            status, said = screen.end()
            self.assertIn(status, (1, 130))
            self.assertIn("Destroy what was made in this run (part 1)", said)
            self.assertFalse(screen.on_second)

    def test_the_real_key_id_is_refused_here(self):
        status, said = Terminal(["check"]).end()
        self.assertEqual(status, 1)
        self.assertIn("start this yourself in a new window of the app Terminal", said)

    def test_an_error_in_the_program_shows_no_traceback(self):
        kept, rk.command_check = rk.command_check, lambda options: {}[b"secret"]
        said, place = io.StringIO(), rk.check_place
        rk.check_place = lambda options: None
        handlers = [(s, signal.getsignal(s)) for s in (signal.SIGTERM, signal.SIGHUP, signal.SIGTSTP)]
        try:
            with contextlib.redirect_stdout(said):
                self.assertEqual(rk.main(["check"]), 1)
        finally:
            rk.command_check, rk.check_place = kept, place
            for number, handler in handlers:
                signal.signal(number, handler)
        self.assertNotIn("secret", said.getvalue())
        self.assertIn("KeyError", said.getvalue())


if __name__ == "__main__":
    if "--bin" in sys.argv:
        at = sys.argv.index("--bin")
        BIN = os.path.abspath(sys.argv[at + 1])
        del sys.argv[at:at + 2]
    unittest.main(verbosity=2)
