#!/usr/bin/env python3
"""site_screens.py: the screenshots of the Az apps for the website, from the scenes of scripts/site_screens.toml.

    site_screens.py list                          the scenes, one per line
    site_screens.py check-data                    the scene data and scripts/demo_apps.toml agree
    site_screens.py cargo-packages                the cargo packages of the apps of the scenes, one per line (the app is named by its
                                                  identity, the package by `cargo_package` of scripts/demo_apps.toml)
    site_screens.py features                      the cargo features some binary needs (package/feature, comma separated)
    site_screens.py scenarios <dir>               one scenario file per scene in <dir>/<slug>/, and <dir>/plan.json
    site_screens.py run <bins> <dir> <shots>      every scenario of <dir> in its app (<bins>/<package>); the pictures land in <shots>
    site_screens.py pack <shots> <out>            the pictures of a run into <out>/<slug>/<platform>-<n>.webp and screens.json
    site_screens.py check <out>                   the packed tree: sizes, structure, bytes, manifest and files agree
    site_screens.py cuts <out>                    the parts of the pictures that the pages show (`cut`), worked out again after a change of the data;
                                                  the pictures stay
    site_screens.py contact <out> <dir>           one PNG per app in <dir>: its phone pictures, then its desktop pictures, side by side
    site_screens.py heroes <shots> <out>          the hero pictures of the products: one WebP per product in <out> (site-screens/heroes), a desktop window
                                                  and a phone composed from the pictures of the run, and heroes.json
    site_screens.py check-heroes <out>            the hero folder: files, sizes, bytes, manifest and data agree
    site_screens.py explore <dir> <packages>      scenarios that look at apps with no scenes yet (AzMail,AzNotes): the first picture of each
                                                  platform, and the HTML and the accessibility tree of the window in the log. Run them with
                                                  `run`. The log names the ids, classes and texts a scene can click.

A scene has a `key`: a stable word that a feature section of a page names. The key is unique on its platform and goes
into screens.json. The file names are positional and can change when scenes are inserted, so a page uses the key.
A scene with `strip = false` is for a feature section only: the front strip of the app leaves it out.
A scene may name `open` (a file the system hands to the app), `args` (more switches) and `data` (a folder of the repository
whose files are copied into the fresh data folder of the run, in the layout the app keeps its data in). A scene with an
`app_state` table (or an `app_state_file`, a JSON file of the repository) instead restores that JSON object through setup.app_state /
set_app_state and takes only its picture. The display preset of a phone scene is still set before it.
A scene with `own_shot` is a scene of the program's own list: a simulator of a phone (companion_sim) puts itself into it and takes the
picture. An app for phones only is shown that way.
An app that shows the desktop only says `platforms = ["desktop"]`. An app that no page of /apps shows says `platforms = []`: it has
hero scenes only. It may name its binary (`bin`) and the features of its package that the binary needs (`features`).
A `[[app.hero_scene]]` is a scene for a hero picture only. It is run like a scene and leaves no picture in the folder of the app, so
the pages of the app do not change. It may be on a platform the app does not show. Its id is hero-<platform>-<key>.
A `[[hero]]` names the product, the alt text and the two scenes (`desktop` and `phone`, each `<slug>:<key>`) or files of the
repository (`desktop_file`, `phone_file`) that the picture of the product is composed from. `[heroes]` holds its size and budgets.
A product with a top-band hero has one entry without a `name`. A picture for a block further down a page has a `name` that starts with the product and a dash.

The pages show a cutout of a picture, because the words of a whole program window are too small on a page (docgen/pictures.rs). It is a place
and two sizes in points: `cut_wide` for a wide screen, `cut_phone` for a phone. The platform has sizes for all its scenes, a scene can have its
own. The place is `cut_at`, of the scene or of the app (`cut_at = { desktop = ... }`): the selector of an element, `[selector, x, y]` for a
point counted from an element, or `[x, y]` in the window. `cut_phone_at` is a place of its own for the phone. The run writes the places of
the elements into the log, so a new picture has its cutout by itself when the element is still there. `cut = false` shows the whole picture.
A `[[picture]]` entry says the same for a picture that is no scene (`address`, `wide`, `phone`: left, top, width, height).

Options of scenarios, run, pack and check:
    --only <scenes>    only these scenes. A comma separated list of <slug>, <slug>/<platform> or <slug>/<id>,
                       for example docs,sheets/desktop,present/mobile-2. The word `heroes` names every scene that a hero picture
                       is composed from. SITE_SCREENS_ONLY is the same.
                       A packed folder keeps the pictures of the other scenes. Its screens.json is written when
                       the folder holds a picture of every scene.
Option of scenarios:
    --dump end|steps   print the HTML and the accessibility tree of the window into the log before the picture
                       (SITE_SCREENS_DUMP). With steps the tree is also printed after every step of the scene. For the
                       try of a new scene: the log names what its next step can click. The result is not for the site.
Option of scenarios, pack, contact and heroes:
    --lang <code>      the pictures in another language of the site (SITE_SCREENS_LANG), after those in English. The apps start in it, and
                       the pictures lie next to the English ones as <platform>-<n>.<code>.webp. `text_<code>` beside the `text` of a step is
                       the word the step uses then: a button has another word in German, the sample content has not.
Option of run:
    --jobs <n>         run n scenes at the same time (SITE_SCREENS_JOBS). The default is 1. A loaded machine may
                       settle a frame later, so a picture of a busy run can differ from one of a quiet run.

A scene is one picture of one real app. `scenarios` writes the steps that set the window up, then the steps of the
scene, then one take_screenshot. The window steps are the size, the scale, the preset and the look.
The CI job runs each scenario in the app over the headless backend (AZ_E2E=<file>).
The run writes its picture into <shots>/<slug>/<platform>-<n>/. `pack` checks the picture, cuts the bands of the
preset and writes lossy WebP. `check` is the gate. It names every scene that is wrong.
It never lets a blank or an oversized picture through.

Python 3.11 or later (tomllib), or the tomli package. `pack` and `check` need Pillow.
"""
import concurrent.futures
import contextlib
import http.server
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

try:
    import tomllib
except ImportError:  # pragma: no cover  (a runner's Python 3.10; the backport has the same API)
    try:
        import tomli as tomllib
    except ImportError:
        sys.exit("site_screens.py needs Python 3.11 or later (tomllib), or the tomli package (python3 -m pip install --user tomli)")

ROOT = pathlib.Path(__file__).resolve().parent.parent
SCENES = ROOT / "scripts" / "site_screens.toml"
DEMO_APPS = ROOT / "scripts" / "demo_apps.toml"
# The list of the apps the site shows: the suite app and every app of a group of this file. An app outside the groups, or in a
# group with `linked = false`, is hidden. docgen (`is_linked` in doc/src/docgen/apps.rs) reads the same file for the same question.
SITE_MAP = ROOT / "doc" / "site_map.toml"
# The runner's list of ops: the steps of a scene are held to it, so that a typo fails here and not after a run.
E2E_SOURCE = ROOT / "layout" / "src" / "e2e" / "full.rs"

SCHEMA = 1
PLATFORMS = ("mobile", "desktop")
SLUG = re.compile(r"^[a-z][a-z0-9]*(-[a-z0-9]+)*$")
# The `dpi` of a window is 96 times its scale.
DPI_AT_1X = 96
# The longest one scene may take, from the start of the process to the picture. A longer scene is stuck.
# The run names it and goes on.
SCENE_TIMEOUT = 240
# A picture of one color, or almost one, shows nothing of the app.
# Real screens have a large flat background. The bar is low: some structure beyond the main color.
MIN_COLORS = 16
MIN_STRUCTURE = 0.02
# The height of a phone over its width. The shortest current phone is 16:9, the tallest 20:9.
MOBILE_ASPECT = (16 / 9, 20 / 9)
# The scenario ends with the one picture of the scene. A scene must not take its own.
FORBIDDEN_OPS = ("take_screenshot", "take_native_screenshot")
# The keys a scene may set.
SCENE_KEYS = {"platform", "name", "alt", "key", "strip", "documents", "own_shot", "steps", "args", "open", "data", "theme", "mode", "env", "preset", "crop_top", "crop_bottom", "app_state", "app_state_file", "cut_at", "cut_phone_at", "cut_wide", "cut_phone", "cut", "text"}
APP_KEYS = {"package", "bin", "features", "slug", "name", "platforms", "sample", "app_bytes", "prelude_mobile", "prelude_desktop", "scene", "hero_scene", "cut_at"}
# The name of a binary of a package: `bin` of an app.
BIN_NAME = re.compile(r"^[A-Za-z][A-Za-z0-9_.-]*$")
# The products whose top band has a composed hero picture. Other named pictures may illustrate a
# feature block of these products (currently ci-runs), without putting a hero on that product page.
HERO_PRODUCTS = ("workspace",)
HERO_BLOCK_PRODUCTS = ("ci",)
HERO_KEYS = {"product", "name", "alt", "desktop", "phone", "desktop_file", "phone_file"}
HEROES_KEYS = {"width", "height", "max_bytes", "total_bytes"}
# The most words of the alt text of a hero picture: one sentence.
HERO_ALT_WORDS = 32
PLATFORM_KEYS = {"width", "height", "scale", "preset", "under_bars", "crop_top", "crop_bottom", "quality", "max_bytes", "cut_at", "cut_wide", "cut_phone"}
# The names `set_display_preset` takes (core/src/display_features.rs).
PRESETS = ("off", "pixel8", "iphone_island", "iphone_notch", "iphone_home_button", "corner_hole", "double_hole")


class DataError(Exception):
    """The scene data is wrong. The message names the place."""


def read_app_state(name):
    """The JSON object of the file `name` (from the root of the repository) and none, or none and why not. A file of states is the
    app's own envelope: the app's name, its format's version and the state (`kind`, `version`, `state`)."""
    path = ROOT / name
    if not path.is_file():
        return None, "app_state_file names %s, which is not a file of the repository" % name
    try:
        state = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        return None, "app_state_file %s is not JSON: %s" % (name, error)
    if not isinstance(state, dict):
        return None, "app_state_file %s is not a JSON object" % name
    return state, None


def is_place(value):
    """The place where a cutout begins: a point `[x, y]` of the window, the selector of an element of the scene, or `[selector, x, y]`: a point
    counted from the element."""
    if isinstance(value, list) and len(value) == 3:
        return isinstance(value[0], str) and is_place(value[0]) and all(isinstance(v, int) and not isinstance(v, bool) for v in value[1:])
    return (isinstance(value, str) and value[:1] in ("#", ".")) or is_size(value, 0)


def selector_of(place):
    """The element a place is counted from. `None` for a point of the window."""
    first = place if isinstance(place, str) else place[0]
    return first if isinstance(first, str) else None


def point_of(place, places):
    """The point of the window a place names. `places` are the places of the elements."""
    selector = selector_of(place)
    if selector is None:
        return place
    x, y = places[selector]
    dx, dy = place[1:] if isinstance(place, list) else (0, 0)
    return [x + dx, y + dy]


def is_size(value, least=1):
    return isinstance(value, list) and len(value) == 2 and all(isinstance(v, int) and not isinstance(v, bool) and v >= least for v in value)


