#!/usr/bin/env python3
"""app_bundle.py: packs a built program of an Azlin app with its identity (id, names, icon, permission texts of app.toml).

    app_bundle.py macos <app> <program> <out dir> [--lib libazul.dylib ...]     <out>/<Name>.app, signed ad hoc
    app_bundle.py macos-files <app> <X.app/Contents>                            only Info.plist, the names and the icon (azul-doc bundle macos)
    app_bundle.py linux <app> <out dir>                                         <out>/share: desktop file, metainfo, icons
    app_bundle.py windows <app> <out.res>                                       the icon and the version resource, for the linker

<app> is the package, the slug or the folder of the app (AzNotes, notes, apps/notes). The pictures are drawn on this computer, or read
from the folder AZ_APP_ICONS names (scripts/app_icons.py). A missing icon is an error and nothing is written.
Standard library only.
"""
import argparse
import gzip
import os
import pathlib
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_icons  # noqa: E402
import app_meta  # noqa: E402

ROOT = HERE.parent


def release_version():
    """AZUL_VERSION of rust.yml's env: the one version of the release and so of every app."""
    text = (ROOT / ".github" / "workflows" / "rust.yml").read_text(encoding="utf-8")
    found = re.search(r'(?m)^  AZUL_VERSION:\s*"([^"]+)"', text)
    return found.group(1) if found else "0.0.0"


def release_date():
    """The date of the release in api.json (its first lines), "" without one: a fixed date, so that the same program is the same package."""
    with open(ROOT / "api.json", encoding="utf-8") as fh:
        found = re.search(r'"date":\s*"(\d{4}-\d{2}-\d{2})"', fh.read(4096))
    return found.group(1) if found else ""


def made_icons():
    return os.environ.get("AZ_APP_ICONS") or None


# ---------------------------------------------------------------------------------------------
# macOS
# ---------------------------------------------------------------------------------------------
def macos_files(meta, contents, icon, version="", build="1", deployment_target=""):
    """What says who the app is in <X.app>/Contents: Info.plist, PkgInfo, the icon and the names of every language."""
    contents = pathlib.Path(contents)
    plist = app_meta.macos_plist(meta, version or release_version(), build, "AppIcon", deployment_target)
    app_meta.write(contents, {"Info.plist": plistlib.dumps(plist, fmt=plistlib.FMT_XML), "PkgInfo": "APPL????"})
    app_icons.write_files(str(contents / "Resources"), icon)
    app_meta.write(contents / "Resources", {f"{lang}.lproj/InfoPlist.strings": app_meta.info_strings(meta, "macos", lang) for lang in meta.langs})


# What the hardened runtime of macOS lets a program do besides, for each kind of app.toml that needs it. Without the key the system refuses the
# camera of a signed program without a question. Everything else stays closed: no unsigned library, no code that is made at run time.
ENTITLEMENTS = {
    "camera": "com.apple.security.device.camera",
    "microphone": "com.apple.security.device.audio-input",
    "speech_recognition": "com.apple.security.device.audio-input",
    "location": "com.apple.security.personal-information.location",
}


# The keychain access groups of our programs, behind the id of the team: one for each service of libs/storage/src/keyring_places.rs (a test compares
# them). The programs that name a group share the items of that service, and macOS asks nobody about them. The services of the command line programs
# (azproxy, azci) are not here: a program without a bundle cannot have the entitlement and would not find its items. It is a restricted entitlement:
# Apple's profile for the app has to allow it, else macOS does not start the app.
KEYCHAIN_GROUPS = ["io.azlin.workspace", "io.azlin.ssh", "io.azlin.mail", "io.azlin.storage", "io.azlin.git", "io.azlin.hosting", "io.azlin.ai"]


