#!/usr/bin/env python3
"""release_check.py: is this the release key, and did it sign this file?

  release_check.py [--key FILE] live            the live manifest of every program of install/hosts.json that has builds is signed by the key
  release_check.py [--key FILE] file FILE SIG   FILE is signed by the key, and is no test build
  release_check.py --key FILE key               it is the release key, by its id; reads nothing from the network

The key is 5,248 hex digits. Its id has to be the one in install/release-key-id, so an old key or a test key stops here. Without --key the key is
read from the live install script; the id decides, not where the key came from. The signature is checked by azlin-verify, whose sha256 is pinned in
install/check-tools.json: the file that AZLIN_VERIFY names, else it is downloaded.
Exit codes: 0 good, 1 wrong key or bad signature, 2 usage, download or a machine without a check tool.
"""
import hashlib
import json
import os
import pathlib
import platform
import re
import subprocess
import sys
import tempfile
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "scripts"))
import check_no_test_hooks  # noqa: E402

TOOLS = "https://tools.azlin.io/install"
INSTALL_SCRIPT = "https://ci.azlin.io/install.sh"
MOST_BYTES = 64 << 20
USER_AGENT = "azci-tools-check/1"


class Refused(Exception):
    """The key is not the release key, the signature is not good, or the file must not be in a release."""


def fetch(url, timeout=30):
    if not url.startswith("https://"):
        raise ValueError(f"{url}: only https is read")
    with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": USER_AGENT}), timeout=timeout) as answer:
        data = answer.read(MOST_BYTES + 1)
    if len(data) > MOST_BYTES:
        raise ValueError(f"{url}: over {MOST_BYTES >> 20} MiB")
    return data


def key_id(key):
    """The id that azlin_sign keygen prints for a suite 3 key: 32 hex digits of SHA-384 over 0x0003 and the key."""
    return hashlib.sha384(b"\x00\x03" + bytes.fromhex(key)).hexdigest()[:32]


def checked_key(text, want=None):
    """The key of the text, when it is the release key."""
    key = "".join(text.split())
    if not re.fullmatch(r"[0-9a-f]{5248}", key):
        raise Refused("the public key is not 5,248 lower-case hex digits")
    want = want or (HERE / "install" / "release-key-id").read_text().strip()
    if key_id(key) != want:
        raise Refused(f"the public key has the id {key_id(key)}, the release key is {want}")
    return key


def release_key(file=None):
    if file:
        return checked_key(pathlib.Path(file).read_text())
    found = set(re.findall(r"(?<![0-9a-f])[0-9a-f]{5248}(?![0-9a-f])", fetch(INSTALL_SCRIPT).decode("utf-8", "replace")))
    if len(found) != 1:
        raise Refused(f"{INSTALL_SCRIPT} holds {len(found)} public keys, not one")
    return checked_key(found.pop())


def check_tool(folder):
    """azlin-verify for this machine, with the pinned sha256."""
    os_name = {"Linux": "linux", "Darwin": "macos"}.get(platform.system())
    cpu = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower())
    pin = json.loads((HERE / "install" / "check-tools.json").read_text())["tools"].get(f"{cpu}-{os_name}")
    if not pin:
        raise ValueError(f"there is no azlin-verify for {platform.system()} {platform.machine()}")
    given = os.environ.get("AZLIN_VERIFY")
    data = pathlib.Path(given).read_bytes() if given else fetch(f"{TOOLS}/azlin-verify-{cpu}-{os_name}")
    if hashlib.sha256(data).hexdigest() != pin["sha256"]:
        raise Refused(f"azlin-verify-{cpu}-{os_name} is not the pinned file")
    tool = pathlib.Path(folder) / "azlin-verify"
    tool.write_bytes(data)
    tool.chmod(0o700)
    return tool


def verify(key, text, signature, tool=None):
    """Raises Refused when the key did not sign the text."""
    with tempfile.TemporaryDirectory(prefix="azlin-release-check-") as folder:
        tool = tool or check_tool(folder)
        file, sig = pathlib.Path(folder) / "text", pathlib.Path(folder) / "sig"
        file.write_bytes(text)
        sig.write_bytes(signature)
        run = subprocess.run([str(tool), key, str(file), str(sig)], capture_output=True, text=True, timeout=60)
    if run.returncode != 0:
        raise Refused(f"the signature is not good: {(run.stderr or run.stdout).strip()[:200]}")


def signed_file(key, file, signature):
    """Raises Refused when the key did not sign the file, or when the file is a build for tests: a good signature does not make that one right."""
    marks = check_no_test_hooks.build_markers(file)
    if marks:
        raise Refused(f"{file} is a test build ({check_no_test_hooks.named(marks)})")
    verify(key, pathlib.Path(file).read_bytes(), pathlib.Path(signature).read_bytes())


def live(key):
    hosts = json.loads((HERE / "install" / "hosts.json").read_text())
    programs = sorted({p for p in hosts["hosts"].values() if hosts["builds"].get(p)})
    if not programs:
        raise Refused("install/hosts.json names no program with builds: nothing was checked")
    for program in programs:
        verify(key, fetch(f"{TOOLS}/{program}/manifest"), fetch(f"{TOOLS}/{program}/manifest.sig"))
        print(f"the live manifest of {program} is signed by the release key {key_id(key)}")


def main(argv):
    file = None
    if argv[:1] == ["--key"] and len(argv) > 1:
        file, argv = argv[1], argv[2:]
    if not (argv == ["live"] or (argv == ["key"] and file) or (len(argv) == 3 and argv[0] == "file")):
        print(__doc__, file=sys.stderr)
        return 2
    try:
        key = release_key(file)
        if argv == ["live"]:
            live(key)
        elif argv == ["key"]:
            print(f"this is the release key {key_id(key)}")
        else:
            signed_file(key, argv[1], argv[2])
            print(f"{argv[1]} is signed by the release key {key_id(key)}")
    except Refused as why:
        print(f"release_check: {why}", file=sys.stderr)
        return 1
    except (OSError, ValueError, subprocess.SubprocessError) as why:
        print(f"release_check: {type(why).__name__}: {why}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
