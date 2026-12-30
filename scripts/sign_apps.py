#!/usr/bin/env python3
"""sign_apps.py: signs all apps of a release folder in one call (scripts/sign-release.sh apps).

    scripts/sign-release.sh apps --dir FOLDER --version 0.3.0 --signer COMMAND --out stable.json
        [--channel stable|beta] [--tag 0.3.0] [--rollout four-days|everyone|halted] [--notes notes.json] [--before FILE|none]
        [--closes-hole all|APP,APP] [--safe-from APP=VERSION,APP=none,APP=not-yet] [--statements FOLDER] [--pins PINS] [--tool azlin-release] [--yes]

FOLDER is what scripts/demo_publish.py assemble wrote: the files of the release page and release-assets.json. The result is one file for the
channel: a list of every app with the SHA-384 of its files, signed once by the release key, and the statements that lead from the root key to that
key. The clients read it at https://azlin.io/dl/updates/<channel>.json (libs/app-release).

1. Every package is looked into: a test build, or an AzWorkspace without the public release key, is not signed.
2. The list is written and shown: every app with its version, its systems and what was signed before. You type the version to go on. An app that is
   not in this folder stays as it is in the list before. The version before the new one stays too: it is what people get when the new one is halted.
3. COMMAND FILE SIGNATURE_FILE signs it, one call for all apps. It has the key; this program never sees it.
4. The result is checked as a client checks it, from the root key that is compiled into the apps (UPDATE_ROOT_KEYS), and every file of this release is
   unpacked.

The list before is the one that was signed here last: a copy stays as signed-<channel>.json in the folder of the statements, which is in the repository.
What stays from it is signed again, so it has to be the owner's own, never a download. After the release key was replaced the old list does not count any
more: --before none, with every app in the folder.

One thing is read online: the lists of all channels, for the holes that they name. A hole that stable knows is known in the next beta list too, and the
other way round. Every address has to answer: one that cannot be reached stops the signing, and "not found" is shown. The list of another channel that was
signed here and is not online yet counts too. A hole whose fix has a number above everything in this list is asked about at every signing: name the value
with --safe-from.

--closes-hole azmail,azdrive: this release closes a security hole in these apps. Everyone gets them at once, whatever --rollout says (but halted), and
the apps tell everybody with an older version. Every app has its own copy of the toolkit in it, so a hole there is one of `all`. The lists after this one
remember it by themselves. --safe-from azmail=not-yet: it has a known hole and there is no fix; only a newer version can end that. --safe-from also
takes an app that only stays in the list. After --before none a
list cannot remember: then --safe-from names for every app the lowest version without a known hole, none or not-yet.

--rollout halted, with the version that is out: it was broken. Nobody is offered it any more, new people get the version before it, and the apps tell
whoever has it. When it closed a hole that is open again now, its safe-from becomes not-yet by itself. A list that says not-yet of an app in this release
asks for a second yes, which --yes does not give.

--statements is the folder with the public files of the ceremony (scripts/release_custody/ROOT_KEY.md): the statement about the release key with the
highest number is taken, and every step from root to root. --notes is {"en": ["..."], "de": ["..."]}, or the same for single apps:
{"azwriter": {"en": [...]}, "*": {...}}. Nothing is uploaded.
"""
import argparse
import fnmatch
import http.client
import json
import os
import pathlib
import re
import shlex
import subprocess
import sys
import tarfile
import tempfile
import urllib.error
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))
import check_no_test_hooks  # noqa: E402
import offered  # noqa: E402
import release_keys  # noqa: E402

STATEMENTS = HERE / "release_custody" / "root"
ANCHORS = ROOT / "libs" / "appkit-config" / "src" / "anchors.rs"
SOURCES = ROOT / "doc" / "workers" / "downloads" / "sources.json"
CHANNELS = ("stable", "beta")
LIST_MAX = 1 << 20  # as in libs/app-release/src/bundle.rs
COLUMNS = ("linux", "linux-arm64", "macos-arm64", "macos-intel", "windows", "windows-arm64")


class Refused(Exception):
    """Nothing is signed; the text says why."""


def compiled_pins(path=ANCHORS):
    """The entries of UPDATE_ROOT_KEYS, as one text."""
    found = re.search(r"pub const UPDATE_ROOT_KEYS: &\[&str\] = &\[(.*?)\];", path.read_text(encoding="utf-8"), re.S)
    if not found:
        raise Refused(f"{path} has no UPDATE_ROOT_KEYS")
    return ",".join(re.findall(r'"([^"]+)"', found.group(1)))


