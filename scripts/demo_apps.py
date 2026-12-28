#!/usr/bin/env python3
"""demo_apps.py: the one reader of scripts/demo_apps.toml.

    demo_apps.py check                 the manifest, the workspace, the manifests of the apps and the
                                       release-page generator agree (fails with every disagreement)
    demo_apps.py plan [--e2e] [--only "AzA AzB"]   the build matrices of a `demos` run, as GITHUB_OUTPUT lines (--e2e: also the
                                       artifact-only QA variant of the phone libazul and the apps that ask for it; --only: just
                                       these apps, and so just the libraries they link)
    demo_apps.py desktop-lib <package>      the library variant a desktop app links (desktop, desktop-debug)
    demo_apps.py features <leg> <variant>   the cargo features of one library of the plan (android-x86_64 mobile-e2e, linux desktop-e2e)
    demo_apps.py mobile-lib <package>       the library variant a phone app links (mobile, mobile-iroh)
    demo_apps.py e2e-lib <package>          the QA library variant of its QA build (mobile-e2e, mobile-e2e-iroh)
    demo_apps.py qa-only <package>          exit 0 for an app that exists only as a QA build (qa_only = true), 1 for any other
    demo_apps.py assets [<package>]    the file names every app is built as, one per line
    demo_apps.py weights <status.json> the weight the measured build seconds of a run suggest for each app
    demo_apps.py status <dir> ...      merge the result files of a run into demo-status.json / .md

Python 3.11+ (tomllib); the build scripts that run on every runner (demo_build.py, demo_gate.py) need
only the standard library of older ones.
"""
import functools
import json
import os
import pathlib
import re
import sys

try:
    import tomllib
except ImportError:  # pragma: no cover  (Python 3.10: a runner's default; the backport has the same API)
    try:
        import tomli as tomllib
    except ImportError:
        sys.exit("demo_apps.py needs Python 3.11 or later (tomllib), or the tomli package (python3 -m pip install --user tomli)")

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import app_meta  # noqa: E402  (the one reader of app.toml: the id, the names and the permissions of an app)
import documents_manifest  # noqa: E402  (the rules of an app's [[document]] and [links])

ROOT = pathlib.Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "scripts" / "demo_apps.toml"

DESKTOP = ("linux", "macos-arm64", "macos-intel", "windows")
MOBILE = ("android", "ios")
PLATFORMS = DESKTOP + MOBILE
# What a platform is built as: the columns of the status table and the suffixes of the assets.
OS_SUFFIX = {"linux": "linux", "macos-arm64": "macos", "macos-intel": "macos-intel", "windows": "windows"}
BIN_EXT = {"windows": ".exe"}
MOBILE_TARGETS = {
    "android-arm64": "aarch64-linux-android",
    "android-x86_64": "x86_64-linux-android",
    "ios-device": "aarch64-apple-ios",
    "ios-sim": "aarch64-apple-ios-sim",
}
ARTIFACT_COLUMNS = DESKTOP + tuple(MOBILE_TARGETS)  # one status column per built file
LEG_RUNNER = {
    "linux": "ubuntu-22.04",
    "macos-arm64": "macos-15",
    "macos-intel": "macos-15",
    "windows": "windows-2022",
}
LEG_CODEGEN_OS = {"linux": "Linux", "macos-arm64": "macOS", "macos-intel": "macOS", "windows": "Windows"}
MAX_DESCRIPTION = 110
DEFAULT_E2E_LIB = "mobile-e2e"
DEFAULT_E2E_DESKTOP_LIB = "desktop-e2e"
# The library every desktop app links unless it names another (`desktop_lib`): the shipped libazul, with no debug server.
DEFAULT_DESKTOP_LIB = "desktop"
# The apps whose own build carries the engine's debug server (a [lib.*] that is not artifact_only and has `debug-server`): AzBuilder's
# editor IS the page that server serves. Every other app links the shipped library; a new name here is a decision of the owner
# (scripts/test_demo_apps.py pins the list, `check` refuses any other app that names such a library).
DEBUG_SERVER_APPS = ("AzBuilder",)
# What an app's sources say when it uses the engine's iroh API (azul.iroh: the endpoint of a meeting, the link to AzReview).
IROH_USE = re.compile(r"\bIroh(?:Endpoint|Config|Connection|Event|RelayMode)\b|\bazul::iroh\b")
# What app.toml says of an app (doc/app_metadata.md): a second value in scripts/demo_apps.toml would be a second truth.
IDENTITY_KEYS = ("bundle_id", "android", "ios", "documents", "links")


# ---------------------------------------------------------------------------------------------
# The manifest
# ---------------------------------------------------------------------------------------------
# The status an app can carry.
APP_STATUSES = ("demo",)


def load(path=MANIFEST):
    with open(path, "rb") as fh:
        m = tomllib.load(fh)
    for app in m.get("app", []):
        app.setdefault("qa_only", False)
        app.setdefault("cut", False)
        if app["qa_only"] is True:
            # an app that exists only as a QA build (AzSelfTest): the library it links IS its QA library, and it asks for QA builds
            app["e2e"] = True
            app.setdefault("e2e_lib", app.get("mobile_lib", DEFAULT_E2E_LIB))
        app["second_truth"] = [k for k in IDENTITY_KEYS if k in app]
        app.setdefault("cargo_package", app["package"])
        app["meta"] = meta = app_meta.load(ROOT).get(app["package"])     # None: `check` says that the app has no app.toml
        app["label"] = app.pop("name", None)                             # what the website calls the app, when that is not its package
        app["name"] = meta.name() if meta else app["package"]
        app["bundle_id"] = meta.id if meta else ""
        app["documents"], app["links"] = (meta.documents, meta.links) if meta else ([], {})
        app.setdefault("weight", 1)
        app.setdefault("features", [])
        app.setdefault("e2e_features", [])   # the cargo features of the QA build only, besides `features` (AzDrive: test-hooks, its scripts' fixed clock and disk)
        app.setdefault("needs", [])
        app.setdefault("known_failing", {})
        app.setdefault("engine_ok", {})
        app.setdefault("e2e", False)
        app.setdefault("e2e_lib", DEFAULT_E2E_LIB)
        app.setdefault("e2e_desktop_lib", DEFAULT_E2E_DESKTOP_LIB)
        app.setdefault("desktop_lib", DEFAULT_DESKTOP_LIB)
        app.setdefault("iroh", False)
        app.setdefault("local_ai", False)
        app.setdefault("speech", False)
        app.setdefault("azci", False)
    # An app that says `qa_only = true` is no app of the release: it is built only as a QA build, when a run asks for them, and it is no
    # row or link of the page, no release asset, no cell of the status table and no entry of the shipped plan. It is kept apart HERE, in
    # m["qa_app"], so that everything that reads m["app"] (the page, the asset list, the status table, the shipped plan, the publish step)
    # cannot ship it by forgetting to skip it. What builds the QA variants and what checks the manifest read both lists.
    m["qa_app"] = [a for a in m.get("app", []) if a["qa_only"] is True]
    # An app that says `cut = true` was taken out of the release: its code stays in the workspace and its tests run, and no run builds,
    # publishes or lists it. It is kept apart in m["cut_app"] for the same reason. `plan --only` may still name it, for a build by hand.
    m["cut_app"] = [a for a in m.get("app", []) if a["cut"] is True and a["qa_only"] is not True]
    m["app"] = [a for a in m.get("app", []) if a["qa_only"] is not True and a["cut"] is not True]
    return m


def apps_of(m, platform=None):
    return [a for a in m["app"] if platform is None or platform in a["platforms"]]


def qa_apps_of(m):
    """The apps that ask for QA builds: the apps of the release that say e2e = true, and the QA-only apps (which have no other build)."""
    return [a for a in list(m["app"]) + list(m.get("qa_app", [])) if a.get("e2e")]


def staged_name(app, column, e2e=False):
    """The file a build produces for `column` (a desktop platform or a MOBILE_TARGETS key). `e2e`: the QA build against the
    artifact-only lib with the engine's debug server, <Name>-e2e-<column> (AzWidgets-e2e-linux, AzWidgets-e2e-android-x86_64.apk):
    never a release asset."""
    p = app["package"]
    if column in DESKTOP:
        return f"{p}{'-e2e' if e2e else ''}-{OS_SUFFIX[column]}{BIN_EXT.get(column, '')}"
    if e2e:
        p += "-e2e"
    return {
        "android-arm64": f"{p}-android-arm64.apk",
        "android-x86_64": f"{p}-android-x86_64.apk",
        "ios-device": f"{p}-ios-device.app.zip",
        "ios-sim": f"{p}-ios-sim.app.zip",
    }[column]


def macos_app_name(app, column):
    """The file a macOS job stages beside the bare program: its .app, packed. The publish job ships the .app of it."""
    return staged_name(app, column) + ".app.tar.gz"


def ships_speech(m, app):
    """Whether the desktop downloads of `app` carry the speech engine (scripts/speech_engine.py): the app says `speech = true`, and the one switch
    for all of them, `ship` under [speech_engine], is on."""
    return bool(app.get("speech")) and m.get("speech_engine", {}).get("ship") is True


def brings_azci(app, column):
    """Whether the download of `app` for `column` has the program azci next to the app's own: there is no azci for Windows and the phones."""
    return bool(app.get("azci")) and column in DESKTOP and column != "windows"


def azci_name(column):
    """The file a build job stages for it, beside the program of the app."""
    return f"azci-{column}"


def local_ai_use(app):
    """Whether the app's own Cargo.toml depends on azlin-localai with the feature `loader`: the crate that opens the runtime library of the
    on-device AI (the cdylib of libs/localai-candle) when the person asks a model. Such an app needs the library in its bundle."""
    with open(ROOT / app["dir"] / "Cargo.toml", "rb") as fh:
        manifest = tomllib.load(fh)
    tables = [manifest.get("dependencies", {})] + [t.get("dependencies", {}) for t in manifest.get("target", {}).values()]
    for table in tables:
        dep = table.get("azlin-localai")
        if isinstance(dep, dict) and "loader" in dep.get("features", []):
            return True
    return False


