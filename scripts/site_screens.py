#!/usr/bin/env python3
"""site_screens.py: the screenshots of the Az apps for the website, from the scenes of scripts/site_screens.toml.

    site_screens.py list                          the scenes, one per line
    site_screens.py check-data                    the scene data and scripts/demo_apps.toml agree
    site_screens.py scenarios <dir>               one scenario file per scene in <dir>/<slug>/, and <dir>/plan.json
    site_screens.py run <bins> <dir> <shots>      every scenario of <dir> in its app (<bins>/<package>); the pictures land in <shots>
    site_screens.py pack <shots> <out>            the pictures of a run into <out>/<slug>/<platform>-<n>.webp and screens.json
    site_screens.py check <out>                   the packed tree: sizes, structure, bytes, manifest and files agree
    site_screens.py contact <out> <dir>           one PNG per app in <dir>: its phone pictures, then its desktop pictures, side by side

A scene is one picture of one real app. `scenarios` writes the steps that set the window up (the size of the
platform, the scale, the look), then the steps of the scene, then one take_screenshot. The CI job runs each
scenario in the app over the headless backend (AZ_E2E=<file>) and keeps the picture the run writes into
<shots>/<slug>/<platform>-<n>/. `pack` checks each picture and writes it as lossy WebP. `check` is the gate:
it fails with the name of every scene that is wrong, and never lets a blank or oversized picture through.

Python 3.11 or later (tomllib), or the tomli package. `pack` and `check` need Pillow.
"""
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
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

SCHEMA = 1
PLATFORMS = ("mobile", "desktop")
SLUG = re.compile(r"^[a-z][a-z0-9]*(-[a-z0-9]+)*$")
# The device pixels per inch of one point at scale 1: the engine's `dpi` of a window is 96 times the scale.
DPI_AT_1X = 96
# One scene, process start to the picture. A scene that needs longer is stuck: the run names it and goes on.
SCENE_TIMEOUT = 240
# A picture that is one colour, or almost one, shows nothing of the app. Real screens have a large flat
# background, so the bar is low: some structure beyond the main colour is all it asks for.
MIN_COLORS = 16
MIN_STRUCTURE = 0.02
# The height of a phone over its width, from the shortest to the tallest current one (16:9 and 20:9).
MOBILE_ASPECT = (16 / 9, 20 / 9)
# The ops a scene must not use: the scenario ends with the one picture of the scene.
FORBIDDEN_OPS = ("take_screenshot", "take_native_screenshot")
# Per-scene keys a scene may set.
SCENE_KEYS = {"platform", "name", "alt", "steps", "args", "open", "theme", "mode"}
APP_KEYS = {"package", "slug", "name", "sample", "prelude_mobile", "prelude_desktop", "scene"}
PLATFORM_KEYS = {"width", "height", "scale", "preset", "crop_top", "crop_bottom", "quality", "max_bytes"}
# The names `set_display_preset` takes (core/src/display_features.rs).
PRESETS = ("off", "pixel8", "iphone_island", "iphone_notch", "iphone_home_button", "corner_hole", "double_hole")


class DataError(Exception):
    """The scene data is wrong; the message names the place."""


