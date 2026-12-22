#!/usr/bin/env python3
"""desktop_packages.py: the packages for macOS and Windows of a release, one command for all apps.

    desktop_packages.py zip     --dir FOLDER                                                 <Name>-windows.zip, any computer
    desktop_packages.py mac     --dir FOLDER --identity "Developer ID Application: ..." --profile azlin         <Name>-macos.dmg, <Name>-macos-intel.dmg, a Mac
    desktop_packages.py windows --dir FOLDER --version 0.3.0 --publisher "CN=..." --sign "osslsigncode sign ... -in {in} -out {out}"   <Name>-windows.msix
    desktop_packages.py winget  --dir FOLDER --version 0.3.0 --url https://azlin.io/dl/0.3.0 --out FOLDER [--date 2026-12-22]

FOLDER is what scripts/demo_publish.py assemble wrote: the .tar.gz of every app and release-assets.json. The new files go beside them and into that
list, and only the apps of apps/offered.toml get any; `--app NAME`, once or more, takes these alone. A file of the list is not made again.

`mac` signs the app, has Apple check it, makes the disk image, and puts the signed app back into the .tar.gz, which is what an update installs. So the
order of a release is: assemble, zip, mac, windows, winget, then `scripts/sign-release.sh apps`, which signs the list of the files as they are.
"""
import argparse
import json
import os
import pathlib
import sys
import tarfile
import tempfile
import zipfile
from xml.etree import ElementTree

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_bundle  # noqa: E402
import app_icons  # noqa: E402
import app_meta  # noqa: E402
import demo_apps  # noqa: E402
import demo_publish  # noqa: E402
import mac_dmg  # noqa: E402
import mac_sign  # noqa: E402
import msix_pack  # noqa: E402
import offered  # noqa: E402
import winget_manifest  # noqa: E402

LISTING = "release-assets.json"
KINDS = {"zip": ".zip", "mac": ".dmg", "windows": ".msix"}


class PackagesError(Exception):
    """The packages of the release are not complete."""


def package_name(row, kind):
    """`AzNotes-windows.exe.tar.gz` -> `AzNotes-windows.zip`, `AzNotes-macos.tar.gz` -> `AzNotes-macos.dmg`."""
    return row["name"].removesuffix(".tar.gz").removesuffix(".exe") + KINDS[kind]


def read_listing(folder):
    return json.loads((folder / LISTING).read_text(encoding="utf-8"))


def add(folder, name, app, column):
    """Writes the file into the list of the release; a row with the same name is replaced."""
    rows = [r for r in read_listing(folder) if r["name"] != name]
    path = folder / name
    rows.append({"name": name, "app": app, "column": column, "sha256": demo_publish.sha256_of(path), "size": path.stat().st_size})
    fresh = folder / f"{LISTING}.new"
    fresh.write_text(json.dumps(rows, indent=2) + "\n", encoding="utf-8")
    os.replace(fresh, folder / LISTING)


def archives(folder, system, only=(), say=print):
    """The .tar.gz of the offered apps (or of `only`) for `system`, `macos` or `windows`: one for each column of scripts/demo_apps.toml. A missing
    one is an error, unless the manifest says that it cannot be built today."""
    wanted = [p for p in offered.desktop() if not only or p in only]
    unknown = set(only) - set(wanted)
    if unknown:
        raise PackagesError(f"{', '.join(sorted(unknown))}: not in apps/offered.toml")
    listed = {(r["app"], r["column"]): r for r in read_listing(folder) if r["name"].endswith(".tar.gz")}
    apps = {a["package"]: a for a in demo_apps.load()["app"]}
    rows, missing = [], []
    for package in wanted:
        for column in [c for c in demo_apps.columns_of(apps[package]) if c.startswith(system)]:
            known = apps[package]["known_failing"].get(column)
            if (package, column) in listed:
                rows.append(listed[package, column])
            elif known:
                say(f"{package} for {column}: not in this release ({known})")
            else:
                missing.append(f"{package} for {column}")
    if missing:
        raise PackagesError(f"no file of {', '.join(missing)}")
    for row in rows:
        if demo_publish.sha256_of(folder / row["name"]) != row["sha256"]:
            raise PackagesError(f"{row['name']} is not the file of the list: run demo_publish.py assemble again")
    return rows


def is_made(folder, name):
    """Whether the package is there and is the one of the list. After another `assemble`, or a stop before its row was written, it is made again."""
    row = next((r for r in read_listing(folder) if r["name"] == name), None)
    return row is not None and (folder / name).is_file() and demo_publish.sha256_of(folder / name) == row["sha256"]


def check_version(version):
    """The programs carry one version, the one of the release."""
    if version != app_bundle.release_version():
        raise PackagesError(f"the programs are {app_bundle.release_version()} (AZUL_VERSION in rust.yml), not {version}")


def unpacked(path, folder):
    with tarfile.open(path, mode="r:gz") as tar:
        tar.extractall(folder, filter="tar")