def profile_allows(meta, profile):
    """The entitlements that the provisioning profile `profile` (a file from developer.apple.com, "Developer ID") lets the app claim: its id, its team
    and the shared keychain groups. A profile that is of another app, or without the groups, is an error."""
    raw = pathlib.Path(profile).read_bytes()
    start, end = raw.find(b"<?xml"), raw.find(b"</plist>")
    if start < 0 or end < 0:
        raise app_meta.MetaError(f"{profile} is no provisioning profile")
    said = plistlib.loads(raw[start:end + len(b"</plist>")])
    team = (said.get("TeamIdentifier") or [""])[0]
    allowed = said.get("Entitlements") or {}
    ours, groups = f"{team}.{meta.id}", [f"{team}.{group}" for group in KEYCHAIN_GROUPS]
    fits = lambda pattern, name: pattern == name or (pattern.endswith("*") and name.startswith(pattern[:-1]))
    if not team or not fits(allowed.get("com.apple.application-identifier", ""), ours):
        raise app_meta.MetaError(f"{profile} is not for {meta.id}: it is for {allowed.get('com.apple.application-identifier', 'no app')}")
    left = [group for group in groups if not any(fits(pattern, group) for pattern in allowed.get("keychain-access-groups") or [])]
    if left:
        raise app_meta.MetaError(f"{profile} does not allow the keychain group {left[0]}: switch on Keychain Sharing for {meta.id} and make the profile again")
    return {"com.apple.application-identifier": ours, "com.apple.developer.team-identifier": team, "keychain-access-groups": groups}


def macos_entitlements(meta, profile=None):
    """The entitlements of the app, as a dict: the ones of the kinds it uses, and with a provisioning profile the shared keychain."""
    return {**{ENTITLEMENTS[kind]: True for kind, _ in meta.permissions if kind in ENTITLEMENTS}, **(profile_allows(meta, profile) if profile else {})}


def codesign_app(codesign, app, libs, meta, identity=None, profile=None):
    """Signs the .app inside out: the signature of the bundle seals the ones of the libraries. Without `identity` ad hoc, which is enough on the
    Mac that made it. With one ("Developer ID Application: ...") under the hardened runtime, with the time of Apple and the entitlements of the app.
    `profile`: Apple's provisioning profile for the app, which goes into it: its keychain items are shared with our other programs then. Without one
    the app keeps them in the login keychain, where macOS asks about the items of another program."""
    if profile and not identity:
        raise app_meta.MetaError("a provisioning profile belongs to an app that is signed with the certificate of the team")
    def run(*command):
        try:
            subprocess.run([codesign, *command], check=True, capture_output=True, text=True)
        except subprocess.CalledProcessError as e:
            raise app_meta.MetaError(f"codesign {command[-1]}: {(e.stderr or '').strip()[:500] or f'exit {e.returncode}'}") from e

    if not identity:
        for target in [*libs, app]:
            run("--force", "--sign", "-", str(target))
    else:
        sign = ["--force", "--options", "runtime", "--timestamp", "--sign", identity]
        for target in libs:
            run(*sign, str(target))
        with tempfile.TemporaryDirectory(prefix="entitlements-") as work:
            wanted = pathlib.Path(work) / "entitlements.plist"
            wanted.write_bytes(plistlib.dumps(macos_entitlements(meta, profile)))
            if profile:
                shutil.copyfile(profile, pathlib.Path(app) / "Contents" / "embedded.provisionprofile")
            run(*sign, "--entitlements", str(wanted), str(app))
    run("--verify", "--strict", str(app))


