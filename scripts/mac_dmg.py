#!/usr/bin/env python3
"""mac_dmg.py: a disk image with one app and a link to the folder Applications, to drag the app onto it.

    mac_dmg.py make <Name.app> <out.dmg>        needs hdiutil, so a Mac
    mac_dmg.py check <Name.app> <file.dmg>      mounts the image where no window opens and compares it with the app, file by file

The window has a plain background, the app on the left and Applications on the right (scripts/ds_store.py): nothing opens a window to make it. The
name of the image is the name of the app. The same app gives an image of the same content; hdiutil writes an id of its own into each.
"""
import hashlib
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import ds_store  # noqa: E402

LINK = "Applications"


class DmgError(Exception):
    """No image was made, or it does not hold the app."""


def run(command):
    done = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    if done.returncode:
        raise DmgError(f"{' '.join(command[:2])} ended with {done.returncode}: {done.stderr.strip()[:300]}")
    return done.stdout


def lay_out(app, folder):
    """What the image shows: the app, the link, and how the window looks."""
    app, folder = pathlib.Path(app), pathlib.Path(folder)
    if app.suffix != ".app" or not (app / "Contents" / "Info.plist").is_file():
        raise DmgError(f"{app} is no app of macOS")
    shutil.copytree(app, folder / app.name, symlinks=True)
    os.symlink(f"/{LINK}", folder / LINK)
    (folder / ".DS_Store").write_bytes(ds_store.window({app.name: (150, 160), LINK: (410, 160)}))


def content(folder):
    """{relative path: what is there} of a folder: the hash of a file and whether it runs, the target of a link."""
    out, folder = {}, pathlib.Path(folder)
    for path in sorted(folder.rglob("*")):
        name = path.relative_to(folder).as_posix()
        if path.is_symlink():
            out[name] = "-> " + os.readlink(path)
        elif path.is_file():
            out[name] = f"{hashlib.sha256(path.read_bytes()).hexdigest()} {'x' if path.stat().st_mode & 0o100 else '-'}"
    return out


def make(app, out):
    """Writes the image `out`; one that is there already is not replaced."""
    app, out = pathlib.Path(app), pathlib.Path(out)
    if out.exists():
        raise DmgError(f"{out} is there already")
    with tempfile.TemporaryDirectory(prefix="dmg-") as work:
        stage = pathlib.Path(work) / "stage"
        stage.mkdir()
        lay_out(app, stage)
        try:
            run(["hdiutil", "create", "-volname", app.stem, "-srcfolder", str(stage), "-fs", "HFS+", "-format", "UDZO", "-imagekey", "zlib-level=9", str(out)])
            check(app, out)
        except DmgError:
            out.unlink(missing_ok=True)
            raise


def check(app, image):
    """The image verifies, and holds the app as it is, the link, and nothing else."""
    app = pathlib.Path(app)
    run(["hdiutil", "verify", str(image)])
    with tempfile.TemporaryDirectory(prefix="dmg-check-") as work:
        run(["hdiutil", "attach", "-nobrowse", "-noautoopen", "-readonly", "-mountpoint", work, str(image)])
        try:
            found = {n: v for n, v in content(work).items() if not n.startswith((".Trashes", ".fseventsd", ".HFS+"))}
        finally:
            run(["hdiutil", "detach", work, "-force"])     # it is mounted for reading only
    wanted = {f"{app.name}/{name}": value for name, value in content(app).items()} | {LINK: f"-> /{LINK}"}
    found.pop(".DS_Store", None)
    wrong = sorted(set(found.items()) ^ set(wanted.items()))
    if wrong:
        raise DmgError(f"{image} does not hold the app as it is: {wrong[0][0]} and {len(wrong) - 1} more")


def main(argv):
    if len(argv) != 3 or argv[0] not in ("make", "check"):
        print(__doc__, file=sys.stderr)
        return 2
    try:
        (make if argv[0] == "make" else check)(argv[1], argv[2])
    except (DmgError, OSError) as e:
        print(f"mac_dmg: {e}", file=sys.stderr)
        return 1
    print(f"{argv[2]}: good")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