def zips(folder, only=(), say=print):
    """The Windows program (and what lies beside it) as a .zip, which every Windows opens with a double click."""
    for row in archives(folder, "windows", only, say):
        name = package_name(row, "zip")
        if is_made(folder, name):
            continue
        with tarfile.open(folder / row["name"], mode="r:gz") as tar, zipfile.ZipFile(folder / f"{name}.new", "w", zipfile.ZIP_DEFLATED, compresslevel=9) as out:
            for info in sorted(tar.getmembers(), key=lambda i: i.name):
                if info.isreg():
                    # `AzNotes-windows.exe` in the archive of the updates; the program has its own name here
                    target = f"{row['app']}.exe" if info.name == row["name"].removesuffix(".tar.gz") else info.name
                    entry = zipfile.ZipInfo(target)
                    entry.compress_type = zipfile.ZIP_DEFLATED
                    out.writestr(entry, tar.extractfile(info).read())
        os.replace(folder / f"{name}.new", folder / name)
        add(folder, name, row["app"], row["column"])
        say(name)


def mac(folder, identity, profile, only=(), say=print):
    """Signs, has Apple check, makes the image, and puts the signed app into the .tar.gz of the updates."""
    for row in archives(folder, "macos", only, say):
        name = package_name(row, "mac")
        if is_made(folder, name):
            continue
        meta = app_meta.of(row["app"])
        with tempfile.TemporaryDirectory(prefix="mac-package-", dir=folder) as work:
            work = pathlib.Path(work)
            (work / "app").mkdir()
            unpacked(folder / row["name"], work / "app")
            app = work / "app" / f"{meta.name()}.app"
            if not app.is_dir():
                raise PackagesError(f"{row['name']} has no {app.name}")
            mac_sign.sign(meta, app, work / name, identity, profile)
            app_bundle.pack_app(app, work / row["name"])
            # the archive and its row first: a run that stops after them has no image in the list yet, and makes both again
            os.replace(work / row["name"], folder / row["name"])
            add(folder, row["name"], row["app"], row["column"])
            os.replace(work / name, folder / name)
        add(folder, name, row["app"], row["column"])
        say(name)


def windows(folder, version, publisher, sign, only=(), say=print):
    """The .msix of every app. Without a signature there is none: no Windows installs it."""
    check_version(version)
    for row in archives(folder, "windows", only, say):
        name = package_name(row, "windows")
        if is_made(folder, name):
            continue
        with tempfile.TemporaryDirectory(prefix="windows-package-", dir=folder) as work:
            unpacked(folder / row["name"], work)
            program = pathlib.Path(work) / row["name"].removesuffix(".tar.gz")
            beside = {p.relative_to(work).as_posix(): p.read_bytes() for p in pathlib.Path(work).rglob("*") if p.is_file() and p != program}
            msix_pack.write(folder / name, msix_pack.make(app_meta.of(row["app"]), program, publisher, version, beside=beside), sign)
        add(folder, name, row["app"], row["column"])
        say(name)


def winget(folder, version, url, out, date=None, only=(), say=print):
    """The files for winget-pkgs: with the .msix where there is one, else with the .zip."""
    check_version(version)
    for row in archives(folder, "windows", only, say):
        packages = {}
        for kind in ("zip", "windows"):
            path = folder / package_name(row, kind)
            packages[kind] = (path, f"{url.rstrip('/')}/{path.name}") if is_made(folder, path.name) else (None, None)
        if not packages["zip"][0] and not packages["windows"][0]:
            raise PackagesError(f"{row['app']} has neither .zip nor .msix here")
        app_meta.write(out, winget_manifest.files(app_meta.of(row["app"]), version, *packages["zip"], *packages["windows"], date=date))
    say(f"{out}: winget validate --manifest <folder of an app>, then a pull request for each app to github.com/microsoft/winget-pkgs")


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("what", choices=("zip", "mac", "windows", "winget"))
    ap.add_argument("--dir", required=True, type=pathlib.Path)
    ap.add_argument("--app", action="append", default=[])
    for name in ("--identity", "--profile", "--version", "--publisher", "--sign", "--url", "--out", "--date"):
        ap.add_argument(name)
    args = ap.parse_args(argv)
    needed = {"zip": (), "mac": ("identity", "profile"), "windows": ("version", "publisher", "sign"), "winget": ("version", "url", "out")}[args.what]
    missing = [f"--{n}" for n in needed if not getattr(args, n)]
    if missing:
        ap.error(f"{args.what} needs {' and '.join(missing)}")
    try:
        if args.what == "zip":
            zips(args.dir, args.app)
        elif args.what == "mac":
            mac(args.dir, args.identity, args.profile, args.app)
        elif args.what == "windows":
            windows(args.dir, args.version, args.publisher, args.sign, args.app)
        else:
            winget(args.dir, args.version, args.url, args.out, args.date, args.app)
    except (PackagesError, mac_sign.SignError, mac_dmg.DmgError, msix_pack.PackError, app_meta.MetaError, app_icons.IconError, OSError, tarfile.TarError,
            zipfile.BadZipFile, ElementTree.ParseError, KeyError, ValueError) as e:
        print(f"desktop_packages: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
