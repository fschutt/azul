"""Tests of release_key_custody.py with keys of their own.

    python3 -I -B scripts/release_custody/test_release_key_custody.py --bin FOLDER [test names]

FOLDER holds azlin_sign and azlin_verify (cargo build --release -p azlin-crypto --features os-rng --example azlin_sign --example azlin_verify).
No test calls `security` or opens a keychain: the four keychain functions, the RAM disk and the check of the place are replaced
(see `stand_ins`), so the tests run on Linux too. They end programs by signals: run them on a server, not on somebody's desk.
What only macOS has (the QR code in a picture, the RAM disk, diskutil) runs with --mac; that makes no window and no question.
"""

import contextlib
import fcntl
import hashlib
import http.server
import importlib.util
import inspect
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
only_mac = unittest.skipUnless("--mac" in sys.argv, "needs --mac on a Mac")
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
    own = draw(64)
    secret = bytearray(secret or own)
    return secret, rk.make_parts(secret, key_id, draw)


def stand_ins(state):
    """Puts files in the folder `state` in the place of the keychain, the RAM disk and the USB sticks. `state/how` changes what they do."""
    keychain, sticks, ram = (os.path.join(state, name) for name in ("keychain", "sticks", "ram"))
    for folder in (keychain, sticks, ram):
        os.makedirs(folder, exist_ok=True)

    def how(word):
        with contextlib.suppress(OSError), open(os.path.join(state, "how")) as file:
            return word in file.read().split()
        return False

    def has(name):
        return os.path.exists(os.path.join(keychain, name))

    def get(name):
        if not has(name) or how("locked"):
            return None
        with open(os.path.join(keychain, name), "rb") as file:
            return file.read()

    def add(name, value):
        if has(name) or how("full"):
            return
        with open(os.path.join(keychain, name), "wb") as file:
            file.write(value[:-1] if how("damaging") else value)
        if how("interrupted"):  # Ctrl-C while the first item is written
            os.kill(os.getpid(), signal.SIGINT)

    class Ram:
        left = None

        def __enter__(self):
            self.folder = tempfile.mkdtemp(dir=ram)
            return self.folder

        def __exit__(self, *_):
            shutil.rmtree(self.folder)

    rk.keychain_has, rk.keychain_get, rk.keychain_add = has, get, add
    rk.keychain_delete = lambda name: os.unlink(os.path.join(keychain, name))
    rk.RamDisk = Ram
    rk.check_place = lambda: None
    rk.file_vault_is_off = lambda: how("filevault-off")
    rk.volumes = lambda: sorted(os.path.join(sticks, name) for name in os.listdir(sticks))
    rk.volume_facts = lambda folder: {"MountPoint": folder, "Internal": False, "BusProtocol": "USB", "FilesystemType": "apfs" if "BACKUP" in folder else "exfat", "WritableVolume": True}
    rk.eject = lambda disk: True
    rk.find_printers = lambda: []
    os.path.ismount = lambda folder: True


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

    def test_the_random_bytes_are_those_of_the_system(self):
        for function in (rk.make_parts, rk.split_secret):
            self.assertIs(inspect.signature(function).parameters["draw"].default, os.urandom)
        asked, secret = [], bytes(64)
        rk.make_parts(secret, ID, lambda n: asked.append(n) or os.urandom(n))
        self.assertEqual(asked, [4, 64], "the set id and one coefficient for each byte, each a draw of its own")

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