def list_addresses(path=ANCHORS):
    """Where the apps look for the list of a channel (UPDATE_SOURCES), with {channel} in it."""
    found = re.findall(r'\blist: "(https://[^"]*\{channel\}[^"]*)"', path.read_text(encoding="utf-8"))
    if not found:
        raise Refused(f"{path} has no UPDATE_SOURCES")
    return found


def fetch(url):
    """The bytes at `url`; None when the server says that there is no such file."""
    request = urllib.request.Request(url, headers={"User-Agent": "azlin-release", "Cache-Control": "no-cache"})
    try:
        with urllib.request.urlopen(request, timeout=30) as reply:
            data = reply.read(LIST_MAX + 1)
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        raise
    if len(data) > LIST_MAX:
        raise OSError(f"{url} sends more than {LIST_MAX} bytes")
    return data


def online_lists(folder, addresses=None, say=print):
    """The lists of all channels that are online, written into `folder`: [(channel, path)]. The tool checks their signatures. Every address has to
    answer: a list at one of them can be older than the one at the other. An address without a list is said."""
    out = []
    for channel in CHANNELS:
        found, failed, empty = [], [], []
        for number, address in enumerate(addresses or list_addresses()):
            url = address.replace("{channel}", channel)
            try:
                data = fetch(url)
            except (OSError, http.client.HTTPException) as e:  # URLError, HTTPError and a time-out are an OSError
                failed.append(f"{url}: {e}")
                continue
            if data is None:
                empty.append(url)
            else:
                path = pathlib.Path(folder) / f"online-{channel}-{number}.json"
                path.write_bytes(data)
                found.append((channel, path))
        if failed:
            raise Refused(f"nothing was signed: the {channel} list could not be fetched, so nobody knows which holes it names ({'; '.join(failed)})")
        if not found:
            say(f"{channel}: no list online")
        elif empty:
            say(f"{channel}: no list at {', '.join(empty)}")
        out += found
    return out


def folders_of(assets, sources=SOURCES):
    """{key of the app: its folder at azlin.io/dl}, from the list of the downloads."""
    rows = json.loads(sources.read_text(encoding="utf-8"))["sources"]
    out = {}
    for asset in assets:
        folder = next((row["app"] for row in rows if row["files"] != "*" and fnmatch.fnmatchcase(asset["name"], row["files"])), None)
        if folder:
            out[asset["app"].lower()] = folder
    return out


def updates_of(assets):
    """The files that an update installs: the .tar.gz of the offered apps (apps/offered.toml). A disk image or a Windows package is a first download."""
    apps = offered.desktop()
    return [a for a in assets if a["column"] in COLUMNS and a["name"].endswith(".tar.gz") and a["app"] in apps]


def look_into(folder, assets, pins=""):
    """Refuses a package that holds a test build, an AzWorkspace that could install nothing, and an app that believes none of the root keys `pins`:
    it could never be updated."""
    roots = [pin.split(":")[2].encode("ascii") for pin in pins.split(",") if pin]
    key = release_keys.release_key().encode("ascii")
    for asset in assets:
        path = folder / asset["name"]
        holds_key, holds_root = asset["app"] != "AzWorkspace", not roots
        with tarfile.open(path, "r:gz") as tar, tempfile.TemporaryDirectory(prefix="sign-apps-") as work:
            for entry in tar:
                if not entry.isreg():
                    continue
                out = pathlib.Path(work) / "file"
                out.write_bytes(tar.extractfile(entry).read())
                markers = check_no_test_hooks.build_markers(str(out))
                if markers:
                    raise Refused(f"{asset['name']}: {entry.name} is a test build ({check_no_test_hooks.named(markers)})")
                data = out.read_bytes()
                holds_key = holds_key or key in data
                holds_root = holds_root or any(root in data for root in roots)
        if not holds_root:
            raise Refused(f"{asset['name']} was built without the root key (UPDATE_ROOT_KEYS): it could never be updated")
        if not holds_key:
            raise Refused(f"{asset['name']} does not hold the public release key: it could install neither azci nor azproxy")


def notes_of(path):
    """The notes as the tool takes them: {app or *: [[language, sentence], ...]}."""
    if not path:
        return {}
    data = json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
    if any(isinstance(value, list) for value in data.values()):
        data = {"*": data}
    out = {}
    for app, languages in data.items():
        if set(languages) != {"en", "de"} or len(languages["en"]) != len(languages["de"]):
            raise Refused(f"the notes of {app} need the same sentences in English and in German")
        out[app] = [[language, sentence] for language in ("en", "de") for sentence in languages[language]]
    return out


