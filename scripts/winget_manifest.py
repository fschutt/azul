#!/usr/bin/env python3
"""winget_manifest.py: the files that winget-pkgs wants for an app, from its app.toml and the finished download.

    winget_manifest.py <app> <out dir> --version 0.3.0 --zip FILE --zip-url URL [--msix FILE --msix-url URL] [--date 2026-12-22]

<out dir>/<letter>/Azlin/<Name>/<version>/ gets the version file, the installer file and a text file for each language. A signed .msix is the
installer when there is one; without a certificate it is the .zip with the program. Nothing is sent: the pull request to
github.com/microsoft/winget-pkgs is the owner's.
"""
import argparse
import hashlib
import json
import pathlib
import re
import sys
import zipfile
from xml.etree import ElementTree

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_meta  # noqa: E402
import appx_manifest  # noqa: E402

SCHEMA = "1.9.0"
KINDS = ("version", "installer", "defaultLocale", "locale")


def sha256_of(data):
    return hashlib.sha256(data).hexdigest().upper()


def family_name(name, publisher):
    """The package family name: the name and the hash of the publisher that Windows writes behind it."""
    digest = hashlib.sha256(publisher.encode("utf-16-le")).digest()[:8]
    bits = int.from_bytes(digest, "big") << 1
    letters = "0123456789abcdefghjkmnpqrstvwxyz"
    return f"{name}_{''.join(letters[bits >> shift & 31] for shift in range(60, -1, -5))}"


def scalar(value):
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, str) and re.fullmatch(r"[A-Za-z][A-Za-z0-9./:_-]*", value) and value.lower() not in ("true", "false", "null", "yes", "no", "on", "off", "y", "n"):
        return value
    return json.dumps(value, ensure_ascii=False)        # a JSON string is a YAML string


def yaml(data, indent=""):
    """The small part of YAML that these files need: maps, lists, strings."""
    out = []
    for key, value in data.items():
        if isinstance(value, dict):
            out += [f"{indent}{key}:", yaml(value, indent + "  ").rstrip("\n")]
        elif isinstance(value, list):
            out.append(f"{indent}{key}:")
            for item in value:
                if isinstance(item, dict):
                    lines = yaml(item, indent + "  ").rstrip("\n").split("\n")
                    out += [f"{indent}- {lines[0].strip()}", *lines[1:]]
                else:
                    out.append(f"{indent}- {scalar(item)}")
        else:
            out.append(f"{indent}{key}: {scalar(value)}")
    return "\n".join(out) + "\n"


def signed_msix(path):
    """(name, publisher, minimum version, hash of the signature, version) of a signed package."""
    with zipfile.ZipFile(path) as z:
        if "AppxSignature.p7x" not in z.namelist():
            raise app_meta.MetaError(f"{path} is not signed: winget installs no package without a signature")
        root = ElementTree.fromstring(z.read("AppxManifest.xml"))
        signature = sha256_of(z.read("AppxSignature.p7x"))
    identity = next(e for e in root if e.tag.endswith("}Identity"))
    target = next(e for e in root.iter() if e.tag.endswith("}TargetDeviceFamily"))
    return identity.get("Name"), identity.get("Publisher"), target.get("MinVersion"), signature, identity.get("Version")


