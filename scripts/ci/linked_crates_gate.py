#!/usr/bin/env python3
"""Some crates may be linked by one program only. This gate stops a push in which another one gets them.

Example: the remote desktop client decodes messages of a server that nobody has checked. AzWorkspace needs it to set up a Windows server; azproxy, azci, azrun
and the mail server do not. If azci got a dependency on a crate that leads to `sspi`, this gate would say `azlin-azci reaches sspi: azlin-azci -> ... -> sspi`.

It reads Cargo.lock and asks no cargo. The lock file has the dependencies of every feature, of every system and of the tests, so a program that does not reach
a crate here does not link it in any build. (A program of the list may still not link it: a feature can be off.)

    linked_crates_gate.py [Cargo.lock]
"""
import re
import sys
from pathlib import Path

# (what, the names or the starts of the names of the crates, the crates of ours that may reach them)
RULES = [
    (
        "the remote desktop client",
        ("azlin-rdp-setup", "ironrdp*", "sspi", "winscard", "cryptoki*", "picky*"),
        {"azlin-rdp-setup", "azlin-workspace"},
    ),
]


def packages(lock: str) -> dict:
    """`name version` -> (is it ours, the keys of its dependencies)."""
    found = []
    for block in lock.split("[[package]]\n")[1:]:
        value = lambda key: (re.search(rf'^{key} = "([^"]+)"', block, re.M) or [None, None])[1]
        depends = re.search(r"^dependencies = \[\n(.*?)^\]", block, re.M | re.S)
        found.append((value("name"), value("version"), value("source"), re.findall(r'^ "([^"]+)"', depends[1], re.M) if depends else []))
    if not found:
        raise SystemExit("linked_crates_gate.py: no package in the lock file")
    of_name = {}
    for name, version, source, _ in found:
        of_name.setdefault(name, []).append((name, version, source))
    out = {}
    for name, version, source, depends in found:
        keys = []
        for text in depends:
            # `name`, `name version` or `name version (source)`: cargo writes as much as it takes to name one package
            parts = text.split(" ", 2)
            fits = [key for key in of_name.get(parts[0], []) if (len(parts) < 2 or key[1] == parts[1]) and (len(parts) < 3 or key[2] is None or parts[2][1:-1] == key[2] or key[2].startswith(parts[2][1:-1] + "#"))]
            if len(fits) != 1:
                raise SystemExit(f"linked_crates_gate.py: {name} names {text!r}, and {len(fits)} packages of the lock file fit")
            keys.append(fits[0])
        out[(name, version, source)] = keys
    return out


def is_named(crate: str, names: tuple) -> bool:
    return any(crate.startswith(name[:-1]) if name.endswith("*") else crate == name for name in names)


def ways(tree: dict, start: tuple, names: tuple):
    """The shortest way from `start` to a crate of `names`, or None."""
    seen, queue = {start: None}, [start]
    for key in queue:
        if is_named(key[0], names):
            way = []
            while key is not None:
                way.append(key[0])
                key = seen[key]
            return way[::-1]
        for next_key in tree[key]:
            if next_key not in seen:
                seen[next_key] = key
                queue.append(next_key)
    return None


def faults(lock: str, rules=None) -> list:
    tree, out = packages(lock), []
    for what, names, may in rules or RULES:
        if not any(is_named(key[0], names) for key in tree):
            out.append(f"{what}: none of its crates is in the lock file. Take the rule out of RULES, or mend the names in it.")
        for key in sorted((key for key in tree if key[2] is None), key=lambda key: key[0]):
            if key[0] not in may and (way := ways(tree, key, names)):
                out.append(f"{key[0]} reaches {way[-1]} ({what}): {' -> '.join(way)}")
    return out


def main() -> int:
    path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[2] / "Cargo.lock"
    found = faults(path.read_text(encoding="utf-8"))
    for line in found:
        print(line)
    print("linked_crates_gate.py:", f"{len(found)} programs or crates of ours get what is not for them" if found else "green")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
