#!/usr/bin/env python3
"""appx_manifest.py: the AppxManifest.xml and the tiles of an Azlin app, from its app.toml.

    appx_manifest.py <app> <out dir> --publisher "CN=..." [--version 0.3.0] [--build 0] [--arch x64] [--resources]

<out dir> gets AppxManifest.xml and Assets/*.png. scripts/msix_pack.py puts them and the program into a package.

- The program runs with full trust, as the .exe does: the package changes how it is installed, not what it may do. The capabilities say what
  the app uses (the permission kinds of app.toml), and Windows asks the person for camera, microphone and location.
- The publisher is the subject of the certificate, letter for letter, or the one that the Microsoft Store assigns. There is no default: a
  package with another publisher than its certificate cannot be installed.
- The names: Windows takes one name from the manifest, and one for each language only from a resources.pri, which Microsoft's makepri.exe makes.
  Without --resources the manifest has the English name. With it, the names are references, and <out dir>/priconfig.xml and Strings/ are written
  for `makepri.exe new /pr <out dir> /cf <out dir>/priconfig.xml /of <out dir>/resources.pri`.
"""
import argparse
import pathlib
import re
import sys
from xml.sax.saxutils import escape, quoteattr

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_bundle  # noqa: E402
import app_icons  # noqa: E402
import app_meta  # noqa: E402

NAMESPACES = (
    ("", "http://schemas.microsoft.com/appx/manifest/foundation/windows10"),
    ("uap", "http://schemas.microsoft.com/appx/manifest/uap/windows10"),
    ("rescap", "http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"),
)
MIN_VERSION, TESTED_VERSION = "10.0.17763.0", "10.0.26100.0"     # Windows 10 1809, the first with MSIX, and Windows 11 24H2
WINDOWS_LANG = {"en": "en-US", "de": "de-DE"}
ARCHITECTURES = ("x64", "arm64")
# The kinds of app.toml. In the order of the schema: capabilities, then device capabilities.
CAPABILITIES = {"local_network": "privateNetworkClientServer"}
DEVICES = {"camera": "webcam", "microphone": "microphone", "speech_recognition": "microphone", "location": "location"}
# (file, width, height): the smallest set that Windows shows everywhere. targetsize: the taskbar and the list of the apps.
TILES = (("StoreLogo.png", 50, 50), ("Square44x44Logo.png", 44, 44), ("Square71x71Logo.png", 71, 71), ("Square150x150Logo.png", 150, 150),
         ("Wide310x150Logo.png", 310, 150), ("Square44x44Logo.targetsize-32_altform-unplated.png", 32, 32),
         ("Square44x44Logo.targetsize-256_altform-unplated.png", 256, 256))


def four_parts(version, build="0"):
    """`0.3.0` and a build as the version of a package: four numbers up to 65535. A pre-release has no place in it."""
    if not re.fullmatch(r"\d+(\.\d+){1,2}", version) or not re.fullmatch(r"\d+", str(build)):
        raise app_meta.MetaError(f"{version!r} with the build {build!r} is no version of a Windows package: up to three numbers and a build number")
    parts = [int(p) for p in version.split(".")]
    parts += [0] * (3 - len(parts)) + [int(build)]
    if any(p > 65535 for p in parts):
        raise app_meta.MetaError(f"{version}.{build}: a part of the version of a Windows package is at most 65535")
    return ".".join(map(str, parts))


def identity_name(meta):
    """`Azlin.Notes`: also the id in winget."""
    return meta.common["ids"]["windows_identity"].replace("<Slug>", meta.slug[:1].upper() + meta.slug[1:])


def short_name(meta):
    """The name on the tile: at most 13 characters, "" when it does not fit without "Azlin "."""
    limit = int(meta.common["limits"]["windows_short_name"])
    for name in (meta.name(), meta.name().removeprefix("Azlin ")):
        if len(name) <= limit:
            return name
    return ""


def check_publisher(publisher):
    """The subject of a certificate as Windows writes it: `CN=Felix Schütt, O=..., C=DE`."""
    part = r'(CN|O|OU|L|S|C|STREET|T|G|I|SN|DC|SERIALNUMBER|OID\.[0-9.]+)=("[^"]+"|[^,="<>#;+]+)'
    if not re.fullmatch(rf"{part}(, {part})*", publisher or "") or len(publisher) > 8192:
        raise app_meta.MetaError(f"the publisher {publisher!r} is no subject of a certificate, such as \"CN=Felix Schütt, C=DE\"")
    return publisher


