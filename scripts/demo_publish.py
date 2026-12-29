#!/usr/bin/env python3
"""demo_publish.py: turn the files of a `demos` run into the assets of the GitHub release, and write companion.json.

    demo_publish.py assemble  --in <dir of downloaded demoapps-* artifacts> --out <dir> [--runtime <dir of localai-runtime-* files>] [--version 0.2.0] [--sha <git sha>]
    demo_publish.py companion --in <dir> --out companion.json [--version 0.2.0] [--sha <git sha>]
    demo_publish.py list      --out <dir>      what the assembled publication carries, and which files of the manifest it does not

`assemble` writes into --out exactly the files the release page links (doc/src/dllgen/demo_apps.rs builds the
same names from scripts/demo_apps.toml): a desktop program as <Name>-<os>[.exe].tar.gz (Linux: with the desktop file, the metainfo and the
icons in share/; macOS: the .app the build job made, with the unquarantine.sh and README the page's "developer cannot be verified" note
refers to; an app that offers on-device AI (`local_ai` in the manifest) with the runtime library of its platform next to the program,
taken from --runtime, and on macOS inside the .app already), a phone file as it is (an Android file only with the signature of our release key),
plus companion.json when AzCompanion's files are there, and release-assets.json listing everything with its
sha256 and size. Nothing is uploaded here: the publish job of demos.yml runs `gh release upload` on --out, and
only when the run was asked to publish.

companion.json is what AzReview's installer reads before it downloads the phone app (it lists the files of AzCompanion, an app for phones
only): {schema, app, version,
release, git, built, protocol_version, min_protocol_version, min_azreview_version, files: [{name, platform, sha256,
size}]}. It is UNSIGNED: the release signing key (scripts/sign-release.sh, the minisign chain the updater of
azul-layout verifies) lives on the owner's machine, not in CI, so signing it is the owner's step
(`scripts/sign-release.sh release --artifact companion.json ...`) and AzReview must treat an unsigned
manifest as unverified. The file says so itself ("signature": null).
"""
import argparse
import datetime
import gzip
import hashlib
import io
import json
import pathlib
import re
import shlex
import shutil
import sys
import tarfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / "ci"))
sys.path.insert(0, str(HERE / "android"))
import app_bundle  # noqa: E402  (the desktop file and the icons of a Linux app)
import app_icons  # noqa: E402
import app_meta  # noqa: E402
import check_localai_bundle  # noqa: E402  (where the runtime library of the on-device AI lives in a bundle)
import demo_apps  # noqa: E402
import release_sign  # noqa: E402  (who signed an APK, and the certificate of our release key)
import speech_engine  # noqa: E402  (the speech engine beside the apps that ship it)

UNQUARANTINE = """#!/bin/bash
# Takes the mark "from the internet" from the app that came with this script, and opens it.
# Every other file in this folder keeps its mark: macOS goes on asking before it opens one of them.
set -euo pipefail
cd "$(dirname "$0")"
app={app}
# the SHA-256 of each file of the app, as it was packed
files() {{ cat <<'FILES'
{files}
FILES
}}
stop() {{ echo "$1 Unpack the download again, into an empty folder." >&2; exit 1; }}
[ -d "$app" ] && [ ! -L "$app" ] || stop "$app is not here."
there=$(find "$app" ! -type d | LC_ALL=C sort)
[ "$there" = "$(files | cut -c67-)" ] || stop "$app has other files than the ones it was packed with."
files | shasum -a 256 -c - >/dev/null 2>&1 || stop "$app is not the app that came with this script."
xattr -dr com.apple.quarantine "$app"
echo "Opening $app"
exec open "$app"
"""

README_MACOS = """## How to run the demos on macOS ("developer cannot be verified" error)

macOS marks everything downloaded from the web as quarantined. This takes the mark from the demo app,
after it has checked that the app is the one of this download, and opens it:

    chmod +x ./unquarantine.sh
    ./unquarantine.sh

"""


