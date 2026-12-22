"""Tests of release_root.py with keys of their own, in a terminal, against the code of the clients.

    python3 -I -B scripts/release_custody/test_release_root.py --bin FOLDER --release FILE [test names]

FOLDER holds azlin_sign and azlin_verify, FILE is the program azlin-release (cargo build --release -p azlin-app-release --features sign).
No test calls `security` or opens a keychain: the stand-ins of test_release_key_custody.py take the place of everything that only a Mac has.
They end programs by signals: run them on a server.
"""

import importlib.util
import io
import json
import os
import subprocess
import sys
import tarfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, name + ".py"))
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


kit = load("test_release_key_custody")
sys.modules["release_key_custody"] = kit.rk  # one module with the stand-ins, for the program too
root = load("release_root")
RELEASE = None


class Ceremony(kit.Commands):
    def start(self, *arguments):
        screen = kit.Terminal([os.path.abspath(__file__), "--as-program", self.state, "--bin", kit.BIN, "--key", self.public] + list(arguments))
        self.screens.append(screen)
        return screen

    def path(self, *names):
        return os.path.join(self.state, *names)

    def read(self, *names):
        with open(self.path(*names), encoding="ascii") as file:
            return file.read()

    def give_all(self, screen):
        """Writes the three parts down and types them back."""
        sheets = []
        for number in (1, 2, 3):
            sheets.append(self.write_down(screen, number))
            self.type_lines(screen, sheets[-1])
            screen.wait("Part %d is read back and right" % number).type("n\r")
        return sheets

    def make_root(self, folder="made"):
        screen = self.start("new", self.path(folder))
        screen.wait("Enter to make the key").type("\r")
        sheets = self.give_all(screen)
        status, said = screen.end()
        self.assertEqual(status, 0, said)
        self.assertIn("GOOD: all three parts of the ROOT key", said)
        return sheets, said

    def two_parts(self, screen, sheets, pair=(0, 2)):
        self.type_part(screen, sheets[pair[0]])
        screen.wait("SECOND PART")
        self.type_part(screen, sheets[pair[1]])

    def release(self, *arguments):
        done = subprocess.run([RELEASE] + list(arguments), stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        return done.returncode, done.stdout.decode()

    def bundle(self, name, key_secret, statement, *steps):
        """A signed release of one app, put together with `statement`; the path of the file."""
        folder = self.path(name)
        os.mkdir(folder)
        with tarfile.open(os.path.join(folder, "AzNotes-linux.tar.gz"), "w:gz") as tar:
            entry = tarfile.TarInfo("AzNotes-linux")
            entry.mode, entry.size = 0o755, 7
            tar.addfile(entry, io.BytesIO(b"program"))
        with open(os.path.join(folder, "release-assets.json"), "w") as file:
            json.dump([{"name": "AzNotes-linux.tar.gz", "app": "AzNotes", "column": "linux", "sha256": "", "size": 0}], file)
        with open(os.path.join(folder, "plan.json"), "w") as file:
            json.dump({"channel": "stable", "version": "0.3.0", "tag": "0.3.0", "rollout": "everyone", "folders": {"aznotes": "notes"}}, file)
        text, signature, out = (os.path.join(folder, n) for n in ("list.txt", "list.sig", "stable.json"))
        code, said = self.release("list-text", folder, os.path.join(folder, "plan.json"), text)
        self.assertEqual(code, 0, said)
        secret = os.path.join(folder, "secret")
        with open(os.open(secret, os.O_WRONLY | os.O_CREAT, 0o600), "wb") as file:
            file.write(key_secret)
        subprocess.run([self.signer, "sign", secret, text, signature], check=True, stdout=subprocess.DEVNULL)
        code, said = self.release("bundle", out, statement, statement + ".sig", text, signature, *steps)
        self.assertEqual(code, 0, said)
        return out

    def test_the_first_root_names_the_release_key_and_a_client_believes_it(self):
        sheets, said = self.make_root()
        self.assertEqual(sorted(os.listdir(self.path("made"))), ["pin.txt", "release-key-1.txt", "release-key-1.txt.sig", "root-1.hex"])
        line = self.read("made", "pin.txt").strip()
        self.assertIn(line, said)
        self.assertEqual(self.release("pin", "1", self.path("made", "root-1.hex")), (0, line + "\n"))
        file = self.bundle("release", self.secret, self.path("made", "release-key-1.txt"))
        code, checked = self.release("check", file, line, "stable", self.path("release"), "0.3.0")
        self.assertEqual(code, 0, checked)
        self.assertIn("root key 1, release key 1, channel stable, 1 releases", checked)
        # a build of another root, and the release of another key
        other = root.pin(1, kit.rk.public_key(self.keys[1][1]))
        self.assertEqual(self.release("check", file, other, "stable")[0], 1)
        forged = self.bundle("forged", self.keys[1][0], self.path("made", "release-key-1.txt"))
        self.assertEqual(self.release("check", forged, line, "stable")[0], 1)
        # nothing secret is in the folder or in what was said
        for name in os.listdir(self.path("made")):
            with open(self.path("made", name), "rb") as content:
                self.assertNotIn(sheets[0][3][:16].encode(), content.read())
        self.assertNotIn(sheets[0][3][:16], said)

        # the parts are tried once a year, and the release key is named again
        screen = self.start("check", "--root", self.path("made", "root-1.hex"))
        self.two_parts(screen, sheets, (2, 1))
        status, tried = screen.end()
        self.assertEqual(status, 0, tried)
        self.assertIn("give the root key", tried)

    def test_the_next_release_key_and_the_next_root(self):
        sheets, _ = self.make_root()
        pin_1, root_1 = self.read("made", "pin.txt").strip(), self.path("made", "root-1.hex")
        # one number stands for one key: this is the number of the stolen one
        status, said = self.start("name-key", "1", self.path("taken"), "--root", root_1, "--key", self.keys[1][1]).end()
        self.assertEqual((status, "This one gets the number 2" in said), (1, True), said)
        # the release key was stolen: two parts of the root name the second one
        screen = self.start("name-key", "2", self.path("second"), "--root", root_1, "--key", self.keys[1][1])
        self.two_parts(screen, sheets)
        status, said = screen.end()
        self.assertEqual(status, 0, said)
        self.assertIn("GOOD: release key 2", said)
        file = self.bundle("release-2", self.keys[1][0], self.path("second", "release-key-2.txt"))
        code, checked = self.release("check", file, pin_1, "stable")
        self.assertEqual((code, "release key 2" in checked), (0, True), checked)

        # the next root, signed by both
        screen = self.start("next", "2", self.path("third"), "--root", root_1, "--key", self.keys[1][1], "--key-number", "3")
        self.two_parts(screen, sheets, (0, 1))
        screen.wait("THE ROOT KEY AFTER THIS ONE").wait("Enter to make the key").type("\r")
        new_sheets = self.give_all(screen)
        status, said = screen.end()
        self.assertEqual(status, 0, said)
        self.assertNotEqual(new_sheets, sheets)
        step = [self.path("third", name) for name in ("root-2.txt", "root-2.txt.before.sig", "root-2.txt.root.sig")]
        file = self.bundle("release-3", self.keys[1][0], self.path("third", "release-key-3.txt"), *step)
        pin_2 = self.read("third", "pin.txt").strip()
        for pins in (pin_1, pin_2, pin_1 + "," + pin_2):
            code, checked = self.release("check", file, pins, "stable")
            self.assertEqual((code, "root key 2, release key 3" in checked), (0, True), checked)
        # without the step an app of today does not get there
        alone = self.bundle("release-4", self.keys[1][0], self.path("third", "release-key-3.txt"))
        self.assertEqual(self.release("check", alone, pin_1, "stable")[0], 1)
        self.assertEqual(self.release("check", alone, pin_2, "stable")[0], 0)

    def test_a_run_that_ends_early_leaves_no_file_and_says_what_to_destroy(self):
        screen = self.start("new", self.path("made"))
        screen.wait("Enter to make the key").type("\r")
        self.type_lines(screen, self.write_down(screen, 1))
        screen.wait("Part 1 is read back").type("n\r").wait("PART 2 OF 3").type("\x03")
        status, said = screen.end()
        self.assertEqual(status, 130, said)
        self.assertIn("NOT FINISHED. Copies of part 1", said)
        self.assertNotIn("GOOD", said)
        self.assertFalse(os.path.exists(self.path("made")))
        # a folder that is there is never written into
        os.mkdir(self.path("there"))
        status, said = self.start("new", self.path("there")).end()
        self.assertEqual((status, os.listdir(self.path("there"))), (1, []))
        self.assertIn("has to be a new folder", said)

    def test_a_part_of_the_release_key_is_none_of_the_root(self):
        self.make_root()
        _, parts = kit.made("x", self.key_id, self.secret)
        screen = self.start("check", "--root", self.path("made", "root-1.hex"))
        self.type_part(screen, parts[0].lines())
        screen.wait("Not taken: this part belongs to the key").type("\x03")
        self.assertEqual(screen.end()[0], 130)


class Words(unittest.TestCase):
    def test_what_is_typed_wrong_is_said_before_anything_is_made(self):
        for arguments in (
            [], ["new"], ["new", "a", "b"], ["new", "a", "--root", "x"], ["name-key", "1", "a"], ["name-key", "0", "a", "--root", "x"], ["next", "1", "a", "--root", "x"],
            ["check"], ["check", "a", "--root", "x"], ["new", "a", "--days", "5000"], ["sign", "a"],
        ):
            with self.assertRaises(SystemExit, msg=arguments), open(os.devnull, "w") as nothing:
                sys.stderr, before = nothing, sys.stderr
                try:
                    root.read_arguments(arguments)
                finally:
                    sys.stderr = before
        options = root.read_arguments(["next", "2", "a", "--root", "x"])
        self.assertEqual((options.number, options.folder, options.key_number, options.days), (2, "a", None, 800))

    def test_the_sheets_say_root_key(self):
        _, parts = kit.made("x")
        self.assertIn("Azlin root key, part 1 of 3", kit.rk.page_text(parts[0], "2026-12-22"))
        self.assertIn("release_root.sh", kit.rk.page_text(parts[0], "2026-12-22"))


if __name__ == "__main__":
    if sys.argv[1:2] == ["--as-program"]:
        kit.stand_ins(sys.argv[2])
        os._exit(root.main(sys.argv[3:]))
    kit.rk.keychain_has = kit.rk.keychain_get = kit.rk.keychain_add = kit.rk.keychain_delete = kit.refuse_the_keychain
    for word in ("--bin", "--release"):
        at = sys.argv.index(word)
        path = os.path.abspath(sys.argv[at + 1])
        del sys.argv[at:at + 2]
        if word == "--bin":
            kit.BIN = path
        else:
            RELEASE = path
    unittest.main(verbosity=2)