@only_mac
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
        self.changed, self.sent = {}, []
        self.real = rk.volume_facts, rk.eject
        rk.volume_facts = lambda folder: dict({"MountPoint": folder, "Internal": False, "BusProtocol": "USB", "FilesystemType": "exfat", "WritableVolume": True, "ParentWholeDisk": "disk999"}, **self.changed)
        rk.eject = lambda disk: disk == "disk999"
        self.addCleanup(self.put_back)

    def put_back(self):
        rk.volume_facts, rk.eject = self.real

    def write(self, part):
        return rk.write_to_stick(self.folder, part, DATE, lambda: self.sent.append(part.number))

    def test_a_part_goes_to_the_stick_and_back_and_no_second_one_does(self):
        self.assertTrue(self.write(self.part))
        self.assertEqual(rk.read_from_stick(self.folder).share, self.part.share)
        for number in (0, 1):
            with self.assertRaisesRegex(rk.PartError, "already"):
                self.write(made()[1][number])
        os.mkdir(os.path.join(self.folder, "old"))
        os.rename(rk.part_files(self.folder)[0], os.path.join(self.folder, "old", "x" + rk.STICK_SUFFIX))
        with self.assertRaisesRegex(rk.PartError, "already"):
            self.write(self.part)
        self.assertEqual(self.sent, [2])

    def test_what_is_no_stick_is_refused(self):
        for changed in ({"Internal": True}, {"Internal": None}, {"BusProtocol": "Disk Image"}, {"BusProtocol": "Apple Fabric"}, {"FilesystemType": "apfs"},
                        {"WritableVolume": False}, {"MountPoint": "/"}):
            self.changed = changed
            with self.assertRaises(rk.PartError):
                self.write(self.part)
        self.changed = {}
        os.mkdir(os.path.join(self.folder, "Backups.backupdb"))
        with self.assertRaises(rk.PartError):
            self.write(self.part)
        self.assertEqual((rk.part_files(self.folder), self.sent), ([], []))

    def test_a_stick_that_gives_back_something_else_keeps_no_part(self):
        real = os.read
        os.read = lambda file, most: real(file, most)[:-1]
        try:
            with self.assertRaisesRegex(rk.PartError, "destroy"):
                self.write(self.part)
        finally:
            os.read = real
        self.assertEqual((rk.part_files(self.folder), self.sent), ([], [2]), "it counts as given out all the same")

    @only_mac
    def test_the_disk_of_the_mac_a_cloud_folder_and_a_disk_image_are_refused_for_real(self):
        self.put_back()
        home = os.path.expanduser("~")
        for folder in ("/", home, os.path.join(home, "Library/Mobile Documents"), "/Volumes/Macintosh HD", self.folder, "/Volumes/not there"):
            with self.assertRaises(rk.PartError):
                rk.write_to_stick(folder, self.part, DATE)
        with rk.RamDisk() as folder:
            with self.assertRaises(rk.PartError):
                rk.write_to_stick(folder, self.part, DATE)
            self.assertEqual(rk.part_files(folder), [])


class FakePrinter(http.server.BaseHTTPRequestHandler):
    """A printer on this machine: `server.kinds` is what it takes, `server.states` the states of the job, one for each question."""

    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        operation, server = struct.unpack(">H", body[2:4])[0], self.server
        server.operations.append(operation)
        out = b"\x02\x00\x00\x00\x00\x00\x00\x01\x01" + rk.ipp_attribute(0x47, "attributes-charset", "utf-8")
        if operation == 0x0B:
            out += b"\x04" + b"".join(rk.ipp_attribute(0x49, "" if i else "document-format-supported", kind) for i, kind in enumerate(server.kinds))
        elif operation == 0x02:
            assert rk.ipp_attribute(0x21, "copies", 1) in body and rk.ipp_attribute(0x44, "sides", "one-sided") in body
            server.pages.append(body[body.index(b"%PDF"):])
            out += b"\x02" + rk.ipp_attribute(0x21, "job-id", 77)
        elif operation == 0x09:
            assert rk.ipp_attribute(0x21, "job-id", 77) in body
            state = server.states.pop(0) if len(server.states) > 1 else server.states[0]
            out += b"\x02" + rk.ipp_attribute(0x23, "job-state", state)
        elif operation == 0x08:
            assert rk.ipp_attribute(0x21, "job-id", 77) in body
            server.pages.clear()
        out += b"\x03"
        self.send_response(200)
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def log_message(self, *_):
        pass


def fake_printer(test, states=(5, 9), kinds=("image/urf", "application/pdf"), tls=False):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), FakePrinter)
    server.kinds, server.states, server.operations, server.pages = kinds, list(states), [], []
    if tls:
        folder = tempfile.mkdtemp()
        test.addCleanup(shutil.rmtree, folder)
        pem = os.path.join(folder, "pem")
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=printer", "-keyout", pem, "-out", pem + ".crt"], check=True, stderr=subprocess.DEVNULL)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(pem + ".crt", pem)
        server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    test.addCleanup(server.server_close)
    test.addCleanup(server.shutdown)
    server.uri = "%s://127.0.0.1:%d/ipp/print" % ("ipps" if tls else "ipp", server.server_address[1])
    return server


