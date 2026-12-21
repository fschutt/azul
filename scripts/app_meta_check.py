#!/usr/bin/env python3
"""app_meta_check.py: checks the metadata file of every app (standard library only).

Each app keeps `<dir>/app.toml` and `<dir>/icon.svg` next to its crate; `apps/app_common.toml` holds what all apps share,
including the store limits in `[limits]`. The layout is described in doc/app_metadata.md, the reader is scripts/app_meta.py.

    python3 -I scripts/app_meta_check.py [repo root]

Every app has its id `io.azlin.<slug>`, its names, a purpose for every permission and an icon; an app that ships has the store texts too.
No file that names an app may hold an id of the time before (`com.azul.*`, `org.azul.*`: a phone would take the app for another one, and its
data would be gone). Prints one `PROBLEM <file>: <text>` line per problem and a last line with the count. Exits 1 when a problem is found.
"""
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import app_icons  # noqa: E402
import app_meta  # noqa: E402

LISTS = ("scripts/demo_apps.toml",)
OLD_APP_ID = re.compile(r"\b(?:com|org)\.azul\.Az[A-Z]\w*")
OLD_ID = re.compile(r"\b(?:com|org)\.azul\.[A-Za-z]\w*")


def store_problems(meta):
    """The texts of the stores against the limits of apps/app_common.toml."""
    lim, found = meta.common["limits"], []
    limits = {
        "name": min(lim["apple_name"], lim["play_title"]),
        "subtitle": lim["apple_subtitle"],
        "short_description": lim["play_short_description"],
        "description": min(lim["apple_description"], lim["play_full_description"]),
        "keywords": lim["apple_keywords"],
    }
    for field, limit in limits.items():
        for lang in meta.langs:
            text = meta.text(field, lang)
            if not text:
                found.append(f"{field}.{lang} is missing")
            elif len(text) > limit:
                found.append(f"{field}.{lang} is {len(text)} characters, the limit is {limit}")
    return found


def icon_problems(folder, is_app=True):
    path = folder / "icon.svg"
    if not path.is_file():
        return ["icon.svg is missing"]
    if app_icons.VIEW_BOX not in path.read_text(encoding="utf-8"):
        return [f"icon.svg does not have {app_icons.VIEW_BOX}"]
    if is_app:
        picture = folder / "icon.png"
        if not picture.is_file():
            return ["icon.png is missing (python3 -I scripts/app_icons.py window)"]
        if app_icons.drawn_from(picture.read_bytes()) != app_icons.svg_sha256(folder):
            return ["icon.png is of another icon.svg (python3 -I scripts/app_icons.py window)"]
    return []


def scripts_with_old_ids(root):
    """The scripts and workflows that call one of our apps by an id of the time before: the app they ask for is not on the phone. A test may
    hold one, to show that it is refused."""
    found = []
    for path in sorted([*(root / "scripts").rglob("*.py"), *(root / "scripts").rglob("*.sh"), *(root / ".github" / "workflows").glob("*.yml")]):
        if path.name.startswith("test_"):
            continue
        for n, line in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
            if OLD_APP_ID.search(line):
                found.append((path.relative_to(root).as_posix(), f"line {n}: {OLD_APP_ID.search(line).group(0)} (app_meta.py has the id of today)"))
    return found


def old_ids(path):
    """The ids of the time before in a file: ["line 12: com.azul.X"]. The Java packages of the engine are no ids and in none of these files."""
    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    return [f"line {n}: {m.group(0)} (an app of ours is io.azlin.<slug>)" for n, line in enumerate(lines, 1) for m in OLD_ID.finditer(line)]


def source_problems(folder):
    """A program says the id and shows the icon of its app.toml (libs/app-identity), and none types an id of its own."""
    found, named = [], False
    for path in sorted((folder / "src").rglob("*.rs")):
        text = path.read_text(encoding="utf-8", errors="replace")
        named = named or "azlin_app_identity::this_app!()" in text
        if re.search(r"\.with_app_id\(\s*\"", text):
            found.append(f"{path.relative_to(folder).as_posix()} types an app id: azlin_app_identity::this_app!() takes it from app.toml")
    if (folder / "src").is_dir() and not named:
        found.append("the program does not start through azlin_app_identity::this_app!().create_app(..)")
    return found


def problems(root=app_meta.ROOT):
    """[(file, text)]"""
    root, found, slugs = pathlib.Path(root), [], {}
    try:
        common = app_meta.read_toml(root / app_meta.COMMON)
    except app_meta.MetaError as e:
        return [(app_meta.COMMON, str(e))]
    for path in app_meta.files(root):
        rel = path.relative_to(root).as_posix()
        folder = path.parent.relative_to(root).as_posix()
        try:
            meta = app_meta.AppMeta(app_meta.read_toml(path), common, path)
        except app_meta.MetaError as e:
            found.append((rel, str(e)))
            continue
        texts = []
        if meta.slug in slugs:
            texts.append(f"slug {meta.slug!r} is also used by {slugs[meta.slug]}")
        slugs[meta.slug] = rel
        if meta.dir != folder:
            texts.append(f"dir {meta.dir!r} differs from the folder {folder!r}")
        if meta.ships or meta.id or folder.startswith("apps/"):      # a preview window under libs/ is no app of its own: slug and icon only
            texts += app_meta.build_problems(meta)
        if meta.ships:
            texts += store_problems(meta)
        texts += icon_problems(path.parent, bool(meta.id)) + old_ids(path)
        if meta.id:
            texts += source_problems(path.parent)
        found += [(rel, text) for text in texts]
    for name in LISTS:
        if (root / name).is_file():
            found += [(name, text) for text in old_ids(root / name)]
    return found + scripts_with_old_ids(root)


def main(argv):
    root = pathlib.Path(argv[0]).resolve() if argv else app_meta.ROOT
    found = problems(root)
    for rel, text in found:
        print(f"PROBLEM {rel}: {text}")
    print(f"app_meta_check: {len(app_meta.files(root))} app files, {len(found)} problems")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
