#!/usr/bin/env python3
"""release_keys.py: the PUBLIC release key in the programs that fetch programs of ours.

    release_keys.py env            the two variables for a shell:  eval "$(python3 scripts/release_keys.py env)"
    release_keys.py check FILE...  fails when a program does not hold the key (an .apk is looked into)

AzWorkspace installs azci and azproxy on servers. It takes them from signed manifests, and checks those with the public key that was compiled into
libs/azci (AZCI_RELEASE_PUBLIC_KEY) and libs/azproxy (AZPROXY_RELEASE_PUBLIC_KEY). A build without the variables compiles all the same and says
"no release key" to the person who presses Install. So every build of an app gets them here, from the one file of the repository that has the
key, and the finished program is looked at: a build without the key fails, and nobody downloads it. scripts/demo_build.py does both.

The key is public. Nothing here reads a secret.
"""
import os
import pathlib
import re
import sys
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
KEY_FILE = ROOT / "scripts" / "release_custody" / "release_public_key_suite3.hex"
VARIABLES = ("AZCI_RELEASE_PUBLIC_KEY", "AZPROXY_RELEASE_PUBLIC_KEY")
CRATES = ("azlin-azci", "azlin-azproxy")
KEY = re.compile(r"^[0-9a-f]{5248}$")      # a public key of suite 3: Ed25519 and ML-DSA-87


class NoKey(Exception):
    """A build cannot go on; the text says why."""


def release_key(path=None):
    """The key in the file, checked for its form."""
    path = pathlib.Path(path or KEY_FILE)
    try:
        text = path.read_text(encoding="ascii").strip()
    except (OSError, ValueError) as e:
        raise NoKey(f"the public release key {path} cannot be read: {e}") from e
    if not KEY.match(text):
        raise NoKey(f"{path} is no public key of suite 3 (5248 hex digits)")
    return text


def environment(shipped=True, given=None):
    """The variables for cargo. A build that ships takes the key of the file and no other: a test key that is left in the environment of a
    machine stops it. A QA build may bring the key of its test bed."""
    key = release_key()
    given = os.environ if given is None else given
    out = {}
    for name in VARIABLES:
        other = given.get(name, "").strip()
        if other and other != key:
            if shipped:
                raise NoKey(f"{name} is set to another key than the one of {KEY_FILE.relative_to(ROOT)}: a build that ships takes that one")
            if not KEY.match(other):
                raise NoKey(f"{name} is no public key of suite 3")
        out[name] = other if other and not shipped else key
    return out


def fetches_programs(app_dir):
    """Whether the app in `app_dir` depends on a crate that checks with the key."""
    lines = (ROOT / app_dir / "Cargo.toml").read_text(encoding="utf-8").splitlines()
    return any(line.split("=")[0].strip() in CRATES for line in lines if "=" in line and not line.lstrip().startswith("#"))


def parts_of(path):
    """The bytes to look at: the file, or the libraries in an .apk."""
    if zipfile.is_zipfile(path):
        with zipfile.ZipFile(path) as z:
            for name in z.namelist():
                if name.startswith("lib/") and name.endswith(".so"):
                    yield z.read(name)
    else:
        yield pathlib.Path(path).read_bytes()


def missing(path, key=None):
    """What is wrong with a finished program; "" when it holds the key."""
    key = (key or release_key()).encode("ascii")
    if any(key in part for part in parts_of(path)):
        return ""
    return f"{pathlib.Path(path).name} does not hold the public release key: it could install neither azci nor azproxy"


def main(argv):
    try:
        if argv == ["env"]:
            for name, value in environment().items():
                print(f"export {name}={value}")
            return 0
        if len(argv) > 1 and argv[0] == "check":
            problems = [p for p in map(missing, argv[1:]) if p]
            for problem in problems:
                print(f"release_keys: {problem}", file=sys.stderr)
            return 1 if problems else 0
    except (NoKey, OSError) as e:
        print(f"release_keys: {e}", file=sys.stderr)
        return 1
    print(__doc__.split("\n\n")[1], file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