def set_cut(scene, app, spec):
    """The cutout of a scene, filled in: its own keys, else those of its app (the place, per platform), else those of the platform.
    Returns what is wrong with it."""
    errors = []
    place = app.get("cut_at", {}).get(scene["platform"], spec.get("cut_at", [0, 0]))
    scene["cut_at"] = scene.get("cut_at", place)
    scene["cut_phone_at"] = scene.get("cut_phone_at", scene["cut_at"])
    for key in ("cut_at", "cut_phone_at"):
        if not is_place(scene[key]):
            errors.append("%s is a point [x, y], the selector of an element or [selector, x, y]" % key)
    for key in ("cut_wide", "cut_phone"):
        scene[key] = scene.get(key, spec.get(key))
        if scene[key] is not None and not is_size(scene[key]):
            errors.append("%s is a size [width, height] in points" % key)
    if not isinstance(scene.get("text", 13), int):
        errors.append("text is the size of the words of the cutout, in points")
    if not isinstance(scene.get("cut", True), bool):
        errors.append("cut is true or false")
    elif not scene.get("cut", True):
        scene["cut_wide"] = scene["cut_phone"] = None
    return errors


def cut_selectors(scene):
    """The elements whose places the cutouts of a scene ask for, each once."""
    if not (scene["cut_wide"] or scene["cut_phone"]):
        return []
    return list(dict.fromkeys(s for s in map(selector_of, (scene["cut_at"], scene["cut_phone_at"])) if s))


def cuts_of(scene, places):
    """The parts of the picture the pages show: `{"wide": [x, y, width, height], "phone": [...]}` in points of the picture. `places` are the
    places of the elements in the window. A cutout is moved so that it stays inside the picture, and made smaller when it is
    larger than the picture."""
    cuts = {}
    for name, at in (("wide", "cut_at"), ("phone", "cut_phone_at")):
        size = scene["cut_" + name]
        if size is None:
            continue
        place = point_of(scene[at], places)
        w, h = min(size[0], scene["width"]), min(size[1], scene["height"])
        x = min(max(round(place[0]), 0), scene["width"] - w)
        # a strip and a pair show the closer cutout in a square window, so there is a square of the picture below its place
        tall = min(max(w, h), scene["height"]) if name == "phone" else h
        y = min(max(round(place[1]) - scene["crop_top"], 0), scene["height"] - tall)
        if (w, h) != (scene["width"], scene["height"]):
            cuts[name] = [x, y, w, h]
    return cuts


def load(path=SCENES):
    """The scene data, checked and filled in. Every scene gets its id (<platform>-<n>), its file, its window and its pixel size."""
    with open(path, "rb") as fh:
        raw = tomllib.load(fh)
    errors = []
    if raw.get("schema") != SCHEMA:
        errors.append("schema must be %d" % SCHEMA)
    platforms = raw.get("platform", {})
    for p in PLATFORMS:
        spec = platforms.get(p)
        if not isinstance(spec, dict):
            errors.append("[platform.%s] is missing" % p)
            continue
        for key in sorted(set(spec) - PLATFORM_KEYS):
            errors.append("[platform.%s] has the unknown key %s" % (p, key))
        for key in ("width", "height", "scale", "quality", "max_bytes"):
            if not isinstance(spec.get(key), int) or spec[key] <= 0:
                errors.append("[platform.%s] needs a positive whole number %s" % (p, key))
        for key in ("crop_top", "crop_bottom"):
            if not isinstance(spec.get(key, 0), int) or spec.get(key, 0) < 0:
                errors.append("[platform.%s] %s is a whole number of points, 0 or more" % (p, key))
        if spec.get("scale") not in (1, 2):
            errors.append("[platform.%s] scale is 1 or 2 (at most 2x)" % p)
        if spec.get("preset", "off") not in PRESETS:
            errors.append("[platform.%s] preset is one of %s" % (p, ", ".join(PRESETS)))
        if spec.get("preset", "off") == "off" and (spec.get("crop_top", 0) or spec.get("crop_bottom", 0)):
            errors.append("[platform.%s] crops the bands of a preset, and it has none" % p)
        if not isinstance(spec.get("under_bars", False), bool):
            errors.append("[platform.%s] under_bars is true or false" % p)
        elif spec.get("under_bars", False) and spec.get("preset", "off") == "off":
            errors.append("[platform.%s] under_bars puts the window under the bars of a preset, and it has none" % p)
        if isinstance(spec.get("height"), int) and spec.get("crop_top", 0) + spec.get("crop_bottom", 0) >= spec["height"]:
            errors.append("[platform.%s] crops the whole window" % p)
        elif p == "mobile" and all(isinstance(spec.get(k), int) for k in ("width", "height")):
            # A phone picture has the proportion of a phone: from 16:9 to 20:9 (a current iPhone is 19.5:9), whole window or cropped.
            for what, high in (("window", spec["height"]), ("picture", spec["height"] - spec.get("crop_top", 0) - spec.get("crop_bottom", 0))):
                if not MOBILE_ASPECT[0] <= high / spec["width"] <= MOBILE_ASPECT[1]:
                    errors.append("[platform.mobile] the %s is %d x %d points, %.2f tall for its width; a phone is %.2f to %.2f" % (
                        what, spec["width"], high, high / spec["width"], MOBILE_ASPECT[0], MOBILE_ASPECT[1]))
    look = raw.get("look", {})
    if look.get("theme", "") == "" or look.get("mode") not in ("light", "dark"):
        errors.append("[look] needs a theme and a mode (light or dark)")
    budget = raw.get("budget", {})
    if not isinstance(budget.get("app_bytes"), int):
        errors.append("[budget] needs app_bytes, the bytes of all pictures of one app")
    apps = raw.get("app", [])
    if not apps:
        errors.append("no [[app]]")
    seen_slugs, seen_packages = set(), set()
    for app in apps:
        package = app.get("package", "?")
        where = "app %s" % package
        for key in sorted(set(app) - APP_KEYS):
            errors.append("%s has the unknown key %s" % (where, key))
        slug = app.get("slug", "")
        if not SLUG.match(slug):
            errors.append("%s: the slug %r is not lowercase words joined by dashes" % (where, slug))
        if slug in seen_slugs:
            errors.append("%s: the slug %s is used twice" % (where, slug))
        if slug == HERO_DIR:
            errors.append("%s: the slug %s is the folder of the hero pictures" % (where, slug))
        if package in seen_packages:
            errors.append("%s is listed twice" % where)
        seen_slugs.add(slug)
        seen_packages.add(package)
        if not app.get("name"):
            errors.append("%s needs a name" % where)
        if not isinstance(app.get("sample", True), bool):
            errors.append("%s: sample is true or false" % where)
        if not (isinstance(app.get("cut_at", {}), dict) and all(p in PLATFORMS and is_place(v) for p, v in app.get("cut_at", {}).items())):
            errors.append("%s: cut_at names a place for desktop, for mobile or for both" % where)
        if "app_bytes" in app and (not isinstance(app["app_bytes"], int) or app["app_bytes"] <= 0):
            errors.append("%s: app_bytes is a positive whole number" % where)
        for key in ("prelude_mobile", "prelude_desktop"):
            for step in app.get(key, []):
                if not isinstance(step, dict) or "op" not in step:
                    errors.append("%s: a step of %s is a table with an op" % (where, key))
                elif step["op"] in FORBIDDEN_OPS:
                    errors.append("%s: %s has the step %s, the scenario takes the picture" % (where, key, step["op"]))
        # An app shows the platforms it names, both unless it says otherwise (`platforms = ["desktop"]`: an app
        # with no phone build, or a phone layout that has not landed).
        shown = app.get("platforms", list(PLATFORMS))
        if not isinstance(shown, list) or not all(p in PLATFORMS for p in shown):
            errors.append("%s: platforms is a list of mobile and desktop" % where)
            shown = list(PLATFORMS)
        elif not shown:
            # No page of /apps shows this app: it is the source of pictures for the product pages, and nothing else.
            if app.get("scene"):
                errors.append("%s: platforms is empty and the app has scenes for the pages" % where)
            elif not app.get("hero_scene"):
                errors.append("%s: platforms is empty and the app has no hero scene" % where)
        if "bin" in app and not (isinstance(app["bin"], str) and BIN_NAME.match(app["bin"])):
            errors.append("%s: bin is the name of a binary of the package" % where)
        if "features" in app and not (isinstance(app["features"], list) and app["features"] and all(isinstance(f, str) and BIN_NAME.match(f) for f in app["features"])):
            errors.append("%s: features is a list of names of features of the package" % where)
        counts = {p: 0 for p in PLATFORMS}
        seen_keys = set()
        # The scenes of the pages, then the scenes of the hero pictures. A hero scene is run like the others and leaves no picture in the
        # folder of the app, so it may be on a platform the app does not show and it has no place in the order of the screens.
        entries = [(False, s) for s in app.get("scene", [])] + [(True, s) for s in app.get("hero_scene", [])]
        for is_hero, scene in entries:
            platform = scene.get("platform")
            if platform not in PLATFORMS:
                errors.append("%s: a scene has the platform %r (mobile or desktop)" % (where, platform))
                continue
            if is_hero:
                sid = "hero-%s-%s" % (platform, scene.get("key"))
            else:
                if platform not in shown:
                    errors.append("%s: a %s scene, and the app shows only %s" % (where, platform, " and ".join(shown)))
                    continue
                if platform == "mobile" and counts["desktop"]:
                    errors.append("%s: a phone scene after a desktop scene (the site lists the phone screens first)" % where)
                counts[platform] += 1
                sid = "%s-%d" % (platform, counts[platform])
            at = "%s, %sscene %s" % (where, "hero " if is_hero else "", sid)
            for key in sorted(set(scene) - SCENE_KEYS):
                errors.append("%s has the unknown key %s" % (at, key))
            # The alt text of a hero picture is the hero's own: its scenes need a name and a key only.
            for key in (("name",) if is_hero else ("name", "alt")):
                if not scene.get(key):
                    errors.append("%s needs a %s" % (at, key))
            if not isinstance(scene.get("key"), str) or not SLUG.match(scene["key"]):
                errors.append("%s: needs a key of lowercase words joined by dashes, not %r" % (at, scene.get("key")))
            elif (platform, scene["key"]) in seen_keys:
                errors.append("%s: the key %s is used twice on %s" % (at, scene["key"], platform))
            else:
                seen_keys.add((platform, scene["key"]))
            if not isinstance(scene.get("strip", True), bool):
                errors.append("%s: strip is true or false" % at)
            for step in scene.get("steps", []):
                if not isinstance(step, dict) or "op" not in step:
                    errors.append("%s: a step is a table with an op" % at)
                elif step["op"] in FORBIDDEN_OPS:
                    errors.append("%s: the step %s is the scenario's own, the scene ends with one picture" % (at, step["op"]))
            if "app_state_file" in scene:
                if "app_state" in scene:
                    errors.append("%s: app_state and app_state_file are one or the other" % at)
                else:
                    state, why = read_app_state(scene["app_state_file"])
                    if why:
                        errors.append("%s: %s" % (at, why))
                    else:
                        scene["app_state"] = state
            if "app_state" in scene:
                if not isinstance(scene["app_state"], dict):
                    errors.append("%s: app_state is the JSON object of the application's RefAny state" % at)
                if scene.get("steps") or "open" in scene:
                    errors.append("%s: an app_state scene sets the state, then takes its picture; it has no other steps" % at)
            if not all(isinstance(a, str) for a in scene.get("args", [])):
                errors.append("%s: args are strings" % at)
            if "open" in scene and not (ROOT / scene["open"]).is_file():
                errors.append("%s: open names %s, which is not a file of the repository" % (at, scene["open"]))
            if "data" in scene and not (ROOT / scene["data"]).is_dir():
                errors.append("%s: data names %s, which is not a folder of the repository" % (at, scene["data"]))
            if scene.get("mode", look.get("mode")) not in ("light", "dark"):
                errors.append("%s: mode is light or dark" % at)
            spec = platforms.get(platform, {})
            if "own_shot" in scene:
                # the program puts itself into the scene of that name and takes the picture (companion_sim, a simulator of a phone)
                if not (isinstance(scene["own_shot"], str) and SLUG.match(scene["own_shot"])):
                    errors.append("%s: own_shot is the name of a scene of the program" % at)
                if scene.get("steps") or any(k in scene for k in ("open", "data", "app_state")):
                    errors.append("%s: an own_shot scene is set by the program; it has no steps and no content of its own" % at)
            if not isinstance(scene.get("documents", False), bool):
                errors.append("%s: documents is true or false" % at)
            if "env" in scene and not (isinstance(scene["env"], dict) and all(isinstance(k, str) and isinstance(v, str) for k, v in scene["env"].items())):
                errors.append("%s: env is a table of strings" % at)
            if scene.get("preset", "off") not in PRESETS:
                errors.append("%s: preset is one of %s" % (at, ", ".join(PRESETS)))
            for key in ("crop_top", "crop_bottom"):
                if key in scene and not (isinstance(scene[key], int) and not isinstance(scene[key], bool) and scene[key] >= 0):
                    errors.append("%s: %s is a number of points, 0 or more" % (at, key))
            if "preset" not in scene and ("crop_top" in scene or "crop_bottom" in scene) and spec.get("preset", "off") == "off":
                errors.append("%s: crops the bands of a preset, and the scene has none" % at)
            scene["id"] = sid
            scene["file"] = sid + ".webp"
            scene["hero_only"] = is_hero
            scene["strip"] = scene.get("strip", True) and not is_hero
            # The window, and the picture: the window without the bands of its preset (the status bar and the gesture bar
            # are the system's, the engine leaves them empty). The page shows the picture at its size in points.
            scene["scale"] = spec.get("scale", 1)
            # A scene may take the preset and the crops of its own: a desktop window put on a phone display has one surface, so
            # the popups and dialogs of the app show inside it (a picture of a window holds no other window).
            scene["preset"] = scene.get("preset", spec.get("preset", "off"))
            # `under_bars` puts the window under the status bar, which the preset hides: the app draws its own strip in the band,
            # so the picture keeps the band (crop_top 0) and shows the strip beside the camera hole.
            scene["under_bars"] = spec.get("under_bars", False)
            scene["window_width"] = spec.get("width", 0)
            scene["window_height"] = spec.get("height", 0)
            scene["crop_top"] = scene.get("crop_top", spec.get("crop_top", 0))
            scene["crop_bottom"] = scene.get("crop_bottom", spec.get("crop_bottom", 0))
            if scene["crop_top"] + scene["crop_bottom"] >= scene["window_height"] > 0:
                errors.append("%s: crops the whole window" % at)
            scene["width"] = scene["window_width"]
            scene["height"] = scene["window_height"] - scene["crop_top"] - scene["crop_bottom"]
            scene["pixel_width"] = scene["width"] * scene["scale"]
            scene["pixel_height"] = scene["height"] * scene["scale"]
            errors += ["%s: %s" % (at, e) for e in set_cut(scene, app, spec)]
        for p in shown:
            if counts[p] == 0:
                errors.append("%s has no %s scene" % (where, p))
        # The two lists are told apart from here on: `scene` is what the pages show, `hero_scene` what the heroes are composed from.
        app["hero_scene"] = [s for is_hero, s in entries if is_hero]
        app.setdefault("scene", [])
    errors += check_heroes_data(raw)
    if errors:
        raise DataError("\n".join(errors))
    return raw


