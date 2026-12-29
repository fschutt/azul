#!/usr/bin/env python3
"""check_localai_bundle.py: does the bundle of an app that offers on-device AI hold the runtime library?

    check_localai_bundle.py runtime <file> --column <column>
        the file is the runtime library built for <column> (scripts/ci/localai_runtime.sh runs this on what it built): the right kind of
        file for the platform, the right processor, and every function the apps call is exported
    check_localai_bundle.py bundle <file> --app <package> --column <column> [--no-ai]
        one bundle: the .tar.gz of a desktop app, the .apk of an Android app, the .app.zip of an iOS app. With --no-ai the app does not
        offer on-device AI and the bundle must NOT hold the library
    check_localai_bundle.py name <target|file|staged|kind> <column>
        one fact about a column, for scripts/ci/localai_runtime.sh: the Rust target, the file name the apps look for, the file name the
        jobs stage, and the kind of build (desktop, android or ios)
    check_localai_bundle.py assets <dir>
        every release asset of a run in <dir> (scripts/demo_publish.py assemble writes it), against scripts/demo_apps.toml: the assets
        of an app with `local_ai = true` hold the library, the others hold none. Exit 1 when one does not

The apps look for the library as azul_localai::local::runtime_file_name says (libs/localai/src/local.rs): in `runtime/` next to
the program (inside a macOS `.app` next to the program), in `Frameworks/` of an iOS app, and by its name in the library folder of an Android app. This file names the places a bundle keeps it
and the tests in scripts/test_check_localai_bundle.py pin both sides to the Rust source.

Standard library only. The `assets` command reads the manifest, which needs Python 3.11 (tomllib).
"""
import argparse
import io
import pathlib
import struct
import sys
import tarfile
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent

# The file name the apps look for, per platform column (the same as runtime_file_name() in azul-localai's local.rs).
SO, DYLIB, DLL = "libazul_localai_candle.so", "libazul_localai_candle.dylib", "azul_localai_candle.dll"
SHIPPED_NAME = {
    "linux": SO, "macos-arm64": DYLIB, "macos-intel": DYLIB, "windows": DLL,
    "android-arm64": SO, "android-x86_64": SO, "ios-device": DYLIB, "ios-sim": DYLIB,
}
RUST_TARGET = {
    "linux": "x86_64-unknown-linux-gnu", "macos-arm64": "aarch64-apple-darwin", "macos-intel": "x86_64-apple-darwin",
    "windows": "x86_64-pc-windows-msvc", "android-arm64": "aarch64-linux-android", "android-x86_64": "x86_64-linux-android",
    "ios-device": "aarch64-apple-ios", "ios-sim": "aarch64-apple-ios-sim",
}
DESKTOP = ("linux", "macos-arm64", "macos-intel", "windows")
ANDROID_ABI = {"android-arm64": "arm64-v8a", "android-x86_64": "x86_64"}
# What the library of a column must be: the kind of file and the processor.
EXPECTED = {
    "linux": ("elf", "x86_64"), "android-arm64": ("elf", "aarch64"), "android-x86_64": ("elf", "x86_64"),
    "macos-arm64": ("macho", "aarch64"), "macos-intel": ("macho", "x86_64"), "ios-device": ("macho", "aarch64"), "ios-sim": ("macho", "aarch64"),
    "windows": ("pe", "x86_64"),
}
# The functions of the C surface (libs/localai-candle/src/ffi.rs) that the loader (azul-localai's loader.rs) looks up.
REQUIRED_EXPORTS = (
    "azl_abi_version", "azl_cpu_ok", "azl_generator_new", "azl_generator_free", "azl_generate", "azl_kev_new", "azl_kev_free", "azl_kev_ask",
)
# The loader (loader.rs) reads the version of the surface from the library; a library of another version is refused there.


def staged_name(column):
    """The file the runtime job stages and the apps jobs and the publish job read (one per column, so that the files of several columns
    can sit in one folder): localai-runtime-<column>.<so|dylib|dll>."""
    return f"localai-runtime-{column}.{SHIPPED_NAME[column].rsplit('.', 1)[1]}"


def kind_of(column):
    """How the column is built: desktop, android or ios."""
    return "android" if column in ANDROID_ABI else "ios" if column.startswith("ios") else "desktop"


