#!/usr/bin/env python3
"""app_meta.py: the one reader of <dir>/app.toml and apps/app_common.toml (doc/app_metadata.md), and the writer of what each system
reads of an app: the id, the names, the permissions, the texts of the prompts, the desktop files.

    app_meta.py get <package|slug|dir> <id|name.en|name.de|slug|dir|package>     one value, for a shell script
    app_meta.py android-res <package> <res dir> [suffix]     strings.xml of the names and purposes, in values/ and values-de/
    app_meta.py android-permissions <package>                the permissions of the manifest, comma separated
    app_meta.py ios-files <package> <app dir> [suffix]       <lang>.lproj/InfoPlist.strings and PrivacyInfo.xcprivacy
    app_meta.py linux <package> <dir> [exec]                 share/applications/<id>.desktop and share/metainfo/<id>.metainfo.xml

Standard library only (tomllib: Python 3.11, or the tomli package).
"""
import functools
import pathlib
import plistlib
import re
import sys
from xml.sax.saxutils import escape, quoteattr

try:
    import tomllib
except ImportError:  # pragma: no cover  (Python 3.10: the backport has the same API)
    try:
        import tomli as tomllib
    except ImportError:
        sys.exit("app_meta.py needs Python 3.11 or later (tomllib), or the tomli package")

ROOT = pathlib.Path(__file__).resolve().parent.parent
PATTERNS = ("apps/*/app.toml", "examples/*/app.toml", "libs/*/app.toml")
COMMON = "apps/app_common.toml"
MAX_FILE = 256 * 1024       # an app.toml is some 8 KB
OLD_PREFIXES = ("com.azul.", "org.azul.")


class MetaError(ValueError):
    """An app.toml that is missing, does not parse or lacks what a build needs."""


# What a permission kind stands for on each system (doc/app_metadata.md, section 2). `ios` and `macos`: the Info.plist keys whose text is the
# purpose of the kind. `android`: the <uses-permission> entries.
KINDS = {
    "camera": dict(ios=("NSCameraUsageDescription",), macos=("NSCameraUsageDescription",), android=("CAMERA",)),
    "microphone": dict(ios=("NSMicrophoneUsageDescription",), macos=("NSMicrophoneUsageDescription",), android=("RECORD_AUDIO",)),
    "speech_recognition": dict(ios=("NSSpeechRecognitionUsageDescription", "NSMicrophoneUsageDescription"),
                               macos=("NSSpeechRecognitionUsageDescription", "NSMicrophoneUsageDescription"), android=("RECORD_AUDIO",)),
    "location": dict(ios=("NSLocationWhenInUseUsageDescription",), macos=("NSLocationUsageDescription", "NSLocationWhenInUseUsageDescription"),
                     android=("ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION")),
    "biometric": dict(ios=("NSFaceIDUsageDescription",), macos=(), android=("USE_BIOMETRIC",)),
    "local_network": dict(ios=("NSLocalNetworkUsageDescription",), macos=("NSLocalNetworkUsageDescription",),
                          android=("ACCESS_WIFI_STATE", "CHANGE_WIFI_MULTICAST_STATE")),
    "motion": dict(ios=("NSMotionUsageDescription",), macos=(), android=("ACTIVITY_RECOGNITION",)),
    # delivery times survive a restart of the phone (AzulAlarms.java)
    "notifications": dict(ios=(), macos=(), android=("POST_NOTIFICATIONS", "RECEIVE_BOOT_COMPLETED")),
    # to the minute, for calendars and alarm clocks only (the rule of Google Play); every other app's reminders may come some minutes late
    "exact_alarm": dict(ios=(), macos=(), android=("USE_EXACT_ALARM",)),
    # the app looks for news while it is not on the screen (AzulBackground.java); the person switches it on in the app
    "background": dict(ios=(), macos=(), android=("WAKE_LOCK", "FOREGROUND_SERVICE", "FOREGROUND_SERVICE_SPECIAL_USE")),
    "screen_capture": dict(ios=(), macos=(), android=()),
}
BONJOUR_SERVICES = ("_irohv1._udp",)    # the service of the engine's local discovery (local_network)