def safe_from_of(args, assets, forgets):
    """{app or *: the lowest version without a known hole, none or not-yet}, from --closes-hole and --safe-from. `forgets`: there was a list, and
    this one does not start from it, so every app needs its value here."""
    apps = {a["app"].lower() for a in assets}
    out = {}
    for app in filter(None, (args.closes_hole or "").split(",")):
        out["*" if app == "all" else app] = args.version
    for entry in filter(None, (args.safe_from or "").split(",")):
        app, _, value = entry.partition("=")
        app = "*" if app == "all" else app
        if not value or app in out:
            raise Refused(f"--safe-from {entry}: it is APP=VERSION, APP=none or APP=not-yet, and each app is named once, here or in --closes-hole")
        out[app] = value
    # An app that only stays in the list may be named with --safe-from: the tool knows the list and refuses any other name.
    unknown = sorted(app for app in filter(None, (args.closes_hole or "").split(",")) if app != "all" and app not in apps)
    if unknown:
        raise Refused(f"{', '.join(unknown)}: no such app in this release")
    missing = sorted(apps - set(out))
    if forgets and missing and "*" not in out:
        raise Refused("nothing is taken over from the list before, so its known holes would be forgotten. "
                      f"Name them with --safe-from APP=VERSION or APP=none, still missing: {', '.join(missing)}")
    return out


def statements_of(folder):
    """The arguments for `bundle`: the newest statement about the release key, and the steps from root to root in their order."""
    folder = pathlib.Path(folder)

    def numbered(kind):
        found = ((re.match(rf"^{kind}-(\d+)\.txt$", p.name), p) for p in folder.glob(f"{kind}-*.txt"))
        return sorted((int(m.group(1)), p) for m, p in found if m)

    keys = numbered("release-key")
    if not keys:
        raise Refused(f"{folder} has no statement about the release key: the ceremony of the root key makes it (scripts/release_custody/ROOT_KEY.md)")
    steps = []
    for _, path in numbered("root"):
        steps += [path, pathlib.Path(f"{path}.before.sig"), pathlib.Path(f"{path}.root.sig")]
    newest = keys[-1][1]
    return [newest, pathlib.Path(f"{newest}.sig")], steps


def tool_command(tool):
    if tool:
        return [tool]
    return ["cargo", "run", "-q", "--release", "--locked", "--manifest-path", str(ROOT / "Cargo.toml"), "-p", "azlin-app-release", "--features", "sign", "--"]


