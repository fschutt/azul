#!/usr/bin/env python3
"""engine_pin.py: the engine that builds and tries the tools is the one that their users run.

The engine is our build of Wasmer. The row "wasmer" of tools.json names its file for each kind of machine by size and SHA-384 (the key "engines").
Another Wasmer, for example one that a machine has in its PATH, packs a tool in another way or lets a case pass that ours refuses.

  engine_pin.py FILE [--trial]    checks that FILE is that file: WASMER=FILE of ingest.sh
  engine_pin.py --into FOLDER     loads the file from the tools store into FOLDER, or takes the one that is there from an earlier run

It prints one line of JSON: {"path": the file, "engine": "pinned", "sha384": ..., "version": "7.6.0-p114"}. With --trial a FILE that is not the pinned one is
taken too, for example an engine that was built today: "engine" is "trial" then, and upload.py sends no tool of such a run.
Exit: 0 the engine is there, 2 it is not, with one sentence that says why.
The machine is the one of uname; AZCI_PLATFORM names another one by its key in tools.json, for example linux_aarch64."""
import argparse, enum, hashlib, json, os, pathlib, platform, shutil, subprocess, sys, urllib.request

HERE = pathlib.Path(__file__).resolve().parent
STORE = "https://tools.azlin.io/v1/blobs/"
PART = 1 << 20  # the store answers with 1 MiB at most
KEYS = {"linux_amd64": "x86_64-unknown-linux-gnu", "linux_aarch64": "aarch64-unknown-linux-gnu", "darwin_arm64": "aarch64-apple-darwin"}
MACHINES = {("Linux", "x86_64"): "linux_amd64", ("Linux", "aarch64"): "linux_aarch64", ("Linux", "arm64"): "linux_aarch64", ("Darwin", "arm64"): "darwin_arm64"}


class Engine(enum.Enum):
    PINNED = "pinned"
    TRIAL = "trial"


class Refused(Exception):
    """The engine is not there. The text is the sentence for the person who started the build."""


def pin_of_this_machine(spec):
    """(target, row) of this machine from the engines of the row wasmer."""
    key = os.environ.get("AZCI_PLATFORM") or MACHINES.get((platform.system(), platform.machine()))
    target = KEYS.get(key)
    engines = next((t.get("engines", {}) for t in spec["tools"] if t["name"] == "wasmer"), {})
    if target not in engines:
        raise Refused(f"tools.json pins no engine for this machine ({key or platform.system() + ' ' + platform.machine()}); it has {', '.join(engines) or 'none'}")
    return target, engines[target]


def sha384(path):
    digest = hashlib.sha384()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def is_pinned(path, row):
    return path.stat().st_size == row["size"] and sha384(path) == row["sha384"]


def part(url, first):
    """(bytes, size of the whole file) of the part that begins at first. The store says the size in Content-Range: bytes 0-1048575/30928647."""
    request = urllib.request.Request(url, headers={"User-Agent": "azci-ingest", "Range": f"bytes={first}-{first + PART - 1}"})
    for attempt in range(1, 4):
        try:
            with urllib.request.urlopen(request, timeout=60) as answer:
                return answer.read(PART), int(answer.headers["Content-Range"].rsplit("/", 1)[1])
        except (OSError, TypeError, ValueError) as error:
            if attempt == 3:
                raise Refused(f"the tools store did not send the engine ({url}, from byte {first}): {error}") from error


def load(folder, row, store):
    """The pinned engine in folder. The store keeps the file as it is or packed with zstd, and the packed file begins with the four bytes 28 b5 2f fd."""
    path = folder / "wasmer-engine"
    if path.is_file() and is_pinned(path, row):
        return path
    folder.mkdir(parents=True, exist_ok=True)
    stored = folder / "wasmer-engine.stored"
    with open(stored, "wb") as file:
        first, size = 0, 1
        while first < size:
            data, size = part(store + "sha384-" + row["sha384"], first)
            # A packed file is smaller than the engine, so a larger one is not the engine.
            if not data or size > row["size"]:
                raise Refused(f"the tools store sent {first + len(data)} of {size} bytes, and the engine has {row['size']}")
            file.write(data)
            first += len(data)
    with open(stored, "rb") as file:
        packed = file.read(4) == b"\x28\xb5\x2f\xfd"
    if packed:
        if not shutil.which("zstd"):
            raise Refused("the program zstd is missing: the tools store sends the engine packed with it (install the package zstd)")
        unpack = subprocess.run(["zstd", "-q", "-d", "-f", str(stored), "-o", str(path)], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=600)
        if unpack.returncode:
            raise Refused(f"zstd did not unpack the engine: {unpack.stderr.strip()}")
        stored.unlink()
    else:
        stored.replace(path)
    if not is_pinned(path, row):
        raise Refused(f"{path} is not the pinned engine: its SHA-384 is {sha384(path)}, tools.json says {row['sha384']}")
    path.chmod(0o755)
    return path


def given(path, row, trial):
    """(path, Engine) of a file that the person names. row is None on a machine for which tools.json pins no engine."""
    if not path.is_file():
        raise Refused(f"WASMER={path}: there is no such file")
    if row and is_pinned(path, row):
        return path.resolve(), Engine.PINNED
    if not trial:
        raise Refused(f"WASMER={path} is not the pinned engine (tools.json, the row wasmer, SHA-384 {row['sha384'][:16]}...). Leave WASMER away and the pinned one is loaded. "
                      "To try another engine, set AZCI_ENGINE_TRIAL=1; the tools of such a run cannot be uploaded")
    return path.resolve(), Engine.TRIAL


def main(args, store=STORE):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("file", nargs="?", type=pathlib.Path)
    parser.add_argument("--into", type=pathlib.Path)
    parser.add_argument("--trial", action="store_true")
    options = parser.parse_args(args)
    if (options.file is None) == (options.into is None):
        parser.error("name a FILE or --into FOLDER")
    spec = json.loads((HERE / "tools.json").read_text())
    try:
        try:
            target, row = pin_of_this_machine(spec)
        except Refused:
            if not options.trial or options.into:
                raise
            target, row = None, None
        if row and row.get("stale"):
            print(f"engine_pin.py: the pinned engine for {target} is {row['store_version']}, older than the patches of today", file=sys.stderr)
        path, engine = (load(options.into, row, store).resolve(), Engine.PINNED) if options.into else given(options.file, row, options.trial)
    except Refused as why:
        print(f"engine_pin.py: {why}", file=sys.stderr)
        return 2
    version = row["store_version"] if engine is Engine.PINNED else None
    print(json.dumps({"path": str(path), "engine": engine.value, "sha384": sha384(path), "version": version}))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