def unquarantine_script(app, sums):
    """The script beside a macOS app. `sums`: {path in the archive: SHA-256} for every file of the app."""
    lines = [f"{sums[path]}  ./{path}" for path in sorted(sums, key=lambda path: f"./{path}".encode())]
    return UNQUARANTINE.format(app=shlex.quote(f"./{app}"), files="\n".join(lines))


LIMITS = "libs/review-link/src/limits.rs"


def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def staged_files(in_dir, manifest):
    """{staged name: (app, column, path)} for every file of the run that is a build of a manifest app."""
    by_name = {}
    for app in manifest["app"]:
        for col in demo_apps.columns_of(app):
            by_name[demo_apps.staged_name(app, col)] = (app, col)
    found = {}
    for path in sorted(pathlib.Path(in_dir).rglob("*")):
        if path.is_file() and path.name in by_name and "logs" not in path.parts:
            found[path.name] = (*by_name[path.name], path)
    return found


def add_bytes(tar, name, data, mode):
    info = tarfile.TarInfo(name)
    info.size = len(data)
    info.mode = mode
    info.mtime = 0
    tar.addfile(info, io.BytesIO(data))


def azci_for(app, col, src):
    """The azci to pack beside the program `src` of `app`: none for a macOS app, which has it inside its .app. An app that brings it and has none stops
    the publication."""
    if col.startswith("macos") or not demo_apps.brings_azci(app, col):
        return None
    path = src.with_name(demo_apps.azci_name(col))
    if not path.is_file():
        raise SystemExit(f"demo_publish: {app['package']} brings azci, and there is no {path.name} beside {src.name}")
    return path


def tar_desktop(app, col, src, dst, runtime=None, speech=None, azci=None):
    """<Name>-<os>[.exe] -> <same>.tar.gz with what makes it an app of its system: on Linux the desktop file, the metainfo and the icons in
    share/, on macOS the .app that the build job packed beside the program (<src>.app.tar.gz) and the script that clears its quarantine; a
    Windows program carries its icon and names itself. `runtime`: the runtime library of the on-device AI (a path), for an app that offers
    it: it goes next to the program, where the app looks first. `speech`: {path: (bytes, mode)} of the speech engine, for an app that ships it.
    `azci`: the program azci (a path), for an app that brings it."""
    name = src.name
    beside = {}
    if col == "linux":
        beside = app_bundle.linux_files(app["meta"], name, app_bundle.release_version())
    elif col.startswith("macos"):
        packed = src.with_name(demo_apps.macos_app_name(app, col))
        if not packed.is_file():
            raise app_meta.MetaError(f"{app['package']}: no {packed.name}: the macOS job packs the .app of every program")
        runtime = None      # inside the .app, under its signature
    # the gzip header holds a time stamp: a fixed one makes the same binary the same bytes, so that a publication that is run again (the
    # publish job re-run, demos-publish.yml) finds its assets on the release unchanged and uploads only what is missing
    with open(dst, "wb") as raw, gzip.GzipFile(filename="", mode="wb", fileobj=raw, compresslevel=6, mtime=0) as zipped, \
            tarfile.open(fileobj=zipped, mode="w", format=tarfile.GNU_FORMAT) as tar:
        if col.startswith("macos"):
            bundle, sums = app["meta"].name() + ".app", {}
            with tarfile.open(packed, mode="r:gz") as made:
                for info in made:
                    path = info.name.removeprefix("./")
                    if not (info.isreg() or info.isdir()) or not (path == bundle or path.startswith(bundle + "/")) or "\\" in path or "\n" in path:
                        raise app_meta.MetaError(f"{packed.name}: {info.name!r} is no file of {bundle}, so unquarantine.sh could not check it")
                    data = made.extractfile(info).read() if info.isreg() else None
                    if data is not None:
                        sums[path] = hashlib.sha256(data).hexdigest()
                    tar.addfile(info, None if data is None else io.BytesIO(data))
            add_bytes(tar, "unquarantine.sh", unquarantine_script(bundle, sums).encode(), 0o755)
            add_bytes(tar, "README-macOS.txt", README_MACOS.encode(), 0o644)
            return
        info = tar.gettarinfo(str(src), arcname=name)
        info.mode = 0o755
        info.mtime = 0
        info.uid = info.gid = 0
        info.uname = info.gname = ""
        with open(src, "rb") as fh:
            tar.addfile(info, fh)
        for path, data in sorted(beside.items()):
            add_bytes(tar, path, data, 0o644)
        if runtime is not None:
            add_bytes(tar, check_localai_bundle.path_in_bundle(col, app["package"]), pathlib.Path(runtime).read_bytes(), 0o755)
        if azci is not None:
            add_bytes(tar, "azci", pathlib.Path(azci).read_bytes(), 0o755)
        for path, (data, mode) in sorted((speech or {}).items()):
            add_bytes(tar, path, data, mode)


