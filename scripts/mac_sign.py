#!/usr/bin/env python3
"""mac_sign.py: signs an app with the owner's Developer ID, has it notarized by Apple, and makes the disk image that opens without a warning.

    mac_sign.py <app> <Name.app> <out.dmg> --identity "Developer ID Application: Name (TEAMID)" --profile azlin [--dry-run]

<app> is the package, the slug or the folder of the app (for its entitlements). --provision names Apple's provisioning profile for the app (kind
"Developer ID", with Keychain Sharing): the app shares its keychain items with our other programs then, and macOS asks about none. Before the first time, once, in the app Terminal:

    xcrun notarytool store-credentials azlin --apple-id <Apple ID> --team-id <TEAMID>      (it asks for an app-specific password)

1. The libraries, then the app are signed under the hardened runtime, with the entitlements of its permissions.
2. Apple checks the app (`notarytool submit --wait`, a few minutes). Its answer is stapled to the app, so it opens without the internet too.
3. The disk image is made of the stapled app, signed, checked by Apple and stapled as well.
4. `spctl` says what the Mac of a stranger will say: accepted, source=Notarized Developer ID.

The .app in place is the signed one afterwards: it is the one that goes into the package of the updates. The certificate and the password stay in the
keychain; this program sees neither. --dry-run shows the commands and starts none.
"""
import argparse
import json
import pathlib
import plistlib
import shlex
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_bundle  # noqa: E402
import app_meta  # noqa: E402
import mac_dmg  # noqa: E402

ACCEPTED = "source=Notarized Developer ID"


class SignError(Exception):
    """The app is not ready to be given to anybody."""


def run(command, both=False):
    done = subprocess.run([str(c) for c in command], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    if done.returncode:
        raise SignError(f"{shlex.join(str(c) for c in command[:3])} ended with {done.returncode}: {(done.stderr or done.stdout).strip()[:500]}")
    return done.stdout + (done.stderr if both else "")


def libraries(app):
    """The programs and libraries inside the app but the app's own program, the deepest first."""
    app = pathlib.Path(app)
    own = app / "Contents" / "MacOS" / plistlib.loads((app / "Contents" / "Info.plist").read_bytes())["CFBundleExecutable"]
    found = [p for p in app.rglob("*") if p.is_file() and not p.is_symlink() and is_macho(p) and p != own]
    return sorted(found, key=lambda p: (-len(p.parts), str(p)))


def is_macho(path):
    with open(path, "rb") as f:
        return f.read(4) in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe", b"\xce\xfa\xed\xfe")


def notarize(path, profile):
    """Sends a file to Apple and waits for the answer."""
    try:
        said = json.loads(run(["xcrun", "notarytool", "submit", path, "--keychain-profile", profile, "--wait", "--timeout", "2h", "--output-format", "json"]))
    except ValueError as e:
        raise SignError("notarytool gave no answer that can be read") from e
    if not isinstance(said, dict):
        raise SignError("notarytool gave no answer that can be read")
    if said.get("status") != "Accepted":
        why = ""
        if said.get("id"):
            why = "\n" + run(["xcrun", "notarytool", "log", said["id"], "--keychain-profile", profile])[:4000]
        raise SignError(f"Apple did not accept {pathlib.Path(path).name}: {said.get('status')}{why}")


def staple(path):
    run(["xcrun", "stapler", "staple", path])
    run(["xcrun", "stapler", "validate", path])


def accepted(command, path):
    said = run([*command, path], both=True)
    if ACCEPTED not in said:
        raise SignError(f"a stranger's Mac would warn about {pathlib.Path(path).name}: {said.strip()[:300]}")


def sign(meta, app, dmg, identity, profile, provision=None):
    app, dmg = pathlib.Path(app), pathlib.Path(dmg)
    if not identity.startswith("Developer ID Application: "):
        raise SignError(f"{identity!r} is no Developer ID Application certificate")
    if dmg.exists():
        raise SignError(f"{dmg} is there already")
    codesign = shutil.which("codesign")
    if not codesign:
        raise SignError("codesign is not here: this runs on a Mac")
    app_bundle.codesign_app(codesign, app, libraries(app), meta, identity, provision)
    with tempfile.TemporaryDirectory(prefix="notarize-") as work:
        packed = pathlib.Path(work) / "app.zip"
        run(["ditto", "-c", "-k", "--keepParent", app, packed])
        notarize(packed, profile)
    staple(app)
    accepted(["spctl", "--assess", "--type", "execute", "-vv"], app)
    mac_dmg.make(app, dmg)
    try:
        run([codesign, "--force", "--timestamp", "--sign", identity, dmg])
        notarize(dmg, profile)
        staple(dmg)
        accepted(["spctl", "--assess", "--type", "open", "--context", "context:primary-signature", "-vv"], dmg)
    except SignError:
        dmg.unlink(missing_ok=True)
        raise


def dry_run(meta, app, dmg, identity, profile, provision=None):
    print("codesign --options runtime --timestamp --sign", shlex.quote(identity), "on:")
    for path in [*libraries(app), pathlib.Path(app)]:
        print("  ", path)
    print("entitlements:", ", ".join(app_bundle.macos_entitlements(meta, provision)) or "none")
    print(f"xcrun notarytool submit --keychain-profile {shlex.quote(profile)} --wait, stapler, spctl: for the app, then for {dmg}")


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("app")
    ap.add_argument("bundle")
    ap.add_argument("dmg")
    ap.add_argument("--identity", required=True)
    ap.add_argument("--profile", required=True)
    ap.add_argument("--provision")
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args(argv)
    try:
        (dry_run if args.dry_run else sign)(app_meta.find(args.app), args.bundle, args.dmg, args.identity, args.profile, args.provision)
    except (SignError, mac_dmg.DmgError, app_meta.MetaError, OSError) as e:
        print(f"mac_sign: {e}", file=sys.stderr)
        return 1
    if not args.dry_run:
        print(f"{args.dmg}: signed, notarized and stapled")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