# The required-reason APIs the engine calls on iOS (Apple: "Describing use of required reason API"): the file times std::fs and SQLite read
# inside the app's own folders and of files the person picked, the clock of the timers, the free space before a file is written.
PRIVACY_APIS = (
    ("NSPrivacyAccessedAPICategoryFileTimestamp", ("C617.1", "3B52.1")),
    ("NSPrivacyAccessedAPICategorySystemBootTime", ("35F9.1",)),
    ("NSPrivacyAccessedAPICategoryDiskSpace", ("E174.1",)),
)


class AppMeta:
    """One app.toml, with the shared file behind it."""

    def __init__(self, data, common, path):
        self.data, self.common, self.path = data, common, pathlib.Path(path)
        app = data.get("app") or {}
        self.slug, self.package, self.dir = str(app.get("slug", "")), str(app.get("package", "")), str(app.get("dir", ""))
        self.ships, self.id = app.get("ships", True) is True, str(app.get("bundle_id", ""))
        self.homepage = str(app.get("homepage", ""))

    @property
    def langs(self):
        return list(self.common["locales"]["shipped"])

    @property
    def default_lang(self):
        return self.common["locales"]["default"]

    def text(self, field, lang=None):
        """The text of `[field]` in `lang` (the default language without one); "" when the file has none."""
        value = (self.data.get(field) or {}).get(lang or self.default_lang, "")
        return str(value).strip()

    def name(self, lang=None):
        return self.text("name", lang)

    @property
    def permissions(self):
        """[(kind, {lang: purpose})] in the order of the file."""
        return [(str(p.get("kind", "")), p.get("purpose") or {}) for p in self.data.get("permission") or []]

    @property
    def documents(self):
        """The [[document]] tables, as scripts/documents_manifest.py reads them."""
        return [dict(d) for d in self.data.get("document") or []]

    @property
    def links(self):
        return dict(self.data.get("links") or {})

    @property
    def category(self):
        return self.data.get("category") or {}


# ---------------------------------------------------------------------------------------------
# reading
# ---------------------------------------------------------------------------------------------
def read_toml(path):
    path = pathlib.Path(path)
    try:
        if path.stat().st_size > MAX_FILE:
            raise MetaError(f"{path}: larger than {MAX_FILE} bytes")
        return tomllib.loads(path.read_text(encoding="utf-8"))
    except OSError as e:
        raise MetaError(f"{path}: {e.strerror or e}") from e
    except (tomllib.TOMLDecodeError, UnicodeDecodeError) as e:
        raise MetaError(f"{path}: does not parse: {e}") from e


def files(root=ROOT):
    return sorted(p for pattern in PATTERNS for p in pathlib.Path(root).glob(pattern))


def build_problems(meta):
    """What is wrong with the values a build puts into an app: [text]. scripts/app_meta_check.py checks these and the store texts."""
    found = []
    if not re.fullmatch(r"[a-z0-9]+", meta.slug):
        found.append(f"slug {meta.slug!r} is not [a-z0-9]+")
    if meta.id != f"io.azlin.{meta.slug}":
        found.append(f"bundle_id {meta.id!r} is not 'io.azlin.{meta.slug}'")
    for lang in meta.langs:
        if not meta.name(lang):
            found.append(f"name.{lang} is missing")
        elif re.search(r"[\x00-\x1f]", meta.name(lang)):
            found.append(f"name.{lang} has a control character")
    limit = int(meta.common["limits"]["purpose_string"])
    for kind, purpose in meta.permissions:
        if kind not in KINDS:
            found.append(f"permission {kind!r} is none of {sorted(KINDS)}")
        for lang in meta.langs:
            text = str(purpose.get(lang, "")).strip()
            if not text:
                found.append(f"permission {kind}: purpose.{lang} is missing")
            elif len(text) > limit:
                found.append(f"permission {kind}: purpose.{lang} is {len(text)} characters, the limit is {limit}")
    kinds = [k for k, _ in meta.permissions]
    for kind in sorted({k for k in kinds if kinds.count(k) > 1}):
        found.append(f"permission {kind} is listed twice")
    return found


