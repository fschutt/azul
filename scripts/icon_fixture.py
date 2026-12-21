"""icon_fixture.py: pictures for the tests that pack an app. The preflight host has no SVG renderer, and a test needs none: it packs these
pictures (a gradient of the right size) through AZ_APP_ICONS, the way a build job packs what the plan job drew."""
import pathlib
import tempfile

import app_bundle
import app_icons
import app_meta


def picture(size, seed=0, alpha=True):
    row = b"".join(bytes(((x * 255 // size + seed) & 255, 255 - x * 255 // size, 128, 255)) for x in range(size))
    return app_icons.png_write([row] * size, alpha)


def write(folder, packages=()):
    """<folder>/<slug>/<variant>-<size>.png of every app (or of `packages`)."""
    made = {size: picture(size) for size in sorted({z for _, z in app_icons.ALL_JOBS})}
    opaque = {size: picture(size, alpha=False) for size in app_icons.VARIANTS["bleed"][1]}
    for meta in app_meta.load().values():
        if meta.id and (not packages or meta.package in packages):
            for variant, size in app_icons.ALL_JOBS:
                path = pathlib.Path(folder) / meta.slug / f"{variant}-{size}.png"
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(made[size] if variant != "bleed" else opaque[size])
    return str(folder)


def stage_app(folder, name, libs=()):
    """What a macOS job stages beside the program `name` (AzNotes-macos): <name>.app.tar.gz. Nothing for a file of another system."""
    package, _, column = name.partition("-")
    if not column.startswith("macos"):
        return
    folder = pathlib.Path(folder)
    with tempfile.TemporaryDirectory() as work:
        app = app_bundle.macos_app(app_meta.of(package), folder / name, work, libs, sign=False)
        app_bundle.pack_app(app, folder / f"{name}.app.tar.gz")
