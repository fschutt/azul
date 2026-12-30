#!/usr/bin/env python3
"""Tests of scripts/sign_apps.py with throwaway keys and the real tools.

    python3 scripts/test_sign_apps.py --bin FOLDER_WITH_azlin_sign --tool azlin-release

Without the two arguments only the parts that need no program run.
"""
import argparse
import contextlib
import io
import json
import os
import pathlib
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
import unittest.mock
import urllib.error

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / "release_custody"))
import release_keys  # noqa: E402
import sign_apps  # noqa: E402

BIN = TOOL = None
needs_tools = unittest.skipUnless("--tool" in sys.argv, "needs --bin and --tool")


def package(path, files):
    with tarfile.open(path, "w:gz") as tar:
        for name, content in files.items():
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(content), 0o755
            tar.addfile(entry, io.BytesIO(content))


class Folder(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.root = pathlib.Path(d.name)
        self.release = self.root / "release"
        self.release.mkdir()
        self.assets = []
        self.add("AzWriter", b"writer")
        self.add("AzWorkspace", b"ws" + release_keys.release_key().encode())

    def add(self, app, content, column="linux"):
        name = f"{app}-{column}.tar.gz"
        package(self.release / name, {f"{app}-linux": content})
        self.assets = [a for a in self.assets if a["name"] != name] + [{"name": name, "app": app, "column": column, "sha256": "", "size": 0}]
        (self.release / "release-assets.json").write_text(json.dumps(self.assets))


class Parts(Folder):
    def test_an_update_is_the_archive_of_an_offered_app(self):
        rows = [("AzNotes-linux.tar.gz", "AzNotes", "linux"), ("AzNotes-macos.dmg", "AzNotes", "macos-arm64"), ("AzNotes-windows.msix", "AzNotes", "windows"),
                ("AzNotes-android-arm64.apk", "AzNotes", "android-arm64"), ("AzClock-linux.tar.gz", "AzClock", "linux")]
        found = sign_apps.updates_of([{"name": n, "app": a, "column": c} for n, a, c in rows])
        self.assertEqual([a["name"] for a in found], ["AzNotes-linux.tar.gz"])

    def test_a_test_build_and_a_workspace_without_the_key_are_not_signed(self):
        sign_apps.look_into(self.release, self.assets)
        self.add("AzWriter", b"x AZLIN-BUILD-MARKER:test-hooks:the anchors come from files")
        with self.assertRaisesRegex(sign_apps.Refused, "AzWriter-linux is a test build"):
            sign_apps.look_into(self.release, self.assets)
        self.add("AzWriter", b"writer")
        self.add("AzWorkspace", b"ws")
        with self.assertRaisesRegex(sign_apps.Refused, "neither azci nor azproxy"):
            sign_apps.look_into(self.release, self.assets)

    def test_the_folders_are_the_ones_of_the_downloads(self):
        self.assertEqual(sign_apps.folders_of(self.assets), {"azwriter": "docs", "azworkspace": "workspace"})

    def test_the_notes_come_in_both_languages(self):
        path = self.root / "notes.json"
        path.write_text(json.dumps({"en": ["One."], "de": ["Eins."]}))
        self.assertEqual(sign_apps.notes_of(path), {"*": [["en", "One."], ["de", "Eins."]]})
        path.write_text(json.dumps({"azwriter": {"en": ["One."], "de": ["Eins."]}}))
        self.assertEqual(list(sign_apps.notes_of(path)), ["azwriter"])
        for wrong in ({"en": ["One."]}, {"en": ["One.", "Two."], "de": ["Eins."]}):
            path.write_text(json.dumps(wrong))
            with self.assertRaises(sign_apps.Refused):
                sign_apps.notes_of(path)

    def test_the_closed_holes_are_named_for_each_app(self):
        def safe(closes=None, safe_from=None, forgets=False):
            args = argparse.Namespace(version="0.3.1", closes_hole=closes, safe_from=safe_from)
            return sign_apps.safe_from_of(args, self.assets, forgets)
        self.assertEqual(safe(), {})
        self.assertEqual(safe("azwriter"), {"azwriter": "0.3.1"})
        self.assertEqual(safe("all"), {"*": "0.3.1"})
        self.assertEqual(safe("azwriter", "azworkspace=0.3.0"), {"azwriter": "0.3.1", "azworkspace": "0.3.0"})
        self.assertEqual(safe(None, "all=none", forgets=True), {"*": "none"})
        for wrong in (("azmial", None), (None, "azwriter"), (None, "azwriter="), ("azwriter", "azwriter=none")):
            with self.assertRaises(sign_apps.Refused, msg=wrong):
                safe(*wrong)
        with self.assertRaisesRegex(sign_apps.Refused, "still missing: azworkspace$"):
            safe("azwriter", forgets=True)

    def test_an_app_without_a_fix_is_found_by_its_newest_version(self):
        def entry(app, version, safe):
            return f"app {app} {version}\nrollout everyone\nsafe-from {safe}\nnote en safe-from not-yet\n"
        found = lambda *entries: sign_apps.without_fix("azlin-app-list 1\n" + "".join(entries), self.assets)
        self.assertEqual(found(entry("azworkspace", "0.3.1", "none"), entry("azwriter", "0.3.1", "not-yet")), ["azwriter"])
        # the fix is there, and the version before it stays in the list as it was
        self.assertEqual(found(entry("azwriter", "0.3.2", "0.3.2"), entry("azwriter", "0.3.1", "not-yet")), [])
        # an app that only stays in the list was asked about when it began to say so
        kept = entry("azmail", "0.3.1", "not-yet")
        self.assertEqual(sign_apps.without_fix(kept, self.assets, kept), [])
        self.assertEqual(sign_apps.without_fix(kept, self.assets, entry("azmail", "0.3.1", "none")), ["azmail"])

    def test_a_list_that_cannot_be_fetched_stops_the_signing(self):
        web = {}

        def fetch(url):
            if isinstance(web.get(url), Exception):
                raise web[url]
            return web.get(url)

        def lists():
            with unittest.mock.patch.object(sign_apps, "fetch", fetch):
                addresses = ["one/{channel}", "two/{channel}"]
                said.clear()
                return [(channel, path.read_bytes()) for channel, path in sign_apps.online_lists(self.root, addresses, said.append)]
        said = []
        self.assertEqual(lists(), [], "no channel has a list yet")
        self.assertEqual(said, [f"{channel}: no list online" for channel in sign_apps.CHANNELS])
        web["one/stable"], web["two/stable"] = b"a", b"b"
        self.assertEqual(lists(), [("stable", b"a"), ("stable", b"b")])
        web["two/stable"] = None
        self.assertEqual(lists(), [("stable", b"a")])
        self.assertIn("stable: no list at two/stable", said)
        # the one that answers may have an older list
        web["two/stable"] = OSError("away")
        with self.assertRaisesRegex(sign_apps.Refused, "the stable list could not be fetched"):
            lists()
        web["two/stable"] = None
        # the beta list may be there: one address does not answer, the other one says that there is none
        web["one/beta"] = urllib.error.HTTPError("one/beta", 503, "busy", None, None)
        with self.assertRaisesRegex(sign_apps.Refused, "the beta list could not be fetched"):
            lists()

    def test_the_addresses_of_the_lists_are_the_ones_of_the_apps(self):
        addresses = sign_apps.list_addresses()
        self.assertEqual(addresses[0], "https://azlin.io/dl/updates/{channel}.json")
        self.assertEqual(len(addresses), 2)

    def test_the_compiled_root_keys_are_read(self):
        path = self.root / "anchors.rs"
        path.write_text('pub const UPDATE_ROOT_KEYS: &[&str] = &[\n    "1:3:aa",\n    "2:3:bb",\n];\n')
        self.assertEqual(sign_apps.compiled_pins(path), "1:3:aa,2:3:bb")
        self.assertIsInstance(sign_apps.compiled_pins(), str)

    def test_without_a_root_key_or_a_statement_it_says_what_comes_first(self):
        args = argparse.Namespace(dir=str(self.release), out=str(self.root / "o"), pins="", statements=str(self.root))
        if not sign_apps.compiled_pins():
            with self.assertRaisesRegex(sign_apps.Refused, "ROOT_KEY.md"):
                sign_apps.sign(args)
        args.pins = "1:3:aa"
        with self.assertRaisesRegex(sign_apps.Refused, "no statement"):
            sign_apps.sign(args)


@needs_tools
class Signing(Folder):
    def setUp(self):
        super().setUp()
        import release_root
        self.key = self.new_key("key")
        root = self.new_key("root")
        self.statements = self.root / "root"
        self.statements.mkdir()
        text = self.statements / "release-key-1.txt"
        text.write_text(release_root.key_statement(1, int(time.time()), 400, root[1], self.key[1]))
        subprocess.run([f"{BIN}/azlin_sign", "sign", root[0], text, f"{text}.sig"], check=True, stdout=subprocess.DEVNULL)
        self.root_key, self.pins = root, release_root.pin(1, root[1])
        # what is online: the address and its bytes, or an error. No test asks the network.
        self.web = {}
        patch = unittest.mock.patch.object(sign_apps, "fetch", self.fetch)
        patch.start()
        self.addCleanup(patch.stop)
        self.programs(b"")

    def programs(self, version, apps=("AzWriter", "AzWorkspace")):
        """The release folder of `version`: the same file names in every release, as on the release page."""
        for app in apps:
            key = release_keys.release_key().encode() if app == "AzWorkspace" else b""
            self.add(app, app.encode() + version + key + self.pins.encode())

    def fetch(self, url):
        if isinstance(self.web.get(url), Exception):
            raise self.web[url]
        return self.web.get(url)

    def upload(self, name, channel):
        self.web[sign_apps.list_addresses()[0].replace("{channel}", channel)] = (self.root / name).read_bytes()

    def new_folder(self, name):
        self.release = self.root / name
        self.release.mkdir()
        self.assets = []

    def new_key(self, name):
        secret, public = self.root / f"{name}.secret", self.root / f"{name}.pub"
        subprocess.run([f"{BIN}/azlin_sign", "keygen", secret, public], check=True, stdout=subprocess.DEVNULL)
        return secret, public.read_text().strip()

    def signer(self, secret):
        """A command as the owner's: it has the key, and counts its calls."""
        path = self.root / "signer.sh"
        path.write_text(f'#!/bin/sh\necho "$1" >> {self.root}/calls\nexec {BIN}/azlin_sign sign {secret} "$1" "$2"\n')
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        return str(path)

    def sign(self, version, out, *more, secret=None):
        said = io.StringIO()
        with contextlib.redirect_stdout(said), contextlib.redirect_stderr(said):
            code = sign_apps.main(["--dir", str(self.release), "--version", version, "--signer", self.signer(secret or self.key[0]), "--out", str(self.root / out),
                                   "--statements", str(self.statements), "--pins", self.pins, "--tool", TOOL, "--yes", *more])
        return code, said.getvalue()

    def test_all_apps_are_signed_in_one_call_and_checked(self):
        code, said = self.sign("0.3.0", "stable.json")
        self.assertEqual(code, 0, said)
        self.assertEqual((self.root / "calls").read_text().count("\n"), 1, "one signature for all apps")
        self.assertIn("azworkspace", said)
        self.assertIn("2 files unpacked", said)
        # never over a list that is there
        self.assertEqual(self.sign("0.3.0", "stable.json")[0], 1)
        time.sleep(1.1)
        code, said = self.sign("0.3.1", "next.json")
        self.assertEqual(code, 0, said)
        self.assertIn("(was 0.3.0)", said)
        time.sleep(1.1)
        code, said = self.sign("0.2.0", "back.json")
        self.assertEqual((code, (self.root / "back.json").exists()), (1, False), said)

    def safe(self, name):
        text = json.loads((self.root / name).read_text())["list"]["text"]
        return [line.removeprefix("safe-from ") for line in text.splitlines() if line.startswith("safe-from ")]

    def rollouts(self, name):
        text = json.loads((self.root / name).read_text())["list"]["text"]
        return [line.removeprefix("rollout ") for line in text.splitlines() if line.startswith("rollout ")]

    def listed(self, name):
        text = json.loads((self.root / name).read_text())["list"]["text"]
        return [line.removeprefix("app ") for line in text.splitlines() if line.startswith("app ")]

    def test_the_second_release_goes_out_step_by_step_and_an_app_alone_as_well(self):
        code, said = self.sign("0.3.0", "first.json", "--rollout", "everyone")
        self.assertEqual(code, 0, said)
        time.sleep(1.1)
        self.new_folder("second")
        self.programs(b" 0.4.0")
        code, said = self.sign("0.4.0", "second.json")
        self.assertEqual(code, 0, said)
        # everyone keeps getting 0.3.0 until the new one is at a hundred percent, and its files are not in this folder
        self.assertEqual(self.listed("second.json"), ["azworkspace 0.4.0", "azworkspace 0.3.0", "azwriter 0.4.0", "azwriter 0.3.0"])
        self.assertIn("azwriter 0.3.0 stays from the release 0.3.0", said)
        self.assertIn("stays from the list before: linux-x86_64 ", said)
        self.assertIn("2 files unpacked", said)
        time.sleep(1.1)
        self.new_folder("third")
        self.programs(b" 0.4.1", ["AzWriter"])
        code, said = self.sign("0.4.1", "third.json", "--rollout", "everyone")
        self.assertEqual(code, 0, said)
        self.assertEqual(self.listed("third.json"), ["azworkspace 0.4.0", "azworkspace 0.3.0", "azwriter 0.4.1", "azwriter 0.3.0"])
        self.assertIn("1 files unpacked", said)
        time.sleep(1.1)
        # a bad one is halted: the version before it is on offer again
        code, said = self.sign("0.4.1", "halted.json", "--rollout", "halted")
        self.assertEqual(code, 0, said)
        self.assertIn("nobody is offered it, new people get 0.3.0", said)
        self.assertEqual(self.listed("halted.json"), ["azworkspace 0.4.0", "azworkspace 0.3.0", "azwriter 0.4.1", "azwriter 0.3.0"])

    def test_nothing_of_a_list_of_the_stolen_key_is_signed_again(self):
        import release_root
        self.assertEqual(self.sign("0.3.0", "stolen.json", "--rollout", "everyone")[0], 0)
        time.sleep(1.1)
        new = self.new_key("new")
        text = self.statements / "release-key-2.txt"
        text.write_text(release_root.key_statement(2, int(time.time()), 400, self.root_key[1], new[1]))
        subprocess.run([f"{BIN}/azlin_sign", "sign", self.root_key[0], text, f"{text}.sig"], check=True, stdout=subprocess.DEVNULL)
        self.new_folder("after")
        self.programs(b" 0.4.0")
        for before in ([], ["--before", str(self.root / "stolen.json")]):
            code, said = self.sign("0.4.0", "after.json", *before, secret=new[0])
            self.assertEqual((code, (self.root / "after.json").exists()), (1, False), said)
            self.assertIn("release key 1 was replaced", said)
        # What the list of the old key said of holes is not lost in silence: every app is named.
        code, said = self.sign("0.4.0", "after.json", "--before", "none", secret=new[0])
        self.assertEqual((code, (self.root / "after.json").exists()), (1, False), said)
        self.assertIn("still missing: azworkspace, azwriter", said)
        code, said = self.sign("0.4.0", "after.json", "--before", "none", "--safe-from", "azwriter=0.3.0,azworkspace=none", secret=new[0])
        self.assertEqual(code, 0, said)
        self.assertEqual(self.listed("after.json"), ["azworkspace 0.4.0", "azwriter 0.4.0"])
        self.assertEqual(self.safe("after.json"), ["none", "0.3.0"])
        # The stable list that is online is still the one of the stolen key. Nothing of it is believed, and that is said.
        self.web[sign_apps.list_addresses()[0].replace("{channel}", "stable")] = (self.root / "stolen.json").read_bytes()
        (self.statements / "signed-stable.json").unlink()
        time.sleep(1.1)
        code, said = self.sign("0.5.0-beta.1", "beta.json", "--channel", "beta", secret=new[0])
        self.assertEqual((code, (self.root / "beta.json").exists()), (1, False), said)
        self.assertIn("is of a release key that was replaced", said)

    def test_a_closed_hole_goes_to_everyone_at_once_and_is_not_forgotten(self):
        self.assertEqual(self.sign("0.3.0", "first.json", "--rollout", "everyone")[0], 0)
        time.sleep(1.1)
        code, said = self.sign("0.3.1", "fix.json", "--closes-hole", "azwriter")
        self.assertEqual(code, 0, said)
        self.assertIn("closes a hole", said)
        self.assertEqual(self.listed("fix.json"), ["azworkspace 0.3.1", "azworkspace 0.3.0", "azwriter 0.3.1", "azwriter 0.3.0"])
        self.assertEqual(self.safe("fix.json"), ["none", "none", "0.3.1", "none"])
        self.assertEqual(self.rollouts("fix.json")[2], "everyone", "AzWriter is for everyone at once")
        self.assertNotEqual(self.rollouts("fix.json")[0], "everyone")
        time.sleep(1.1)
        code, said = self.sign("0.3.2", "next.json", "--rollout", "everyone")
        self.assertEqual(code, 0, said)
        self.assertEqual(self.safe("next.json"), ["none", "none", "0.3.1", "0.3.1"])
        time.sleep(1.1)
        code, said = self.sign("0.3.3", "back.json", "--safe-from", "azwriter=none")
        self.assertEqual((code, (self.root / "back.json").exists()), (1, False), said)
        self.assertIn("a known hole is never forgotten", said)

    def test_a_hole_that_stable_names_is_known_in_the_first_beta_list(self):
        self.assertEqual(self.sign("0.3.0", "first.json", "--rollout", "everyone")[0], 0)
        time.sleep(1.1)
        self.assertEqual(self.sign("0.3.1", "fix.json", "--closes-hole", "azwriter")[0], 0)
        time.sleep(1.1)
        # signed here and not online yet: the copy in the folder of the statements knows it
        code, said = self.sign("0.4.0-beta.1", "copy.json", "--channel", "beta")
        self.assertEqual(code, 0, said)
        self.assertEqual(self.safe("copy.json"), ["none", "0.3.1"])
        self.assertIn("safe-from 0.3.1 comes from the stable list", said)
        # signed on another computer: only what is online knows it
        for channel in sign_apps.CHANNELS:
            (self.statements / f"signed-{channel}.json").unlink()
        self.upload("fix.json", "stable")
        code, said = self.sign("0.4.0-beta.1", "online.json", "--channel", "beta")
        self.assertEqual(code, 0, said)
        self.assertEqual(self.safe("online.json"), ["none", "0.3.1"])
        time.sleep(1.1)
        code, said = self.sign("0.4.0-beta.2", "none.json", "--channel", "beta", "--safe-from", "azwriter=none")
        self.assertEqual((code, (self.root / "none.json").exists()), (1, False), said)
        self.assertIn("a known hole is never forgotten", said)
        # the server is away, or it sends the list of another channel
        address = sign_apps.list_addresses()[0].replace("{channel}", "stable")
        for wrong, why in ((OSError("away"), "the stable list could not be fetched"), ((self.root / "online.json").read_bytes(), "the stable list")):
            self.web[address] = wrong
            code, said = self.sign("0.4.0-beta.2", "away.json", "--channel", "beta")
            self.assertEqual((code, (self.root / "away.json").exists()), (1, False), said)
            self.assertIn(why, said)

    def test_a_list_that_is_online_and_not_here_is_not_started_anew_in_silence(self):
        self.assertEqual(self.sign("0.3.0", "first.json", "--rollout", "everyone")[0], 0)
        time.sleep(1.1)
        (self.statements / "signed-stable.json").unlink()
        self.upload("first.json", "stable")
        code, said = self.sign("0.3.1", "second.json")
        self.assertEqual((code, (self.root / "second.json").exists()), (1, False), said)
        self.assertIn("a stable list is online", said)
        code, said = self.sign("0.3.1", "anew.json", "--before", "none")
        self.assertEqual(code, 0, said)

    def test_a_halted_fix_opens_the_hole_again_and_asks_for_a_yes(self):
        self.assertEqual(self.sign("0.3.0", "first.json", "--rollout", "everyone")[0], 0)
        time.sleep(1.1)
        self.assertEqual(self.sign("0.3.1", "fix.json", "--closes-hole", "azwriter", "--rollout", "everyone")[0], 0)
        time.sleep(1.1)
        asked = []
        for answer, code_then in ((False, 1), (True, 0)):
            with unittest.mock.patch("builtins.input", side_effect=lambda question, answer=answer: asked.append(question) or ("yes" if answer else "no")):
                code, said = self.sign("0.3.1", "halted.json", "--rollout", "halted")
            self.assertEqual((code, (self.root / "halted.json").exists()), (code_then, answer), said)
            self.assertIn("safe-from goes from 0.3.1 to not-yet: the version on offer, 0.3.0, has the hole again", said)
        self.assertEqual(len(asked), 2, "--yes does not answer it")
        self.assertTrue(asked[0].startswith("azwriter: "), asked)
        self.assertEqual(self.safe("halted.json"), ["none", "none", "not-yet", "none"])
        self.assertEqual(self.rollouts("halted.json"), ["halted", "everyone", "halted", "everyone"])
        self.assertEqual(self.listed("halted.json"), ["azworkspace 0.3.1", "azworkspace 0.3.0", "azwriter 0.3.1", "azwriter 0.3.0"])

    def test_an_app_without_the_root_key_is_not_signed(self):
        self.add("AzWriter", b"writer")
        code, said = self.sign("0.3.0", "stable.json")
        self.assertEqual((code, (self.root / "stable.json").exists()), (1, False), said)
        self.assertIn("built without the root key", said)

    def test_the_wrong_key_leaves_nothing(self):
        code, said = self.sign("0.3.0", "stable.json", secret=self.new_key("other")[0])
        self.assertEqual((code, (self.root / "stable.json").exists()), (1, False), said)

    def test_who_does_not_type_the_version_signs_nothing(self):
        args = argparse.Namespace(dir=str(self.release), version="0.3.0", signer=self.signer(self.key[0]), out=str(self.root / "o.json"), channel="stable", tag=None,
                                  rollout="everyone", closes_hole=None, safe_from=None, notes=None, before=None, statements=str(self.statements), pins=self.pins, tool=TOOL, yes=False)
        with self.assertRaisesRegex(sign_apps.Refused, "nothing was signed"):
            sign_apps.sign(args, say=lambda _: None, agree=lambda _: False)
        self.assertFalse((self.root / "calls").exists() or (self.root / "o.json").exists())


if __name__ == "__main__":
    for word in ("--bin", "--tool"):
        if word in sys.argv:
            at = sys.argv.index(word)
            path = os.path.abspath(sys.argv[at + 1])
            del sys.argv[at:at + 2]
            BIN, TOOL = (path, TOOL) if word == "--bin" else (BIN, path)
    unittest.main(verbosity=2)