def load(path=SCENES):
    """The scene data, checked and filled in: every scene has its id (<platform>-<n>), file, window and pixel size."""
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
        if package in seen_packages:
            errors.append("%s is listed twice" % where)
        seen_slugs.add(slug)
        seen_packages.add(package)
        if not app.get("name"):
            errors.append("%s needs a name" % where)
        if not isinstance(app.get("sample", True), bool):
            errors.append("%s: sample is true or false" % where)
        for key in ("prelude_mobile", "prelude_desktop"):
            for step in app.get(key, []):
                if not isinstance(step, dict) or "op" not in step:
                    errors.append("%s: a step of %s is a table with an op" % (where, key))
                elif step["op"] in FORBIDDEN_OPS:
                    errors.append("%s: %s has the step %s, the scenario takes the picture" % (where, key, step["op"]))
        counts = {p: 0 for p in PLATFORMS}
        for scene in app.get("scene", []):
            platform = scene.get("platform")
            if platform not in PLATFORMS:
                errors.append("%s: a scene has the platform %r (mobile or desktop)" % (where, platform))
                continue
            counts[platform] += 1
            n = counts[platform]
            sid = "%s-%d" % (platform, n)
            at = "%s, scene %s" % (where, sid)
            for key in sorted(set(scene) - SCENE_KEYS):
                errors.append("%s has the unknown key %s" % (at, key))
            for key in ("name", "alt"):
                if not scene.get(key):
                    errors.append("%s needs a %s" % (at, key))
            for step in scene.get("steps", []):
                if not isinstance(step, dict) or "op" not in step:
                    errors.append("%s: a step is a table with an op" % at)
                elif step["op"] in FORBIDDEN_OPS:
                    errors.append("%s: the step %s is the scenario's own, the scene ends with one picture" % (at, step["op"]))
            if not all(isinstance(a, str) for a in scene.get("args", [])):
                errors.append("%s: args are strings" % at)
            if "open" in scene and not (ROOT / scene["open"]).is_file():
                errors.append("%s: open names %s, which is not a file of the repository" % (at, scene["open"]))
            if scene.get("mode", look.get("mode")) not in ("light", "dark"):
                errors.append("%s: mode is light or dark" % at)
            spec = platforms.get(platform, {})
            scene["id"] = sid
            scene["file"] = sid + ".webp"
            # The window, and the picture: the window without the bands of its preset (the status bar and the gesture bar
            # are the system's, the engine leaves them empty). The page shows the picture at its size in points.
            scene["scale"] = spec.get("scale", 1)
            scene["preset"] = spec.get("preset", "off")
            scene["window_width"] = spec.get("width", 0)
            scene["window_height"] = spec.get("height", 0)
            scene["crop_top"] = spec.get("crop_top", 0)
            scene["crop_bottom"] = spec.get("crop_bottom", 0)
            scene["width"] = scene["window_width"]
            scene["height"] = scene["window_height"] - scene["crop_top"] - scene["crop_bottom"]
            scene["pixel_width"] = scene["width"] * scene["scale"]
            scene["pixel_height"] = scene["height"] * scene["scale"]
        for p in PLATFORMS:
            if counts[p] == 0:
                errors.append("%s has no %s scene" % (where, p))
    if errors:
        raise DataError("\n".join(errors))
    return raw


def demo_apps():
    """The apps of scripts/demo_apps.toml by package name."""
    with open(DEMO_APPS, "rb") as fh:
        m = tomllib.load(fh)
    return {a["package"]: a for a in m.get("app", [])}


def check_data(m):
    """The disagreements between the scene data and the demo list."""
    listed = demo_apps()
    errors = []
    for app in m["app"]:
        entry = listed.get(app["package"])
        if entry is None:
            errors.append("%s is not in scripts/demo_apps.toml" % app["package"])
        elif "linux" not in entry.get("platforms", []):
            errors.append("%s is not built for linux, where the pictures are taken" % app["package"])
    return errors


def scenes_of(m):
    """Every scene as (app, scene), in the order of the data."""
    return [(app, scene) for app in m["app"] for scene in app.get("scene", [])]