def capabilities(meta):
    """([capability], [device capability]) of the kinds that the app uses."""
    kinds = [kind for kind, _ in meta.permissions]
    general = ["internetClient"] + [CAPABILITIES[k] for k in kinds if k in CAPABILITIES]
    return list(dict.fromkeys(general)), list(dict.fromkeys(DEVICES[k] for k in kinds if k in DEVICES))


def extensions(meta):
    """The file types and the links that Windows offers the app for."""
    out = []
    for i, document in enumerate(meta.documents):
        types = [e.lower().lstrip(".") for e in document.get("extensions") or [] if re.fullmatch(r"\.?[A-Za-z0-9]{1,20}", e)]
        if types:
            rows = "".join(f"              <uap:FileType>.{t}</uap:FileType>\n" for t in dict.fromkeys(types))
            name = re.sub(r"[^a-z0-9]+", "-", str(document.get("name", "")).lower()).strip("-") or f"type-{i}"
            out.append(f'        <uap:Extension Category="windows.fileTypeAssociation">\n          <uap:FileTypeAssociation Name={quoteattr(name)}>\n'
                       f"            <uap:SupportedFileTypes>\n{rows}            </uap:SupportedFileTypes>\n          </uap:FileTypeAssociation>\n        </uap:Extension>\n")
    for scheme in meta.links.get("schemes") or []:
        out.append(f'        <uap:Extension Category="windows.protocol">\n          <uap:Protocol Name={quoteattr(scheme.lower())}/>\n        </uap:Extension>\n')
    return "".join(out)


def manifest(meta, publisher, version, build="0", arch="x64", resources=False):
    """The text of AppxManifest.xml."""
    if arch not in ARCHITECTURES:
        raise app_meta.MetaError(f"{arch!r} is none of {ARCHITECTURES}")
    name, about = ("ms-resource:AppName", "ms-resource:AppAbout") if resources else (meta.name(), app_meta.one_line(meta.text("short_description")))
    if not name or not about:
        raise app_meta.MetaError(f"{meta.package}: a package needs a name and a short description")
    general, devices = capabilities(meta)
    head = " ".join(f'xmlns{":" + p if p else ""}="{uri}"' for p, uri in NAMESPACES)
    tile_name = short_name(meta)
    tile = "".join(f" {k}={quoteattr(v)}" for k, v in (("ShortName", tile_name), ("Square71x71Logo", r"Assets\Square71x71Logo.png"), ("Wide310x150Logo", r"Assets\Wide310x150Logo.png")) if v)
    shown = '          <uap:ShowNameOnTiles>\n              <uap:ShowOn Tile="square150x150Logo"/>\n              <uap:ShowOn Tile="wide310x150Logo"/>\n            </uap:ShowNameOnTiles>'
    more = extensions(meta)
    return f"""<?xml version="1.0" encoding="utf-8"?>
<Package {head} IgnorableNamespaces="uap rescap">
  <Identity Name={quoteattr(identity_name(meta))} Publisher={quoteattr(check_publisher(publisher))} Version="{four_parts(version, build)}" ProcessorArchitecture="{arch}"/>
  <Properties>
    <DisplayName>{escape(name)}</DisplayName>
    <PublisherDisplayName>{escape(meta.common["developer"]["name"])}</PublisherDisplayName>
    <Logo>Assets\\StoreLogo.png</Logo>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="{MIN_VERSION}" MaxVersionTested="{TESTED_VERSION}"/>
  </Dependencies>
  <Resources>
{"".join(f'    <Resource Language="{WINDOWS_LANG[lang]}"/>' + chr(10) for lang in meta.langs)}  </Resources>
  <Applications>
    <Application Id="{meta.package}" Executable="{meta.package}.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName={quoteattr(name)} Description={quoteattr(about)} BackgroundColor="transparent" Square150x150Logo="Assets\\Square150x150Logo.png" Square44x44Logo="Assets\\Square44x44Logo.png">
        <uap:DefaultTile{tile}>
  {shown}
        </uap:DefaultTile>
      </uap:VisualElements>
{f"      <Extensions>{chr(10)}{more}      </Extensions>{chr(10)}" if more else ""}    </Application>
  </Applications>
  <Capabilities>
{"".join(f'    <Capability Name="{c}"/>' + chr(10) for c in general)}    <rescap:Capability Name="runFullTrust"/>
{"".join(f'    <DeviceCapability Name="{c}"/>' + chr(10) for c in devices)}  </Capabilities>
</Package>
"""