def macos_app(meta, program, out, libs=(), version="", build="1", deployment_target="", icons=None, sign=True, identity=None, resources=(), profile=None):
    """<out>/<Name>.app with the program, the libraries `libs` [(file, name)] next to it, the files `resources` [(file, path)] in Resources, Info.plist, the icon
    and the names of every language.
    `identity`: the certificate that signs it; ad hoc without one. `profile`: see codesign_app."""
    icon = app_icons.icon_files(meta, "macos", icons or made_icons())      # first: without an icon there is no app
    codesign = shutil.which("codesign") if sign else None
    if sign and not codesign:
        raise app_meta.MetaError("codesign is not here: a macOS app is packed on a Mac")
    app = pathlib.Path(out) / f"{meta.name()}.app"
    if app.is_symlink() or app.exists():
        # `out` can be a folder where a person keeps apps: only a bundle of this app goes
        try:
            was = plistlib.loads((app / "Contents" / "Info.plist").read_bytes()).get("CFBundleIdentifier")
        except (OSError, ValueError, plistlib.InvalidFileException):
            was = None
        if app.is_symlink() or was != meta.id:
            raise app_meta.MetaError(f"{app} is there already and is not {meta.id}. Choose another folder")
        shutil.rmtree(app)
    contents = app / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    macos_files(meta, contents, icon, version, build, deployment_target)
    for source, name in resources:
        to = contents / "Resources" / name
        to.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, to)
        to.chmod(0o644)
    copied = []
    for source, name in libs:
        copied.append(contents / "MacOS" / name)
        shutil.copyfile(source, copied[-1])
    copied.append(contents / "MacOS" / meta.package)
    shutil.copyfile(program, copied[-1])
    for path in copied:
        path.chmod(0o755)
    if codesign:
        codesign_app(codesign, app, copied[:-1], meta, identity, profile)
    return app


def pack_app(app, dst):
    """The .app as a .tar.gz, the same bytes for the same files: one file, with the modes a folder loses in an artifact store."""

    app = pathlib.Path(app)
    with open(dst, "wb") as raw, gzip.GzipFile(filename="", mode="wb", fileobj=raw, compresslevel=6, mtime=0) as zipped, \
            tarfile.open(fileobj=zipped, mode="w", format=tarfile.GNU_FORMAT) as tar:
        for path in [app, *sorted(app.rglob("*"))]:
            info = tar.gettarinfo(str(path), arcname=path.relative_to(app.parent).as_posix())
            info.mtime = info.uid = info.gid = 0
            info.uname = info.gname = ""
            if info.isreg():
                with open(path, "rb") as fh:
                    tar.addfile(info, fh)
            else:
                tar.addfile(info)


# ---------------------------------------------------------------------------------------------
# Linux
# ---------------------------------------------------------------------------------------------
def linux_files(meta, program, version="", icons=None):
    """{path under the prefix: bytes}: the desktop file, the metainfo and the icons, all named by the id."""
    texts = app_meta.linux_files(meta, program, version, release_date())
    return {**{k: v.encode("utf-8") for k, v in texts.items()}, **app_icons.icon_files(meta, "linux", icons or made_icons())}


# ---------------------------------------------------------------------------------------------
# Windows
# ---------------------------------------------------------------------------------------------
LANG_IDS = {"en": 0x0409, "de": 0x0407}
RT_ICON, RT_GROUP_ICON, RT_VERSION = 3, 14, 16


def pad4(data):
    return data + b"\0" * (-len(data) % 4)


def res_entry(kind, name, lang, data):
    """One resource of a .res file: type and name as numbers."""
    head = struct.pack("<HHHH", 0xFFFF, kind, 0xFFFF, name) + struct.pack("<IHHII", 0, 0x1030, lang, 0, 0)
    return struct.pack("<II", len(data), 8 + len(head)) + head + pad4(data)