def path_in_bundle(column, package):
    """Where the library is inside the bundle of `package` for `column`."""
    if column.startswith("macos"):
        sys.path.insert(0, str(ROOT / "scripts"))
        import app_meta  # noqa: E402  (needs tomllib: Python 3.11)
        return f"{app_meta.of(package).name()}.app/Contents/MacOS/{SHIPPED_NAME[column]}"      # next to the program, inside the .app
    if column in DESKTOP:
        return f"runtime/{SHIPPED_NAME[column]}"                          # a folder next to the program, in the .tar.gz
    if column in ANDROID_ABI:
        return f"lib/{ANDROID_ABI[column]}/{SHIPPED_NAME[column]}"        # the library folder of the app, in the .apk
    return f"{package}.app/Frameworks/{SHIPPED_NAME[column]}"             # Frameworks/ of the .app, in the .app.zip


# ---------------------------------------------------------------------------------------------
# what a library file is
# ---------------------------------------------------------------------------------------------
def identify(data):
    """(kind, processor) of a library file: kind "elf", "macho" or "pe" (None when it is none of them), processor "x86_64", "aarch64",
    "fat" (a universal Mach-O file) or a description of what it is."""
    if data[:4] == b"\x7fELF":
        if len(data) < 20 or data[5] != 1:
            return "elf", "not little endian"
        (machine,) = struct.unpack_from("<H", data, 18)
        return "elf", {62: "x86_64", 183: "aarch64"}.get(machine, f"machine {machine}")
    if data[:4] == b"\xcf\xfa\xed\xfe":
        (cpu,) = struct.unpack_from("<I", data, 4)
        return "macho", {0x01000007: "x86_64", 0x0100000C: "aarch64"}.get(cpu, f"cputype {cpu:#x}")
    if data[:4] == b"\xca\xfe\xba\xbe":
        return "macho", "fat"
    if data[:2] == b"MZ" and len(data) >= 0x40:
        (lfanew,) = struct.unpack_from("<I", data, 0x3C)
        if data[lfanew:lfanew + 4] == b"PE\0\0":
            (machine,) = struct.unpack_from("<H", data, lfanew + 4)
            return "pe", {0x8664: "x86_64", 0xAA64: "aarch64"}.get(machine, f"machine {machine:#x}")
    return None, None


def elf_exports(data):
    """The names an ELF64 library defines in its dynamic symbol table, or None when the file has no readable section table."""
    if len(data) < 64 or data[4] != 2 or data[5] != 1:
        return None
    (shoff,) = struct.unpack_from("<Q", data, 40)
    shentsize, shnum = struct.unpack_from("<HH", data, 58)
    if not shoff or shentsize < 64 or shoff + shnum * shentsize > len(data):
        return None
    sections = [struct.unpack_from("<IIQQQQII", data, shoff + i * shentsize) for i in range(shnum)]
    names = set()
    for _name, kind, _flags, _addr, offset, size, link, _info in sections:
        if kind != 11 or link >= len(sections):          # SHT_DYNSYM
            continue
        strtab = sections[link]
        str_off, str_size = strtab[4], strtab[5]
        if offset + size > len(data) or str_off + str_size > len(data):
            return None
        for at in range(offset, offset + size - 23, 24):
            st_name, _info, _other, shndx = struct.unpack_from("<IBBH", data, at)
            if shndx == 0 or st_name >= str_size:
                continue
            end = data.find(b"\0", str_off + st_name, str_off + str_size)
            names.add(data[str_off + st_name:end if end >= 0 else str_off + str_size].decode("ascii", "replace"))
    return names


def inspect(data, column):
    """What is wrong with `data` as the runtime library of `column`: a list of sentences, empty when it is fine."""
    problems = []
    want_kind, want_cpu = EXPECTED[column]
    kind, cpu = identify(data)
    if kind != want_kind:
        problems.append(f"is no {want_kind} library ({'unknown file' if kind is None else kind}), which {column} needs")
        return problems
    if cpu != want_cpu:
        problems.append(f"is built for {cpu}, {column} needs {want_cpu}")
    exports = elf_exports(data) if kind == "elf" else None
    for name in REQUIRED_EXPORTS:
        # (a name ends at its NUL: azl_generate is not found in azl_generator_new)
        found = name in exports if exports is not None else name.encode() + b"\0" in data
        if not found:
            problems.append(f"does not export {name} (it is not the on-device AI runtime, or the exports were stripped)")
    return problems