@functools.lru_cache(maxsize=8)
def load(root=ROOT):
    """{package: AppMeta} of every app.toml under `root`. Two files of one package are an error; the rest is build_problems()."""
    common = read_toml(pathlib.Path(root) / COMMON)
    found = {}
    for path in files(root):
        meta = AppMeta(read_toml(path), common, path)
        if meta.package in found:
            raise MetaError(f"{path}: the package {meta.package!r} is also in {found[meta.package].path}")
        found[meta.package] = meta
    return found


def of(package, root=ROOT):
    """The AppMeta of an app a build is about to pack: an error when it has none, or one that would give the app a wrong identity."""
    meta = load(root).get(package)
    if meta is None:
        raise MetaError(f"{package} has no app.toml (doc/app_metadata.md)")
    problems = build_problems(meta)
    if problems:
        raise MetaError(f"{meta.path}: " + "; ".join(problems))
    return meta


def find(word, root=ROOT):
    """The AppMeta by package, slug or folder."""
    folder = str(word).rstrip("/")
    for meta in load(root).values():
        if word in (meta.package, meta.slug) or folder == meta.dir or pathlib.Path(folder).resolve() == meta.path.parent.resolve():
            return of(meta.package, root)
    raise MetaError(f"no app.toml has the package, slug or folder {word!r}")


# ---------------------------------------------------------------------------------------------
# Android
# ---------------------------------------------------------------------------------------------
def android_permissions(meta):
    """Every <uses-permission> of the app: the ones every app keeps, then those of its kinds."""
    out = list(meta.common["android"]["baseline_permissions"])
    for kind, _ in meta.permissions:
        out += ["android.permission." + p for p in KINDS[kind]["android"]]
    return list(dict.fromkeys(out))


def android_text(text):
    """`text` as the value of a <string>: the XML escapes and the ones of Android's resource compiler."""
    text = re.sub(r"\s+", " ", text).strip()
    text = text.replace("\\", "\\\\").replace("'", "\\'").replace('"', '\\"')
    if text[:1] in ("@", "?"):
        text = "\\" + text
    return escape(text)


def android_strings(meta, suffix=""):
    """{"values/strings.xml": text, "values-de/strings.xml": text}: `app_name` and `permission_<kind>`. `suffix` marks a QA build."""
    out = {}
    for lang in meta.langs:
        rows = [("app_name", meta.name(lang) + suffix)] + [(f"permission_{kind}", str(purpose[lang])) for kind, purpose in meta.permissions]
        body = "".join(f'    <string name="{key}">{android_text(value)}</string>\n' for key, value in rows)
        folder = "values" if lang == meta.default_lang else f"values-{lang}"
        out[f"{folder}/strings.xml"] = f'<?xml version="1.0" encoding="utf-8"?>\n<resources>\n{body}</resources>\n'
    return out


# ---------------------------------------------------------------------------------------------
# iOS and macOS
# ---------------------------------------------------------------------------------------------
def usage_texts(meta, system, lang=None):
    """{NS...UsageDescription: purpose} of `system` ("ios" or "macos"). The text of a kind's own key wins over one a second kind shares."""
    out = {}
    for kind, purpose in meta.permissions:
        for key in KINDS[kind][system]:
            if key not in out or key == KINDS[kind][system][0]:
                out[key] = str(purpose[lang or meta.default_lang]).strip()
    return out