def hero_scene_of(m, slug, platform, key):
    """The scene of an app with a platform and a key, whether the pages show it or only a hero. `None` when there is none."""
    for app in m["app"]:
        if app["slug"] == slug:
            for scene in app.get("scene", []) + app.get("hero_scene", []):
                if scene["platform"] == platform and scene["key"] == key:
                    return app, scene
    return None


def check_heroes_data(raw):
    """The problems of the `[heroes]` table and the `[[hero]]` list: one top-band hero for each
    product in HERO_PRODUCTS, and each picture's two sides a scene (`<slug>:<key>`) or a file."""
    if "heroes" not in raw and "hero" not in raw:
        return []
    errors = []
    spec = raw.get("heroes", {})
    for key in sorted(set(spec) - HEROES_KEYS):
        errors.append("[heroes] has the unknown key %s" % key)
    for key in sorted(HEROES_KEYS):
        if not isinstance(spec.get(key), int) or isinstance(spec.get(key), bool) or spec[key] <= 0:
            errors.append("[heroes] needs a positive whole number %s" % key)
    heroes = raw.get("hero", [])
    if not heroes:
        errors.append("no [[hero]]")
    seen = set()
    for hero in heroes:
        product = hero.get("product")
        name = hero.get("name", product)
        at = "hero %s" % name
        for key in sorted(set(hero) - HERO_KEYS):
            errors.append("%s has the unknown key %s" % (at, key))
        if product not in HERO_PRODUCTS + HERO_BLOCK_PRODUCTS:
            errors.append("%s: the product is one of %s" % (at, ", ".join(HERO_PRODUCTS + HERO_BLOCK_PRODUCTS)))
        if "name" in hero and not (isinstance(name, str) and SLUG.match(name) and name.startswith("%s-" % product)):
            errors.append("%s: the name of a picture besides the hero of a product starts with the product and a dash" % at)
        if name in seen:
            errors.append("%s is listed twice" % at)
        seen.add(name)
        alt = hero.get("alt", "")
        if not isinstance(alt, str) or not alt.strip():
            errors.append("%s needs an alt text" % at)
        elif len(alt.split()) > HERO_ALT_WORDS or "\n" in alt:
            errors.append("%s: the alt text is one sentence of at most %d words" % (at, HERO_ALT_WORDS))
        for side, platform in (("desktop", "desktop"), ("phone", "mobile")):
            ref, file = hero.get(side), hero.get(side + "_file")
            if (ref is None) == (file is None):
                errors.append("%s: the %s picture is a scene (%s) or a file (%s_file), one of them" % (at, side, side, side))
            elif ref is not None:
                slug, _, key = str(ref).partition(":")
                found = None
                for app in raw.get("app", []):
                    if app.get("slug") == slug:
                        found = [s for s in app.get("scene", []) + app.get("hero_scene", []) if s.get("platform") == platform and s.get("key") == key]
                if not found:
                    errors.append("%s: %s = %r names no %s scene of an app (<slug>:<key>)" % (at, side, ref, platform))
            elif not (ROOT / str(file)).is_file():
                errors.append("%s: %s_file names %s, which is not a file of the repository" % (at, side, file))
    for product in HERO_PRODUCTS:
        if heroes and product not in seen:
            errors.append("the product %s has no [[hero]] of its own (one without a name)" % product)
    return errors


def demo_apps():
    """The apps of scripts/demo_apps.toml by package name."""
    with open(DEMO_APPS, "rb") as fh:
        m = tomllib.load(fh)
    return {a["package"]: a for a in m.get("app", [])}


def cargo_package_of(package):
    """The cargo package of an app that the scenes name by its identity: `cargo_package` of its entry in scripts/demo_apps.toml,
    else the name itself (a package that is not an app of the demo list, the preview window of the forge views)."""
    return demo_apps().get(package, {}).get("cargo_package", package)


# The command line of the apps that do not take the shared kit's switches. `data` is the switch for the data folder (the
# kit's apps take --data-dir), `without` are switches the app refuses. A test holds each entry to the app's args.rs.
APP_CLI = {
    "AzCalendar": {"data": "--data", "without": ["--size"]},
    "AzTasks": {"data": "--data", "without": []},
}


def data_switch(package):
    """The switch that gives the app its data folder."""
    return APP_CLI.get(package, {}).get("data", "--data-dir")


def window_args(package, width, height, theme, mode):
    """The size, the theme and the mode on the command line. An app that takes no --size gets its window from the
    scenario (the resize step), which every scenario has."""
    size = [] if "--size" in APP_CLI.get(package, {}).get("without", []) else ["--size", "%dx%d" % (width, height)]
    return size + ["--theme", theme, "--mode", mode]


def check_data(m):
    """The disagreements between the scene data and the demo list."""
    listed = demo_apps()
    errors = []
    for app in m["app"]:
        if app.get("platforms") == []:
            # an app that no page of /apps shows (the forge views): a preview of a package, not a product of the demo list
            continue
        entry = listed.get(app["package"])
        if entry is None:
            errors.append("%s is not in scripts/demo_apps.toml" % app["package"])
        elif "linux" not in entry.get("platforms", []) and not all("own_shot" in s for s in app["scene"] + app.get("hero_scene", [])):
            # (an app for phones only is photographed through its simulator, which runs here)
            errors.append("%s is not built for linux, where the pictures are taken" % app["package"])
        elif "mobile" in app.get("platforms", PLATFORMS) and not any(p in entry.get("platforms", []) for p in ("android", "ios")):
            errors.append("%s has no phone build, and the scenes show a phone" % app["package"])
        elif any(s["platform"] == "mobile" for s in app.get("hero_scene", [])) and not any(p in entry.get("platforms", []) for p in ("android", "ios")):
            errors.append("%s has no phone build, and a hero scene shows a phone" % app["package"])
    schema = op_schema()
    if schema is not None:
        errors += lint_steps(m, schema)
    return errors


def parse_only(m, text):
    """The scenes a filter names, as a set of (slug, id). `None` for no filter."""
    tokens = [t.strip() for t in (text or "").split(",") if t.strip()]
    if not tokens:
        return None
    apps = {app["slug"]: app for app in m["app"]}
    wanted, errors = set(), []
    for token in tokens:
        if token == "heroes":
            # every scene a hero picture is composed from, and every hero scene
            wanted |= hero_scene_ids(m)
            continue
        slug, _, rest = token.partition("/")
        app = apps.get(slug)
        if app is None:
            errors.append("--only: no app has the slug %r" % slug)
            continue
        everything = app["scene"] + app.get("hero_scene", [])
        if rest == "":
            picked = everything
        elif rest in PLATFORMS:
            picked = [s for s in everything if s["platform"] == rest]
        else:
            picked = [s for s in everything if s["id"] == rest]
        if not picked:
            errors.append("--only: %r names no scene" % token)
        wanted |= {(slug, s["id"]) for s in picked}
    if errors:
        raise DataError("\n".join(errors))
    return wanted