@functools.lru_cache(maxsize=None)
def iroh_use_in(app_dir):
    """The first file (relative to the repository) in the non-test sources of the app's own crate that uses the engine's iroh API (a line
    comment does not count); None when none does. Only the app's own crate is read: whether a crate it depends on compiles a module that
    uses iroh depends on cargo features (azlin-storage has an S3-over-iroh transport behind `azul` that AzMaps never turns on), which a
    scan of the sources cannot tell: an app that reaches iroh only through a library crate says so in the manifest (`iroh = true`)."""
    hits = []
    for f in sorted((ROOT / app_dir / "src").rglob("*.rs")):
        if f.name.endswith("_test.rs") or "tests" in f.relative_to(ROOT / app_dir).parts:
            continue
        try:
            text = f.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        if ("Iroh" in text or "azul::iroh" in text) and any(IROH_USE.search(line.split("//", 1)[0]) for line in text.splitlines()):
            hits.append(f.relative_to(ROOT).as_posix())
    return hits[0] if hits else None


def android_entry_missing(app):
    """Why an app's own crate has no Android entry (what is missing), or "" when it has one: `ctor::ctor` in src/lib.rs and a `ctor`
    dependency in the Cargo.toml."""
    base = ROOT / app["dir"]
    try:
        lib = (base / "src" / "lib.rs").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return f"{app['dir']}/src/lib.rs is not readable"
    try:
        manifest = (base / "Cargo.toml").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return f"{app['dir']}/Cargo.toml is not readable"
    lacks = []
    if not re.search(r"#\[ctor::ctor(\(unsafe\))?\]", lib):
        lacks.append(f"no `#[ctor::ctor]` function in {app['dir']}/src/lib.rs")
    if not re.search(r"^ctor\s*=", manifest, re.M):
        lacks.append(f"no `ctor` dependency in {app['dir']}/Cargo.toml")
    return "; ".join(lacks)


def iroh_use(app):
    """Where an app says it uses the engine's iroh API: a file of its own sources, or "scripts/demo_apps.toml (iroh = true)", or None."""
    return iroh_use_in(app["dir"]) or ("scripts/demo_apps.toml (iroh = true)" if app.get("iroh") else None)


def has_iroh(lib):
    """Whether a [lib.*] table has the cargo feature `iroh`."""
    return "iroh" in str((lib or {}).get("features", "")).split(",")


def has_debug_server(lib):
    """Whether a [lib.*] table has the cargo feature `debug-server`."""
    return "debug-server" in str((lib or {}).get("features", "")).split(",")


def select(m, only):
    """`m` with only the apps named in `only` (a list of packages; empty or None: all of them). A name that is no app is an error."""
    if not only:
        return m
    listed = list(m["app"]) + list(m.get("cut_app", []))
    known = {a["package"] for a in listed}
    unknown = sorted(set(only) - known)
    if unknown:
        raise ValueError(f"demo_apps: --only names {unknown}, which are no apps of the release in scripts/demo_apps.toml ({sorted(known)})")
    chosen = dict(m)
    chosen["app"] = [a for a in listed if a["package"] in only]
    return chosen


def lib_family(lib):
    """"phone" when a lib's targets are all phone columns, "desktop" when all are desktop legs, None otherwise (none, mixed, unknown)."""
    targets = set((lib or {}).get("targets", []))
    if targets and targets <= set(MOBILE_TARGETS):
        return "phone"
    if targets and targets <= set(DESKTOP):
        return "desktop"
    return None


def artifact_only_libs(m, family=None):
    """{name: lib} of the library variants that are QA artifacts and never ship; `family`: only the "phone" or the "desktop" ones."""
    return {k: v for k, v in m.get("lib", {}).items() if v.get("artifact_only") and (family is None or lib_family(v) == family)}


def release_name(app, column):
    """The asset name on the GitHub release: the desktop binaries are tarred, the phone files are not."""
    n = staged_name(app, column)
    return n + ".tar.gz" if column in DESKTOP else n


def columns_of(app):
    """The built files of an app, in column order."""
    cols = []
    for p in app["platforms"]:
        if p in DESKTOP:
            cols.append(p)
        elif p == "android":
            cols += ["android-arm64", "android-x86_64"]
        elif p == "ios":
            cols += ["ios-device", "ios-sim"]
    return [c for c in ARTIFACT_COLUMNS if c in cols]


# ---------------------------------------------------------------------------------------------
# check
# ---------------------------------------------------------------------------------------------
def workspace_az_packages():
    """{package: dir} of the Az* packages the workspace lists (the root Cargo.toml's members)."""
    with open(ROOT / "Cargo.toml", "rb") as fh:
        members = tomllib.load(fh)["workspace"]["members"]
    found = {}
    for member in members:
        manifest = ROOT / member / "Cargo.toml"
        if not manifest.is_file():
            continue
        with open(manifest, "rb") as fh:
            data = tomllib.load(fh)
        # the identity of an app is the name of its binary (the cargo package is azlin-<name>, the binary stays AzXxx)
        for name in [b.get("name", "") for b in data.get("bin", [])] + [data.get("package", {}).get("name", "")]:
            if re.fullmatch(r"Az[A-Z][A-Za-z0-9]*", name):
                found[name] = member
    return found


