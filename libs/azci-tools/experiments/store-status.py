#!/usr/bin/env python3
"""store-status.py [--held FILE] [azci-out]: what an upload of this dry run would do to each row of the store, in plain words.

  NEW        no row has this key: the upload writes it. When the bytes are in the store under another key (an artifact of a new patch set), only
             the row is written and no chunk is sent ("row only").
  REPLACED   a row has this key and other bytes: the upload writes the new bytes and then deletes the old chunks that no other row uses.
  UNCHANGED  a row has this key and the same bytes: the upload says "have" and sends nothing. (Its provenance text may still be updated.)
  FAILED     a tool whose build or smoke test did not pass: it is not in the list and the upload does not touch the store for it. A row of an
             older upload with the same name and version stays as it is, and the line says so.
  KEPT       rows of the store that this list does not name: the upload leaves them alone (for example artifacts of an older patch set).

The comparison is the one that upload.py makes: a tool has the key (name, version, target), an artifact the key of ARTIFACT_KEY, and "same bytes"
means the same sha384 of the plain bytes. FILE is what the store holds after the last upload (default libs/azci-tools/store-held.json: the rows of
the dry-run-list.json of the dry run that the owner approved, and the rows of the file before that this list does not name, the KEPT rows; it names
"dry_run" and "upload_run"). After every upload that file is replaced the same way. azci-out is the
folder that `store-publish.sh fetch-dry-run` or `list` makes (default <repo>/azci-out): dry-run-list.json and ingest.json. Nothing is changed and
nothing is contacted."""
import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve()
ROOT = HERE.parents[3]
DEFAULT_HELD = HERE.parents[1] / "store-held.json"
LIMIT = 300  # characters of the reason of a failed tool


def load(path):
    try:
        return json.loads(pathlib.Path(path).read_text())
    except (OSError, ValueError) as e:
        sys.exit(f"store-status.py: {path}: {e}")


def classify(objects, held_objects):
    """[(status, object, old object or None, note)] for the objects of the list, then the KEPT rows as [("KEPT", old, None, "")]."""
    held = {tuple(o["key"]): o for o in held_objects}
    held_digests = {o["digest"] for o in held_objects}
    named = set()
    rows = []
    for o in objects:
        key = tuple(o["key"])
        named.add(key)
        old = held.get(key)
        if old is None:
            note = "row only, the bytes are in the store under another key" if o["digest"] in held_digests else "new bytes"
            rows.append(("NEW", o, None, note))
        elif old["digest"] == o["digest"]:
            rows.append(("UNCHANGED", o, old, ""))
        else:
            rows.append(("REPLACED", o, old, f"was {old['digest'][:19]}.. {old['size']} bytes, is {o['size']} bytes"))
    kept = [("KEPT", o, None, "") for k, o in sorted(held.items()) if k not in named]
    return rows, kept


def failed_tools(ingest, held_objects):
    """[(record, why, older row or None)] for the tools of ingest.json that did not pass."""
    out = []
    for t in ingest.get("tools", []):
        if t.get("ok"):
            continue
        why = {k: v for k, v in t.items() if k not in ("provenance", "name", "version", "source", "ok")}
        reason = json.dumps(why, sort_keys=True) if why else "no reason recorded"
        older = [o for o in held_objects if o["key"][0] == "tools" and o["key"][1] == t["name"] and o["key"][2] == t["version"]]
        out.append((t, reason[:LIMIT], older))
    return out


def describe(o):
    key = o["key"]
    if key[0] == "tools":
        return f"tools      {key[1]} {key[2]} {key[3]}"
    return f"artifacts  {o.get('label', key[1][:26])} (patch set {key[3][:19]}..)"


def report(listing, ingest, held_listing, out=print):
    objects = listing["objects"]
    held_objects = held_listing["objects"]
    rows, kept = classify(objects, held_objects)
    failed = failed_tools(ingest, held_objects)
    count = {s: sum(1 for r in rows if r[0] == s) for s in ("NEW", "REPLACED", "UNCHANGED")}
    out(f"STORE STATUS: this list of {len(objects)} objects against the store after upload {held_listing.get('upload_run', '?')} "
        f"({len(held_objects)} rows)")
    for status in ("NEW", "REPLACED"):
        for s, o, old, note in rows:
            if s == status:
                out(f"  {status:<9}  {describe(o)}  {o['size']} bytes  {o['digest'][:19]}..  ({note})")
    for t, reason, older in failed:
        keep = (f"the store keeps its row {older[0]['digest'][:19]}.. {older[0]['size']} bytes" if older
                else "the store has no row of this name and version")
        out(f"  FAILED     tools      {t['name']} {t['version']}: {reason} ({keep}; this run writes nothing for it)")
    unchanged = [o for s, o, _, _ in rows if s == "UNCHANGED"]
    if unchanged:
        names = sorted({o["key"][1] + " " + o["key"][2] if o["key"][0] == "tools" else o.get("label", "artifact " + o["key"][1][:19]) for o in unchanged})
        out(f"  UNCHANGED  {len(unchanged)} row{'s' if len(unchanged) != 1 else ''}, nothing is sent: " + ", ".join(names[:12]) + (f", and {len(names) - 12} more" if len(names) > 12 else ""))
    if kept:
        groups = {}
        for _, o, _, _ in kept:
            g = "tools" if o["key"][0] == "tools" else f"artifacts of patch set {o['key'][3][:19]}.."
            groups[g] = groups.get(g, 0) + 1
        out("  KEPT       " + str(len(kept)) + " rows of the store that this list does not name, they stay: "
            + ", ".join(f"{n} {g}" for g, n in sorted(groups.items())))
    out(f"RESULT | store status | {count['NEW']} new, {count['REPLACED']} replaced, {count['UNCHANGED']} unchanged, {len(failed)} failed, {len(kept)} kept")
    return count, failed, kept


def main(argv):
    args = list(argv)
    held_path = DEFAULT_HELD
    if args[:1] == ["--held"]:
        if len(args) < 2:
            sys.exit("store-status.py: --held needs a file")
        held_path = pathlib.Path(args[1])
        args = args[2:]
    if len(args) > 1:
        sys.exit("usage: store-status.py [--held FILE] [azci-out]")
    out = pathlib.Path(args[0]) if args else ROOT / "azci-out"
    listing = load(out / "dry-run-list.json")
    ingest_path = out / "ingest.json"
    ingest = load(ingest_path) if ingest_path.is_file() else {"tools": []}
    if not pathlib.Path(held_path).is_file():
        print(f"STORE STATUS: {held_path} is missing, so this list cannot be compared with what the store holds. "
              f"All {len(listing['objects'])} objects are shown as they are in the list; nothing is claimed about the store.")
        print("RESULT | store status | not compared (no record of the store)")
        return 0
    report(listing, ingest, load(held_path))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