def op_schema(path=E2E_SOURCE):
    """What the runner takes as a step: {op: {field: optional}} for the ops that have named fields, and the set of
    every word the source quotes (the assertions are dispatched by name there). `None` without the source."""
    try:
        text = pathlib.Path(path).read_text(encoding="utf-8")
    except OSError:
        return None
    lines = text.split("\n")
    start = next((i for i, l in enumerate(lines) if l.startswith("pub enum DebugEvent")), None)
    if start is None:
        return None
    end = next((i for i in range(start, len(lines)) if lines[i] == "}"), len(lines))
    body = lines[start + 1:end]
    snake = lambda name: re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()
    ops, i = {}, 0
    while i < len(body):
        m = re.match(r"^    ([A-Z][A-Za-z0-9]*)\s*(\{|\(|,)", body[i])
        if not m:
            i += 1
            continue
        name, kind = m.group(1), m.group(2)
        if kind == "{":
            fields, optional, j = {}, False, i + 1
            while j < len(body) and not re.match(r"^    \}", body[j]):
                if re.match(r"^        #\[serde", body[j]) and "default" in body[j]:
                    optional = True
                f = re.match(r"^        (?:pub )?([a-z_][a-z0-9_]*)\s*:\s*(.+?),?\s*$", body[j])
                if f:
                    fields[f.group(1)] = optional or f.group(2).startswith("Option<")
                    optional = False
                j += 1
            ops[snake(name)] = fields
            i = j + 1
        else:
            ops[snake(name)] = {} if kind == "," else None
            i += 1
    # the ops that wait for their node take the step's `timeout_ms` besides the fields of their op in the enum
    waiting = re.search(r"pub static OPS_WAITING_FOR_TARGET[^=]*=\s*&\[(.*?)\];", text, re.S)
    if waiting is None and pathlib.Path(path) == E2E_SOURCE:
        raise ValueError(f"{path}: the table OPS_WAITING_FOR_TARGET is not there, so the lint cannot know which steps take timeout_ms")
    for op in re.findall(r'\("([a-z_]+)",\s*"[a-z_]+",\s*TargetFinder::', waiting.group(1) if waiting else ""):
        if ops.get(op) is not None:
            ops[op]["timeout_ms"] = True
    quoted = set(re.findall(r'"([a-z][a-z0-9_]*)"', text))
    if pathlib.Path(path) == E2E_SOURCE:
        # the ops of the apps (azmeet_open_room, azcal_page, ...): each app lists its own in e2e_ops.rs or a file of a name like ws_e2e.rs,
        # their fields are the app's
        for source in sorted(f for top in ("examples", "apps", "libs") for f in ROOT.glob(f"{top}/*/src/*e2e*.rs")):
            source_text = source.read_text(encoding="utf-8")
            quoted |= set(re.findall(r'pub const OP_[A-Z0-9_]+: &str = "([a-z][a-z0-9_]*)"', source_text))
            # an app may name its constants as it likes (STATE_OP, COMMAND_OP, LOAD_SAMPLE): its ops all begin with az<app>_
            quoted |= set(re.findall(r'pub const [A-Z][A-Z0-9_]*: &str = "(az[a-z0-9]*_[a-z0-9_]+)"', source_text))
    return ops, quoted


# What a step takes besides the fields of its op in the enum: `wait` with `real = true` waits on the wall clock.
STEP_EXTRAS = {"wait": {"real"}}


def spoken(step, lang=None):
    """The step in a language: `text_de` in the place of `text` for German. Without a language the English step."""
    out = {k: v for k, v in step.items() if not TEXT_IN.match(k)}
    if lang and "text_" + lang in step:
        out["text"] = step["text_" + lang]
    return out


FOLDER_OF_SAMPLES = "scripts/site_screens/"
# The apps that write their sample before the window tells them the language of the system: they get it on the command line.
TOLD_THEIR_LANGUAGE = {"AzMail", "AzCalendar"}


def said_file(name, lang):
    """The sample `name` (a path from the root of the repository) in the language `lang`: scripts/site_screens/<lang>/X in the place of
    scripts/site_screens/X where there is one, else the English sample."""
    if not name.startswith(FOLDER_OF_SAMPLES):
        return name
    own = "%s%s/%s" % (FOLDER_OF_SAMPLES, lang, name[len(FOLDER_OF_SAMPLES):])
    return own if (ROOT / own).exists() else name


def english_file(name):
    """The English sample that `said_file` put the one of a language in the place of."""
    for lang in LOCALES:
        name = name.replace(FOLDER_OF_SAMPLES + lang + "/", FOLDER_OF_SAMPLES)
    return name


def in_language(m, lang):
    """The scene data for a run in another language: the apps start in it, their sample files are the ones in it, and each picture has
    the code in its file name."""
    if lang not in LOCALES:
        raise DataError("--lang takes one of: " + ", ".join(LOCALES))

    def told(scene):
        stem, _, ending = scene["file"].rpartition(".")
        out = dict(scene, file="%s.%s.%s" % (stem, lang, ending), env=dict(LOCALES[lang], **scene.get("env", {})))
        for key in ("open", "data"):
            if key in scene:
                out[key] = said_file(scene[key], lang)
        out["args"] = [said_file(a, lang) for a in scene.get("args", [])]
        if "app_state_file" in scene:
            own = said_file(scene["app_state_file"], lang)
            state, why = read_app_state(own)
            if why:
                raise DataError(why)
            out.update(app_state_file=own, app_state=state)
        return out
    apps = [dict(a, scene=[told(s) for s in a["scene"]], hero_scene=[told(s) for s in a.get("hero_scene", [])]) for a in m["app"]]
    return dict(m, app=apps, lang=lang)


def language_files(names):
    """The names of the files that may lie next to the English pictures `names`: the same in each other language."""
    return {"%s.%s.webp" % (n[:-len(".webp")], lang) for n in names for lang in LOCALES}


def lint_step(step, schema):
    """The problems of one step: an op the runner does not know, a field it does not take, a field it needs."""
    ops, quoted = schema
    if any(TEXT_IN.match(k) for k in step) and "text" not in step:
        return ["a text in another language needs the English `text` beside it"]
    step = spoken(step)
    op = step.get("op")
    if op not in ops and op not in quoted:
        return ["the op %r is not one of the runner's" % op]
    fields = ops.get(op)
    if fields is None:
        return []
    problems = []
    for key in sorted(set(step) - {"op"} - set(fields) - STEP_EXTRAS.get(op, set())):
        problems.append("the op %s takes no field %r (it takes %s)" % (op, key, ", ".join(sorted(fields)) or "none"))
    for key, optional in fields.items():
        if not optional and key not in step:
            problems.append("the op %s needs the field %r" % (op, key))
    if op == "click" and not (step.get("selector") or step.get("text") or "node_id" in step or ("x" in step and "y" in step)):
        problems.append("the op click needs a selector, a text, a node_id or x and y")
    return problems


def lint_steps(m, schema):
    """The problems of every step and prelude of the data, with the scene they are in."""
    errors = []
    for app in m["app"]:
        for key in ("prelude_mobile", "prelude_desktop"):
            for n, step in enumerate(app.get(key, []), 1):
                errors += ["%s: step %d of %s: %s" % (app["slug"], n, key, p) for p in lint_step(step, schema)]
        for scene in app["scene"] + app.get("hero_scene", []):
            for n, step in enumerate(scene.get("steps", []), 1):
                errors += ["%s %s: step %d: %s" % (app["slug"], scene["id"], n, p) for p in lint_step(step, schema)]
            # the steps the script adds itself: the scenario of the scene without the steps of the data
            bare_app = {k: v for k, v in app.items() if not k.startswith("prelude_")}
            for step in scenario(m, bare_app, dict(scene, steps=[]))[0]["steps"]:
                errors += ["%s %s: a step of the script: %s" % (app["slug"], scene["id"], p) for p in lint_step(step, schema)]
    return errors


def scenes_of(m, only=None, heroes=False):
    """Every scene as (app, scene), in the order of the data. `only` is the set of (slug, id) a filter names. The scenes of the hero
    pictures follow those of the pages when `heroes` is true: they are run, and they are not packed."""
    return [
        (app, scene)
        for app in m["app"]
        for scene in app.get("scene", []) + (app.get("hero_scene", []) if heroes else [])
        if only is None or (app["slug"], scene["id"]) in only
    ]


def hero_scene_ids(m):
    """The (slug, id) of every scene a hero picture is composed from, and of every hero scene."""
    ids = {(app["slug"], scene["id"]) for app in m["app"] for scene in app.get("hero_scene", [])}
    for hero in m.get("hero", []):
        for side, platform in (("desktop", "desktop"), ("phone", "mobile")):
            if side in hero:
                slug, _, key = hero[side].partition(":")
                found = hero_scene_of(m, slug, platform, key)
                if found:
                    ids.add((slug, found[1]["id"]))
    return ids


DUMPS = ("end", "steps")
# Ops that only ask: the step after one of them may print its answer, so no settle steps come between.
ASKING_OPS = ("list_popups", "list_windows", "list_doms", "get_state", "get_app_state")


# The words before the place of an element in the log of a scene. `places_in` finds the answers by them.
PLACE = "SITE_PLACE "


def place_steps(scene):
    """The steps that write the places of the elements of the cutouts into the log of a scene. A hero picture has no cutout."""
    if scene["hero_only"]:
        return []
    steps = []
    for selector in cut_selectors(scene):
        steps += [{"op": "print", "text": PLACE + selector}, {"op": "get_node_layout", "selector": selector}, {"op": "print_response"}]
    return steps


def places_in(log):
    """The places the log of a scene names: selector to `[x, y]` in the window. The answer of the engine is the first JSON after the words."""
    places = {}
    for part in log.split(PLACE)[1:]:
        selector, _, rest = part.partition("\n")
        at = rest.find("{")
        if at < 0:
            continue
        try:
            answer, _ = json.JSONDecoder().raw_decode(rest[at:])
        except ValueError:
            continue
        rect = rect_in(answer)
        if rect:
            places[selector.strip()] = [rect["x"], rect["y"]]
    return places


def rect_in(answer):
    """The rectangle of the element in the window in an answer to `get_node_layout`, however deep it stands."""
    if not isinstance(answer, dict):
        return None
    for key in ("screen_rect", "rect"):
        rect = answer.get(key)
        if isinstance(rect, dict) and "x" in rect and "y" in rect:
            return rect
    return next((r for r in map(rect_in, answer.values()) if r), None)


def scenario(m, app, scene, dump=None):
    """The scenario of one scene: its fake app state or its window steps, then one picture. With dump "end" the HTML
    and the accessibility tree of the window are printed into the log before the picture, with "steps" the tree is also
    printed after every step (a try of a new scene: the log names what the next step can click)."""
    if "app_state" in scene:
        steps = []
        if scene.get("preset", "off") != "off":
            # The preset is the window's environment (the bars, the touch), not the app's state: it is set over the state
            preset_step = {"op": "set_display_preset", "preset": scene["preset"]}
            if scene.get("under_bars"):
                preset_step["under_bars"] = True
            steps += [preset_step, {"op": "wait_frame"}, {"op": "wait_frame"}, {"op": "wait_settled", "timeout_ms": 3000}]
        # what the state asks for in the background (the preview of a file) is there after a moment
        steps.append({"op": "wait", "ms": 1500, "real": True})
        if dump:
            steps += [{"op": "get_html_string"}, {"op": "print_response"}, {"op": "get_accessibility_tree"}, {"op": "print_response"}]
        steps += place_steps(scene)
        steps.append({"op": "take_screenshot"})
        return [{
            "name": "site_%s_%s" % (app["slug"], scene["id"]),
            "description": "%s, %s: %s" % (app["name"], scene["id"], scene["name"]),
            "setup": {
                "window_width": scene["window_width"],
                "window_height": scene["window_height"],
                "dpi": DPI_AT_1X * scene["scale"],
                "app_state": scene["app_state"],
            },
            "steps": steps,
        }]
    look = m["look"]
    theme = scene.get("theme", look["theme"])
    mode = scene.get("mode", look["mode"])
    settle = [{"op": "wait_frame"}, {"op": "wait_frame"}, {"op": "wait_settled", "timeout_ms": 3000}]
    preset_step = {"op": "set_display_preset", "preset": scene["preset"]}
    if scene.get("under_bars"):
        preset_step["under_bars"] = True
    steps = [
        preset_step,
        {"op": "resize", "width": scene["window_width"], "height": scene["window_height"]},
        {"op": "dpi_changed", "dpi": DPI_AT_1X * scene["scale"]},
        {"op": "set_mode", "mode": mode},
        {"op": "set_theme", "theme": theme},
    ]
    steps += settle
    if "open" in scene:
        # The system hands the app a file, as a share sheet or "Open with" does: the sample content of the scene.
        steps.append({"op": "simulate_open", "files": [str(ROOT / scene["open"])]})
        steps += settle
    # The steps every scene of the app and platform starts with: they bring the app to a clean state (a status notice
    # such as "Opened <file>" is cleared by switching a UI-only state on and off).
    for number, step in enumerate(app.get("prelude_" + scene["platform"], []) + scene.get("steps", []), 1):
        step = spoken(step, m.get("lang"))
        if step["op"] == "simulate_open" and "files" in step:
            # the files of a step are named from the root of the repository, as `open` is
            step["files"] = [str(ROOT / f) for f in step["files"]]
        steps.append(step)
        if step["op"] in ASKING_OPS:
            # an op that asks something is followed by print_response at once: a settle between them would be the answer
            continue
        steps += settle
        if dump == "steps":
            steps += [{"op": "print", "text": "AFTER STEP %d: %s" % (number, json.dumps(step, sort_keys=True))}, {"op": "get_accessibility_tree"}, {"op": "print_response"}]
    if dump:
        steps += [{"op": "get_html_string"}, {"op": "print_response"}, {"op": "get_accessibility_tree"}, {"op": "print_response"}]
    steps += place_steps(scene)
    steps.append({"op": "take_screenshot"})
    return [{
        "name": "site_%s_%s" % (app["slug"], scene["id"]),
        "description": "%s, %s: %s" % (app["name"], scene["id"], scene["name"]),
        "steps": steps,
    }]