def check(m=None):
    m = m or load()
    errors = []
    err = errors.append
    apps = list(m["app"]) + list(m.get("qa_app", [])) + list(m.get("cut_app", []))
    names = [a["package"] for a in apps]
    for dup in sorted({n for n in names if names.count(n) > 1}):
        err(f"{dup} is listed twice")
    # the status of an app: the website reads it
    for a in apps:
        if a.get("status") not in APP_STATUSES:
            err(f"{a['package']} needs a `status` of {list(APP_STATUSES)} (the label it carries on /apps), not {a.get('status')!r}")
    workspace = workspace_az_packages()
    for pkg in sorted(set(workspace) - set(names)):
        err(f"{pkg} is a package of the workspace ({workspace[pkg]}) but not in scripts/demo_apps.toml: "
            f"add it, with its platforms (an app that does not belong on the page says why in `known_failing`)")
    for pkg in sorted(set(names) - set(workspace)):
        err(f"{pkg} is in scripts/demo_apps.toml but is no AzXxx package of the workspace")
    # the SDK levels the manifest records are the ones the template of the Android manifest says
    android = m.get("android", {})
    template = (ROOT / "scripts" / "android" / "AndroidManifest.xml").read_text(encoding="utf-8")
    for key, attr in (("min_sdk", "minSdkVersion"), ("target_sdk", "targetSdkVersion")):
        want = android.get(key)
        if isinstance(want, bool) or not isinstance(want, int):
            err(f"[android] {key} must be a number (the {attr} of scripts/android/AndroidManifest.xml), not {want!r}")
            continue
        found = re.search(rf'android:{attr}="(\d+)"', template)
        if not found or int(found.group(1)) != want:
            err(f"[android] {key} = {want} but scripts/android/AndroidManifest.xml says {attr}=\"{found.group(1) if found else '?'}\"")
    if all(isinstance(android.get(k), int) for k in ("min_sdk", "target_sdk")) and android["target_sdk"] < android["min_sdk"]:
        err(f"[android] target_sdk {android['target_sdk']} is below min_sdk {android['min_sdk']}")
    libs = m.get("lib", {})
    for name, lib in libs.items():
        if "test-hooks" in str(lib.get("features", "")).split(",") and not lib.get("artifact_only"):
            err(f"lib {name} has the cargo feature test-hooks and is not artifact_only: a build that reads stand-ins and failure "
                f"injections from the environment must never ship (scripts/check_no_test_hooks.py)")
    for name, lib in artifact_only_libs(m).items():
        if lib_family(lib) is None:
            err(f"lib {name}: targets {lib.get('targets')} must be a non-empty subset of the phone columns {list(MOBILE_TARGETS)} "
                f"or of the desktop legs {list(DESKTOP)}, not a mix")
        if "debug-server" not in str(lib.get("features", "")).split(","):
            err(f"lib {name} is artifact_only (the QA variant with the engine's debug server) and carries no debug-server feature")
    # A library that is shipped (not artifact_only) and has the engine's debug server is private to the apps that name it, and only the apps of
    # DEBUG_SERVER_APPS may: the shared `desktop` library and the DLL stay shut (dll/tests/run_mode_gate.rs pins the DLL's recipes).
    for name, lib in libs.items():
        if lib.get("artifact_only") or not has_debug_server(lib):
            continue
        only_for = lib.get("only_for")
        if not isinstance(only_for, list) or not only_for:
            err(f"lib {name} is shipped and has the cargo feature debug-server: it needs `only_for` = the apps that link it")
            continue
        if name == DEFAULT_DESKTOP_LIB:
            err(f"lib {name} is the library every desktop app links by default and it has the debug server: a shut door must stay shut")
        for p in only_for:
            if p not in DEBUG_SERVER_APPS:
                err(f"lib {name} lists {p} in only_for: only {list(DEBUG_SERVER_APPS)} may link a shipped library with the debug server "
                    f"(scripts/demo_apps.py DEBUG_SERVER_APPS; a new name is the owner's decision)")
        if lib_family(lib) != "desktop":
            err(f"lib {name} has the debug server and ships: targets {lib.get('targets')} must be desktop legs {list(DESKTOP)}")
    for a in apps:
        p = a["package"]
        chosen = libs.get(a["desktop_lib"])
        if a["desktop_lib"] != DEFAULT_DESKTOP_LIB or p in DEBUG_SERVER_APPS:
            if chosen is None or chosen.get("artifact_only") or lib_family(chosen) != "desktop":
                err(f"{p}: desktop_lib {a['desktop_lib']!r} must name a shipped desktop lib ({sorted(k for k, v in libs.items() if lib_family(v) == 'desktop' and not v.get('artifact_only'))})")
            elif has_debug_server(chosen) and p not in (chosen.get("only_for") or []):
                err(f"{p}: desktop_lib {a['desktop_lib']!r} has the debug server and lists only {chosen.get('only_for')}")
        if chosen is not None and lib_family(chosen) == "desktop":
            lacking = [c for c in columns_of(a) if c in DESKTOP and c not in chosen.get("targets", [])]
            if lacking:
                err(f"{p}: desktop_lib {a['desktop_lib']!r} is not built for {lacking} (its targets: {chosen.get('targets')})")
        if p in DEBUG_SERVER_APPS and chosen is not None and not has_debug_server(chosen):
            err(f"{p}: its editor is the page of the engine's debug server, and desktop_lib {a['desktop_lib']!r} has none")
        if p not in DEBUG_SERVER_APPS and chosen is not None and has_debug_server(chosen):
            err(f"{p}: desktop_lib {a['desktop_lib']!r} has the debug server: only {list(DEBUG_SERVER_APPS)} link one")
    for name, lib in libs.items():
        for p in lib.get("only_for") or []:
            if not any(a["package"] == p and a["desktop_lib"] == name for a in apps):
                err(f"lib {name} lists {p} in only_for and {p} does not name it as desktop_lib")
    assets = {}
    for a in apps:
        p = a["package"]
        where = f"{p}:"
        d = ROOT / a.get("dir", "")
        if workspace.get(p) and a.get("dir") != workspace[p]:
            err(f"{where} dir is {a.get('dir')!r}, the workspace has it at {workspace[p]!r}")
        if not (d / "Cargo.toml").is_file():
            err(f"{where} {a.get('dir')}/Cargo.toml does not exist")
            continue
        if not re.fullmatch(r"Az[A-Z][A-Za-z0-9]*", p):
            err(f"{where} breaks the AzXxx convention (package, binary and asset stem are one string)")
        desc = a.get("description", "")
        if not desc or len(desc) > MAX_DESCRIPTION or "\n" in desc:
            err(f"{where} the description is empty, longer than {MAX_DESCRIPTION} characters or has a line break")
        bad = [x for x in a.get("platforms", []) if x not in PLATFORMS]
        if bad or not a.get("platforms"):
            err(f"{where} platforms {a.get('platforms')} must be a non-empty subset of {list(PLATFORMS)}")
        qa_only = a.get("qa_only") is True
        if not isinstance(a.get("qa_only", False), bool):
            err(f"{where} qa_only must be true or false, not {a['qa_only']!r}: anything but true leaves the app in the list of the release")
        if not isinstance(a.get("cut", False), bool):
            err(f"{where} cut must be true or false, not {a['cut']!r}: anything but true leaves the app in the list of the release")
        elif a.get("cut") and qa_only:
            err(f"{where} is qa_only and cut: a QA-only app is no app of the release already")
        if qa_only and any(x not in MOBILE for x in a.get("platforms", [])):
            err(f"{where} is qa_only (built only as a QA build, for the phones) and lists platforms {a['platforms']}: android and ios only")
        if any(x in MOBILE for x in a["platforms"]):
            lib = a.get("mobile_lib")
            if lib not in libs or lib == "desktop":
                err(f"{where} is built for a phone and needs mobile_lib = one of "
                    f"{[k for k in libs if k != 'desktop']}, not {lib!r}")
            elif qa_only:
                # its only builds are QA builds: the library it links is an artifact_only one, and it is its QA library
                if not libs[lib].get("artifact_only") or lib_family(libs[lib]) != "phone":
                    err(f"{where} is qa_only, so its only builds are QA builds: mobile_lib must name an artifact_only phone lib "
                        f"({sorted(artifact_only_libs(m, 'phone'))}), not {lib!r}")
                if a.get("e2e_lib") != lib:
                    err(f"{where} is qa_only: the QA lib it is built against is the one it links, e2e_lib {a.get('e2e_lib')!r} "
                        f"must be its mobile_lib {lib!r}")
            elif libs[lib].get("artifact_only"):
                err(f"{where} mobile_lib {lib!r} is artifact_only: a shipped app never links a QA variant of the library")
        # [app.smoke] after_tap / after_tap_gone: lists of texts for the screen after the button `tap` was pressed
        smoke = a.get("smoke") or {}
        for key in ("after_tap", "after_tap_gone", "probe_after"):
            if key in smoke:
                if not isinstance(smoke[key], list) or not all(isinstance(t, str) and t.strip() for t in smoke[key]):
                    err(f"{where} [app.smoke] {key} must be a list of texts")
                elif not smoke.get("tap"):
                    err(f"{where} [app.smoke] {key} is looked for after a button was pressed and the app names no `tap`")
        # [app.smoke] log_present / log_absent: texts the app's log must hold / must not hold after the boot test
        for key in ("log_present", "log_absent"):
            if key in smoke and (not isinstance(smoke[key], list) or not all(isinstance(t, str) and t.strip() for t in smoke[key])):
                err(f"{where} [app.smoke] {key} must be a list of texts")
        if isinstance(smoke.get("log_present"), list) and isinstance(smoke.get("log_absent"), list):
            both = sorted(set(smoke["log_present"]) & set(smoke["log_absent"]))
            if both:
                err(f"{where} [app.smoke] log_present and log_absent both name {both}: no log can pass")
        if "probe_tap" in smoke:
            if not isinstance(smoke["probe_tap"], str) or not smoke["probe_tap"].strip():
                err(f"{where} [app.smoke] probe_tap must name the key of the first press")
            elif not smoke.get("tap"):
                err(f"{where} [app.smoke] probe_tap is a press before the `tap` one and the app names no `tap`")
            elif not smoke.get("probe_after"):
                err(f"{where} [app.smoke] probe_tap needs probe_after, the texts that must be on the screen 1 s after it")
        # the id, the names and the permissions come from the app.toml next to the crate, and from nowhere else
        meta = a["meta"]
        if meta is None:
            err(f"{where} {a.get('dir')}/app.toml is missing: it gives the app its id, its names and its permissions (doc/app_metadata.md)")
        else:
            for problem in app_meta.build_problems(meta):
                err(f"{where} {a.get('dir')}/app.toml: {problem}")
            if a["label"] is not None and a["label"].removeprefix("Az") != meta.name().removeprefix("Azlin "):
                err(f"{where} the label {a['label']!r} in scripts/demo_apps.toml is not the name {meta.name()!r} of its app.toml")
            if meta.dir != a.get("dir"):
                err(f"{where} app.toml says dir {meta.dir!r}, scripts/demo_apps.toml {a.get('dir')!r}")
            if set(meta.data["app"].get("platforms") or []) != {"macos" if x.startswith("macos") else x for x in a.get("platforms", [])}:
                err(f"{where} app.toml lists platforms {meta.data['app'].get('platforms')}, scripts/demo_apps.toml {a.get('platforms')}")
        for key in a["second_truth"]:
            err(f"{where} `{key}` in scripts/demo_apps.toml: {a.get('dir')}/app.toml has it, delete it here")
        # the files and links the app opens: scripts/documents_manifest.py holds every rule (names, types, schemes); the phone builds are
        # what reads them
        docs, links = a.get("documents") or [], a.get("links") or {}
        if docs or links:
            if not any(x in MOBILE for x in a["platforms"]):
                err(f"{where} declares [[document]] / [links], which only the phone builds read, and is built for no phone")
            for problem in documents_manifest.validate(docs, links):
                err(f"{where} {problem}")
        if a.get("e2e"):
            # a QA build is linked against an artifact_only lib of the family of the column: `e2e_lib` for the phone columns of the app,
            # `e2e_desktop_lib` for its desktop ones (a shipped lib would put the debug server into what ships: never)
            qa_built = set()
            for key, family in (("e2e_lib", "phone"), ("e2e_desktop_lib", "desktop")):
                cols = [c for c in columns_of(a) if (c in MOBILE_TARGETS) == (family == "phone")]
                if not cols:
                    continue
                qa = libs.get(a[key])
                if qa is None or not qa.get("artifact_only") or lib_family(qa) != family:
                    err(f"{where} {key} {a[key]!r} must name an artifact_only {family} lib ({sorted(artifact_only_libs(m, family))})")
                else:
                    qa_built |= set(cols) & set(qa.get("targets", []))
            if not qa_built:
                err(f"{where} says e2e = true but no QA lib builds a column of it ({sorted(columns_of(a))}; "
                    f"e2e_lib {a['e2e_lib']!r}, e2e_desktop_lib {a['e2e_desktop_lib']!r})")
        # The activity of an APK only loads the library; what starts the app is the constructor of the app's own library
        # (`#[cfg(target_os = "android")] #[ctor::ctor] fn azul_android_init`, the `ctor` crate under `cfg(target_os = "android")`).
        # An app without it installs, opens to the empty activity and is "alive" with nothing on the screen, a failure only a boot test finds.
        if "android" in a.get("platforms", []):
            missing = android_entry_missing(a)
            if missing:
                err(f"{where} lists android but has no Android entry: {missing}")
        # An app that uses the engine's iroh API needs a library that has it: with the lean `mobile` one its endpoint cannot bind on a phone
        # (bind_failure), and its QA build needs the iroh twin of the QA library as well. iOS drops the local-network traffic of an app that
        # says nothing about it, and the call goes through the relay only.
        if any(x in MOBILE for x in a["platforms"]):
            used = iroh_use(a)
            if used:
                iroh_libs = sorted(k for k, v in libs.items() if has_iroh(v) and not v.get("artifact_only"))
                if a.get("mobile_lib") in libs and not has_iroh(libs[a["mobile_lib"]]):
                    err(f"{where} uses the engine's iroh API ({used}) but links mobile_lib = {a['mobile_lib']!r}, a library without the "
                        f"`iroh` feature: on a phone its endpoint cannot bind (bind_failure); name one of {iroh_libs}")
                if a.get("e2e") and a["e2e_lib"] in libs and not has_iroh(libs[a["e2e_lib"]]):
                    qa_iroh = sorted(k for k, v in artifact_only_libs(m).items() if has_iroh(v))
                    err(f"{where} uses the engine's iroh API ({used}) and has e2e = true, but its QA lib {a['e2e_lib']!r} has no `iroh` "
                        f"feature: name e2e_lib = one of {qa_iroh}")
                if meta is not None and not any(kind == "local_network" for kind, _ in meta.permissions):
                    err(f"{where} uses the engine's iroh API ({used}) but its app.toml has no permission local_network: iOS drops the local-network "
                        f"traffic of an app without NSLocalNetworkUsageDescription and NSBonjourServices _irohv1._udp")
        # An app that opens the runtime library of the on-device AI says so (`local_ai = true`) and its bundles carry the library; an app that
        # says so and does not open it would carry ten megabytes it never loads (scripts/ci/check_localai_bundle.py holds the bundles to this).
        if not isinstance(a.get("speech"), bool):
            err(f"{where} speech must be true or false, not {a.get('speech')!r}")
        elif a["speech"] and not set(a["platforms"]) & set(DESKTOP):
            err(f"{where} says speech = true and has no desktop build: the speech engine comes with those only")
        if not isinstance(a.get("azci"), bool):
            err(f"{where} azci must be true or false, not {a.get('azci')!r}")
        elif a["azci"] and not any(brings_azci(a, c) for c in columns_of(a)):
            err(f"{where} says azci = true and has no build for Linux or macOS: azci comes with those only")
        if not isinstance(a.get("local_ai"), bool):
            err(f"{where} local_ai must be true or false, not {a.get('local_ai')!r}")
        elif a["local_ai"] != local_ai_use(a):
            err(f"{where} says local_ai = {str(a['local_ai']).lower()} and its Cargo.toml {'does not depend' if a['local_ai'] else 'depends'} on "
                f"azlin-localai with the feature `loader`: the two must agree, the bundles carry the runtime library of the on-device AI for the apps that open it")
        for k in a["known_failing"]:
            if k not in ARTIFACT_COLUMNS and k not in PLATFORMS:
                err(f"{where} known_failing names {k!r}, which is no platform")
        for k, why in a["known_failing"].items():
            if not str(why).strip():
                err(f"{where} known_failing.{k} needs the reason")
        for k, why in a["engine_ok"].items():
            if k not in ("azul-core", "azul-layout", "azul-css") or not str(why).strip():
                err(f"{where} engine_ok.{k}: names an engine crate (azul-core, azul-layout, azul-css) and says why the app compiles it")
        manifest = tomllib.loads((d / "Cargo.toml").read_text(encoding="utf-8"))
        # an app whose build is a known failure says why in the manifest, and is not held to what it lacks
        pending = bool(a["known_failing"])
        # the binary is named after the package (dll/tests/demo_naming_contract.rs: the asset name is built from it)
        bins = [b.get("name") for b in manifest.get("bin", [])]
        if bins and p not in bins and not pending:
            err(f"{where} declares [[bin]] {bins} and none is named {p}: the staged file and the page would not agree")
        # the app links the prebuilt libazul: its dependency on azul-dll is the link-dynamic facade, nothing more
        deps = [manifest.get("dependencies", {})]
        for target in manifest.get("target", {}).values():
            deps.append(target.get("dependencies", {}))
        for table in deps:
            dll = table.get("azul")
            if dll is None:
                continue
            feats = set(dll.get("features", []))
            engine = feats & {"link-static", "cabi_internal", "cabi_export", "e2e-scripting", "debug-server", "dist", "build-dll"}
            if engine:
                err(f"{where} asks azul-dll for {sorted(engine)}: that compiles the engine into the app "
                    f"(every app links the prebuilt libazul; the feature belongs in [lib.*] of the manifest)")
        for target, table in manifest.get("target", {}).items():
            if "azul" in table.get("dependencies", {}) and any(x in target for x in ("android", "ios")):
                err(f"{where} a target-specific azul-dll entry for {target}: the single [dependencies] entry serves every target")
        if any(x in MOBILE for x in a["platforms"]):
            crate_types = manifest.get("lib", {}).get("crate-type", [])
            if "cdylib" not in crate_types and "android" in a["platforms"] and not pending:
                err(f"{where} is built for Android and needs [lib] crate-type to include cdylib")
        for col in columns_of(a):
            if qa_only:
                continue     # it has no shipped file: nothing it is built as is a release asset (the QA names carry the package as well)
            for name in (staged_name(a, col), release_name(a, col)):
                other = assets.setdefault(name, p)
                if other != p:
                    err(f"{where} asset {name} is also {other}'s")
    wf = (ROOT / ".github" / "workflows" / "rust.yml").read_text(encoding="utf-8")
    for line in wf.splitlines():
        if re.search(r"for\s+demo\s+in\s+Az[A-Z]", line):
            err("rust.yml still loops over a hard-coded list of apps: " + line.strip())
    return errors


