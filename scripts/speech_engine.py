#!/usr/bin/env python3
"""speech_engine.py: the speech engine beside the apps that write down what is said (Whistle, run by the Cactus engine).

    speech_engine.py fetch --out <dir> --columns "linux windows" [--apps "AzA AzB"]
        <dir>/<column>/: the engine, the model, the licence and the notice of each column, from the vendor, each held to its pinned hash
        (scripts/fetch_whistle.sh). With --apps nothing is fetched when none of them ships it
    speech_engine.py put <folder or Name.app> --column <column>
        the same files into the place where the app looks: `speech/` beside the program, inside a Mac app its MacOS and Resources folders
    speech_engine.py assets <dir>
        every release asset of a run in <dir>: the apps that ship it hold it whole, the others hold nothing of it. Exit 1 otherwise

ONE LINE SWITCHES IT OFF for every app: `ship = false` under [speech_engine] in scripts/demo_apps.toml. An app ships it when it says `speech = true`
there. The apps know the engine through one interface only (dll/src/desktop/extra/speech/builtin/engine.rs), and without the files they use the
recogniser of the system: another engine needs another set of files here and another implementation there, and no change in an app.

The engine is a library that is opened at run time, from the places of `default_places` (dll/src/desktop/extra/speech/builtin/mod.rs). It is never
linked into a program, and libazul does not hold it.

Standard library only. What reads the manifest needs Python 3.11 (tomllib).
"""
import argparse
import hashlib
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / "ci"))
import check_localai_bundle  # noqa: E402  (what kind of library a file is, and for which processor)
import demo_apps  # noqa: E402

FETCH = HERE / "fetch_whistle.sh"
FOLDER = "speech"
MODEL, LICENSE, NOTICE = "whistle.cact", "LICENSE-cactus.txt", "NOTICE.txt"
# (the engine's file on each system, the vendor's name of the build)
COLUMNS = {
    "linux": ("libcactus.so", "manylinux2014_x86_64"),
    "macos-arm64": ("libcactus.dylib", "macosx_11_0_arm64"),
    "macos-intel": ("libcactus.dylib", "macosx_11_0_x86_64"),
    "windows": ("libcactus.dll", "win_amd64"),
}

NOTICE_TEXT = """\
Speech recognition: Whistle, run by the Cactus engine

Publisher   Cactus Compute, https://huggingface.co/Cactus-Compute
Engine      {engine}, Cactus {version}, revision {engine_revision}
Model       whistle.cact, revision {model_revision}
Licence     Apache License 2.0, in LICENSE-cactus.txt

The licence file of the publisher names no copyright holder. The engine is published as a program only, without its source.
Both files are the publisher's own, unchanged{signed}. The recognition runs on this computer.

Without this folder the app uses the speech recognition of the system.
"""


class SpeechError(Exception):
    """The files are not there, or are not the pinned ones."""


def pinned(name):
    """A value that scripts/fetch_whistle.sh pins."""
    found = re.search(rf'^{name}="?([^"\s]+)"?', FETCH.read_text(encoding="utf-8"), re.M)
    if not found:
        raise SpeechError(f"scripts/fetch_whistle.sh has no {name}")
    return found.group(1)


def notice(column):
    return NOTICE_TEXT.format(engine=COLUMNS[column][0], version=pinned("ENGINE_VERSION"), engine_revision=pinned("ENGINE_REVISION"),
                              model_revision=pinned("MODEL_REVISION"),
                              signed=" but for our signature on the engine, which macOS asks for" if column.startswith("macos") else "")


def read(column, folder):
    """{name: bytes} of the four files of `column` in `folder`, each looked at."""
    engine = COLUMNS[column][0]
    found = {}
    for name in (engine, MODEL, LICENSE, NOTICE):
        try:
            found[name] = (pathlib.Path(folder) / name).read_bytes()
        except OSError as e:
            raise SpeechError(f"the speech engine for {column} is not whole: {name}: {e.strerror}") from e
    problem = wrong(column, found)
    if problem:
        raise SpeechError(f"the speech engine for {column}: {problem}")
    return found


def wrong(column, files):
    """What is wrong with the files {name: bytes}, else ""."""
    engine = COLUMNS[column][0]
    missing = [name for name in (engine, MODEL, LICENSE, NOTICE) if name not in files]
    if missing:
        return f"{', '.join(missing)} is missing"
    if check_localai_bundle.identify(files[engine]) != check_localai_bundle.EXPECTED[column]:
        return f"{engine} is no library for {column}"
    for name, pin in ((MODEL, "MODEL_SHA256"), (LICENSE, "LICENSE_SHA256")):
        if hashlib.sha256(files[name]).hexdigest() != pinned(pin):
            return f"{name} is not the pinned one"
    if files[NOTICE] != notice(column).encode():
        return f"{NOTICE} does not say what is beside it"
    return ""


def fetch(columns, out):
    """The files of every column of `columns` in <out>/<column>/."""
    out = pathlib.Path(out)
    model = None
    for column in columns:
        folder = out / column
        folder.mkdir(parents=True, exist_ok=True)
        if model and not (folder / MODEL).exists():
            shutil.copyfile(model, folder / MODEL)       # one model for all: the script finds it there and checks it
        done = subprocess.run(["bash", str(FETCH), str(folder), "--platform", COLUMNS[column][1]])
        if done.returncode:
            raise SpeechError(f"the speech engine for {column} could not be fetched")
        (folder / NOTICE).write_bytes(notice(column).encode())
        read(column, folder)
        model = folder / MODEL