def installer(meta, version, zip_file, zip_url, msix=None, msix_url=None):
    """The part of the installer file that depends on the kind of the download."""
    if msix:
        name, publisher, minimum, signature, packed = signed_msix(msix)
        if packed.rsplit(".", 1)[0] != appx_manifest.four_parts(version).rsplit(".", 1)[0]:
            raise app_meta.MetaError(f"{msix} has the version {packed}, not {version}")
        if name != appx_manifest.identity_name(meta):
            raise app_meta.MetaError(f"{msix} is the package of {name}")
        return {
            "InstallerType": "msix", "MinimumOSVersion": minimum, "PackageFamilyName": family_name(name, publisher),
            "Installers": [{"Architecture": "x64", "InstallerUrl": msix_url, "InstallerSha256": sha256_of(pathlib.Path(msix).read_bytes()), "SignatureSha256": signature}],
        }
    with zipfile.ZipFile(zip_file) as z:
        inside = z.namelist()
        if f"{meta.package}.exe" not in inside:
            raise app_meta.MetaError(f"{zip_file} has no {meta.package}.exe")
    return {
        "InstallerType": "zip", "NestedInstallerType": "portable", "MinimumOSVersion": appx_manifest.MIN_VERSION,
        # winget starts a program through a link in another folder; one with a library beside it has to be started where it lies
        **({"ArchiveBinariesDependOnPath": True} if len(inside) > 1 else {}),
        "NestedInstallerFiles": [{"RelativeFilePath": f"{meta.package}.exe", "PortableCommandAlias": meta.package.lower()}],
        "Installers": [{"Architecture": "x64", "InstallerUrl": zip_url, "InstallerSha256": sha256_of(pathlib.Path(zip_file).read_bytes())}],
    }


def texts(meta, lang, package, version):
    """The text file of a language. The one of the default language says who publishes the app and under which licence."""
    common, default = meta.common["developer"], lang == meta.default_lang
    head = {"PackageIdentifier": package, "PackageVersion": version, "PackageLocale": appx_manifest.WINDOWS_LANG[lang]}
    tags = list(dict.fromkeys(re.sub(r"\s+", "-", t.strip().lower()) for t in meta.text("keywords", lang).split(",") if t.strip()))[:16]
    out = {
        **head, "Publisher": common["name"], "PublisherUrl": common["website"], "PackageName": meta.name(lang), "PackageUrl": meta.homepage or common["website"],
        "License": "MIT" if default else None, "Copyright": common["copyright"], "ShortDescription": app_meta.one_line(meta.text("short_description", lang)),
        "Description": meta.text("description", lang), "Tags": tags,
    }
    return {k: v for k, v in out.items() if v} | {"ManifestType": "defaultLocale" if default else "locale", "ManifestVersion": SCHEMA}


def files(meta, version, zip_file=None, zip_url=None, msix=None, msix_url=None, date=None):
    """{relative path: text} of the folder in winget-pkgs."""
    package = appx_manifest.identity_name(meta)
    if not re.fullmatch(r"\d+(\.\d+){1,3}", version):
        raise app_meta.MetaError(f"{version!r} is no version of a release")
    for url in (msix_url if msix else zip_url,):
        if not (url or "").startswith("https://"):
            raise app_meta.MetaError(f"{url!r} is no https address of the download")
    default = appx_manifest.WINDOWS_LANG[meta.default_lang]
    base = {"PackageIdentifier": package, "PackageVersion": version}
    data = {
        "": ("version", {**base, "DefaultLocale": default, "ManifestType": "version"}),
        ".installer": ("installer", {**base, **({"ReleaseDate": date} if date else {}), **installer(meta, version, zip_file, zip_url, msix, msix_url), "ManifestType": "installer"}),
    }
    for lang in meta.langs:
        data[f".locale.{appx_manifest.WINDOWS_LANG[lang]}"] = ("defaultLocale" if lang == meta.default_lang else "locale", texts(meta, lang, package, version))
    vendor, name = package.split(".", 1)
    folder = f"{vendor[0].lower()}/{vendor}/{name}/{version}"
    out = {}
    for suffix, (kind, values) in data.items():
        values = {**values, "ManifestVersion": SCHEMA}
        out[f"{folder}/{package}{suffix}.yaml"] = f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.{kind}.{SCHEMA}.schema.json\n\n{yaml(values)}"
    return out


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("app")
    ap.add_argument("out")
    ap.add_argument("--version", required=True)
    for name in ("--zip", "--zip-url", "--msix", "--msix-url", "--date"):
        ap.add_argument(name)
    args = ap.parse_args(argv)
    try:
        if not (args.zip or args.msix):
            raise app_meta.MetaError("name the download with --zip or --msix")
        app_meta.write(args.out, files(app_meta.find(args.app), args.version, args.zip, args.zip_url, args.msix, args.msix_url, args.date))
    except (app_meta.MetaError, OSError, zipfile.BadZipFile) as e:
        print(f"winget_manifest: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