# ---------------------------------------------------------------------------------------------
# plan
# ---------------------------------------------------------------------------------------------
def pack(apps, groups):
    """Greedy balance of `apps` (weight descending) into at most `groups` bins -> [[package, ...], ...]. The apps with on-device AI stay in
    one bin: its job builds the runtime library they carry, once."""
    ai = [a for a in apps if a.get("local_ai")]
    units = [[a] for a in apps if not a.get("local_ai")] + ([ai] if ai else [])
    groups = max(1, min(groups, len(units)))
    bins = [[0, []] for _ in range(groups)]
    for unit in sorted(units, key=lambda u: (-sum(a["weight"] for a in u), u[0]["package"])):
        lightest = min(bins, key=lambda b: (b[0], len(b[1])))
        lightest[0] += sum(a["weight"] for a in unit)
        lightest[1] += [a["package"] for a in unit]
    return [sorted(b[1]) for b in bins if b[1]]


def azul_version():
    """AZUL_VERSION of rust.yml's env: the release the assets belong to (one place names it)."""
    text = (ROOT / ".github" / "workflows" / "rust.yml").read_text(encoding="utf-8")
    m = re.search(r'(?m)^  AZUL_VERSION:\s*"([^"]+)"', text)
    return m.group(1) if m else ""


def phone_lib_features(m, lib, column):
    """The cargo features the phone library `lib` ([lib.*] of the manifest) is built with for `column`: the table's own, and on Android the
    one the engine's activity glue needs. The lib job of the plan builds it with these, and its libazul.info.json says them back."""
    return m["lib"][lib]["features"] + (",android-activity" if column.startswith("android") else "")