def beside(column, folder):
    """{path beside the program: (bytes, mode)} for the archive of a Linux or Windows app."""
    engine = COLUMNS[column][0]
    return {f"{FOLDER}/{name}": (data, 0o755 if name == engine else 0o644) for name, data in read(column, folder).items()}


def in_app(column, folder):
    """(libraries, resources) for app_bundle.macos_app: the engine lies beside the program, where the libraries of an app are signed; the
    rest in Resources."""
    read(column, folder)
    folder = pathlib.Path(folder)
    engine = COLUMNS[column][0]
    return [(folder / engine, engine)], [(folder / name, f"{FOLDER}/{name}") for name in (MODEL, LICENSE, NOTICE)]


def put(target, column, folder):
    """The files of `folder` into an app of one's own build."""
    target = pathlib.Path(target)
    if target.suffix == ".app":
        libs, resources = in_app(column, folder)
        rows = [(source, target / "Contents" / "MacOS" / name) for source, name in libs]
        rows += [(source, target / "Contents" / "Resources" / name) for source, name in resources]
    else:
        rows = [(pathlib.Path(folder) / name, target / FOLDER / name) for name in read(column, folder)]
    for source, to in rows:
        to.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, to)
        to.chmod(0o755 if to.name == COLUMNS[column][0] else 0o644)


# ---------------------------------------------------------------------------------------------
# the check of what goes out
# ---------------------------------------------------------------------------------------------
def held(asset):
    """{name: bytes} of the engine's files in an archive, wherever they lie."""
    names = {MODEL, LICENSE, *(engine for engine, _ in COLUMNS.values())}
    with tarfile.open(str(asset), mode="r:gz") as tar:
        members = [m for m in tar.getmembers() if m.isfile()]
        folders = {str(pathlib.PurePosixPath(m.name).parent) for m in members if pathlib.PurePosixPath(m.name).name in names}
        return {m.name: tar.extractfile(m).read() for m in members
                if pathlib.PurePosixPath(m.name).name in names or (pathlib.PurePosixPath(m.name).name == NOTICE and str(pathlib.PurePosixPath(m.name).parent) in folders)}


def places(app, column):
    """{path in the archive: name}: where the four files have to be."""
    engine = COLUMNS[column][0]
    if column.startswith("macos"):
        contents = f"{app['meta'].name()}.app/Contents"
        return {f"{contents}/MacOS/{engine}": engine, **{f"{contents}/Resources/{FOLDER}/{n}": n for n in (MODEL, LICENSE, NOTICE)}}
    return {f"{FOLDER}/{n}": n for n in (engine, MODEL, LICENSE, NOTICE)}


def check_asset(asset, app, column, ships):
    """What is wrong with one archive, else ""."""
    found = held(asset)
    if not ships:
        return f"holds {', '.join(sorted(found))}, and {app['package']} does not ship the speech engine" if found else ""
    want = places(app, column)
    elsewhere = sorted(set(found) - set(want))
    if elsewhere:
        return f"{', '.join(elsewhere)}: the app does not look there"
    return wrong(column, {want[path]: data for path, data in found.items()})


def check_assets(folder):
    manifest = demo_apps.load()
    lines, bad = [], 0
    for app in manifest["app"]:
        for column in (c for c in demo_apps.columns_of(app) if c in COLUMNS):
            asset = pathlib.Path(folder) / demo_apps.release_name(app, column)
            if not asset.is_file():
                continue
            ships = demo_apps.ships_speech(manifest, app)
            problem = check_asset(asset, app, column, ships)
            bad += bool(problem)
            lines.append(f"FAIL {asset.name}: {problem}" if problem else f"ok   {asset.name}: {'holds the speech engine' if ships else 'holds none'}")
    if not lines:
        raise SpeechError(f"no release asset in {folder}: nothing was checked")
    return lines, bad


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="command", required=True)
    f = sub.add_parser("fetch")
    f.add_argument("--out", required=True)
    f.add_argument("--columns", required=True)
    f.add_argument("--apps", default=None)
    p = sub.add_parser("put")
    p.add_argument("target")
    p.add_argument("--column", required=True, choices=sorted(COLUMNS))
    p.add_argument("--files", default="target/speech-engine-files")
    a = sub.add_parser("assets")
    a.add_argument("folder")
    args = ap.parse_args(argv)
    try:
        if args.command == "fetch":
            manifest = demo_apps.load()
            wanted = [x for x in manifest["app"] if args.apps is None or x["package"] in args.apps.split()]
            if not any(demo_apps.ships_speech(manifest, x) for x in wanted):
                print("speech_engine: no app of this job ships it")
                return 0
            unknown = [c for c in args.columns.split() if c not in COLUMNS]
            if unknown:
                raise SpeechError(f"no speech engine for {', '.join(unknown)}")
            fetch(args.columns.split(), args.out)
        elif args.command == "put":
            fetch([args.column], args.files)
            put(args.target, args.column, pathlib.Path(args.files) / args.column)
        else:
            lines, bad = check_assets(args.folder)
            print("\n".join(lines))
            return 1 if bad else 0
    except SpeechError as e:
        print(f"speech_engine: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