def app_args(m, app, scene):
    """The switches of one scene after the data folder: the window, the look and the sample content."""
    look = m["look"]
    return (["--sample"] if app.get("sample", True) else []) + window_args(
        app["package"], scene["window_width"], scene["window_height"],
        scene.get("theme", look["theme"]), scene.get("mode", look["mode"]),
    ) + (["--language", m["lang"]] if "lang" in m and app["package"] in TOLD_THEIR_LANGUAGE else []) + list(scene.get("args", []))


def cmd_scenarios(m, out, only=None, dump=None):
    out = pathlib.Path(out)
    plan = []
    for app, scene in scenes_of(m, only, heroes=True):
        folder = out / app["slug"]
        folder.mkdir(parents=True, exist_ok=True)
        path = folder / (scene["id"] + ".json")
        path.write_text(json.dumps(scenario(m, app, scene, dump), indent=1) + "\n", encoding="utf-8")
        plan.append({
            "package": app["package"],
            "bin": app.get("bin", app["package"]),
            "slug": app["slug"],
            "scene": scene["id"],
            "scenario": str(path.relative_to(out)),
            "args": list(scene.get("args", [])) if "own_shot" in scene else app_args(m, app, scene),
            "data_switch": data_switch(app["package"]),
            "data": scene.get("data"),
            "env": scene.get("env", {}),
            "documents": scene.get("documents", False),
            "own_shot": scene.get("own_shot"),
            "lang": m.get("lang", "en"),
        })
    (out / "plan.json").write_text(json.dumps(plan, indent=1) + "\n", encoding="utf-8")
    print("%d scenarios in %s" % (len(plan), out))


def cmd_explore(m, out, packages, platforms=PLATFORMS):
    """Scenarios that look at apps: the window as a scene of each platform would have it, a picture, and the HTML and the
    accessibility tree of the window printed into the log of the run. The slug of an app is its package without the Az, in lowercase
    (`/apps/mail`, not `/apps/azmail`), and the scene id is the platform. An app without a phone build gets no phone scenario."""
    out = pathlib.Path(out)
    listed = demo_apps()
    plan, errors = [], []
    for package in packages:
        entry = listed.get(package)
        if entry is None:
            errors.append("%s is not in scripts/demo_apps.toml" % package)
            continue
        if "linux" not in entry.get("platforms", []):
            errors.append("%s is not built for linux, where the pictures are taken" % package)
            continue
        slug = (package[2:] if package.startswith("Az") and package[2:3].isupper() else package).lower()
        has_phone = any(p in entry.get("platforms", []) for p in ("android", "ios"))
        for platform in platforms:
            if platform == "mobile" and not has_phone:
                continue
            spec = m["platform"][platform]
            scene = {
                "platform": platform,
                "id": platform,
                "name": "explore",
                "preset": spec.get("preset", "off"),
                "window_width": spec["width"],
                "window_height": spec["height"],
                "scale": spec["scale"],
                "hero_only": False,
                # a picture for the one who writes the scenes, so there is no cutout to place
                "cut_wide": None,
                "cut_phone": None,
            }
            app = {"slug": slug, "name": package, "package": package}
            steps = scenario(m, app, dict(scene, steps=[]))[0]["steps"]
            # the picture ends the scenario: the dumps come before it
            steps[-1:-1] = [
                {"op": "get_html_string"}, {"op": "print_response"},
                {"op": "get_accessibility_tree"}, {"op": "print_response"},
            ]
            folder = out / slug
            folder.mkdir(parents=True, exist_ok=True)
            path = folder / (platform + ".json")
            path.write_text(json.dumps([{"name": "explore_%s_%s" % (slug, platform), "description": "look at %s on a %s" % (package, platform), "steps": steps}], indent=1) + "\n", encoding="utf-8")
            plan.append({
                "package": package,
                "slug": slug,
                "scene": platform,
                "scenario": str(path.relative_to(out)),
                "args": ["--sample"] + window_args(package, spec["width"], spec["height"], m["look"]["theme"], m["look"]["mode"]),
                "data_switch": data_switch(package),
            })
    if errors:
        print("\n".join("FAIL " + e for e in errors), file=sys.stderr)
        return 1
    out.mkdir(parents=True, exist_ok=True)
    (out / "plan.json").write_text(json.dumps(plan, indent=1) + "\n", encoding="utf-8")
    print("%d exploring scenarios in %s" % (len(plan), out))
    return 0


# The word in `args` that stands for the data folder of the run. A scene that needs a folder of its own (a folder that an
# app lists as its home) names a place in it, as {data}/drive-home. The folder is not in a git checkout, so the app
# shows no branch of the repository.
DATA_WORD = "{data}"


def with_data(args, data):
    """The switches with the data folder of the run in the place of the word."""
    return [a.replace(DATA_WORD, data) for a in args]


# The folder that holds the data folders of the scenes, when a picture may show one (the Export page of AzWriter names its
# folder). With it set, a scene keeps its data in <parent>/Azlin, a plain place that reads like a home folder, and not in a
# temporary folder with a random name. Scenes that run at the same time use <parent>/Azlin2, <parent>/Azlin3 and so on.
DATA_PARENT_ENV = "SITE_SCREENS_DATA_PARENT"


def data_slot_name():
    """The name of the data folder of the worker that runs this scene: Azlin for the first, Azlin2 for the second."""
    name = threading.current_thread().name
    tail = name.rsplit("_", 1)[-1]
    index = int(tail) if name.startswith("ThreadPoolExecutor") and tail.isdigit() else 0
    return "Azlin" if index == 0 else "Azlin%d" % (index + 1)


DOCUMENTS_LOCK = threading.Lock()


@contextlib.contextmanager
def data_folder(documents=False):
    """A fresh, empty data folder for one scene. It is a folder of the system's temporary place unless SITE_SCREENS_DATA_PARENT
    names the parent of the folders that a picture may show. A scene with `documents = true` then has ~/Documents/Azlin, one scene
    at a time. A folder of that name that is there already belongs to a person: the run stops and leaves it alone."""
    parent = os.environ.get(DATA_PARENT_ENV)
    if parent and documents:
        with DOCUMENTS_LOCK:
            folder = pathlib.Path.home() / "Documents" / "Azlin"
            folder.mkdir(parents=True)
            try:
                yield str(folder)
            finally:
                shutil.rmtree(folder, ignore_errors=True)
        return
    if not parent:
        with tempfile.TemporaryDirectory(prefix="Azlin-") as data:
            yield data
        return
    folder = pathlib.Path(parent) / data_slot_name()
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    try:
        yield str(folder)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


# The language of the pictures: the scenes click the English texts of the apps, so the apps start in English on every host, whatever
# language the host is set to. A scene that shows another language names it in its own env.
SCENE_LOCALE = {"LANG": "en_US.UTF-8", "LC_ALL": "en_US.UTF-8", "LANGUAGE": "en_US:en"}
# The same for a run in another language of the site (`--lang`).
LOCALES = {"de": {"LANG": "de_DE.UTF-8", "LC_ALL": "de_DE.UTF-8", "LANGUAGE": "de_DE:de"}}
# `text_de` of a step: its text in German.
TEXT_IN = re.compile(r"^text_[a-z]{2}$")


def scene_env(item, out, folder, base=None):
    """The environment of the process of one scene: the host's, the language of the pictures, the scene's own, then the switches of the run."""
    env = dict(os.environ if base is None else base)
    env.update(SCENE_LOCALE)
    env.update(item.get("env") or {})
    env.update({
        "AZ_E2E": str((out / item["scenario"]).resolve()),
        "AZ_E2E_SHOT_DIR": str(folder.resolve()),
        "AZ_BACKEND": "headless",
        "AZ_LOG": "off",
        "AZLIN_CONFIG": "off",
    })
    return env


def run_once(item, bins, out, shots):
    """One scene in its app: a process of its own on a fresh data folder. Returns the result, the log and the time. The scene
    runs once: a failing scene fails the job, and its log stays in `<slug>/<scene>.log`. A step that asks for a node waits for
    it in the engine (`timeout_ms` of the step, five seconds by default)."""
    binary = bins / item.get("bin", item["package"])
    if not binary.is_file():
        return {"item": item, "code": None, "problem": "no binary %s" % binary, "text": "", "seconds": 0.0, "pictures": 0}
    folder = shots / item["slug"] / item["scene"]
    folder.mkdir(parents=True, exist_ok=True)
    env = scene_env(item, out, folder)
    started = time.monotonic()
    # An app may show its data folder in the status bar (AzTasks does), so the name is a plain one.
    with data_folder(item.get("documents", False)) as data:
        if item.get("data"):
            # the content the scene starts from: files in the layout the app keeps its data in
            # (what a language does not have of its own is the English file)
            for layer in dict.fromkeys((english_file(item["data"]), item["data"])):
                shutil.copytree(ROOT / layer, data, dirs_exist_ok=True)
        cmd = [str(binary.resolve()), item.get("data_switch", "--data-dir"), data] + with_data(item["args"], data)
        if item.get("own_shot"):
            env.pop("AZ_E2E")
            cmd = [str(binary.resolve())] + item["args"] + ["--lang", item["lang"], "--scenes", item["own_shot"], "--shots", str(folder.resolve())]
        try:
            done = subprocess.run(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=SCENE_TIMEOUT, check=False)
            code, text = done.returncode, done.stdout.decode("utf-8", "replace")
        except subprocess.TimeoutExpired as e:
            code, text = -1, (e.stdout or b"").decode("utf-8", "replace") + "\ntimed out after %d seconds" % SCENE_TIMEOUT
    seconds = time.monotonic() - started
    (shots / item["slug"] / (item["scene"] + ".log")).write_text(text, encoding="utf-8")
    return {"item": item, "code": code, "problem": None, "text": text, "seconds": seconds, "pictures": len(list(folder.rglob("*.png")))}


def report_one(result):
    """The line of one scene, the tail of its log when it failed. Returns the failure text or None."""
    item = result["item"]
    who = "%s %s" % (item["slug"], item["scene"])
    if result["problem"]:
        print("scene %s: %s" % (who, result["problem"]), flush=True)
        return "%s: %s" % (who, result["problem"])
    lines = ["scene %s: exit %d, %d picture(s), %.1f s" % (who, result["code"], result["pictures"], result["seconds"])]
    failure = None
    if result["code"] != 0 or result["pictures"] != 1:
        failure = "%s: exit %d, %d picture(s)" % (who, result["code"], result["pictures"])
        lines += ["    | " + line for line in result["text"].splitlines()[-40:]]
    print("\n".join(lines), flush=True)
    return failure