def speech_for(manifest, app, col, speech_dir):
    """The speech engine to pack with the desktop build of `app` for `col`: nothing for an app that does not ship it, and for a macOS app, which
    has it inside its .app. An app that ships it and finds none stops the publication."""
    if col.startswith("macos") or not demo_apps.ships_speech(manifest, app):
        return None
    try:
        if not speech_dir:
            raise speech_engine.SpeechError("no --speech: scripts/speech_engine.py fetches it")
        return speech_engine.beside(col, pathlib.Path(speech_dir) / col)
    except speech_engine.SpeechError as e:
        raise SystemExit(f"demo_publish: {app['package']} ships the speech engine: {e}") from e


def runtime_for(app, col, runtime_dir):
    """The runtime library to pack with the desktop build of `app` for `col`: None for an app that does not offer on-device AI. An app
    that does and finds no library in `runtime_dir` is an error: the publication stops, a person would download a program whose
    on-device AI says the runtime was not found."""
    if not app["local_ai"] or col.startswith("macos"):       # a macOS app has it inside its .app
        return None
    path = pathlib.Path(runtime_dir) / check_localai_bundle.staged_name(col) if runtime_dir else None
    if path is None or not path.is_file():
        raise SystemExit(f"demo_publish: {app['package']} offers on-device AI, and the runtime library for {col} "
                         f"({check_localai_bundle.staged_name(col)}) is not in {runtime_dir or '--runtime'}: it is built by the runtime jobs of demos.yml")
    return path


def protocol_constants():
    """PROTOCOL_VERSION, MIN_PROTOCOL_VERSION and MIN_AZREVIEW_VERSION of the phone link crate (None when absent)."""
    try:
        text = (ROOT / LIMITS).read_text(encoding="utf-8")
    except OSError:
        text = ""
    def grab(name, kind):
        m = re.search(rf"pub const {name}\s*:\s*{kind}\s*=\s*(\"[^\"]*\"|\d+)\s*;", text)
        if not m:
            return None
        v = m.group(1)
        return v.strip('"') if v.startswith('"') else int(v)
    return grab("PROTOCOL_VERSION", "u16"), grab("MIN_PROTOCOL_VERSION", "u16"), grab("MIN_AZREVIEW_VERSION", "&str")


def app_version(manifest, package):
    app = next(a for a in manifest["app"] if a["package"] == package)
    with open(ROOT / app["dir"] / "Cargo.toml", "rb") as fh:
        return demo_apps.tomllib.load(fh)["package"]["version"]