def scaled(rows, size):
    """A square picture in `size` pixels: each new pixel is the mean of the ones it covers, weighed by their alpha."""
    old = len(rows)
    out = []
    for y in range(size):
        top, bottom = y * old // size, max((y + 1) * old // size, y * old // size + 1)
        line = bytearray()
        for x in range(size):
            left, right = x * old // size, max((x + 1) * old // size, x * old // size + 1)
            red = green = blue = alpha = 0
            for row in rows[top:bottom]:
                for i in range(left * 4, right * 4, 4):
                    a = row[i + 3]
                    red, green, blue, alpha = red + row[i] * a, green + row[i + 1] * a, blue + row[i + 2] * a, alpha + a
            count = (bottom - top) * (right - left)
            line += bytes((red // alpha, green // alpha, blue // alpha, alpha // count)) if alpha else b"\0\0\0\0"
        out.append(bytes(line))
    return out


def tiles(meta, icons=None):
    """{"Assets/<name>.png": bytes}: the icon in every size, the wide one with the icon in the middle."""
    big = app_icons.png_read(app_icons.render(meta, (("tile", 512),), icons or app_bundle.made_icons())["tile", 512])[2]
    made, out = {}, {}
    for name, width, height in TILES:
        side = min(width, height)
        if side not in made:
            made[side] = scaled(big, side)
        gap = bytes(4 * ((width - side) // 2))
        out[f"Assets/{name}"] = app_icons.png_write([gap + row + gap for row in made[side]] if gap else made[side])
    return out


def resource_files(meta):
    """What makepri.exe reads: the names in both languages, and its configuration."""
    out = {}
    for lang in meta.langs:
        rows = "".join(f'  <data name="{key}" xml:space="preserve"><value>{escape(value)}</value></data>\n'
                       for key, value in (("AppName", meta.name(lang)), ("AppAbout", app_meta.one_line(meta.text("short_description", lang)))))
        out[f"Strings/{WINDOWS_LANG[lang]}/Resources.resw"] = ('<?xml version="1.0" encoding="utf-8"?>\n<root>\n'
                                                                '  <resheader name="resmimetype"><value>text/microsoft-resx</value></resheader>\n'
                                                                f'  <resheader name="version"><value>2.0</value></resheader>\n{rows}</root>\n')
    out["priconfig.xml"] = ('<?xml version="1.0" encoding="utf-8"?>\n<resources targetOsVersion="10.0.0" majorVersion="1">\n  <index root="\\" startIndexAt="\\">\n    <default>\n'
                            f'      <qualifier name="Language" value="{WINDOWS_LANG[meta.default_lang]}"/>\n      <qualifier name="Scale" value="100"/>\n    </default>\n'
                            '    <indexer-config type="folder" foldernameAsQualifier="true" filenameAsQualifier="true" qualifierDelimiter="."/>\n'
                            '    <indexer-config type="resw" convertDotsToSlashes="true" initialPath=""/>\n  </index>\n</resources>\n')
    return out


def files(meta, publisher, version, build="0", arch="x64", icons=None, resources=False):
    """{path in the package: bytes} but the program."""
    out = {"AppxManifest.xml": manifest(meta, publisher, version, build, arch, resources).encode("utf-8"), **tiles(meta, icons)}
    if resources:
        out.update({k: v.encode("utf-8") for k, v in resource_files(meta).items()})
    return out


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("app")
    ap.add_argument("out")
    ap.add_argument("--publisher", required=True)
    ap.add_argument("--version", default=app_bundle.release_version())
    ap.add_argument("--build", default="0")
    ap.add_argument("--arch", default="x64", choices=ARCHITECTURES)
    ap.add_argument("--resources", action="store_true")
    args = ap.parse_args(argv)
    try:
        app_icons.write_files(args.out, files(app_meta.find(args.app), args.publisher, args.version, args.build, args.arch, resources=args.resources))
    except (app_meta.MetaError, app_icons.IconError) as e:
        print(f"appx_manifest: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