# ---------------------------------------------------------------------------------------------
# bundles
# ---------------------------------------------------------------------------------------------
def read_member(bundle, column, package):
    """The library inside the bundle at `bundle` (a path or the bytes of a .tar.gz, .apk or .app.zip): its bytes, or None when it is not there."""
    want = path_in_bundle(column, package)
    if column in DESKTOP:
        with (tarfile.open(fileobj=io.BytesIO(bundle), mode="r:gz") if isinstance(bundle, bytes) else tarfile.open(str(bundle), mode="r:gz")) as tar:
            for member in tar.getmembers():
                name = member.name[2:] if member.name.startswith("./") else member.name
                if member.isfile() and name == want:
                    handle = tar.extractfile(member)
                    return handle.read() if handle else None
        return None
    with zipfile.ZipFile(io.BytesIO(bundle) if isinstance(bundle, bytes) else str(bundle)) as z:
        return z.read(want) if want in z.namelist() else None


def check_bundle(bundle, package, column, offers_ai=True, label=None):
    """The problems of one bundle: the library is missing from the bundle of an app that offers on-device AI, is the wrong one, or is in
    the bundle of an app that does not offer it. `label` names the bundle in the sentences."""
    label = label or (str(bundle) if not isinstance(bundle, bytes) else f"{package} ({column})")
    where = path_in_bundle(column, package)
    try:
        data = read_member(bundle, column, package)
    except (OSError, tarfile.TarError, zipfile.BadZipFile, EOFError) as e:
        return [f"{label}: cannot be read: {e}"]
    if not offers_ai:
        return [] if data is None else [f"{label}: holds {where}, and {package} does not offer on-device AI (local_ai in scripts/demo_apps.toml)"]
    if data is None:
        return [f"{label}: has no {where}: a person who downloads a model would see that the runtime was not found"]
    return [f"{label}: {where} {p}" for p in inspect(data, column)]


# ---------------------------------------------------------------------------------------------
# command line
# ---------------------------------------------------------------------------------------------
def check_assets(directory):
    """(lines, problems) for the release assets in `directory`: every asset of the manifest that is there is checked."""
    sys.path.insert(0, str(ROOT / "scripts"))
    import demo_apps  # noqa: E402  (needs tomllib: Python 3.11)

    manifest = demo_apps.load()
    lines, problems = [], []
    for app in manifest["app"]:
        for column in demo_apps.columns_of(app):
            asset = pathlib.Path(directory) / demo_apps.release_name(app, column)
            if not asset.is_file():
                continue
            found = check_bundle(asset, app["package"], column, offers_ai=bool(app["local_ai"]), label=asset.name)
            problems += found
            lines.append(f"FAIL {asset.name}" if found else
                         f"ok   {asset.name}: " + ("holds the runtime library" if app["local_ai"] else "offers no on-device AI, holds none"))
    return lines, problems


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="command", required=True)
    r = sub.add_parser("runtime")
    r.add_argument("file")
    r.add_argument("--column", required=True, choices=sorted(EXPECTED))
    b = sub.add_parser("bundle")
    b.add_argument("file")
    b.add_argument("--app", required=True)
    b.add_argument("--column", required=True, choices=sorted(EXPECTED))
    b.add_argument("--no-ai", action="store_true")
    a = sub.add_parser("assets")
    a.add_argument("directory")
    n = sub.add_parser("name")
    n.add_argument("what", choices=("target", "file", "staged", "kind"))
    n.add_argument("column", choices=sorted(EXPECTED))
    args = ap.parse_args(argv)
    if args.command == "name":
        print({"target": RUST_TARGET, "file": SHIPPED_NAME, "kind": {c: kind_of(c) for c in EXPECTED}}.get(args.what, {c: staged_name(c) for c in EXPECTED})[args.column])
        return 0
    if args.command == "runtime":
        data = pathlib.Path(args.file).read_bytes()
        problems = [f"{args.file}: {p}" for p in inspect(data, args.column)]
        lines = [] if problems else [f"ok   {args.file}: the runtime library for {args.column} ({len(data)} bytes)"]
    elif args.command == "bundle":
        problems = check_bundle(args.file, args.app, args.column, offers_ai=not args.no_ai)
        lines = [] if problems else [f"ok   {args.file}"]
    else:
        lines, problems = check_assets(args.directory)
        if not lines:
            problems = [f"no release asset of the manifest in {args.directory}: nothing was checked"]
    for line in lines + problems:
        print(line)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