def plan(m=None, e2e=False, only=None):
    """The matrices of a run. `e2e`: also the artifact-only QA variant (the input of the run asks for it). `only`: a list of packages, and
    the run is those apps and the libraries they link, nothing else (a library is built when an app of the run links it)."""
    m = select(m or load(), only)
    plan_cfg = m.get("plan", {})
    out = {"version": azul_version(), "only": " ".join(only or [])}
    libs = m["lib"]
    desktop_targets = {
        "linux": dict(target="", os=LEG_RUNNER["linux"], lib_file="libazul.a"),
        "macos-arm64": dict(target="", os=LEG_RUNNER["macos-arm64"], deployment_target="11.0", lib_file="libazul.a"),
        "macos-intel": dict(target="x86_64-apple-darwin", os=LEG_RUNNER["macos-intel"], deployment_target="10.12", lib_file="libazul.a"),
        "windows": dict(target="", os=LEG_RUNNER["windows"], lib_file="azul.lib"),
    }
    family = {"linux": "linux", "macos-arm64": "macos", "macos-intel": "macos", "windows": "windows"}
    lib_jobs = {k: [] for k in ("linux", "macos", "windows", "android", "ios")}
    for leg in DESKTOP:
        # one library per variant an app of this leg links: the shipped `desktop` one, and a variant only the app that names it uses
        # (`desktop_lib`: AzBuilder's static archive with the debug server, which is built when AzBuilder is part of the run)
        for variant in sorted({a["desktop_lib"] for a in apps_of(m, leg)}, key=lambda v: (v != DEFAULT_DESKTOP_LIB, v)):
            t = desktop_targets[leg]
            suffix = "" if variant == DEFAULT_DESKTOP_LIB else "-" + variant
            lib_jobs[family[leg]].append(dict(
                id=f"lib-{leg}{suffix}", kind="desktop", leg=leg, variant=variant, features=libs[variant]["features"],
                profile=libs[variant].get("profile", "prod-release"), codegen_os=LEG_CODEGEN_OS[leg],
                artifact=f"demolib-{leg}{suffix}", **{k: v for k, v in t.items() if k != "lib_file"}))
    needed_variants = {}
    for a in m["app"]:
        if any(p in MOBILE for p in a["platforms"]):
            needed_variants.setdefault(a["mobile_lib"], []).append(a)
    for variant, vapps in sorted(needed_variants.items()):
        for col, target in MOBILE_TARGETS.items():
            kind = "android" if col.startswith("android") else "ios"
            if not any(col in columns_of(a) for a in vapps):
                continue
            features = phone_lib_features(m, variant, col)
            lib_jobs[kind].append(dict(
                id=f"lib-{col}-{variant}", kind=kind, leg=col, variant=variant, features=features, target=target,
                os="ubuntu-22.04" if kind == "android" else "macos-15", codegen_os="Linux" if kind == "android" else "macOS",
                artifact=f"demolib-{col}-{variant}"))
    if e2e:
        for variant, lib in sorted(artifact_only_libs(m, "phone").items()):
            wanting = [a for a in qa_apps_of(m) if a["e2e_lib"] == variant]
            for col in lib["targets"]:
                if not any(col in columns_of(a) for a in wanting):
                    continue
                kind = "android" if col.startswith("android") else "ios"
                lib_jobs[kind].append(dict(
                    id=f"lib-{col}-{variant}", kind=kind, leg=col, variant=variant,
                    features=phone_lib_features(m, variant, col), target=MOBILE_TARGETS[col],
                    os="ubuntu-22.04" if kind == "android" else "macos-15", codegen_os="Linux" if kind == "android" else "macOS",
                    artifact=f"demolib-{col}-{variant}"))
    if e2e:   # the desktop QA libraries: the shipped one plus the debug server, for the apps that say e2e = true
        for variant, lib in sorted(artifact_only_libs(m, "desktop").items()):
            wanting = [a for a in qa_apps_of(m) if a["e2e_desktop_lib"] == variant]
            for leg in lib["targets"]:
                if not any(leg in a["platforms"] for a in wanting):
                    continue
                t = desktop_targets[leg]
                lib_jobs[family[leg]].append(dict(
                    id=f"lib-{leg}-{variant}", kind="desktop", leg=leg, variant=variant, features=lib["features"],
                    profile=lib.get("profile", "prod-release"), codegen_os=LEG_CODEGEN_OS[leg],
                    artifact=f"demolib-{leg}-{variant}", **{k: v for k, v in t.items() if k != "lib_file"}))
    for k, v in lib_jobs.items():
        out["libs_" + k] = v
    # --- the desktop apps: one job per (leg, group)
    apps_by_family = {k: [] for k in ("linux", "macos", "windows")}
    for leg in DESKTOP:
        apps = apps_of(m, leg)
        if not apps:
            continue
        # the apps of a leg are packed per library they link (an app builds against ONE library), the shipped one first
        by_lib = {}
        for a in apps:
            by_lib.setdefault(a["desktop_lib"], []).append(a)
        groups = []
        for variant in sorted(by_lib, key=lambda v: (v != DEFAULT_DESKTOP_LIB, v)):
            n = plan_cfg.get("groups", {}).get(leg, 4) if variant == DEFAULT_DESKTOP_LIB else 1
            groups += [(variant, group) for group in pack(by_lib[variant], n)]
        runtime_leg_taken = False
        for i, (variant, group) in enumerate(groups, 1):
            t = desktop_targets[leg]
            suffix = "" if variant == DEFAULT_DESKTOP_LIB else "-" + variant
            # the job of the FIRST group of this leg that holds an app which opens the on-device AI runtime also builds that library (one
            # per leg, uploaded as demoruntime-<leg>); the publish job packs it next to the program of every such app
            builds_runtime = not runtime_leg_taken and any(a["local_ai"] for a in apps if a["package"] in group)
            runtime_leg_taken = runtime_leg_taken or builds_runtime
            apps_by_family[family[leg]].append(dict(
                leg=leg, group=i, groups=len(groups), apps=" ".join(group), os=LEG_RUNNER[leg], os_suffix=OS_SUFFIX[leg],
                bin_ext=BIN_EXT.get(leg, ""), codegen_os=LEG_CODEGEN_OS[leg], lib_artifact=f"demolib-{leg}{suffix}",
                lib_file=t["lib_file"], target=t["target"], deployment_target=t.get("deployment_target", ""),
                artifact=f"demoapps-{leg}-{i}", results_artifact=f"demoresults-{leg}-{i}", variant="",
                runtime_column=leg if builds_runtime else "", runtime_artifact=f"demoruntime-{leg}"))
    if e2e:   # the QA builds of the desktop apps: one job per leg, against the QA library, in artifacts the shipped-files patterns never match
        for variant, lib in sorted(artifact_only_libs(m, "desktop").items()):
            for leg in lib["targets"]:
                qa_apps = [a["package"] for a in qa_apps_of(m) if a["e2e_desktop_lib"] == variant and leg in a["platforms"]]
                if not qa_apps:
                    continue
                t = desktop_targets[leg]
                apps_by_family[family[leg]].append(dict(
                    leg=leg, group=1, groups=1, apps=" ".join(qa_apps), os=LEG_RUNNER[leg], os_suffix=OS_SUFFIX[leg],
                    bin_ext=BIN_EXT.get(leg, ""), codegen_os=LEG_CODEGEN_OS[leg], lib_artifact=f"demolib-{leg}-{variant}",
                    lib_file=t["lib_file"], target=t["target"], deployment_target=t.get("deployment_target", ""),
                    artifact=f"demoe2e-{leg}", results_artifact=f"demoresults-{leg}-e2e", variant=variant,
                    runtime_column="", runtime_artifact=""))
    for k, v in apps_by_family.items():
        out["apps_" + k] = v
    # --- the editor proof: the apps that carry the engine's debug server are started the way a user starts them (nothing set), on Linux,
    # from the artifact of the group that built them (scripts/ci/azbuilder_proof.py)
    by_package = {a["package"]: a for a in m["app"]}
    out["proof_linux"] = [dict(app=package, artifact=e["artifact"], staged=staged_name(by_package[package], "linux"))
                          for e in apps_by_family["linux"] for package in e["apps"].split()
                          if e["variant"] == "" and package in DEBUG_SERVER_APPS]
    # --- the phone apps: one job per target, every app of it against its own variant of the library
    for kind in ("android", "ios"):
        entries = []
        for col, target in MOBILE_TARGETS.items():
            if not col.startswith(kind):
                continue
            apps = [a for a in m["app"] if col in columns_of(a)]
            if not apps:
                continue
            entries.append(dict(
                leg=col, kind=kind, target=target, apps=" ".join(a["package"] for a in apps),
                os="ubuntu-22.04" if kind == "android" else "macos-15", codegen_os="Linux" if kind == "android" else "macOS",
                lib_artifacts=" ".join(sorted({f"demolib-{col}-{a['mobile_lib']}" for a in apps})),
                artifact=f"demoapps-{col}", results_artifact=f"demoresults-{col}", variant="",
                # a shipped build of an app that opens the on-device AI runtime takes the library into the app: this job builds it first
                runtime_column=col if any(a["local_ai"] for a in apps) else ""))
        if e2e:   # the QA builds: the same app build against the artifact-only lib, in artifacts the shipped-files patterns never match
            for variant, lib in sorted(artifact_only_libs(m, "phone").items()):
                for col, target in MOBILE_TARGETS.items():
                    apps = [a for a in qa_apps_of(m) if a["e2e_lib"] == variant and col in columns_of(a)]
                    if col.startswith(kind) and col in lib["targets"] and apps:
                        entries.append(dict(
                            leg=col, kind=kind, target=target, apps=" ".join(a["package"] for a in apps),
                            os="ubuntu-22.04" if kind == "android" else "macos-15", codegen_os="Linux" if kind == "android" else "macOS",
                            lib_artifacts=f"demolib-{col}-{variant}", artifact=f"demoe2e-{col}-{variant}",
                            results_artifact=f"demoresults-{col}-e2e-{variant}", variant=variant, runtime_column=""))
        out["apps_" + kind] = entries
    # the buttons the boot tests press after the first screenshot: {package: label}
    out["smoke_taps"] = json.dumps({a["package"]: a["smoke"]["tap"] for a in m["app"]
                                    if (a.get("smoke") or {}).get("tap")}, sort_keys=True)
    out["smoke_expects"] = json.dumps({a["package"]: a["smoke"]["expect"] for a in m["app"]
                                       if (a.get("smoke") or {}).get("expect")}, sort_keys=True)
    # what the app's log must hold and must not hold after the boot test: {package: {"present": [...], "absent": [...]}}
    out["smoke_logs"] = json.dumps({a["package"]: {"present": a["smoke"].get("log_present", []), "absent": a["smoke"].get("log_absent", [])}
                                    for a in m["app"] if (a.get("smoke") or {}).get("log_present") or (a.get("smoke") or {}).get("log_absent")},
                                   sort_keys=True)
    # what must be on the screen once the button was pressed, and what must be gone: {package: {"found": [...], "gone": [...]}}
    # and a FIRST press with a short effect (a toast) with what must be on the screen 1 s later (probe_tap, probe_found)
    out["smoke_after"] = json.dumps({a["package"]: {"found": a["smoke"].get("after_tap", []), "gone": a["smoke"].get("after_tap_gone", []),
                                                    "probe_tap": a["smoke"].get("probe_tap", ""), "probe_found": a["smoke"].get("probe_after", [])}
                                     for a in m["app"] if (a.get("smoke") or {}).get("tap")
                                     and (a["smoke"].get("after_tap") or a["smoke"].get("after_tap_gone") or a["smoke"].get("probe_tap"))},
                                    sort_keys=True)
    return out


def write_github_output(out):
    lines = []
    for key, value in out.items():
        text = json.dumps({"include": value}, separators=(",", ":")) if isinstance(value, list) else str(value)
        lines.append(f"{key}={text}")
    target = os.environ.get("GITHUB_OUTPUT")
    if target:
        with open(target, "a", encoding="utf-8") as fh:
            fh.write("\n".join(lines) + "\n")
    return lines


# ---------------------------------------------------------------------------------------------
# status
# ---------------------------------------------------------------------------------------------
CELL = {"built": "built", "reused": "reused", "failed": "FAILED", "skipped": "skipped", "pending": "pending"}


def human(n):
    n = float(n or 0)
    for unit in ("B", "KB", "MB", "GB"):
        if n < 1024 or unit == "GB":
            return f"{n:.0f} {unit}" if unit == "B" else f"{n:.1f} {unit}"
        n /= 1024
    return str(n)


def read_results(dirs):
    results = {}
    for d in dirs:
        for f in sorted(pathlib.Path(d).rglob("*.result.json")):
            try:
                r = json.loads(f.read_text(encoding="utf-8"))
            except ValueError:
                continue
            if r.get("variant"):    # a QA build (artifact only): not the shipped cell of the same column
                continue
            results[(r["app"], r["column"])] = r
    return results