def version_node(key, value=b"", children=(), text=False):
    """A block of VS_VERSIONINFO: length, value length (in characters for a text), type, the key and what is in it, each on 4 bytes."""
    head = pad4(b"\0" * 6 + key.encode("utf-16-le") + b"\0\0")
    body = head + value
    for child in children:
        body = pad4(body) + child
    return struct.pack("<HHH", len(body), len(value) // 2 if text else len(value), 1 if text else 0) + body[6:]


def version_info(meta, lang, version, build):
    parts = [min(int(p), 0xFFFF) for p in re.findall(r"\d+", version)[:3]] + [min(int(build), 0xFFFF)]
    while len(parts) < 4:
        parts.insert(-1, 0)
    high, low = parts[0] << 16 | parts[1], parts[2] << 16 | parts[3]
    fixed = struct.pack("<13I", 0xFEEF04BD, 0x10000, high, low, high, low, 0x3F, 0, 0x40004, 1, 0, 0, 0)
    rows = {"CompanyName": meta.common["developer"]["name"], "FileDescription": meta.name(lang), "FileVersion": version,
            "InternalName": meta.id, "LegalCopyright": meta.common["developer"]["copyright"], "OriginalFilename": meta.package + ".exe",
            "ProductName": meta.name(lang), "ProductVersion": version}
    strings = [version_node(k, v.encode("utf-16-le") + b"\0\0", text=True) for k, v in rows.items()]
    code = LANG_IDS[lang]
    table = version_node("StringFileInfo", children=[version_node(f"{code:04x}04b0", children=strings, text=True)], text=True)
    trans = version_node("VarFileInfo", children=[version_node("Translation", struct.pack("<HH", code, 1200))], text=True)
    return version_node("VS_VERSION_INFO", fixed, [table, trans])


def windows_res(meta, version="", build="1", icons=None):
    """A .res file: the icon as resource 1 (Explorer, the taskbar and the engine's windows take it) and the version in each language."""
    ico = app_icons.icon_files(meta, "windows", icons or made_icons())["app.ico"]
    count = struct.unpack("<HHH", ico[:6])[2]
    out = struct.pack("<II", 0, 32) + struct.pack("<HHHH", 0xFFFF, 0, 0xFFFF, 0) + b"\0" * 16      # the empty entry that marks a 32 bit .res
    group = struct.pack("<HHH", 0, 1, count)
    for i in range(count):
        row = ico[6 + 16 * i:22 + 16 * i]
        size, at = struct.unpack("<II", row[8:])
        out += res_entry(RT_ICON, i + 1, LANG_IDS["en"], ico[at:at + size])
        group += row[:12] + struct.pack("<H", i + 1)
    out += res_entry(RT_GROUP_ICON, 1, LANG_IDS["en"], group)
    for lang in meta.langs:
        out += res_entry(RT_VERSION, 1, LANG_IDS[lang], version_info(meta, lang, version or release_version(), build))
    return out


def windows_link_args(res):
    """The linker settings of a release program on Windows: no console window opens with it, and it carries its icon and version. A program
    that is used from a terminal writes to that terminal (libs/start-mode takes the console of the process that started it).
    /DEPENDENTLOADFLAG:0x800: Windows takes the libraries of the import list from System32 only, and not a `version.dll` that lies beside the
    program in the Downloads folder (scripts/ci/windows_imports.py)."""
    return ["-C", "link-arg=/SUBSYSTEM:WINDOWS", "-C", "link-arg=/ENTRY:mainCRTStartup", "-C", "link-arg=/DEPENDENTLOADFLAG:0x800", "-C",
            f"link-arg={res}"]


# ---------------------------------------------------------------------------------------------
def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="system", required=True)
    for system in ("macos", "macos-files", "linux", "windows"):
        p = sub.add_parser(system)
        p.add_argument("app")
        if system == "macos":
            p.add_argument("program")
            p.add_argument("--lib", action="append", default=[])
        p.add_argument("out")
        p.add_argument("--version", default="")
        p.add_argument("--build", default="1")
    args = ap.parse_args(argv)
    try:
        meta = app_meta.find(args.app)
        if args.system == "macos":
            print(macos_app(meta, args.program, args.out, [(f, pathlib.Path(f).name) for f in args.lib], args.version, args.build))
        elif args.system == "macos-files":
            macos_files(meta, args.out, app_icons.icon_files(meta, "macos", made_icons()), args.version, args.build)
        elif args.system == "linux":
            app_icons.write_files(args.out, linux_files(meta, None, args.version))
        else:
            pathlib.Path(args.out).write_bytes(windows_res(meta, args.version, args.build))
    except (app_meta.MetaError, app_icons.IconError, OSError, subprocess.CalledProcessError) as e:
        detail = getattr(e, "stderr", b"") or b""
        print(f"app_bundle: {e} {detail.decode('utf-8', 'replace')}".strip(), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