def scenario(m, app, scene):
    """The scenario of one scene: the window, the look, the steps of the scene, one picture."""
    look = m["look"]
    theme = scene.get("theme", look["theme"])
    mode = scene.get("mode", look["mode"])
    settle = [{"op": "wait_frame"}, {"op": "wait_frame"}, {"op": "wait_settled", "timeout_ms": 3000}]
    steps = [
        {"op": "set_display_preset", "preset": scene["preset"]},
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
    for step in app.get("prelude_" + scene["platform"], []) + scene.get("steps", []):
        steps.append(dict(step))
        steps += settle
    steps.append({"op": "take_screenshot"})
    return [{
        "name": "site_%s_%s" % (app["slug"], scene["id"]),
        "description": "%s, %s: %s" % (app["name"], scene["id"], scene["name"]),
        "steps": steps,
    }]


def app_args(m, app, scene):
    """The command line switches of one scene, after the data folder: the window, the look and the sample content."""
    look = m["look"]
    return (["--sample"] if app.get("sample", True) else []) + [
        "--size", "%dx%d" % (scene["window_width"], scene["window_height"]),
        "--theme", scene.get("theme", look["theme"]),
        "--mode", scene.get("mode", look["mode"]),
    ] + list(scene.get("args", []))


def cmd_scenarios(m, out):
    out = pathlib.Path(out)
    plan = []
    for app, scene in scenes_of(m):
        folder = out / app["slug"]
        folder.mkdir(parents=True, exist_ok=True)
        path = folder / (scene["id"] + ".json")
        path.write_text(json.dumps(scenario(m, app, scene), indent=1) + "\n", encoding="utf-8")
        plan.append({
            "package": app["package"],
            "slug": app["slug"],
            "scene": scene["id"],
            "scenario": str(path.relative_to(out)),
            "args": app_args(m, app, scene),
        })
    (out / "plan.json").write_text(json.dumps(plan, indent=1) + "\n", encoding="utf-8")
    print("%d scenarios in %s" % (len(plan), out))


def cmd_run(m, bins, out, shots):
    """Runs every scenario in its app, one process per scene on a fresh data folder: the scenes do not share a state.
    A scene that fails does not stop the others. Returns 1 when any failed, naming each."""
    bins, out, shots = pathlib.Path(bins), pathlib.Path(out), pathlib.Path(shots)
    failures = []
    by_app = {}
    for item in json.loads((out / "plan.json").read_text(encoding="utf-8")):
        who = "%s %s" % (item["slug"], item["scene"])
        binary = bins / item["package"]
        if not binary.is_file():
            failures.append("%s: no binary %s" % (who, binary))
            continue
        folder = shots / item["slug"] / item["scene"]
        folder.mkdir(parents=True, exist_ok=True)
        env = dict(os.environ)
        env.update({
            "AZ_E2E": str((out / item["scenario"]).resolve()),
            "AZ_E2E_SHOT_DIR": str(folder.resolve()),
            "AZ_BACKEND": "headless",
            "AZ_LOG": "off",
            "AZLIN_CONFIG": "off",
        })
        started = time.monotonic()
        with tempfile.TemporaryDirectory(prefix="site-screens-data-") as data:
            cmd = [str(binary.resolve()), "--data-dir", data] + item["args"]
            try:
                done = subprocess.run(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=SCENE_TIMEOUT, check=False)
                code, text = done.returncode, done.stdout.decode("utf-8", "replace")
            except subprocess.TimeoutExpired as e:
                code, text = -1, (e.stdout or b"").decode("utf-8", "replace") + "\ntimed out after %d seconds" % SCENE_TIMEOUT
        seconds = time.monotonic() - started
        by_app[item["slug"]] = by_app.get(item["slug"], 0.0) + seconds
        (shots / item["slug"] / (item["scene"] + ".log")).write_text(text, encoding="utf-8")
        pictures = len(list(folder.rglob("*.png")))
        print("scene %s: exit %d, %d picture(s), %.1f s" % (who, code, pictures, seconds), flush=True)
        if code != 0 or pictures != 1:
            failures.append("%s: exit %d, %d picture(s)" % (who, code, pictures))
            print("\n".join("    | " + line for line in text.splitlines()[-40:]), flush=True)
    for slug, seconds in by_app.items():
        print("app %s: %.1f s for its scenes" % (slug, seconds))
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
    """(colors, share of the pixels that are not the main colour): what a picture of an app has and a blank frame has not."""
    small = img.convert("RGB")
    if small.width * small.height > 400_000:
        small = small.resize((max(1, small.width // 2), max(1, small.height // 2)))
    colors = small.getcolors(maxcolors=small.width * small.height) or []
    total = sum(n for n, _ in colors)
    main = max((n for n, _ in colors), default=0)
    return len(colors), (1 - main / total) if total else 0.0


def check_picture(img, scene):
    """The reasons one picture is not fit, as a list of messages (empty: fit). `img` is the picture as it ships."""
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
    """The picture as opaque RGB: a transparent corner of the render is the page behind it, white."""
    Image = need_pillow()
    if img.mode in ("RGBA", "LA") or "transparency" in img.info:
        base = Image.new("RGB", img.size, (255, 255, 255))
        base.paste(img.convert("RGBA"), mask=img.convert("RGBA").split()[-1])
        return base
    return img.convert("RGB")


def window_size(scene):
    """The pixel size of the window the run photographs: the picture plus the bands of its preset."""
    return (scene["window_width"] * scene["scale"], scene["window_height"] * scene["scale"])


def crop_bands(img, scene):
    """The window without the bands of its preset. `None` when the window has not the size the scene declares."""
    if img.size != window_size(scene):
        return None
    top = scene["crop_top"] * scene["scale"]
    bottom = scene["crop_bottom"] * scene["scale"]
    return img.crop((0, top, img.width, img.height - bottom))


def shots_of(shots, app, scene):
    folder = pathlib.Path(shots) / app["slug"] / scene["id"]
    return sorted(folder.rglob("*.png")) if folder.is_dir() else []


def cmd_pack(m, shots, out):
    Image = need_pillow()
    out = pathlib.Path(out)
    failures = []
    for app in m["app"]:
        folder = out / app["slug"]
        folder.mkdir(parents=True, exist_ok=True)
        entries = []
        for scene in app["scene"]:
            who = "%s %s (%s)" % (app["slug"], scene["id"], scene["name"])
            found = shots_of(shots, app, scene)
            if len(found) != 1:
                failures.append("%s: %d pictures in the run, one expected" % (who, len(found)))
                continue
            with Image.open(found[0]) as raw:
                img = flat_rgb(raw)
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
            entries.append({
                "id": scene["id"],
                "platform": scene["platform"],
                "name": scene["name"],
                "alt": scene["alt"],
                "file": scene["file"],
                "width": scene["width"],
                "height": scene["height"],
                "scale": scene["scale"],
                "pixel_width": scene["pixel_width"],
                "pixel_height": scene["pixel_height"],
                "bytes": size,
            })
        manifest = {"schema": SCHEMA, "slug": app["slug"], "name": app["name"], "package": app["package"], "screens": entries}
        (folder / "screens.json").write_text(json.dumps(manifest, indent=1) + "\n", encoding="utf-8")
    if failures:
        print("\n".join("FAIL " + f for f in failures), file=sys.stderr)
        return 1
    print(report(m, out))
    return cmd_check(m, out)


def report(m, out):
    out = pathlib.Path(out)
    lines, total = [], 0
    for app in m["app"]:
        size = 0
        for scene in app["scene"]:
            path = out / app["slug"] / scene["file"]
            n = path.stat().st_size if path.exists() else 0
            size += n
            lines.append("%8d bytes  %s/%s" % (n, app["slug"], scene["file"]))
        lines.append("%8d bytes  %s in all" % (size, app["slug"]))
        total += size
    lines.append("%8d bytes  all apps" % total)
    return "\n".join(lines)


def cmd_check(m, out):
    """The packed tree against the data: every scene has its picture, the manifest tells the truth, nothing else is there."""
    Image = need_pillow()
    out = pathlib.Path(out)
    errors = []
    expected_dirs = {app["slug"] for app in m["app"]}
    if out.is_dir():
        for extra in sorted(p.name for p in out.iterdir() if p.is_dir() and p.name not in expected_dirs):
            errors.append("%s/ is in the tree but in no [[app]]" % extra)
    for app in m["app"]:
        folder = out / app["slug"]
        manifest_path = folder / "screens.json"
        if not manifest_path.is_file():
            errors.append("%s: screens.json is missing" % app["slug"])
            continue
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        if manifest.get("schema") != SCHEMA or manifest.get("slug") != app["slug"] or manifest.get("name") != app["name"]:
            errors.append("%s: screens.json names another app or schema" % app["slug"])
        listed = {e.get("id"): e for e in manifest.get("screens", [])}
        if [e.get("id") for e in manifest.get("screens", [])] != [s["id"] for s in app["scene"]]:
            errors.append("%s: screens.json lists %s, the data has %s" % (
                app["slug"], [e.get("id") for e in manifest.get("screens", [])], [s["id"] for s in app["scene"]]))
        files = {p.name for p in folder.iterdir() if p.is_file()}
        wanted = {s["file"] for s in app["scene"]} | {"screens.json"}
        for extra in sorted(files - wanted):
            errors.append("%s/%s is in the tree but in no scene" % (app["slug"], extra))
        app_bytes = 0
        for scene in app["scene"]:
            who = "%s %s (%s)" % (app["slug"], scene["id"], scene["name"])
            entry = listed.get(scene["id"])
            path = folder / scene["file"]
            if entry is None or not path.is_file():
                errors.append("%s: no picture" % who)
                continue
            for key in ("platform", "name", "alt", "file", "width", "height", "scale", "pixel_width", "pixel_height"):
                if entry.get(key) != scene[key]:
                    errors.append("%s: screens.json says %s = %r, the data says %r" % (who, key, entry.get(key), scene[key]))
            size = path.stat().st_size
            app_bytes += size
            if entry.get("bytes") != size:
                errors.append("%s: screens.json says %s bytes, the file has %d" % (who, entry.get("bytes"), size))
            spec = m["platform"][scene["platform"]]
            if size > spec["max_bytes"]:
                errors.append("%s: %d bytes, the budget of a %s picture is %d" % (who, size, scene["platform"], spec["max_bytes"]))
            with Image.open(path) as img:
                img.load()
                if img.format != "WEBP":
                    errors.append("%s: the file is %s, not WebP" % (who, img.format))
                errors += ["%s: the picture %s" % (who, p) for p in check_picture(img, scene)]
        if app_bytes > m["budget"]["app_bytes"]:
            errors.append("%s: %d bytes of pictures, the budget of an app is %d" % (app["slug"], app_bytes, m["budget"]["app_bytes"]))
    if errors:
        print("\n".join("FAIL " + e for e in errors), file=sys.stderr)
        return 1
    print("site screens ok: %d scenes of %d apps" % (len(scenes_of(m)), len(m["app"])))
    return 0


def cmd_contact(m, out, dest):
    """One picture per app for a look at the set as the front page shows it: the phone screens first, then the desktop
    screens, in one row of equal height. A tool for review (the CI job keeps them next to the artifact), not part of the site."""
    Image = need_pillow()
    out, dest = pathlib.Path(out), pathlib.Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    gap, height = 24, 900
    for app in m["app"]:
        manifest = json.loads((out / app["slug"] / "screens.json").read_text(encoding="utf-8"))
        tiles = []
        for entry in manifest["screens"]:
            with Image.open(out / app["slug"] / entry["file"]) as img:
                img = img.convert("RGB")
                tiles.append(img.resize((round(img.width * height / img.height), height), Image.LANCZOS))
        sheet = Image.new("RGB", (sum(t.width for t in tiles) + gap * (len(tiles) + 1), height + 2 * gap), (214, 218, 224))
        x = gap
        for tile in tiles:
            sheet.paste(tile, (x, gap))
            x += tile.width + gap
        sheet.save(dest / (app["slug"] + ".png"))
        print("%s: %d pictures, %dx%d" % (app["slug"], len(tiles), sheet.width, sheet.height))
    return 0


def main(argv):
    if len(argv) < 2 or argv[1] in ("-h", "--help"):
        print(__doc__)
        return 0
    cmd = argv[1]
    try:
        m = load()
    except DataError as e:
        print("FAIL scripts/site_screens.toml:\n" + str(e), file=sys.stderr)
        return 1
    if cmd == "list":
        for app, scene in scenes_of(m):
            print("%s\t%s\t%s\t%dx%d@%dx\t%s" % (app["package"], app["slug"], scene["id"], scene["width"], scene["height"], scene["scale"], scene["name"]))
        return 0
    if cmd == "check-data":
        errors = check_data(m)
        if errors:
            print("\n".join("FAIL " + e for e in errors), file=sys.stderr)
            return 1
        print("site screens data ok: %d scenes of %d apps" % (len(scenes_of(m)), len(m["app"])))
        return 0
    if cmd == "scenarios" and len(argv) == 3:
        cmd_scenarios(m, argv[2])
        return 0
    if cmd == "run" and len(argv) == 5:
        return cmd_run(m, argv[2], argv[3], argv[4])
    if cmd == "pack" and len(argv) == 4:
        return cmd_pack(m, argv[2], argv[3])
    if cmd == "check" and len(argv) == 3:
        return cmd_check(m, argv[2])
    if cmd == "contact" and len(argv) == 4:
        return cmd_contact(m, argv[2], argv[3])
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
