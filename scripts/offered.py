#!/usr/bin/env python3
"""offered.py: which apps people get from us (apps/offered.toml).

    offered.py desktop | phone      the packages, one a line
    offered.py check                the file and the app.toml files agree
"""
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_meta  # noqa: E402

ROOT = HERE.parent
LISTS = ("desktop", "phone_only", "kept_back", "internal")


def lists(root=ROOT):
    return app_meta.read_toml(pathlib.Path(root) / "apps" / "offered.toml")


def desktop(root=ROOT):
    """The packages that are offered for a computer, in the order of the file."""
    return list(lists(root)["desktop"])


def phone(root=ROOT):
    """The packages that are offered for a phone: the ones for a computer that name a phone, and the phone's own."""
    metas = app_meta.load(root)
    by_package = {m.package: m for m in (metas.values() if isinstance(metas, dict) else metas)}
    names = [p for p in desktop(root) if {"android", "ios"} & set(by_package[p].data["app"].get("platforms", []))]
    return names + list(lists(root)["phone_only"])


def problems(root=ROOT):
    data, out, seen = lists(root), [], {}
    for name in LISTS:
        for package in data.get(name, []):
            if package in seen:
                out.append(f"{package} is in {seen[package]} and in {name}")
            seen[package] = name
    known = {app_meta.read_toml(p).get("app", {}).get("package", "") for p in pathlib.Path(root).glob("apps/*/app.toml")}
    out += [f"{p}: no apps/*/app.toml has this package" for p in seen if p not in known]
    out += [f"{p} is in no list of apps/offered.toml: say whether it is offered" for p in sorted(known - set(seen) - {""})]
    return out


def main(argv):
    if argv == ["desktop"] or argv == ["phone"]:
        print("\n".join(desktop() if argv[0] == "desktop" else phone()))
        return 0
    if argv == ["check"]:
        found = problems()
        for line in found:
            print(f"offered: {line}", file=sys.stderr)
        return 1 if found else 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