# The word in `args` that stands for the address of the stand-in service.
SERVICE_WORD = "{service}"


# The code a stand-in meeting is given: the Worker's own are nine characters of 2 to 9 and a to z, as 649-9f82-b2b.
STAND_IN_CODE = "xq4-8kd-2nm"


@contextlib.contextmanager
def stand_in_service():
    """A meetings service that is there and holds the rooms it was given, and nothing else. AzMeet asks GET /health, and
    shows a red "The meetings service does not answer" on its start screen when a runner (no network) gets no answer. A
    new meeting is a POST /rooms, which the Worker answers with the room, its code and its link; the stand-in sends back
    what it was given, with a code, and keeps it. The room is read again as GET /rooms/<id or code> and as GET
    /rooms/<id>/sync (the chat room's read of the members and the messages): both answer the kept room, the sync with
    no members and no messages. A join (PUT /rooms/<id>/members/<device>) is answered as a member. The peers of a room are none. The address is
    http://127.0.0.1:<port>, the port the system's pick."""
    rooms = {}

    class Answer(http.server.BaseHTTPRequestHandler):
        def send_json(self, value, status=200):
            body = json.dumps(value).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def sent(self):
            try:
                return json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
            except ValueError:
                return {}

        def parts(self):
            return [p for p in self.path.split("?")[0].split("/") if p]

        def do_GET(self):
            parts = self.parts()
            if parts == ["health"]:
                self.send_json({"ok": True})
            elif len(parts) == 2 and parts[0] == "rooms":
                room = rooms.get(parts[1]) or next((r for r in rooms.values() if r["code"] == parts[1]), None)
                self.send_json(room, 200) if room else self.send_json({"error": "not_found"}, 404)
            elif len(parts) == 3 and parts[0] == "rooms" and parts[2] == "sync":
                if parts[1] in rooms:
                    self.send_json({"room": rooms[parts[1]], "now": int(time.time() * 1000), "members_rev": 0})
                else:
                    self.send_json({"error": "not_found"}, 404)
            else:
                self.send_json({"peers": []})

        def do_POST(self):
            body = self.sent()
            parts = self.parts()
            if parts == ["rooms"] and isinstance(body, dict) and body.get("room"):
                rooms[str(body["room"])] = {
                    "room": body["room"], "code": STAND_IN_CODE, "link": "azlin://meet/" + str(body["room"]),
                    "kind": body.get("kind", "meeting"), "invite_key": body.get("invite_key"),
                    "starts_at": body.get("starts_at"), "ends_at": body.get("ends_at"),
                }
                self.send_json(rooms[str(body["room"])])
            else:
                self.send_json({"peers": []})

        def do_PUT(self):
            self.sent()
            parts = self.parts()
            self.send_json({"state": "member"} if len(parts) == 4 and parts[0] == "rooms" and parts[2] == "members" else {})

        def do_DELETE(self):
            self.send_json({})

        def log_message(self, *args):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Answer)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield "http://127.0.0.1:%d" % server.server_address[1]
    finally:
        server.shutdown()
        server.server_close()


def with_service(plan, url):
    """The plan with the address of the stand-in service in the place of the word {service}."""
    # a scripted run asks the network nothing but the addresses of this variable
    def told(item):
        env = dict(item.get("env") or {})
        if any(SERVICE_WORD in a for a in item["args"]):
            env["AZ_E2E_ALLOW_HTTP"] = "http://127.0.0.1:*"
        return dict(item, args=[a.replace(SERVICE_WORD, url) for a in item["args"]], env=env)
    return [told(item) for item in plan]


def cmd_run(m, bins, out, shots, jobs=1):
    """Runs every scenario of the plan in its app. Each scene gets its own process and a fresh data folder, so scenes
    share no state. `jobs` scenes run at the same time. A failed scene does not stop the others.
    Returns 1 when any failed and names each."""
    bins, out, shots = pathlib.Path(bins), pathlib.Path(out), pathlib.Path(shots)
    plan = json.loads((out / "plan.json").read_text(encoding="utf-8"))
    with contextlib.ExitStack() as stack:
        if any(SERVICE_WORD in a for item in plan for a in item["args"]):
            plan = with_service(plan, stack.enter_context(stand_in_service()))
        return run_plan(plan, bins, out, shots, jobs)


def run_plan(plan, bins, out, shots, jobs):
    started = time.monotonic()
    results = []
    if jobs <= 1:
        results = [run_once(item, bins, out, shots) for item in plan]
        for result in results:
            result["failure"] = report_one(result)
    else:
        with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
            futures = {pool.submit(run_once, item, bins, out, shots): i for i, item in enumerate(plan)}
            slots = [None] * len(plan)
            for future in concurrent.futures.as_completed(futures):
                result = future.result()
                result["failure"] = report_one(result)
                slots[futures[future]] = result
        results = slots
    by_app = {}
    for result in results:
        by_app[result["item"]["slug"]] = by_app.get(result["item"]["slug"], 0.0) + result["seconds"]
    for slug, seconds in by_app.items():
        print("app %s: %.1f s for its scenes" % (slug, seconds))
    print("%d scene(s) in %.1f s with %d job(s)" % (len(results), time.monotonic() - started, max(jobs, 1)))
    failures = [r["failure"] for r in results if r["failure"]]
    if failures:
        print("\n".join("FAIL " + f for f in failures), file=sys.stderr)
        return 1
    return 0


# ---- the pictures ----

def need_pillow():
    try:
        from PIL import Image
    except ImportError:
        sys.exit("site_screens.py pack and check need Pillow (python3 -m pip install --user pillow)")
    return Image