class Printing(unittest.TestCase):
    def test_the_page_is_printed_once_over_tls(self):
        server, pdf, sent = fake_printer(self, tls=True), rk.page_pdf(made()[1][1], DATE), []
        rk.Printer(server.uri).print_page(pdf, lambda: sent.append(1))
        self.assertEqual((server.pages, server.operations, sent), ([pdf], [0x0B, 0x02, 0x09, 0x09], [1]))

    def test_a_page_that_does_not_come_out_is_cancelled(self):
        for states, wait in (((5,), 2), ((6,), 2), ((5, 8), 9), ((7,), 9)):
            server = fake_printer(self, states)
            with self.assertRaises(rk.PartError):
                rk.Printer(server.uri).print_page(rk.page_pdf(made()[1][1], DATE), wait=wait)
            self.assertEqual((server.operations[-1], server.pages), (0x08, []))

    def test_a_stop_while_it_prints_cancels_the_page(self):
        server = fake_printer(self, (5,))
        real, rk.time.sleep = rk.time.sleep, lambda seconds: (_ for _ in ()).throw(KeyboardInterrupt())
        try:
            with self.assertRaises(KeyboardInterrupt):
                rk.Printer(server.uri).print_page(rk.page_pdf(made()[1][1], DATE))
        finally:
            rk.time.sleep = real
        self.assertEqual((server.operations[-1], server.pages), (0x08, []))

    def test_a_printer_that_takes_no_page_of_ours_gets_none(self):
        server, sent = fake_printer(self, kinds=("image/urf",)), []
        with self.assertRaises(rk.PartError):
            rk.Printer(server.uri).print_page(b"", lambda: sent.append(1))
        self.assertEqual((server.operations, sent), ([0x0B], []))

    @only_mac
    def test_the_virtual_printer_of_cups_gets_the_page(self):
        part = made()[1][2]
        for kinds in ("application/pdf,image/jpeg", "image/jpeg"):
            folder = tempfile.mkdtemp()
            self.addCleanup(shutil.rmtree, folder)
            with socket.socket() as probe:
                probe.bind(("127.0.0.1", 0))
                port = probe.getsockname()[1]
            process = subprocess.Popen(["/usr/bin/ippeveprinter", "-r", "off", "-k", "-n", "localhost", "-d", folder, "-p", str(port), "-f", kinds, "custody test"],
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            self.addCleanup(process.wait)
            self.addCleanup(process.terminate)
            for _ in range(50):
                with contextlib.suppress(OSError):
                    socket.create_connection(("127.0.0.1", port), 1).close()
                    break
                time.sleep(0.1)
            pdf = rk.page_pdf(part, DATE)
            rk.Printer("ipp://127.0.0.1:%d/ipp/print" % port).print_page(pdf)
            files = [os.path.join(where, name) for where, _, names in os.walk(folder) for name in names]
            self.assertEqual(len(files), 1, files)
            with open(files[0], "rb") as file:
                got = file.read()
            if got != pdf:
                self.assertEqual(rk.part_from_qr(rk.helper("read", got)[1].decode()).share, part.share)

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
    def check(self, names, environment, kept=False, left=()):
        real = os.isatty, rk.windows_are_kept, os.listdir, os.path.ismount
        os.isatty, rk.windows_are_kept, os.listdir, os.path.ismount = lambda _: True, lambda: kept, lambda _: list(left), lambda path: not path.endswith("0")
        try:
            REAL_CHECK_PLACE(lambda: names, environment)
        finally:
            os.isatty, rk.windows_are_kept, os.listdir, os.path.ismount = real

    def test_the_parts_need_a_window_of_terminal_with_nothing_in_between(self):
        good = {"TERM_PROGRAM": "Apple_Terminal"}
        self.check(["bash", "zsh", "login", "Terminal"], good, left=["Macintosh HD", "STICK", "AZKEY01234560"])
        for names, environment in ((["zsh", "claude", "zsh", "login", "Terminal"], good), (["zsh", "tmux"], good), (["zsh", "script", "zsh", "login", "Terminal"], good),
                                   (["zsh", "login"], good), ([], good), (["zsh", "login", "Terminal"], {}), (["zsh", "sshd"], good)):
            with self.assertRaises(rk.Stop):
                self.check(names, environment)
        with self.assertRaisesRegex(rk.Stop, "content of this window"):
            self.check(["zsh", "login", "Terminal"], good, kept=True)
        with self.assertRaisesRegex(rk.Stop, "AZKEY0123ABCD"):
            self.check(["zsh", "login", "Terminal"], good, left=["AZKEY0123ABCD"])

    def test_the_programs_above_are_found(self):
        self.assertTrue(rk.ancestors())


class Terminal:
    """The program in a pseudo terminal of 80 x 24, and what a person sees there."""

    def __init__(self, arguments):
        self.main, self.second, self.on_second, self.ever = [""], [""] * 25, False, set()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
            os.execv(sys.executable, [sys.executable, "-I", "-B"] + arguments)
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
                os.close(self.fd)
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
    """The commands in a terminal, with two keys that azlin_sign made and the stand-ins for macOS."""

    @classmethod
    def setUpClass(cls):
        cls.folder = os.path.realpath(tempfile.mkdtemp())
        cls.addClassCleanup(shutil.rmtree, cls.folder)
        cls.signer = os.path.join(BIN, "azlin_sign")
        cls.keys = [cls.new_key(name) for name in ("one", "two")]

    @classmethod
    def new_key(cls, name):
        secret, public = os.path.join(cls.folder, name + ".secret"), os.path.join(cls.folder, name + ".pub")
        said = subprocess.run([cls.signer, "keygen", secret, public], check=True, stdout=subprocess.PIPE).stdout.decode()
        with open(secret, "rb") as file:
            return file.read(), public, said.split()[-1]

    def setUp(self):
        self.state = os.path.realpath(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.state)
        self.screens = []
        self.secret, self.public, self.key_id = self.keys[0]
        for name in ("keychain", "sticks"):
            os.mkdir(os.path.join(self.state, name))

    def tearDown(self):
        ram = os.path.join(self.state, "ram")
        self.assertEqual(os.listdir(ram) if os.path.isdir(ram) else [], [], "the RAM disk is still there")
        for screen in self.screens:
            self.assertFalse([row for row in screen.ever if self.secret.hex()[:12] in row.lower().replace(" ", "")])

    def how(self, words):
        with open(os.path.join(self.state, "how"), "w") as file:
            file.write(words)

    def items(self):
        found = {}
        for name in os.listdir(os.path.join(self.state, "keychain")):
            with open(os.path.join(self.state, "keychain", name), "rb") as file:
                found[name] = file.read()
        return found

    def store(self, secret=None):
        digits = (secret or self.secret).hex()
        for name, text in ((rk.SERVICE + "-part1", digits), (rk.SERVICE, "parts-1_digits-128_sha256-" + hashlib.sha256(digits.encode()).hexdigest())):
            with open(os.path.join(self.state, "keychain", name), "w") as file:
                file.write(text)
        return self.items()

    def start(self, command, *more, folder=None):
        screen = Terminal([os.path.abspath(__file__), "--as-program", self.state, command, "--public", self.public, "--key-id", self.key_id, "--bin", folder or BIN] + list(more))
        self.screens.append(screen)
        return screen

    def type_lines(self, screen, lines):
        for n, line in enumerate(lines, 1):
            screen.wait("%d  " % n).type(line)
            screen.wait(line[-4:].upper()).type("\r")

    def type_part(self, screen, lines):
        screen.wait("1, 2 or 3").type("1\r")
        self.type_lines(screen, lines)

    def write_down(self, screen, number):
        """Takes the choice `by hand` and copies the sheet from the screen."""
        screen.wait("PART %d OF 3" % number).wait("1, 2 or 3").type("1\r")
        screen.wait("part %d of 3, set " % number).wait("Enter when it is written")
        lines = [re.sub(r"\s", "", row)[1:] for row in screen.second if re.match(r"^  [1-9]   ", row)]
        self.assertEqual(len(lines), 9)
        screen.type("\r").wait("PART %d: TYPE IT BACK" % number)
        return lines

    def test_split_by_hand_then_check_then_restore(self):
        before = self.store()
        screen = self.start("split")
        screen.wait("Enter to read the key").type("\r")
        sheets = []
        for number in (1, 2, 3):
            sheets.append(self.write_down(screen, number))
            if number == 1:  # a mistake, a line of nothing, back to the menu, and the same sheet again
                screen.type("0" * 20 + "\r").wait("It has to be:   " + " ".join(re.findall("....", sheets[0][0])))
                screen.wait("Enter when the sheet is right").type("\r").wait("Type the 9 lines")
                self.assertFalse([row for row in screen.second if "It has to be" in row], "the right line is still in view")
                screen.type("b\r").wait("DESTROY IT")
                self.assertEqual(self.write_down(screen, 1), sheets[0])
            self.type_lines(screen, [line.lower() for line in sheets[-1]] if number == 2 else sheets[-1])
            screen.wait("Part %d is read back and right" % number)
            screen.type("\r").type("n\r")
        status, said = screen.end()
        self.assertEqual(status, 0, said)
        self.assertIn("GOOD: all three parts are right", said)
        self.assertIn("DESTROY every other sheet, page and stick of today: copies of part 1 were begun", said)
        self.assertNotIn("NOT FINISHED", said)
        self.assertEqual(self.items(), before, "the keychain was changed")

        screen = self.start("check")
        screen.wait("FIRST PART").wait("1, 2 or 3").type("1\r")
        screen.wait("1  ").type("0" * 20 + "\r").wait("line 1 is not right".capitalize()).type("b\r")
        self.type_part(screen, sheets[2])
        screen.wait("SECOND PART (part 3 is read)")
        self.type_part(screen, sheets[2])
        screen.wait("part 3 again")
        self.type_part(screen, sheets[0])
        screen.wait("PARTS 3 AND 1 GIVE THE RELEASE KEY")
        self.type_part(screen, sheets[1])
        status, said = screen.end()
        self.assertEqual(status, 0, said)
        self.assertIn("GOOD: parts 1 and 2 and 3", said)

        for pair in ((0, 1), (0, 2), (2, 1)):
            for name in self.items():
                os.unlink(os.path.join(self.state, "keychain", name))
            screen = self.start("restore")
            self.type_part(screen, sheets[pair[0]])
            screen.wait("SECOND PART")
            self.type_part(screen, sheets[pair[1]])
            status, said = screen.end()
            self.assertEqual(status, 0, said)
            self.assertIn("GOOD: the release key %s is in the keychain" % self.key_id, said)
            self.assertEqual(self.items(), before)

    def test_split_on_a_printer_a_stick_and_by_hand(self):
        self.store()
        server = fake_printer(self)
        for name in ("RED", "BLUE", "BACKUP"):
            os.mkdir(os.path.join(self.state, "sticks", name))
        screen = self.start("split", "--printer", server.uri)
        screen.wait("Enter to read the key").type("\r")
        screen.wait("PART 1 OF 3").wait("1, 2 or 3").type("2\r").wait("easy to read").type("n\r").wait("destroy this page")
        screen.type("2\r").wait("easy to read").type("y\r").wait("READ IT BACK FROM THE PAGE").wait("1 or 2").type("1\r")
        self.assertEqual(len(server.pages), 2)
        page = [re.sub(rb"\s", b"", row)[1:].decode() for row in re.findall(rb"/C 17 Tf [^(]*\((.*?)\) Tj", server.pages[1])]
        self.type_lines(screen, page)
        screen.wait("Part 1 is read back").type("n\r")
        screen.wait("PART 2 OF 3").wait("1, 2 or 3").type("2\r").wait("a printer gets one part only")
        screen.type("3\r").wait("1  BLUE").wait("not taken: ").wait("Number or name").type("GREEN\r").type("BACKUP\r").type("RED\r").wait("was read back").wait("Enter when it is out").type("\r")
        screen.wait("Part 2 is read back").type("n\r")
        screen.wait("PART 3 OF 3").wait("1, 2 or 3").type("3\r").wait("2  RED").type("2\r").wait("already")
        screen.type("3\r").wait("Number or name").type("BLUE\r").wait("Enter when it is out").type("\r").wait("Part 3 is read back").type("n\r")
        screen.wait("Parts 2 and 3 would both be on sticks only")
        self.type_lines(screen, self.write_down(screen, 3))
        screen.wait("Part 3 is read back").type("n\r")
        status, said = screen.end()
        self.assertEqual(status, 0, said)
        self.assertIn("DESTROY every other sheet, page and stick of today: copies of part 1 were", said)
        self.assertEqual(len(server.pages), 2, "a second part went to the printer")
        first = rk.part_from_page("\n".join("%d %s" % (n, " ".join(re.findall("....", line))) for n, line in enumerate(page, 1)))
        other = [rk.read_from_stick(os.path.join(self.state, "sticks", name)) for name in ("RED", "BLUE")]
        for a, b in ((first, other[0]), (first, other[1]), other):
            self.assertEqual(joined(a, b), self.secret)

    def test_the_reading_back_takes_no_older_set(self):
        self.store()
        _, old = made("old", self.key_id, self.secret)
        screen = self.start("split")
        screen.wait("Enter to read the key").type("\r")
        self.write_down(screen, 1)
        self.type_lines(screen, old[0].lines()[:2])  # line 1 is version, number and key id, the set id starts in line 2
        screen.wait("Line 2 is not right").wait("It has to be").type("\r")
        screen.type("\x03")
        self.assertEqual(screen.end()[0], 130)

    def test_what_ends_the_program_clears_the_screen_and_says_what_to_destroy(self):
        self.store()
        for ending in ("\x03", signal.SIGQUIT, signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
            screen = self.start("split")
            screen.wait("Enter to read the key").type("\r")
            sheet = self.write_down(screen, 1)
            self.type_lines(screen, sheet)
            screen.wait("Part 1 is read back").type("n\r").wait("PART 2 OF 3").wait("1, 2 or 3").type("1\r").wait("Enter when it is written")
            screen.type(ending) if isinstance(ending, str) else os.kill(screen.pid, ending)
            status, said = screen.end()
            self.assertIn(status, (1, 130), ending)
            self.assertIn("Copies of part 1, 2 of today may exist", said)
            self.assertFalse(screen.on_second)

    def test_ctrl_backslash_and_ctrl_z_do_nothing(self):
        self.store()
        screen = self.start("split")
        screen.wait("Enter to read the key").type("\x1c\x1a\x1c").type("\r")
        self.write_down(screen, 1)
        screen.type("\x1c\x1a").type("\x1b[A").type("77").wait("1  77")
        os.kill(screen.pid, signal.SIGTSTP)
        screen.type("88").wait("1  7788").type("\x03")
        self.assertEqual(screen.end()[0], 130)

    def test_a_closed_window_ends_the_program(self):
        self.store()
        screen = self.start("split")
        screen.wait("Enter to read the key").type("\r")
        self.write_down(screen, 1)
        os.close(screen.fd)
        for _ in range(100):
            pid, status = os.waitpid(screen.pid, os.WNOHANG)
            if pid:
                break
            time.sleep(0.1)
        self.assertEqual(pid, screen.pid)
        self.assertTrue(os.WIFEXITED(status), "ended by a signal: %d" % status)

    def slow_signer(self, body):
        folder = os.path.join(self.state, "bin")
        os.makedirs(folder, exist_ok=True)
        for name, text in (("azlin_sign", body), ("azlin_verify", 'exec "%s/azlin_verify" "$@"' % BIN)):
            with open(os.path.join(folder, name), "w") as file:
                file.write("#!/bin/bash\n%s\n" % text)
            os.chmod(os.path.join(folder, name), 0o755)
        return folder

    def test_the_key_has_no_file_name_while_it_is_used(self):
        self.store()
        for ending in (signal.SIGQUIT, signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
            screen = self.start("split", folder=self.slow_signer('stat -L -c "%%h %%s %%a" "$2" > %s/seen; exec sleep 30' % self.state))
            screen.wait("Enter to read the key").type("\r")
            seen = os.path.join(self.state, "seen")
            for _ in range(100):
                if os.path.exists(seen) and os.path.getsize(seen):
                    break
                screen.read(0.1)
            with open(seen) as file:
                self.assertEqual(file.read().split(), ["0", "64", "600"], "links, bytes, mode")
            os.unlink(seen)
            names = [name for _, _, files in os.walk(os.path.join(self.state, "ram")) for name in files]
            self.assertEqual(names, ["text"])
            os.kill(screen.pid, ending)
            status, said = screen.end(10)
            self.assertIn(status, (1, 130))
            self.assertNotIn("Destroy", said)
            self.assertEqual(os.listdir(os.path.join(self.state, "ram")), [])

    def test_a_signer_that_fails_does_not_blame_the_parts(self):
        _, parts = made("x", self.key_id, self.secret)
        for body in ("exit 9", "exit 2", "kill -9 $$"):
            screen = self.start("check", folder=self.slow_signer(body))
            self.type_part(screen, parts[0].lines())
            screen.wait("SECOND PART")
            self.type_part(screen, parts[1].lines())
            status, said = screen.end()
            self.assertEqual(status, 1)
            self.assertIn("keep them", said)
            self.assertNotIn("do not give", said)

    def test_a_changed_signer_is_not_started(self):
        kept, folder = (rk.SIGNER_FOLDER, dict(rk.SIGNER_SHA256)), self.slow_signer("touch %s/started" % self.state)
        rk.SIGNER_FOLDER = folder
        try:
            with self.assertRaisesRegex(rk.Stop, "was changed"):
                rk.prove(bytearray(self.secret), types.SimpleNamespace(bin=None, public=self.public, key_id=self.key_id))
            for name in rk.SIGNER_SHA256:
                with open(os.path.join(folder, name), "rb") as file:
                    rk.SIGNER_SHA256[name] = hashlib.sha256(file.read()).hexdigest()
            self.assertEqual(rk.find_signer(None), [os.path.join(folder, name) for name in ("azlin_sign", "azlin_verify")])
        finally:
            rk.SIGNER_FOLDER = kept[0]
            rk.SIGNER_SHA256.update(kept[1])
        self.assertFalse(os.path.exists(os.path.join(self.state, "started")))

    def test_the_proof_takes_the_right_key_only(self):
        class Ram:
            left = None
            __enter__ = lambda _: self.state
            __exit__ = lambda *_: None

        kept, rk.RamDisk = rk.RamDisk, Ram
        options = types.SimpleNamespace(bin=BIN, public=self.public, key_id=self.key_id, after=[])
        try:
            for secret, right in ((self.secret, True), (self.keys[1][0], False), (self.secret[:32] + self.keys[1][0][32:], False), (self.keys[1][0][:32] + self.secret[32:], False)):
                self.assertEqual(rk.prove(bytearray(secret), options), right)
                os.unlink(os.path.join(self.state, "text.sig"))
            with self.assertRaisesRegex(rk.Stop, "Keep the parts"):  # another public key under the id of the first
                rk.prove(bytearray(self.keys[1][0]), types.SimpleNamespace(bin=BIN, public=self.keys[1][1], key_id=self.key_id, after=[]))
        finally:
            rk.RamDisk = kept

    @only_mac
    def test_the_proof_runs_on_the_real_ram_disk_and_leaves_none(self):
        disks = lambda: subprocess.run([rk.HDIUTIL, "info"], stdout=subprocess.PIPE).stdout.count(b"ram://")
        before = disks()
        self.assertTrue(rk.prove(bytearray(self.secret), types.SimpleNamespace(bin=BIN, public=self.public, key_id=self.key_id, after=[])))
        self.assertEqual(disks(), before)

    def test_parts_of_another_key_do_not_pass_the_proof(self):
        _, parts = made("forged", self.key_id, self.keys[1][0])  # intact, with the right key id written on them
        screen = self.start("check")
        self.type_part(screen, parts[0].lines())
        screen.wait("SECOND PART")
        self.type_part(screen, parts[1].lines())
        status, said = screen.end()
        self.assertEqual(status, 1)
        self.assertIn("do not give the release key", said)

    def test_check_with_two_parts_names_the_one_that_was_not_tested(self):
        _, parts = made("x", self.key_id, self.secret)
        for third, expected in ((None, "Part 3 was NOT tested"), (rk.Part(3, self.key_id, parts[0].set_id, bytearray(64)), "part 3 is not")):
            screen = self.start("check")
            self.type_part(screen, parts[0].lines())
            screen.wait("SECOND PART")
            self.type_part(screen, parts[1].lines())
            screen.wait("GIVE THE RELEASE KEY")
            self.type_part(screen, third.lines()) if third else screen.wait("Enter to end").type("\r")
            status, said = screen.end()
            self.assertEqual(status, 1 if third else 0)
            self.assertIn(expected, said)
        self.assertEqual(self.items(), {})

    def restore(self):
        _, parts = made("x", self.key_id, self.secret)
        screen = self.start("restore")
        self.type_part(screen, parts[1].lines())
        screen.wait("SECOND PART")
        self.type_part(screen, parts[2].lines())
        return screen.end()

    def test_restore_leaves_a_key_that_is_there_alone(self):
        before = self.store(self.keys[1][0])
        status, said = self.start("restore").end()
        self.assertEqual((status, self.items()), (1, before))
        self.assertIn("already", said)

    def test_restore_stores_all_or_nothing(self):
        for words in ("full", "damaging"):
            self.how(words)
            status, said = self.restore()
            self.assertEqual(status, 1)
            self.assertIn("did not take the key", said)
            left = self.items()
            if words == "damaging":  # an item that is not what was written is never deleted, and it is named
                self.assertIn("entry %s-part1 may be in it" % rk.SERVICE, said)
                os.unlink(os.path.join(self.state, "keychain", rk.SERVICE + "-part1"))
            else:
                self.assertEqual(left, {})
        self.how("interrupted")
        status, said = self.restore()
        self.assertEqual(status, 0)
        self.assertIn("is in the keychain", said)
        self.assertEqual(self.items(), self.store())

    def keychain_of(self, items, has=None, get=None):
        """Runs keychain_store on a dictionary; `has` and `get` can stand in for a keychain that does not answer."""

        def delete(name):
            del items[name]

        kept = {name: getattr(rk, name) for name in ("keychain_has", "keychain_get", "keychain_add", "keychain_delete")}
        rk.keychain_has, rk.keychain_get = has or (lambda name: name in items), get or items.get
        rk.keychain_add, rk.keychain_delete = items.setdefault, delete
        try:
            rk.keychain_store(bytearray(self.secret))
        finally:
            for name, function in kept.items():
                setattr(rk, name, function)

    def test_an_entry_that_was_there_is_never_deleted(self):
        whole = {}
        self.keychain_of(whole)
        self.assertEqual(whole, self.store())
        for name in whole:
            for content in (whole[name], b"something else"):
                items = {name: content}
                with self.assertRaises(rk.Stop):
                    self.keychain_of(items)
                self.assertEqual(items, {name: content})

        def silent(_):
            raise rk.Stop("the keychain did not answer")

        items = dict(whole)
        with self.assertRaises(rk.Stop):
            self.keychain_of(items, has=silent, get=lambda _: None)
        self.assertEqual(items, whole)

    def test_a_dialog_that_nobody_answers_is_said(self):
        items, answers = {}, iter([False])

        def silent(_):
            raise rk.Stop("security did not run")

        with self.assertRaisesRegex(rk.Stop, "part1 may be in it"):
            self.keychain_of(items, has=lambda _: next(answers), get=silent)

    def test_only_not_found_means_that_an_entry_is_not_there(self):
        kept = subprocess.run
        try:
            for code, expected in ((0, True), (44, False)):
                subprocess.run = lambda *_, **__: types.SimpleNamespace(returncode=code, stdout=b"")
                self.assertIs(REAL_KEYCHAIN["keychain_has"]("one"), expected)
            for code in (1, 36, 51, 128):
                subprocess.run = lambda *_, **__: types.SimpleNamespace(returncode=code, stdout=b"")
                with self.assertRaises(rk.Stop):
                    REAL_KEYCHAIN["keychain_has"]("one")
        finally:
            subprocess.run = kept

    def test_a_ram_disk_that_stays_is_said(self):
        class Ram:
            left = "AZKEY01234567"
            __enter__ = lambda _: self.state
            __exit__ = lambda *_: None

        kept, rk.RamDisk = rk.RamDisk, Ram
        options = types.SimpleNamespace(bin=BIN, public=self.public, key_id=self.key_id, after=[])
        try:
            self.assertTrue(rk.prove(bytearray(self.secret), options))
        finally:
            rk.RamDisk = kept
        self.assertIn("AZKEY01234567", options.after[0])

    def test_a_locked_or_damaged_keychain_gives_no_part(self):
        self.store()
        self.how("locked")
        screen = self.start("split")
        screen.wait("Enter to read the key").type("\r")
        status, said = screen.end()
        self.assertEqual(status, 1)
        self.assertIn("login password", said)
        self.how("")
        with open(os.path.join(self.state, "keychain", rk.SERVICE + "-part1"), "w") as file:
            file.write("00" * 64)
        screen = self.start("split")
        screen.wait("Enter to read the key").type("\r")
        status, said = screen.end()
        self.assertEqual(status, 1)
        self.assertIn("damaged", said)

    def test_split_of_another_key_makes_nothing(self):
        self.store(self.keys[1][0])
        screen = self.start("split")
        screen.wait("Enter to read the key").type("\r")
        status, said = screen.end()
        self.assertEqual(status, 1)
        self.assertIn("nothing was made", said)

    def test_file_vault_is_asked_for(self):
        self.how("filevault-off")
        screen = self.start("split")
        screen.wait("Enter to read the key").wait("FileVault is off").type("\x03")
        self.assertEqual(screen.end()[0], 130)

    def test_no_program_gets_the_secret_in_its_arguments_or_environment(self):
        seen, kept = [], subprocess.run

        def spy(arguments, **more):
            seen.append((" ".join(arguments) + str(more["env"]), more["input"]))
            return types.SimpleNamespace(returncode=44, stdout=b"")

        subprocess.run = spy
        try:
            for name in ("one", "two"):
                REAL_KEYCHAIN["keychain_add"](name, self.secret.hex().encode())
                REAL_KEYCHAIN["keychain_get"](name)
                REAL_KEYCHAIN["keychain_has"](name)
        finally:
            subprocess.run = kept
        self.assertEqual(len(seen), 6)
        self.assertEqual([call for call, _ in seen if self.secret.hex()[:16] in call], [])
        self.assertEqual(seen[0][1], b'add-generic-password -a "azlin-release" -s "one" -w "%s"\n' % self.secret.hex().encode())

    def test_a_long_pause_and_a_sleep_of_the_mac_clear_the_screen(self):
        for idle, clock, expected in ((0, 0, "no key for"), (3600, 3600, "asleep")):
            main, second = pty.openpty()
            screen, kept, real = rk.Screen(), rk.IDLE_SECONDS, time.time
            screen.tty, rk.IDLE_SECONDS, start = second, idle, real()
            jumps = iter([start])
            rk.time.time = lambda: next(jumps, start + clock + 2)
            try:
                with self.assertRaisesRegex(rk.Stop, expected):
                    screen.key()
            finally:
                rk.IDLE_SECONDS, rk.time.time = kept, real
                os.close(main)
                os.close(second)

    def test_an_error_in_the_program_shows_no_traceback(self):
        kept, place = rk.command_check, rk.check_place
        rk.command_check, rk.check_place, said = lambda options: {}[b"secret"], lambda: None, io.StringIO()
        handlers = [(s, signal.getsignal(s)) for s in rk.ENDINGS + (signal.SIGTSTP,)]
        try:
            with contextlib.redirect_stdout(said):
                self.assertEqual(rk.main(["check"]), 1)
        finally:
            rk.command_check, rk.check_place = kept, place
            for number, handler in handlers:
                signal.signal(number, handler)
        self.assertNotIn("secret", said.getvalue())
        self.assertIn("KeyError", said.getvalue())


REAL_CHECK_PLACE = rk.check_place
REAL_KEYCHAIN = {name: getattr(rk, name) for name in ("keychain_has", "keychain_get", "keychain_add")}


def refuse_the_keychain(*_):
    raise AssertionError("a test reached for the keychain")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--as-program"]:
        stand_ins(sys.argv[2])
        sys.exit(rk.main(sys.argv[3:]))
    rk.keychain_has = rk.keychain_get = rk.keychain_add = rk.keychain_delete = refuse_the_keychain
    if "--mac" in sys.argv:
        sys.argv.remove("--mac")
    if "--bin" in sys.argv:
        at = sys.argv.index("--bin")
        BIN = os.path.abspath(sys.argv[at + 1])
        del sys.argv[at:at + 2]
    unittest.main(verbosity=2)