def companion_json(files, manifest, version, sha):
    """companion.json for the AzCompanion files among `files` ({name: (app, col, path)}), or None."""
    # the phone files only, whatever else a run left there: it is the manifest AzReview reads before it downloads the PHONE app
    mine = {n: v for n, v in files.items() if v[0]["package"] == "AzCompanion" and v[1] not in demo_apps.DESKTOP}
    if not mine:
        return None
    protocol, min_protocol, min_azreview = protocol_constants()
    return {
        "schema": 1,
        "app": "AzCompanion",
        "name": next(a["name"] for a in manifest["app"] if a["package"] == "AzCompanion"),
        "version": app_version(manifest, "AzCompanion"),
        "release": version,
        "git": sha,
        "built": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "protocol_version": protocol,
        "min_protocol_version": min_protocol,
        "min_azreview_version": min_azreview,
        "files": [
            {"name": n, "platform": col, "sha256": sha256_of(path), "size": path.stat().st_size}
            for n, (_, col, path) in sorted(mine.items())
        ],
        "signature": None,
        "signature_note": "unsigned: the release signing key is not in CI (scripts/sign-release.sh, on the owner's machine)",
    }


def not_ours(path):
    """Why nobody may download an Android file, None when everybody may. A phone takes an update from whoever signed the installed app. The
    key of a build for trying stands in the repository, so with it everybody could sign an "update" of our app that reads its data. What is
    offered carries the certificate of our release key, and no other."""
    try:
        signers = release_sign.signers(path.read_bytes())
        ours = release_sign.pinned()
    except release_sign.SignError as e:
        return str(e)
    if ours is None:
        return "there is no release key for Android yet"
    return None if signers == {ours} else "not signed with our release key"


def offered(files):
    """`files` without the Android files that nobody may download, and one line on stderr that names those."""
    refused = {name: not_ours(path) for name, (_, col, path) in files.items() if col.startswith("android")}
    refused = {name: why for name, why in refused.items() if why}
    if refused:
        print("demo_publish: NOT published, scripts/android/release_sign.py has to sign them first: "
              + ", ".join(f"{name} ({why})" for name, why in sorted(refused.items())), file=sys.stderr)
    return {name: file for name, file in files.items() if name not in refused}