def apple_plist(meta, system):
    """The keys of Info.plist that come from app.toml, but the id and the names."""
    keys = {
        "CFBundleDevelopmentRegion": meta.default_lang,
        "CFBundleLocalizations": meta.langs,
        "NSHumanReadableCopyright": meta.common["developer"]["copyright"],
        **usage_texts(meta, system),
    }
    if meta.category.get("apple_macos"):
        keys["LSApplicationCategoryType"] = meta.category["apple_macos"]
    if any(kind == "local_network" for kind, _ in meta.permissions):
        keys["NSBonjourServices"] = list(BONJOUR_SERVICES)
    if system == "ios":
        keys["UIDeviceFamily"] = [1, 2] if meta.common["apple"]["ipad"] else [1]
    else:
        keys["LSHasLocalizedDisplayName"] = True
    return keys


def macos_plist(meta, version, build, icon, deployment_target=""):
    """The whole Info.plist of the macOS app, as a dict."""
    return {
        "CFBundleDisplayName": meta.name(), "CFBundleName": meta.name(), "CFBundleExecutable": meta.package,
        "CFBundleIconFile": icon, "CFBundleIdentifier": meta.id, "CFBundleInfoDictionaryVersion": "6.0", "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version, "CFBundleVersion": str(build), "NSHighResolutionCapable": True,
        "LSMinimumSystemVersion": deployment_target or meta.common["apple"]["min_macos"],
        **apple_plist(meta, "macos"),
    }


def info_strings(meta, system, lang, suffix=""):
    """<lang>.lproj/InfoPlist.strings: the name and the purposes in `lang`."""
    rows = {"CFBundleDisplayName": meta.name(lang) + suffix, "CFBundleName": meta.name(lang) + suffix, **usage_texts(meta, system, lang)}
    def quoted(text):
        return text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")
    return "".join(f'"{key}" = "{quoted(value)}";\n' for key, value in sorted(rows.items()))


def privacy_manifest():
    """PrivacyInfo.xcprivacy: no tracking, nothing collected by the maker of the app, and the reasons of PRIVACY_APIS."""
    return plistlib.dumps({
        "NSPrivacyTracking": False, "NSPrivacyTrackingDomains": [], "NSPrivacyCollectedDataTypes": [],
        "NSPrivacyAccessedAPITypes": [{"NSPrivacyAccessedAPIType": api, "NSPrivacyAccessedAPITypeReasons": list(reasons)}
                                      for api, reasons in PRIVACY_APIS],
    }, fmt=plistlib.FMT_XML)


# ---------------------------------------------------------------------------------------------
# Linux
# ---------------------------------------------------------------------------------------------
def one_line(text):
    return re.sub(r"\s+", " ", text).strip()


def desktop_text(text):
    """A value of a desktop file: one line, backslashes escaped (Desktop Entry Specification)."""
    return one_line(text).replace("\\", "\\\\")


def desktop_list(items):
    return "".join(desktop_text(str(i)).replace(";", "\\;") + ";" for i in items if str(i).strip())


def mime_types(meta):
    types = [m for d in meta.documents for m in d.get("mime") or [] if m != "*/*"]
    return list(dict.fromkeys(types + [f"x-scheme-handler/{s}" for s in meta.links.get("schemes") or []]))


def desktop_entry(meta, program=None):
    """<id>.desktop: a Wayland shell and an X11 taskbar match a window to it by the id, so StartupWMClass is the id too."""
    rows = ["[Desktop Entry]", "Type=Application", "Version=1.5"]
    for key, field in (("Name", "name"), ("Comment", "short_description")):
        for lang in meta.langs:
            if meta.text(field, lang):
                rows.append(f"{key}{'' if lang == meta.default_lang else f'[{lang}]'}={desktop_text(meta.text(field, lang))}")
    rows += [f"Exec={program or meta.package} %U", f"Icon={meta.id}", "Terminal=false", f"StartupWMClass={meta.id}"]
    if meta.category.get("freedesktop"):
        rows.append(f"Categories={desktop_list(meta.category['freedesktop'])}")
    if mime_types(meta):
        rows.append(f"MimeType={desktop_list(mime_types(meta))}")
    for lang in meta.langs:
        if meta.text("keywords", lang):
            rows.append(f"Keywords{'' if lang == meta.default_lang else f'[{lang}]'}={desktop_list(meta.text('keywords', lang).split(','))}")
    return "\n".join(rows) + "\n"