def read_qa_builds(dirs):
    """The results of the artifact-only QA builds, [{app, column, variant, status, artifact, size, seconds, first_error}]."""
    found = {}
    for d in dirs:
        for f in sorted(pathlib.Path(d).rglob("*.result.json")):
            try:
                r = json.loads(f.read_text(encoding="utf-8"))
            except ValueError:
                continue
            if r.get("variant"):
                found[(r["app"], r["column"], r["variant"])] = {k: r.get(k) for k in (
                    "app", "column", "variant", "status", "reason", "artifact", "size", "seconds", "first_error")}
    return [found[k] for k in sorted(found)]


def read_smoke(dirs):
    """{(package, column): result} from the boot tests: <dir>/<package>-<column>/result.json (scripts/ci/*_smoke.sh)."""
    found = {}
    for d in dirs:
        for f in sorted(pathlib.Path(d).rglob("result.json")):
            try:
                r = json.loads(f.read_text(encoding="utf-8"))
            except ValueError:
                continue
            if "alive" not in r:
                continue
            for column in ("android-x86_64", "ios-sim"):
                stem = str(r.get("app", ""))
                if stem.endswith("-" + column):
                    found[(stem[: -len(column) - 1], column)] = r
    return found


def read_startchecks(dirs):
    """{(package, leg): text} from the desktop start checks (demo_build.py --run-check: startcheck.<leg>.json)."""
    found = {}
    for d in dirs:
        for f in sorted(pathlib.Path(d).rglob("startcheck.*.json")):
            leg = f.name[len("startcheck."):-len(".json")]
            try:
                for package, text in json.loads(f.read_text(encoding="utf-8")).items():
                    found[(package, leg)] = text
            except ValueError:
                continue
    return found


def read_proofs(dirs):
    """{(package, leg): {"pass": bool, "checks": n, "failed": [names], "skipped": n}} from the editor proofs of a run
    (scripts/ci/azbuilder_proof.py: <dir>/demoproof-<package>-<leg>/proof.json)."""
    found = {}
    for d in dirs:
        for f in sorted(pathlib.Path(d).rglob("proof.json")):
            try:
                r = json.loads(f.read_text(encoding="utf-8"))
                # who it is for: named in the file; else by the directory (a download of several artifacts has one per artifact,
                # a download of one artifact has none)
                package, leg = r.get("package") or "", r.get("leg") or ""
                if not (package and leg) and f.parent.name.startswith("demoproof-"):
                    package, _, leg = f.parent.name[len("demoproof-"):].rpartition("-")
                if not (package and leg):
                    continue
                found[(package, leg)] = {"pass": bool(r.get("pass")), "checks": len(r.get("checks", [])), "skipped": len(r.get("skipped", [])),
                                         "failed": [c["name"] for c in r.get("checks", []) if not c.get("ok")]}
            except (ValueError, TypeError, AttributeError):
                continue
    return found


def read_symbols(dirs):
    """{(package, column): {min_os, imports, unchecked, violations}} from the <App>.<column>.symbols.json files the iOS builds leave
    (scripts/ci/ios_symbol_gate.py through AZ_IOS_SYMBOL_JSON): the counts of its strong imports, `violations` as a number. The files
    of the QA variant (<column>-e2e) are not the shipped cells'."""
    found = {}
    for d in dirs:
        for f in sorted(pathlib.Path(d).rglob("*.symbols.json")):
            stem = f.name[:-len(".symbols.json")]
            package, _, column = stem.rpartition(".")
            if column not in ARTIFACT_COLUMNS:
                continue
            try:
                r = json.loads(f.read_text(encoding="utf-8"))
                found[(package, column)] = {"min_os": r.get("min_os"), "imports": int(r.get("imports", 0)),
                                            "unchecked": int(r.get("unchecked", 0)), "violations": len(r.get("violations") or [])}
            except (ValueError, TypeError, AttributeError):
                continue
    return found


def lib_label(lib):
    """Which library: its target, and for the host target (Linux, arm64 macOS and Windows all build it) the system it was built on."""
    target = lib.get("target") or "host"
    return f"host, {lib['host_os']}" if target == "host" and lib.get("host_os") else target


def lib_deltas(libs):
    """What each library adds to the closest smaller one built for the same target and system (the one whose cargo features it contains,
    with the most of them): [{target, kind, added, size, seconds, base_size, base_seconds}]. `seconds` is the wall clock of the library
    job's build. `target` is lib_label: "host" alone would pair the Linux library with the Windows one."""
    deltas = []
    for lib in libs:
        features = set(str(lib.get("features", "")).split(","))
        base = None
        for other in libs:
            if other is lib or (other.get("kind"), other.get("target"), other.get("host_os")) != (lib.get("kind"), lib.get("target"), lib.get("host_os")):
                continue
            theirs = set(str(other.get("features", "")).split(","))
            if theirs < features and (base is None or len(theirs) > len(base[0])):
                base = (theirs, other)
        if base:
            deltas.append({"target": lib_label(lib), "kind": lib.get("kind"), "added": sorted(features - base[0]),
                           "size": int(lib.get("size") or 0) - int(base[1].get("size") or 0),
                           "seconds": int(lib.get("seconds") or 0) - int(base[1].get("seconds") or 0),
                           "base_size": int(base[1].get("size") or 0), "base_seconds": int(base[1].get("seconds") or 0)})
    return sorted(deltas, key=lambda d: (d["kind"] or "", d["target"] or "", d["added"]))


def read_libs(dirs):
    """The libazul.info.json files the library jobs leave: [{kind, target, features, seconds, size, ...}]."""
    libs = []
    for d in dirs:
        for f in sorted(pathlib.Path(d).rglob("libazul.info.json")):
            try:
                libs.append(json.loads(f.read_text(encoding="utf-8")))
            except ValueError:
                continue
    return libs


def boot_text(r):
    if r is None:
        return None
    if "pass" in r:   # the verdict of scripts/ci/smoke_verdict.py: the one pass line
        if not r["pass"]:
            return "BOOT FAILED: " + str(r.get("reason") or "no reason given")[:110]
        text = "boots"
        # the platform's own launch number: informational, never part of the verdict
        if r.get("displayed_ms") is not None:
            text += f", first window {r['displayed_ms']} ms (the platform's own number)"
        elif r.get("launch_ms") is not None:
            text += f", launched in {r['launch_ms']} ms (the platform's own number)"
        # the engine's own mark (AZ_STARTUP=1): the first frame it handed to the OS, counted from the process creation
        if r.get("first_present_ms") is not None:
            text += f", first present {r['first_present_ms']:.0f} ms (the engine's mark)"
        backend = re.search(r"backend=(\w+)", str(r.get("render_backend") or ""))
        if backend:
            text += f", {backend.group(1)} renderer"
    elif r.get("alive") and not r.get("fatal"):
        text = "boots" + ("" if r.get("screen_nonblank") else " (blank screen)")
    else:
        return "BOOT FAILED: " + str(r.get("fatal") or "not alive after the wait")[:90]
    exp = r.get("expect")
    if exp:
        text += f", \"{exp.get('text')}\" " + ("shown" if exp.get("found") else "NOT SHOWN")
    tap = r.get("tap")
    if tap:
        text += f", \"{tap.get('label')}\" pressed {tap.get('found')}: " + ("fine" if tap.get("alive") and not tap.get("fatal") else "CRASHED")
    return text


def read_jobs(path):
    """{job name: (status, conclusion)} from the jobs of a run, as `gh api --paginate repos/<repo>/actions/runs/<id>/jobs --jq '.jobs[] | {name,
    status, conclusion}'` writes them (one object per line, one array per page or one array in all): the name without the caller's prefix
    ("Demo apps / Apps (linux 1/4)" is "Apps (linux 1/4)"). {} for a file that is not there or not JSON."""
    try:
        text = pathlib.Path(path).read_text(encoding="utf-8")
    except OSError:
        return {}
    decoder = json.JSONDecoder()
    items, at = [], 0
    while at < len(text):
        while at < len(text) and text[at].isspace():
            at += 1
        if at >= len(text):
            break
        try:
            obj, at = decoder.raw_decode(text, at)
        except ValueError:
            return {}
        items.extend(obj if isinstance(obj, list) else [obj])
    return jobs_by_name(items)


def jobs_by_name(items):
    """{job name without the caller's prefix: (status, conclusion)} from a list of {name, status, conclusion} objects."""
    jobs = {}
    for j in items:
        if isinstance(j, dict) and j.get("name"):
            jobs[str(j["name"]).split(" / ", 1)[-1]] = (j.get("status"), j.get("conclusion"))
    return jobs


def apps_job_name(plan_, app, column):
    """The name of the job that builds `app` for `column` (the matrix entry of the plan that names it): "Apps (linux 1/4)", "Apps (ios-sim)"."""
    if column in MOBILE_TARGETS:
        return f"Apps ({column})"
    for key in ("apps_linux", "apps_macos", "apps_windows"):
        for e in plan_.get(key, []):
            if e["leg"] == column and e.get("variant", "") == "" and app in e["apps"].split():
                return f"Apps ({column} {e['group']}/{e['groups']})"
    return None