def run(command, *arguments):
    done = subprocess.run([*command, *map(str, arguments)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    if done.returncode:
        raise Refused(done.stderr.strip() or f"{command[0]} ended with {done.returncode}")
    return done.stdout.strip()


def ask(version):
    try:
        return input(f"Type {version} to sign this: ").strip() == version
    except EOFError:
        return False


def newest_safe_from(text):
    """{app: what its newest version says of holes} in the text of a list. The newest one of an app stands first."""
    app, newest = "", {}
    for line in text.splitlines():
        word, _, value = line.partition(" ")
        if word == "app":
            app = value.split(" ")[0]
        elif word == "safe-from":
            newest.setdefault(app, value)
    return newest


def without_fix(text, assets, before=""):
    """The apps that say `safe-from not-yet` in the list `text`: those of this release, and those that did not say so in the list `before`."""
    released, was = {a["app"].lower() for a in assets}, newest_safe_from(before)
    return sorted(app for app, value in newest_safe_from(text).items() if value == "not-yet" and (app in released or was.get(app) != "not-yet"))


def ask_open_hole(apps):
    """The second question: everybody who has one of `apps` is about to be told that it has a hole and that there is no fix."""
    try:
        return input(f"{', '.join(apps)}: every version has a known hole, also the one on offer, and the apps say so. Type yes to sign this: ").strip() == "yes"
    except EOFError:
        return False


def sign(args, say=print, agree=ask, agree_hole=ask_open_hole):
    folder, out = pathlib.Path(args.dir), pathlib.Path(args.out)
    if out.exists():
        raise Refused(f"{out} is there already: a signed list is never written over")
    pins = args.pins or compiled_pins()
    if not pins:
        raise Refused("the apps hold no root key yet (UPDATE_ROOT_KEYS is empty): the ceremony comes first (scripts/release_custody/ROOT_KEY.md)")
    key, steps = statements_of(args.statements)
    assets = json.loads((folder / "release-assets.json").read_text(encoding="utf-8"))
    desktop = updates_of(assets)
    look_into(folder, desktop, pins)
    signed_before = pathlib.Path(args.statements) / f"signed-{args.channel}.json"
    before = args.before or (signed_before if signed_before.is_file() else "none")
    safe_from = safe_from_of(args, desktop, forgets=str(before) == "none" and signed_before.is_file())
    tool = tool_command(args.tool)
    with tempfile.TemporaryDirectory(prefix="sign-apps-") as work:
        plan, text, signature, made = (pathlib.Path(work) / name for name in ("plan.json", "list.txt", "list.sig", "made.json"))
        plan.write_text(json.dumps({
            "channel": args.channel, "version": args.version, "tag": args.tag or args.version, "rollout": args.rollout,
            "safe_from": safe_from, "notes": notes_of(args.notes), "folders": folders_of(desktop),
        }), encoding="utf-8")
        online = online_lists(work, say=say)
        if str(before) == "none" and not args.before and any(channel == args.channel for channel, _ in online):
            raise Refused(f"nothing was signed: a {args.channel} list is online, and {signed_before} is not here. The apps that are only in that list would "
                          "drop out. Fetch the owner's copy, or start anew with --before none")
        lists = [f"{channel}={path}" for channel, path in online]
        # signed here and perhaps not online yet
        copies = [(channel, pathlib.Path(args.statements) / f"signed-{channel}.json") for channel in CHANNELS if channel != args.channel]
        lists += [f"{channel}={path}" for channel, path in copies if path.is_file()]
        if str(before) != "none":
            lists.append(f"before={before}")
        say(run(tool, "list-text", folder, plan, text, pins, key[0], *lists))
        if not args.yes and not agree(args.version):
            raise Refused("nothing was signed")
        text_before = "" if str(before) == "none" else json.loads(pathlib.Path(before).read_text(encoding="utf-8"))["list"]["text"]
        open_holes = without_fix(text.read_text(encoding="utf-8"), desktop, text_before)
        if open_holes and not agree_hole(open_holes):
            raise Refused(f"nothing was signed: a hole without a fix in {', '.join(open_holes)} needs a yes of its own")
        run(shlex.split(args.signer), text, signature)
        run(tool, "bundle", made, *key, text, signature, *steps)
        say(run(tool, "check", made, pins, args.channel, folder, args.tag or args.version))
        out.write_bytes(made.read_bytes())
        fresh = signed_before.with_suffix(".new")
        fresh.write_bytes(made.read_bytes())
        os.replace(fresh, signed_before)
    say(f"{out}: put it at azlin.io/dl/updates/{args.channel}.json and into the GitHub release app-updates, and commit {signed_before}")


def main(argv):
    ap = argparse.ArgumentParser(prog="sign-release.sh apps", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dir", required=True)
    ap.add_argument("--version", required=True)
    ap.add_argument("--signer", required=True, help="the command that signs: COMMAND FILE SIGNATURE_FILE")
    ap.add_argument("--out", required=True)
    ap.add_argument("--channel", default="stable", choices=CHANNELS)
    ap.add_argument("--tag")
    ap.add_argument("--rollout", default="four-days", choices=("four-days", "everyone", "halted"),
                    help="halted: this version is taken back, new people get the one before it, and whoever has it is told")
    ap.add_argument("--closes-hole", help="the apps whose security hole this release closes, with commas, or all")
    ap.add_argument("--safe-from", help="APP=VERSION: the lowest version without a known hole, APP=none, or APP=not-yet (a known hole without a fix), "
                    "with commas; all=... is for every app")
    ap.add_argument("--notes")
    ap.add_argument("--before", help="another list than the one that was signed here last, or none")
    ap.add_argument("--statements", default=str(STATEMENTS))
    ap.add_argument("--pins", help="the root keys to check against, instead of the compiled ones")
    ap.add_argument("--tool", help="a built azlin-release, instead of cargo run")
    ap.add_argument("--yes", action="store_true", help="do not ask for the version; a hole without a fix is still asked about")
    try:
        sign(ap.parse_args(argv))
    except (Refused, release_keys.NoKey, OSError, ValueError, KeyError, tarfile.TarError) as e:
        print(f"sign-release: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