def metainfo(meta, version="", date=""):
    """<id>.metainfo.xml (AppStream): what a software center shows."""
    def tr(tag, field, indent="  "):
        return "".join(f"{indent}<{tag}{'' if lang == meta.default_lang else f' xml:lang={quoteattr(lang)}'}>{escape(meta.text(field, lang))}</{tag}>\n"
                       for lang in meta.langs if meta.text(field, lang))
    paragraphs = "".join(f"    <p{'' if lang == meta.default_lang else f' xml:lang={quoteattr(lang)}'}>{escape(one_line(p))}</p>\n"
                         for lang in meta.langs for p in meta.text("description", lang).split("\n\n") if p.strip())
    out = ['<?xml version="1.0" encoding="UTF-8"?>\n<component type="desktop-application">\n', f"  <id>{escape(meta.id)}</id>\n",
           "  <metadata_license>CC0-1.0</metadata_license>\n", tr("name", "name"), tr("summary", "short_description")]
    if paragraphs:
        out.append(f"  <description>\n{paragraphs}  </description>\n")
    out.append(f'  <developer id="io.azlin"><name>{escape(meta.common["developer"]["name"])}</name></developer>\n')
    if meta.homepage:
        out.append(f'  <url type="homepage">{escape(meta.homepage)}</url>\n')
    out.append(f'  <launchable type="desktop-id">{escape(meta.id)}.desktop</launchable>\n')
    if version and date:
        out.append(f"  <releases><release version={quoteattr(version)} date={quoteattr(date)}/></releases>\n")
    out.append('  <content_rating type="oars-1.1"/>\n</component>\n')
    return "".join(out)


# ---------------------------------------------------------------------------------------------
def write(folder, texts):
    for rel, text in texts.items():
        path = pathlib.Path(folder) / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(text if isinstance(text, bytes) else text.encode("utf-8"))


def linux_files(meta, program=None, version="", date=""):
    return {f"share/applications/{meta.id}.desktop": desktop_entry(meta, program),
            f"share/metainfo/{meta.id}.metainfo.xml": metainfo(meta, version, date)}


def ios_files(meta, suffix=""):
    return {**{f"{lang}.lproj/InfoPlist.strings": info_strings(meta, "ios", lang, suffix) for lang in meta.langs},
            "PrivacyInfo.xcprivacy": privacy_manifest()}


def get(meta, field):
    head, _, lang = field.partition(".")
    values = {"id": meta.id, "slug": meta.slug, "dir": meta.dir, "package": meta.package}
    if head in values and not lang:
        return values[head]
    if head == "name" and lang in meta.langs:
        return meta.name(lang)
    raise MetaError(f"no field {field!r}")


def main(argv):
    if len(argv) < 2 or argv[0] in ("-h", "--help"):
        print(__doc__, file=sys.stderr)
        return 2
    try:
        meta, rest = find(argv[1]), argv[2:]
        if argv[0] == "get" and len(rest) == 1:
            print(get(meta, rest[0]))
        elif argv[0] == "android-permissions" and not rest:
            print(",".join(android_permissions(meta)))
        elif argv[0] == "android-res" and rest:
            write(rest[0], android_strings(meta, " ".join(["", *rest[1:]])))
        elif argv[0] == "ios-files" and rest:
            write(rest[0], ios_files(meta, " ".join(["", *rest[1:]])))
        elif argv[0] == "linux" and rest:
            write(rest[0], linux_files(meta, rest[1] if len(rest) > 1 else None))
        else:
            print(__doc__, file=sys.stderr)
            return 2
    except MetaError as e:
        print(f"app_meta: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