def pending_cell(jobs, plan_, app, column, run_open=False):
    """For a cell with no result file: (status, reason) from the state of the jobs of the run, or None when they say nothing. A job that
    is queued or running makes the cell PENDING (not a failure: the run is not over); a job that ended without a result, or never started
    because a job it needs did not succeed, is a failure."""
    name = apps_job_name(plan_, app, column)
    state = jobs.get(name) if name else None
    if state is None:
        # the jobs of a matrix that needs a library are created when the library is built: while another job of the run is not over, a
        # job that has no record yet is not a failure, it has not started
        return ("pending", "not started yet: it waits for libazul of its target and for a runner") if run_open and name else None
    job_status, conclusion = state
    if job_status in ("queued", "waiting", "pending", "requested"):
        family = "lib-" + column if column in DESKTOP else "lib-" + column.split("-")[0] + "-"
        libs = {k: v for k, v in jobs.items() if k.startswith("libazul (") and k[len("libazul ("):-1].startswith(family)}
        open_libs = sorted(k for k, v in libs.items() if v[0] != "completed")
        if open_libs:
            return "pending", f"waiting for libazul ({column if column in DESKTOP else column.split('-')[0]}: {len(open_libs)} of {len(libs)} libraries not built yet)"
        return "pending", "queued behind other jobs"
    if job_status == "in_progress":
        return "pending", "building now"
    if conclusion == "skipped":
        return "missing", "not started: a job it needs did not succeed (the libazul of this target, or the codegen)"
    if conclusion == "cancelled":
        return "missing", "the job was cancelled before it wrote a result"
    if conclusion == "success":
        return "missing", "the job finished but wrote no result for this app"
    return "missing", "the job failed before it wrote a result"


def status(dirs, m=None, extra=None, jobs=None, only=None):
    """-> (json-able dict, markdown). `extra`: {"artifacts": n, "runner_minutes": x, "smoke": {...}}. `jobs`: {job name: (status, conclusion)}
    of the run (read_jobs): what a cell without a result file says (pending, or why it is missing). `only`: the apps the run was asked
    for (plan's `only`); the table lists those and no others."""
    m = select(m or load(), only)
    extra = extra or {}
    jobs = jobs_by_name(jobs) if isinstance(jobs, list) else (jobs or {})
    plan_ = plan(m) if jobs else {}
    run_open = any(v[0] != "completed" for k, v in jobs.items() if k != "Status table")   # (the report job is the one that makes this table)
    pending = 0
    results = read_results(dirs)
    smoke = read_smoke(dirs)
    starts = read_startchecks(dirs)
    symbols = read_symbols(dirs)
    proofs = read_proofs(dirs)
    rows = []
    total_files = total_bytes = total_shipped = 0
    unexplained = []
    for a in m["app"]:
        row = {"app": a["package"], "description": a["description"], "cells": {}}
        for col in ARTIFACT_COLUMNS:
            if col not in columns_of(a):
                continue
            known = a["known_failing"].get(col) or a["known_failing"].get(col.split("-")[0])
            r = results.get((a["package"], col))
            if r is None:
                cell = {"status": "missing", "reason": "no result file: the job did not run or did not report"}
                said = pending_cell(jobs, plan_, a["package"], col, run_open)
                if said:
                    cell = {"status": said[0], "reason": said[1]}
                    pending += said[0] == "pending"
            else:
                cell = {k: r.get(k) for k in ("status", "reason", "artifact", "sha256", "size", "shipped_size", "seconds",
                                               "engine_crates", "first_error")}
                if r.get("initializers") is not None:     # an Apple binary: the entries dyld_info lists (one: the ABI guard's)
                    cell["initializers"] = r["initializers"]
                if r.get("page_aligned_libs") is not None:    # an APK: its libraries that passed the 16 KiB page check
                    cell["page_aligned_libs"] = r["page_aligned_libs"]
            cell["staged"] = staged_name(a, col)      # the file the build stages and the asset the release serves: a failed or
            cell["release"] = release_name(a, col)    # missing cell has no `artifact`, and the page's link pruning needs the names
            if known:
                cell["known"] = known
            boot = boot_text(smoke.get((a["package"], col)))
            if boot:
                cell["boot"] = boot
            start = starts.get((a["package"], col))
            if start:
                cell["start"] = start
            if (a["package"], col) in symbols:
                cell["symbols"] = symbols[(a["package"], col)]
            proof = proofs.get((a["package"], col))
            if proof:    # the editor proof: the app started with nothing set, its editor reached, the refusals checked
                cell["proof"] = (f"editor proof passes ({proof['checks']} checks" + (f", {proof['skipped']} skipped" if proof["skipped"] else "") + ")"
                                 if proof["pass"] else "EDITOR PROOF FAILED: " + "; ".join(proof["failed"])[:110])
            if cell["status"] in ("built", "reused"):
                total_files += 1
                total_bytes += cell.get("size") or 0
                total_shipped += cell.get("shipped_size") or 0
            elif cell["status"] == "pending":
                pass
            elif not known and cell["status"] in ("failed", "missing"):
                unexplained.append(f"{a['package']}/{col}")
            row["cells"][col] = cell
        rows.append(row)
    boot_failed = sorted(f"{r['app']}/{c}" for r in rows for c, cell in r["cells"].items()
                         if str(cell.get("boot", "")).startswith("BOOT FAILED"))
    libs = read_libs(dirs)
    # a violation of the iOS symbol gate: a strong import newer than the oldest iOS the app claims (it fails the build too)
    symbol_violations = sorted(f"{package}/{column}" for (package, column), s in symbols.items() if s["violations"])
    # an Apple binary with NO initializer: the generated ABI guard's load-time entry is missing (one is the expected count)
    abi_guard_missing = sorted(f"{r['app']}/{c}" for r in rows for c, cell in r["cells"].items() if cell.get("initializers") == 0)
    summary = {
        "libs": libs, "lib_deltas": lib_deltas(libs), "symbol_violations": symbol_violations, "abi_guard_missing": abi_guard_missing,
        "assets": total_files, "bytes": total_bytes, "shipped_bytes": total_shipped,
        "artifacts_of_the_run": extra.get("artifacts"), "runner_minutes": extra.get("runner_minutes"),
        "unexplained_failures": unexplained, "boot_failures": boot_failed, "smoke": extra.get("smoke", {}), "pending_cells": pending,
        "qa_builds": read_qa_builds(dirs),
    }
    data = {"schema": 1, "apps": rows, "summary": summary}
    return data, render_markdown(data)