def structure(img):
    """The number of colors and the share of pixels that are not the main color. A blank frame has little of both."""
    small = img.convert("RGB")
    if small.width * small.height > 400_000:
        small = small.resize((max(1, small.width // 2), max(1, small.height // 2)))
    colors = small.getcolors(maxcolors=small.width * small.height) or []
    total = sum(n for n, _ in colors)
    main = max((n for n, _ in colors), default=0)
    return len(colors), (1 - main / total) if total else 0.0


def check_picture(img, scene):
    """The reasons one picture is not fit, as messages. An empty list means it is fit. `img` is the picture as it ships."""
    problems = []
    want = (scene["pixel_width"], scene["pixel_height"])
    if img.size != want:
        problems.append("is %dx%d pixels, the scene declares %dx%d" % (img.width, img.height, want[0], want[1]))
        return problems
    colors, share = structure(img)
    if colors < MIN_COLORS or share < MIN_STRUCTURE:
        problems.append("is blank: %d colors, %.1f percent of it differs from its main color" % (colors, share * 100))
    return problems


def flat_rgb(img):
    """The picture as opaque RGB. A transparent corner of the render becomes white, like the page behind it."""
    Image = need_pillow()
    if img.mode in ("RGBA", "LA") or "transparency" in img.info:
        base = Image.new("RGB", img.size, (255, 255, 255))
        base.paste(img.convert("RGBA"), mask=img.convert("RGBA").split()[-1])
        return base
    return img.convert("RGB")


def window_size(scene):
    """The pixel size of the window the run photographs. It is the picture plus the bands of the preset."""
    return (scene["window_width"] * scene["scale"], scene["window_height"] * scene["scale"])


def crop_bands(img, scene):
    """The window without the bands of its preset. `None` when the window is not the size the scene declares."""
    if img.size != window_size(scene):
        return None
    top = scene["crop_top"] * scene["scale"]
    bottom = scene["crop_bottom"] * scene["scale"]
    return img.crop((0, top, img.width, img.height - bottom))


def shots_of(shots, app, scene):
    folder = pathlib.Path(shots) / app["slug"] / scene["id"]
    return sorted(folder.rglob("*.png")) if folder.is_dir() else []


def manifest_entry(scene, size):
    """The line of screens.json for one scene and the bytes of its picture."""
    entry = {
        "id": scene["id"],
        "platform": scene["platform"],
        "name": scene["name"],
        "key": scene["key"],
        "alt": scene["alt"],
        "strip": scene["strip"],
        "file": scene["file"],
        "width": scene["width"],
        "height": scene["height"],
        "scale": scene["scale"],
        "pixel_width": scene["pixel_width"],
        "pixel_height": scene["pixel_height"],
        "bytes": size,
    }
    return entry


def with_cuts(entry, scene, places):
    """The line of a scene with the places of its elements and the parts of the picture that the pages show. A selector that is in no
    place is an error of the caller: `lost_places` names them."""
    entry = dict(entry, cut=cuts_of(scene, places), text=scene.get("text", 13 if scene["platform"] == "desktop" else 14))
    if places:
        entry["places"] = places
    return entry


def lost_places(scene, places):
    return [s for s in cut_selectors(scene) if s not in places]


def cmd_cuts(m, folder):
    """Works the cutouts of a folder of pictures out again, after a change of the scene data. The places of the elements are the ones of
    the run that took the pictures (`places` in screens.json)."""
    failures, changed = [], 0
    for app in m["app"]:
        path = pathlib.Path(folder) / app["slug"] / "screens.json"
        if not path.is_file():
            continue
        manifest = json.loads(path.read_text(encoding="utf-8"))
        scenes = {s["id"]: s for s in app["scene"]}
        for at, entry in enumerate(manifest["screens"]):
            scene, places = scenes.get(entry["id"]), entry.get("places", {})
            if scene is None:
                continue
            lost = lost_places(scene, places)
            if lost:
                failures.append("%s %s: the run did not write the place of %s" % (app["slug"], entry["id"], ", ".join(lost)))
                continue
            new = with_cuts(entry, scene, places)
            changed += new != entry
            manifest["screens"][at] = new
        path.write_text(json.dumps(manifest, indent=1) + "\n", encoding="utf-8")
    print("cutouts: %d changed" % changed)
    if failures:
        print("\n".join("FAIL " + f for f in failures), file=sys.stderr)
        return 1
    return 0


def write_manifest(app, folder):
    """screens.json of an app from the data and the pictures in its folder. `False` when a picture is missing."""
    entries = []
    known = folder / "screens.json"
    before = {e["id"]: e for e in json.loads(known.read_text(encoding="utf-8"))["screens"]} if known.is_file() else {}
    for scene in app["scene"]:
        path = folder / scene["file"]
        if not path.is_file():
            return False
        # a scene that was not in this run keeps the places of the run that took its picture
        places = scene.get("places", before.get(scene["id"], {}).get("places", {}))
        if lost_places(scene, places):
            return False
        entries.append(with_cuts(manifest_entry(scene, path.stat().st_size), scene, places))
    manifest = {"schema": SCHEMA, "slug": app["slug"], "name": app["name"], "package": app["package"], "screens": entries}
    (folder / "screens.json").write_text(json.dumps(manifest, indent=1) + "\n", encoding="utf-8")
    return True


def shown_packages(path=SITE_MAP):
    """The packages the site map file shows: the suite app and every app of a group whose entry keeps `linked` true. The pages
    of every other app are written with `noindex`, and the site carries no picture of it."""
    with open(path, "rb") as fh:
        site = tomllib.load(fh)
    suite = {f["package"] for f in site.get("front_app", []) if f.get("suite")}
    return suite | {a["package"] for g in site.get("app_group", []) for a in g.get("app", []) if a.get("linked", True)}


def without_hidden_apps(m, path=SITE_MAP):
    """The scene data without the apps the site map hides, with the slugs that were left out as the second value."""
    shown = shown_packages(path)
    kept = [a for a in m["app"] if a["package"] in shown]
    left_out = [a["slug"] for a in m["app"] if a["package"] not in shown]
    return dict(m, app=kept), left_out


def cmd_pack(m, shots, out, only=None):
    Image = need_pillow()
    out = pathlib.Path(out)
    failures = []
    touched = set()
    for app, scene in scenes_of(m, only):
        folder = out / app["slug"]
        folder.mkdir(parents=True, exist_ok=True)
        touched.add(app["slug"])
        who = "%s %s (%s)" % (app["slug"], scene["id"], scene["name"])
        found = shots_of(shots, app, scene)
        if len(found) != 1:
            failures.append("%s: %d pictures in the run, one expected" % (who, len(found)))
            continue
        with Image.open(found[0]) as raw:
            img = flat_rgb(raw)
        log = pathlib.Path(shots) / app["slug"] / (scene["id"] + ".log")
        scene["places"] = places_in(log.read_text(encoding="utf-8", errors="replace")) if log.is_file() else {}
        if lost_places(scene, scene["places"]) and not m.get("lang"):
            failures.append("%s: the run did not write the place of %s" % (who, ", ".join(lost_places(scene, scene["places"]))))
            continue
        cropped = crop_bands(img, scene)
        if cropped is None:
            failures.append("%s: the picture is %dx%d pixels, the window of the scene is %dx%d" % ((who,) + img.size + window_size(scene)))
            continue
        img = cropped
        problems = check_picture(img, scene)
        if problems:
            failures += ["%s: the picture %s" % (who, p) for p in problems]
            continue
        spec = m["platform"][scene["platform"]]
        target = folder / scene["file"]
        img.save(target, "WEBP", quality=spec["quality"], method=6)
        size = target.stat().st_size
        if size > spec["max_bytes"]:
            failures.append("%s: %d bytes, the budget of a %s picture is %d" % (who, size, scene["platform"], spec["max_bytes"]))
    for app in m["app"]:
        if app["slug"] not in touched:
            continue
        if not m.get("lang"):
            write_manifest(app, out / app["slug"])
    if failures:
        print("\n".join("FAIL " + f for f in failures), file=sys.stderr)
        return 1
    print(report(m, out, only))
    return cmd_check(m, out, only)


def report(m, out, only=None):
    """The bytes of every picture, of every app and of all."""
    out = pathlib.Path(out)
    lines, total = [], 0
    for app in m["app"]:
        size, shown = 0, 0
        for scene in app["scene"]:
            if only is not None and (app["slug"], scene["id"]) not in only:
                continue
            path = out / app["slug"] / scene["file"]
            n = path.stat().st_size if path.exists() else 0
            size += n
            shown += 1
            lines.append("%8d bytes  %s/%s" % (n, app["slug"], scene["file"]))
        if shown:
            lines.append("%8d bytes  %s in all" % (size, app["slug"]))
        total += size
    lines.append("%8d bytes  all apps" % total)
    return "\n".join(lines)


def cmd_check(m, out, only=None):
    """The packed tree against the data. Every scene has its picture. The manifest tells the truth. Nothing else is there.
    With `only` the check holds the named scenes to their pictures and leaves the folders alone."""
    Image = need_pillow()
    out = pathlib.Path(out)
    errors = []
    expected_dirs = {app["slug"] for app in m["app"]} | {HERO_DIR}
    if out.is_dir() and only is None:
        for extra in sorted(p.name for p in out.iterdir() if p.is_dir() and p.name not in expected_dirs):
            errors.append("%s/ is in the tree but in no [[app]]" % extra)
    for app in m["app"]:
        chosen = [s for s in app["scene"] if only is None or (app["slug"], s["id"]) in only]
        if not chosen:
            continue
        folder = out / app["slug"]
        manifest_path = folder / "screens.json"
        listed = {}
        # the manifest and the list of the files belong to the English pictures
        english = not m.get("lang")
        if not english:
            pass
        elif manifest_path.is_file():
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            if manifest.get("schema") != SCHEMA or manifest.get("slug") != app["slug"] or manifest.get("name") != app["name"]:
                errors.append("%s: screens.json names another app or schema" % app["slug"])
            listed = {e.get("id"): e for e in manifest.get("screens", [])}
            if only is None and [e.get("id") for e in manifest.get("screens", [])] != [s["id"] for s in app["scene"]]:
                errors.append("%s: screens.json lists %s, the data has %s" % (
                    app["slug"], [e.get("id") for e in manifest.get("screens", [])], [s["id"] for s in app["scene"]]))
        elif only is None:
            errors.append("%s: screens.json is missing" % app["slug"])
            continue
        if only is None and english:
            files = {p.name for p in folder.iterdir() if p.is_file()}
            shown = {s["file"] for s in app["scene"]}
            wanted = shown | language_files(shown) | {"screens.json"}
            for extra in sorted(files - wanted):
                errors.append("%s/%s is in the tree but in no scene" % (app["slug"], extra))
        app_bytes = 0
        for scene in chosen:
            who = "%s %s (%s)" % (app["slug"], scene["id"], scene["name"])
            entry = listed.get(scene["id"])
            path = folder / scene["file"]
            if not path.is_file() or (english and entry is None and manifest_path.is_file()):
                errors.append("%s: no picture" % who)
                continue
            size = path.stat().st_size
            app_bytes += size
            if entry is not None:
                for key, want in manifest_entry(scene, size).items():
                    if key == "bytes":
                        if entry.get(key) != size:
                            errors.append("%s: screens.json says %s bytes, the file has %d" % (who, entry.get(key), size))
                    elif entry.get(key) != want:
                        errors.append("%s: screens.json says %s = %r, the data says %r" % (who, key, entry.get(key), want))
                lost = lost_places(scene, entry.get("places", {}))
                if lost:
                    errors.append("%s: screens.json has no place of %s" % (who, ", ".join(lost)))
                elif entry.get("cut") != cuts_of(scene, entry.get("places", {})):
                    errors.append("%s: screens.json says cut = %r, the data says %r (site_screens.py cuts)" % (who, entry.get("cut"), cuts_of(scene, entry.get("places", {}))))
            spec = m["platform"][scene["platform"]]
            if size > spec["max_bytes"]:
                errors.append("%s: %d bytes, the budget of a %s picture is %d" % (who, size, scene["platform"], spec["max_bytes"]))
            try:
                with Image.open(path) as img:
                    img.load()
                    if img.format != "WEBP":
                        errors.append("%s: the file is %s, not WebP" % (who, img.format))
                    errors += ["%s: the picture %s" % (who, p) for p in check_picture(img, scene)]
            except (OSError, ValueError) as e:
                errors.append("%s: %s is not a picture (%s)" % (who, scene["file"], e))
        budget = app.get("app_bytes", m["budget"]["app_bytes"])
        if only is None and app_bytes > budget:
            errors.append("%s: %d bytes of pictures, the budget of this app is %d" % (app["slug"], app_bytes, budget))
    if errors:
        print("\n".join("FAIL " + e for e in errors), file=sys.stderr)
        return 1
    print("site screens ok: %d scenes of %d apps" % (len(scenes_of(m, only)), len({a["slug"] for a, _ in scenes_of(m, only)})))
    return 0


def cmd_contact(m, out, dest):
    """One picture per app, for a look at the set as the front page shows it.
    The phone screens come first, then the desktop screens, in one row of equal height.
    It is a tool for review. The CI job keeps the pictures next to the artifact. They are not part of the site."""
    Image = need_pillow()
    out, dest = pathlib.Path(out), pathlib.Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    gap, height = 24, 900
    for app in m["app"]:
        manifest_path = out / app["slug"] / "screens.json"
        if not manifest_path.is_file():
            print("%s: no screens.json, no contact sheet" % app["slug"])
            continue
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        tiles = []
        for entry in manifest["screens"]:
            name = entry["file"]
            if m.get("lang"):
                named = "%s.%s.webp" % (name[:-len(".webp")], m["lang"])
                name = named if (out / app["slug"] / named).is_file() else name
            with Image.open(out / app["slug"] / name) as img:
                img = img.convert("RGB")
                tiles.append(img.resize((round(img.width * height / img.height), height), Image.LANCZOS))
        sheet = Image.new("RGB", (sum(t.width for t in tiles) + gap * (len(tiles) + 1), height + 2 * gap), (214, 218, 224))
        x = gap
        for tile in tiles:
            sheet.paste(tile, (x, gap))
            x += tile.width + gap
        sheet.save(dest / (app["slug"] + ("." + m["lang"] if m.get("lang") else "") + ".png"))
        print("%s: %d pictures, %dx%d" % (app["slug"], len(tiles), sheet.width, sheet.height))
    return 0


# ---------------------------------------------------------------------------------------------------
# The hero pictures: a desktop window and a phone, composed from the pictures of the run
# ---------------------------------------------------------------------------------------------------

# The geometry of a hero picture, as shares of its canvas. The desktop window is wide and stands behind. The phone is in front and
# overlaps the right edge of the desktop window. The two do not share a top or a bottom, and a product moves both a little.
HERO_MARGIN = 0.02          # the empty edge of the canvas, as a share of its width
HERO_DESKTOP_SHARE = 0.80   # the width of the desktop window
HERO_PHONE_SHARE = 0.84     # the height of the phone
HERO_DESKTOP_TOP = 0.065    # the top of the desktop window, as a share of the canvas height
HERO_JITTER = 0.012         # how far a product moves the two, as a share of the canvas width
HERO_RADIUS_DESKTOP = 10    # the corners, in pixels of the canvas (the page shows the picture at half its size: 5 px as on the app pages)
HERO_RADIUS_PHONE = 30
HERO_BORDER = 2
HERO_QUALITY_START = 92
HERO_QUALITY_FLOOR = 34
HERO_MANIFEST = "heroes.json"
# The folder of the hero pictures inside the tree of the pictures of the apps. No app has this slug.
HERO_DIR = "heroes"


def hero_name(hero):
    """The name of a picture, which is the name of its file: the product of the hero of a product, else the `name` of the entry."""
    return hero.get("name", hero["product"])


def hero_jitter(product):
    """Two numbers in -1..1, the same on every build, from the name of the picture."""
    import hashlib
    digest = hashlib.sha256(("hero-" + product).encode("utf-8")).digest()
    return (digest[0] / 127.5 - 1.0, digest[1] / 127.5 - 1.0)


def hero_layout(product, canvas, desktop_size, phone_size):
    """Where the two windows go: ((x, y, width, height) of the desktop, the same of the phone), in pixels of the canvas.
    The windows keep the proportion of their pictures. The phone overlaps the desktop window, and it is lower than it."""
    width, height = canvas
    margin = round(width * HERO_MARGIN)
    dx, dy = hero_jitter(product)
    desk_w = round(width * HERO_DESKTOP_SHARE)
    desk_h = round(desk_w * desktop_size[1] / desktop_size[0])
    phone_h = round(height * HERO_PHONE_SHARE)
    phone_w = round(phone_h * phone_size[0] / phone_size[1])
    shift = round(width * HERO_JITTER)
    desk_x = margin + round(dx * shift)
    desk_y = round(height * HERO_DESKTOP_TOP) + round(dy * shift)
    phone_x = width - margin - phone_w - round(dy * shift)
    phone_y = height - margin - phone_h + round(dx * shift)
    return (desk_x, desk_y, desk_w, desk_h), (phone_x, phone_y, phone_w, phone_h)


def rounded_window(img, size, radius, Image):
    """The picture scaled to `size`, with rounded corners (the alpha of the result) and a thin border."""
    from PIL import ImageChops, ImageDraw
    scaled = img.convert("RGB").resize(size, Image.LANCZOS)
    # The edge of a corner is drawn at four times the size and scaled down: it has no steps.
    grow = 4

    def rounded(inset, corner):
        shape = Image.new("L", (size[0] * grow, size[1] * grow), 0)
        far = (size[0] - inset) * grow - 1, (size[1] - inset) * grow - 1
        ImageDraw.Draw(shape).rounded_rectangle((inset * grow, inset * grow) + far, radius=corner * grow, fill=255)
        return shape.resize(size, Image.LANCZOS)

    outer = rounded(0, radius)
    window = scaled.convert("RGBA")
    window.putalpha(outer)
    ring = ImageChops.subtract(outer, rounded(HERO_BORDER, max(1, radius - HERO_BORDER)))
    line = Image.new("RGBA", size, (62, 58, 50, 255))
    line.putalpha(ring.point(lambda v: v * 115 // 255))
    window.alpha_composite(line)
    return window


def compose_hero(product, desktop, phone, canvas):
    """One RGBA picture: the desktop window, and over it the phone. `desktop` and `phone` are Pillow images."""
    Image = need_pillow()
    d_box, p_box = hero_layout(product, canvas, desktop.size, phone.size)
    out = Image.new("RGBA", canvas, (0, 0, 0, 0))
    out.alpha_composite(rounded_window(desktop, d_box[2:], HERO_RADIUS_DESKTOP, Image), d_box[:2])
    out.alpha_composite(rounded_window(phone, p_box[2:], HERO_RADIUS_PHONE, Image), p_box[:2])
    return out


def save_hero(img, target, max_bytes):
    """Writes the picture as lossy WebP at the best quality that fits `max_bytes`. Returns (bytes, quality), or (bytes, None) when
    even the lowest quality is over the budget (the file is left at that lowest quality)."""
    quality = HERO_QUALITY_START
    while True:
        img.save(target, "WEBP", quality=quality, alpha_quality=quality, method=6)
        size = pathlib.Path(target).stat().st_size
        if size <= max_bytes:
            return size, quality
        if quality <= HERO_QUALITY_FLOOR:
            return size, None
        quality -= 4


def hero_source(m, hero, side, shots):
    """The picture one side of a hero is made from, as an RGB Pillow image, or a message that says what is missing."""
    Image = need_pillow()
    file = hero.get(side + "_file")
    if file is not None:
        with Image.open(ROOT / file) as raw:
            return flat_rgb(raw), None
    slug, _, key = hero[side].partition(":")
    platform = "desktop" if side == "desktop" else "mobile"
    app, scene = hero_scene_of(m, slug, platform, key)
    who = "hero %s: %s %s (%s)" % (hero_name(hero), slug, scene["id"], scene["name"])
    found = shots_of(shots, app, scene)
    if len(found) != 1:
        return None, "%s: %d pictures in the run, one expected" % (who, len(found))
    with Image.open(found[0]) as raw:
        img = flat_rgb(raw)
    cropped = crop_bands(img, scene)
    if cropped is None:
        return None, "%s: the picture is %dx%d pixels, the window of the scene is %dx%d" % ((who,) + img.size + window_size(scene))
    problems = check_picture(cropped, scene)
    if problems:
        return None, "%s: the picture %s" % (who, "; ".join(problems))
    return cropped, None


def cmd_heroes(m, shots, out):
    """The hero pictures of the data from the pictures of the run: <out>/<product>.webp and <out>/heroes.json."""
    need_pillow()
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    spec = m["heroes"]
    canvas = (spec["width"], spec["height"])
    failures, entries = [], []
    for hero in m["hero"]:
        product = hero_name(hero)
        pictures, problems = {}, []
        for side in ("desktop", "phone"):
            picture, problem = hero_source(m, hero, side, shots)
            if problem:
                problems.append(problem)
            else:
                pictures[side] = picture
        if problems:
            failures += problems
            continue
        img = compose_hero(product, pictures["desktop"], pictures["phone"], canvas)
        target = out / (product + ("." + m["lang"] if m.get("lang") else "") + ".webp")
        size, quality = save_hero(img, target, spec["max_bytes"])
        print("hero %s: %d bytes at quality %s" % (product, size, quality if quality is not None else "%d (over the budget)" % HERO_QUALITY_FLOOR), flush=True)
        entries.append({"product": hero["product"], "name": product, "file": target.name, "alt": hero["alt"], "width": canvas[0], "height": canvas[1], "bytes": size})
    if failures:
        print("\n".join("FAIL " + f for f in failures), file=sys.stderr)
        return 1
    if m.get("lang"):
        # heroes.json lists the English pictures; those of another language lie next to them
        return 0
    manifest = {"schema": SCHEMA, "heroes": entries}
    (out / HERO_MANIFEST).write_text(json.dumps(manifest, indent=1) + "\n", encoding="utf-8")
    return cmd_check_heroes(m, out)


def cmd_check_heroes(m, out):
    """The folder of the hero pictures against the data: every product has its file, the manifest tells the truth, no file is over
    its budget, all of them together are not over theirs, and no picture is blank."""
    Image = need_pillow()
    out = pathlib.Path(out)
    spec = m["heroes"]
    errors = []
    manifest_path = out / HERO_MANIFEST
    listed = {}
    if manifest_path.is_file():
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        if manifest.get("schema") != SCHEMA:
            errors.append("%s has the schema %r" % (HERO_MANIFEST, manifest.get("schema")))
        listed = {e.get("name"): e for e in manifest.get("heroes", [])}
        if [e.get("name") for e in manifest.get("heroes", [])] != [hero_name(h) for h in m["hero"]]:
            errors.append("%s lists %s, the data has %s" % (HERO_MANIFEST, [e.get("name") for e in manifest.get("heroes", [])], [hero_name(h) for h in m["hero"]]))
    else:
        errors.append("%s is missing" % HERO_MANIFEST)
    total = 0
    for hero in m["hero"]:
        product = hero_name(hero)
        path = out / (product + ".webp")
        if not path.is_file():
            errors.append("hero %s: no picture" % product)
            continue
        size = path.stat().st_size
        total += size
        if size > spec["max_bytes"]:
            errors.append("hero %s: %d bytes, the budget of a hero picture is %d" % (product, size, spec["max_bytes"]))
        entry = listed.get(product)
        want = {"product": hero["product"], "file": path.name, "alt": hero["alt"], "width": spec["width"], "height": spec["height"], "bytes": size}
        if entry is not None:
            for key, value in want.items():
                if entry.get(key) != value:
                    errors.append("hero %s: %s says %s = %r, the file and the data say %r" % (product, HERO_MANIFEST, key, entry.get(key), value))
        try:
            with Image.open(path) as img:
                img.load()
                if img.format != "WEBP":
                    errors.append("hero %s: the file is %s, not WebP" % (product, img.format))
                if img.size != (spec["width"], spec["height"]):
                    errors.append("hero %s: the picture is %dx%d, the data says %dx%d" % (product, img.width, img.height, spec["width"], spec["height"]))
                elif img.convert("RGBA").getchannel("A").getextrema()[0] > 16:
                    errors.append("hero %s: the picture has no transparent corner" % product)
                else:
                    colors, share = structure(flat_rgb(img))
                    if colors < MIN_COLORS or share < MIN_STRUCTURE:
                        errors.append("hero %s: the picture is blank (%d colors)" % (product, colors))
        except (OSError, ValueError) as e:
            errors.append("hero %s: %s is not a picture (%s)" % (product, path.name, e))
    shown = {hero_name(h) + ".webp" for h in m["hero"]}
    expected = shown | language_files(shown) | {HERO_MANIFEST}
    if out.is_dir():
        for extra in sorted({p.name for p in out.iterdir()} - expected):
            errors.append("%s/%s is in the folder but in no hero" % (out.name, extra))
    if total > spec["total_bytes"]:
        errors.append("the hero pictures are %d bytes together, the budget is %d" % (total, spec["total_bytes"]))
    if errors:
        print("\n".join("FAIL " + e for e in errors), file=sys.stderr)
        return 1
    print("site heroes ok: %d pictures, %d bytes" % (len(m["hero"]), total))
    return 0


def take_option(argv, name, env=None):
    """Removes `name <value>` from argv and returns the value, else the environment's, else None."""
    if name in argv:
        i = argv.index(name)
        if i + 1 >= len(argv):
            sys.exit("%s needs a value" % name)
        value = argv[i + 1]
        del argv[i:i + 2]
        return value
    return os.environ.get(env) if env else None


def main(argv):
    argv = list(argv)
    if len(argv) < 2 or argv[1] in ("-h", "--help"):
        print(__doc__)
        return 0
    cmd = argv[1]
    only_text = take_option(argv, "--only", "SITE_SCREENS_ONLY")
    jobs_text = take_option(argv, "--jobs", "SITE_SCREENS_JOBS")
    dump = take_option(argv, "--dump", "SITE_SCREENS_DUMP")
    lang = take_option(argv, "--lang", "SITE_SCREENS_LANG")
    if dump and dump not in DUMPS:
        sys.exit("--dump takes one of: " + ", ".join(DUMPS))
    try:
        m = load()
        only = parse_only(m, only_text)
        if lang and lang != "en":
            m = in_language(m, lang)
    except DataError as e:
        print("FAIL scripts/site_screens.toml:\n" + str(e), file=sys.stderr)
        return 1
    try:
        jobs = int(jobs_text) if jobs_text else 1
    except ValueError:
        sys.exit("--jobs takes a whole number")
    if jobs < 1:
        sys.exit("--jobs takes a number of 1 or more")
    if cmd == "list":
        for app, scene in scenes_of(m, only, heroes=True):
            print("%s\t%s\t%s\t%dx%d@%dx\t%s" % (app["package"], app["slug"], scene["id"], scene["width"], scene["height"], scene["scale"], scene["name"]))
        return 0
    if cmd == "cargo-packages":
        # what `cargo build -p` takes: the app is named by its identity, the package may have another name
        for package in sorted({cargo_package_of(app["package"]) for app, _ in scenes_of(m, only, heroes=True)}):
            print(package)
        return 0
    if cmd == "features":
        # the features some package needs for its binary, as cargo takes them: package/feature,package/feature
        wanted = {(cargo_package_of(app["package"]), f) for app, _ in scenes_of(m, only, heroes=True) for f in app.get("features", [])}
        print(",".join("%s/%s" % pair for pair in sorted(wanted)))
        return 0
    if cmd == "check-data":
        errors = check_data(m)
        if errors:
            print("\n".join("FAIL " + e for e in errors), file=sys.stderr)
            return 1
        print("site screens data ok: %d scenes and %d hero scenes of %d apps, %d heroes" % (len(scenes_of(m)), len(scenes_of(m, heroes=True)) - len(scenes_of(m)), len(m["app"]), len(m.get("hero", []))))
        return 0
    if cmd == "scenarios" and len(argv) == 3:
        cmd_scenarios(m, argv[2], only, dump)
        return 0
    if cmd == "run" and len(argv) == 5:
        return cmd_run(m, argv[2], argv[3], argv[4], jobs)
    if cmd == "pack" and len(argv) == 4:
        m, left_out = without_hidden_apps(m)
        if left_out:
            print("left out, the apps the site map hides: %s" % ", ".join(left_out))
        return cmd_pack(m, argv[2], argv[3], only)
    if cmd == "check" and len(argv) == 3:
        m, _ = without_hidden_apps(m)
        return cmd_check(m, argv[2], only)
    if cmd == "cuts" and len(argv) == 3:
        m, _ = without_hidden_apps(m)
        return cmd_cuts(m, argv[2])
    if cmd == "explore" and len(argv) == 4:
        return cmd_explore(m, argv[2], [p for p in argv[3].split(",") if p])
    if cmd == "contact" and len(argv) == 4:
        return cmd_contact(m, argv[2], argv[3])
    if cmd == "heroes" and len(argv) == 4:
        return cmd_heroes(m, argv[2], argv[3])
    if cmd == "check-heroes" and len(argv) == 3:
        return cmd_check_heroes(m, argv[2])
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