def assemble(in_dir, out_dir, version, sha, consume=False, runtime_dir=None, speech_dir=None):
    """The release assets of the files of a run, in `out_dir`. `consume`: the input of a file is gone when its asset is made (a desktop
    binary is deleted after it was packed, a phone file is moved), so the publish job never holds the run twice on its disk: 34 apps are
    about 8 GB of binaries and 5 GB of assets, on a runner with 14 to 20 GB free. `runtime_dir`: the folder of the
    localai-runtime-<column> files (scripts/ci/localai_runtime.sh), packed next to the program of every desktop app that offers on-device
    AI; the phone files carry the library already (they were built with it). `speech_dir`: the folder of the speech engine
    (scripts/speech_engine.py fetch), packed beside every desktop app that ships it."""
    manifest = demo_apps.load()
    files = offered(staged_files(in_dir, manifest))
    out = pathlib.Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    comp = companion_json(files, manifest, version, sha)     # reads the phone files, so before any of them is moved
    listing = []
    for name, (app, col, path) in sorted(files.items()):
        if col in demo_apps.DESKTOP:
            dst = out / demo_apps.release_name(app, col)
            tar_desktop(app, col, path, dst, runtime_for(app, col, runtime_dir), speech_for(manifest, app, col, speech_dir), azci_for(app, col, path))
            if consume:
                path.unlink()
                if demo_apps.brings_azci(app, col):
                    path.with_name(demo_apps.azci_name(col)).unlink(missing_ok=True)
                path.with_name(demo_apps.macos_app_name(app, col)).unlink(missing_ok=True)
        elif consume:
            dst = out / name
            shutil.move(str(path), str(dst))
        else:
            dst = out / name
            dst.write_bytes(path.read_bytes())
        listing.append({"name": dst.name, "app": app["package"], "column": col,
                        "sha256": sha256_of(dst), "size": dst.stat().st_size})
    if comp:
        dst = out / "companion.json"
        dst.write_text(json.dumps(comp, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        listing.append({"name": "companion.json", "app": "AzCompanion", "column": "manifest",
                        "sha256": sha256_of(dst), "size": dst.stat().st_size})
    (out / "release-assets.json").write_text(json.dumps(listing, indent=2) + "\n", encoding="utf-8")
    return listing


def unpublished(listing, manifest):
    """The files of the manifest that a publication does not carry: [(package, column, asset name, known_failing reason or None)]."""
    have = {x["name"] for x in listing}
    missing = []
    for app in manifest["app"]:
        for col in demo_apps.columns_of(app):
            name = demo_apps.release_name(app, col)
            if name not in have:
                reason = app["known_failing"].get(col) or app["known_failing"].get(col.split("-")[0])
                missing.append((app["package"], col, name, reason))
    return missing


def render_listing(listing, manifest):
    """What a publication carries, in markdown (the job summary of demos-publish.yml): the assets, and the files of the manifest that
    are not in it, because the release page then reads "not available" for each."""
    total = sum(x["size"] for x in listing)
    lines = ["### The assets of this publication", "", "| asset | app | platform | size | sha256 |", "|---|---|---|---|---|"]
    for x in listing:
        lines.append(f"| {x['name']} | {x['app']} | {x['column']} | {demo_apps.human(x['size'])} | `{str(x['sha256'])[:12]}` |")
    lines += ["", f"**{len(listing)} assets, {demo_apps.human(total)}**."]
    missing = unpublished(listing, manifest)
    if missing:
        per_app = {}
        for package, col, _, _ in missing:
            per_app.setdefault(package, []).append(col)
        lines += ["", f"Not in this publication ({len(missing)} files; the page reads \"not available\" for each):", ""]
        lines += [f"- {package}: {', '.join(cols)}" for package, cols in sorted(per_app.items())]
    else:
        lines += ["", "Every file of the manifest is in this publication."]
    return "\n".join(lines) + "\n"


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("command", choices=("assemble", "companion", "list"))
    ap.add_argument("--in", dest="in_dir")
    ap.add_argument("--out", required=True)
    ap.add_argument("--version", default=demo_apps.azul_version())
    ap.add_argument("--sha", default="")
    ap.add_argument("--runtime", default="", help="assemble: the folder of the localai-runtime-<column> files, packed into the desktop builds of the apps that offer on-device AI")
    ap.add_argument("--speech", default="", help="assemble: the folder of scripts/speech_engine.py fetch, packed beside the desktop builds of the apps that ship the speech engine")
    ap.add_argument("--consume", action="store_true", help="assemble: delete or move every input file once its asset is made (the publish job's disk)")
    args = ap.parse_args(argv)
    if args.command == "list":
        # demo_publish.py list --out <dir that assemble wrote>: what that publication carries and what it does not
        try:
            listing = json.loads((pathlib.Path(args.out) / "release-assets.json").read_text(encoding="utf-8"))
        except (OSError, ValueError) as e:
            print(f"demo_publish: no release-assets.json in {args.out}: {e}", file=sys.stderr)
            return 1
        print(render_listing(listing, demo_apps.load()))
        return 0 if listing else 1
    if not args.in_dir:
        ap.error(f"{args.command} needs --in")
    if args.command == "assemble":
        try:
            listing = assemble(args.in_dir, args.out, args.version, args.sha, consume=args.consume, runtime_dir=args.runtime or None, speech_dir=args.speech or None)
        except (app_meta.MetaError, app_icons.IconError) as e:
            raise SystemExit(f"demo_publish: {e}") from e
        total = sum(x["size"] for x in listing)
        print(f"{len(listing)} release assets, {total} bytes, in {args.out}")
        for x in listing:
            print(f"  {x['size']:>12}  {x['name']}")
        return 0
    manifest = demo_apps.load()
    comp = companion_json(offered(staged_files(args.in_dir, manifest)), manifest, args.version, args.sha)
    if comp is None:
        print("demo_publish: no AzCompanion file in the run, no companion.json", file=sys.stderr)
        return 1
    pathlib.Path(args.out).write_text(json.dumps(comp, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"wrote {args.out}: {len(comp['files'])} files")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