def render_markdown(data):
    cols = [c for c in ARTIFACT_COLUMNS if any(c in r["cells"] for r in data["apps"])]
    head = "| app | " + " | ".join(cols) + " | engine crates | seconds | size (stripped / shipped) |"
    lines = ["### Demo apps", "", head, "|---|" + "---|" * (len(cols) + 3)]
    for r in data["apps"]:
        cells = []
        secs = 0
        engine = 0
        sizes = []
        for c in cols:
            cell = r["cells"].get(c)
            if cell is None:
                cells.append("-")
                continue
            st = CELL.get(cell["status"], "MISSING")
            if cell["status"] == "failed":
                st = "FAILED: " + (cell.get("first_error") or cell.get("reason") or "?")[:70].replace("|", "/")
            elif cell["status"] == "pending":
                st = "pending: " + str(cell.get("reason") or "?")[:70].replace("|", "/")
            elif cell["status"] == "missing" and cell.get("reason"):
                st = "MISSING: " + str(cell["reason"])[:70].replace("|", "/")
            if cell.get("known") and cell["status"] in ("failed", "missing"):
                st = "known: " + str(cell["known"])[:60].replace("|", "/")
            if cell.get("boot") and cell["status"] in ("built", "reused"):
                st += ", " + cell["boot"]
            if cell.get("start") and cell["status"] in ("built", "reused"):
                st += ", starts" if str(cell["start"]).startswith("ok") else ", NO START: " + str(cell["start"])[:60]
            if cell.get("proof") and cell["status"] in ("built", "reused"):
                st += ", " + str(cell["proof"]).replace("|", "/")
            cells.append(st)
            secs += int(cell.get("seconds") or 0)
            engine += len(cell.get("engine_crates") or [])
            if cell.get("size"):
                sizes.append(f"{human(cell['size'])}/{human(cell.get('shipped_size'))}")
        lines.append(f"| {r['app']} | " + " | ".join(cells) + f" | {engine} | {secs} | {'; '.join(sizes[:2])}{' ...' if len(sizes) > 2 else ''} |")
    files = [(r["app"], c, cell) for r in data["apps"] for c, cell in r["cells"].items() if cell.get("artifact")]
    if files:
        with_apple = any(cell.get("symbols") or cell.get("initializers") is not None or cell.get("page_aligned_libs") is not None
                         for _, _, cell in files)
        lines += ["", "### Files (what the release page links)", "",
                  "| asset | platform | stripped | shipped | seconds | engine crates | sha256 |" + (" platform checks |" if with_apple else ""),
                  "|---|---|---|---|---|---|---|" + ("---|" if with_apple else "")]
        for app, col, cell in files:
            parts = []
            sym = cell.get("symbols")
            if sym:    # scripts/ci/ios_symbol_gate.py: strong imports newer than the oldest iOS the app claims
                parts.append(f"{sym['imports']} imports, {sym['unchecked']} unchecked, {sym['violations']} violations")
            n = cell.get("initializers")
            if n is not None:    # dyld_info -inits: one is the generated ABI guard's load-time entry
                parts.append(f"{n} initializer" + ("" if n == 1 else "s") + ("" if n else " (the ABI guard's entry is missing)"))
            pages = cell.get("page_aligned_libs")
            if pages is not None:    # scripts/android_elf_check.py: every PT_LOAD of every library of the APK aligned for 16 KiB pages
                parts.append(f"16 KiB pages: {pages} librar{'y' if pages == 1 else 'ies'} aligned")
            apple_text = f" {'; '.join(parts) or '-'} |"
            lines.append(f"| {cell['artifact']} | {col} | {human(cell.get('size'))} | {human(cell.get('shipped_size'))} | "
                         f"{cell.get('seconds') or 0} | {len(cell.get('engine_crates') or [])} | `{str(cell.get('sha256') or '')[:12]}` |"
                         + (apple_text if with_apple else ""))
    s = data["summary"]
    lines += ["", f"**{s['assets']} files, {human(s['bytes'])} stripped, {human(s['shipped_bytes'])} as shipped**; "
                  f"artifacts of the run: {s['artifacts_of_the_run']}; runner minutes: {s['runner_minutes']}."]
    if s.get("qa_builds"):
        lines += ["", "### QA builds with the engine's debug server (artifacts of the run, never published)", "",
                  "| app | column | status | size | seconds |", "|---|---|---|---|---|"]
        for q in s["qa_builds"]:
            what = q["status"] if q["status"] == "built" else f"{q['status']}: " + str(q.get("first_error") or q.get("reason") or "?")[:70].replace("|", "/")
            lines.append(f"| {q.get('artifact') or q['app']} | {q['column']} | {what} | {human(q.get('size'))} | {q.get('seconds') or 0} |")
    if s["libs"]:
        lines += ["", "### The libazul every app of a target links (built once)", "",
                  "| target | features | seconds | size | checks |", "|---|---|---|---|---|"]
        for l in sorted(s["libs"], key=lambda l: (l.get("kind", ""), l.get("target", ""), l.get("host_os", ""), l.get("features", ""))):
            checks = "16 KiB pages aligned" if l.get("page_aligned") else "-"
            lines.append(f"| {lib_label(l)} ({l.get('kind')}) | {l.get('features')} | {l.get('seconds')} | {human(l.get('size'))} | {checks} |")
    if s.get("lib_deltas"):
        lines += ["", "### What a library adds to the one without it (same target; seconds are the library job's wall clock)", "",
                  "| target | adds | size | build time |", "|---|---|---|---|"]
        for d in s["lib_deltas"]:
            def signed(n):
                return ("+" if n >= 0 else "-") + human(abs(n))
            pct = lambda n, base: f" ({'+' if n >= 0 else '-'}{abs(n) * 100 / base:.0f} %)" if base else ""
            seconds = f"{'+' if d['seconds'] >= 0 else '-'}{abs(d['seconds'])} s{pct(d['seconds'], d['base_seconds'])}"
            lines.append(f"| {d['target']} ({d['kind']}) | {', '.join(d['added'])} | {signed(d['size'])}{pct(d['size'], d['base_size'])} | {seconds} |")
    if s["smoke"]:
        lines += ["", "### Boot tests", ""] + [f"- {k}: {v}" for k, v in sorted(s["smoke"].items())]
    if s["boot_failures"]:
        lines += ["", "DO NOT BOOT: " + ", ".join(s["boot_failures"])]
    if s.get("abi_guard_missing"):
        lines += ["", "NO ABI GUARD INITIALIZER (dyld_info -inits lists none; one is expected): " + ", ".join(s["abi_guard_missing"])]
    if s.get("symbol_violations"):
        lines += ["", "iOS SYMBOL GATE VIOLATIONS: " + ", ".join(s["symbol_violations"])]
    if s["unexplained_failures"]:
        lines += ["", "UNEXPLAINED: " + ", ".join(s["unexplained_failures"])]
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------------------------
def main(argv):
    if not argv:
        print(__doc__)
        return 2
    cmd, rest = argv[0], argv[1:]
    if cmd == "check":
        errors = check()
        for e in errors:
            print("demo_apps: " + e, file=sys.stderr)
        if not errors:
            m = load()
            qa = f" (+ {len(m['qa_app'])} QA-only)" if m["qa_app"] else ""
            qa += f" (+ {len(m['cut_app'])} cut)" if m["cut_app"] else ""
            print(f"demo_apps: ok - {len(m['app'])} apps{qa}, "
                  f"{sum(len(columns_of(a)) for a in m['app'])} built files")
        return 1 if errors else 0
    if cmd == "plan":
        only = []
        if "--only" in rest:
            at = rest.index("--only")
            if at + 1 >= len(rest):
                print('usage: demo_apps.py plan [--e2e] [--only "AzA AzB"]', file=sys.stderr)
                return 2
            only = rest[at + 1].split()
        try:
            out = plan(e2e="--e2e" in rest, only=only)
        except ValueError as e:
            print(e, file=sys.stderr)
            return 2
        for line in write_github_output(out):
            print(line)
        return 0
    if cmd == "cargo-package":
        # demo_apps.py cargo-package <name>: the cargo package of an app identity (AzNotes -> azlin-notes); any other name is one already
        if len(rest) != 1:
            print("usage: demo_apps.py cargo-package <name>", file=sys.stderr)
            return 2
        m = load()
        for a in m["app"] + m["cut_app"]:
            if a["package"] == rest[0]:
                print(a["cargo_package"])
                return 0
        print(rest[0])
        return 0
    if cmd == "desktop-lib":
        # demo_apps.py desktop-lib <package>: the library variant a desktop app links ([[app]] desktop_lib), for the scripts that build by hand
        if len(rest) != 1:
            print("usage: demo_apps.py desktop-lib <package>", file=sys.stderr)
            return 2
        m = load()
        for a in m["app"] + m["cut_app"]:
            if a["package"] == rest[0] and any(p in DESKTOP for p in a["platforms"]):
                print(a["desktop_lib"])
                return 0
        print(f"demo_apps: {rest[0]} is no desktop app of scripts/demo_apps.toml", file=sys.stderr)
        return 1
    if cmd == "features":
        # demo_apps.py features <leg> <variant>: the cargo features of one library of the plan (the QA variants included), for the
        # scripts that build one by hand (scripts/ci/ios_build_qa.sh, scripts/ci/desktop_e2e_build.sh)
        if len(rest) != 2:
            print("usage: demo_apps.py features <leg> <variant>   (leg: android-*, ios-*, linux, macos-*, windows)", file=sys.stderr)
            return 2
        planned = plan(e2e=True)
        for key in ("libs_android", "libs_ios", "libs_linux", "libs_macos", "libs_windows"):
            for entry in planned[key]:
                if entry["leg"] == rest[0] and entry["variant"] == rest[1]:
                    print(entry["features"])
                    return 0
        print(f"demo_apps: the plan builds no library {rest[1]} for {rest[0]}", file=sys.stderr)
        return 1
    if cmd == "mobile-lib":
        # demo_apps.py mobile-lib <package>: the library variant a phone app links ([[app]] mobile_lib), for the scripts that build by hand
        if len(rest) != 1:
            print("usage: demo_apps.py mobile-lib <package>", file=sys.stderr)
            return 2
        m = load()
        for a in m["app"] + m["qa_app"] + m["cut_app"]:
            if a["package"] == rest[0] and any(p in MOBILE for p in a["platforms"]):
                print(a["mobile_lib"])
                return 0
        print(f"demo_apps: {rest[0]} is no phone app of scripts/demo_apps.toml", file=sys.stderr)
        return 1
    if cmd == "e2e-lib":
        # demo_apps.py e2e-lib <package>: the QA library variant of an app that says e2e = true ([[app]] e2e_lib)
        if len(rest) != 1:
            print("usage: demo_apps.py e2e-lib <package>", file=sys.stderr)
            return 2
        m = load()
        for a in m["app"] + m["qa_app"] + m["cut_app"]:
            if a["package"] == rest[0] and a.get("e2e"):
                print(a["e2e_lib"])
                return 0
        print(f"demo_apps: {rest[0]} has no QA build (e2e = true) in scripts/demo_apps.toml", file=sys.stderr)
        return 1
    if cmd == "qa-only":
        # demo_apps.py qa-only <package>: exit 0 when the app is a QA-only app (it has no shipped build), for the scripts that build both
        if len(rest) != 1:
            print("usage: demo_apps.py qa-only <package>", file=sys.stderr)
            return 2
        return 0 if any(a["package"] == rest[0] for a in load()["qa_app"]) else 1
    if cmd == "assets":
        m = load()
        for a in m["app"]:
            if rest and a["package"] != rest[0]:
                continue
            for c in columns_of(a):
                print(f"{a['package']}\t{c}\t{staged_name(a, c)}\t{release_name(a, c)}")
        return 0
    if cmd == "weights":
        # demo_apps.py weights demo-status.json: the weight (1 light .. 3 heavy) the measured build seconds of each app
        # suggest, from the mean over its desktop builds, next to the weight in the manifest
        data = json.loads(pathlib.Path(rest[0]).read_text(encoding="utf-8"))
        mean = {}
        for row in data["apps"]:
            secs = [c["seconds"] for col, c in row["cells"].items() if col in DESKTOP and c.get("status") == "built" and c.get("seconds")]
            if secs:
                mean[row["app"]] = sum(secs) / len(secs)
        if not mean:
            print("no desktop build with seconds in " + rest[0])
            return 1
        ordered = sorted(mean.values())
        third = lambda v: 1 if v <= ordered[len(ordered) // 3] else (2 if v <= ordered[2 * len(ordered) // 3] else 3)
        have = {a["package"]: a["weight"] for a in load()["app"]}
        for app, v in sorted(mean.items(), key=lambda kv: -kv[1]):
            mark = "" if third(v) == have.get(app) else "   <- manifest says " + str(have.get(app))
            print(f"{app:20} {v:7.0f} s   suggested weight {third(v)}{mark}")
        return 0
    if cmd == "status":
        dirs = [d for d in rest if not d.startswith("--")]
        extra = {}
        for flag in (x for x in rest if x.startswith("--")):
            k, _, v = flag[2:].partition("=")
            extra[k] = v if k == "only" else (json.loads(v) if v[:1] in "[{0123456789" else v)
        jobs_file = extra.pop("jobs", None)
        only = str(extra.pop("only", "")).split()
        data, md = status(dirs, extra=extra, jobs=read_jobs(jobs_file) if jobs_file else None, only=only)
        pathlib.Path("demo-status.json").write_text(json.dumps(data, indent=2, sort_keys=True), encoding="utf-8")
        pathlib.Path("demo-status.md").write_text(md, encoding="utf-8")
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a", encoding="utf-8") as fh:
                fh.write(md)
        print(md)
        return 1 if data["summary"]["unexplained_failures"] else 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
