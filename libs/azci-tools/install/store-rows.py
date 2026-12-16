#!/usr/bin/env python3
"""store-rows.py OUT_DIR ROWS.json: the folder that upload.py reads, for rows that were built by hand.

  OUT_DIR    a folder that does not exist yet; it gets ingest.json and one link to each file
  ROWS.json  {"repo": URL, "commit": 40 hex digits, "ref": name, "rows": [{"name", "version", "target", "file", "path", "smoke"}]}
             path is the file as it is on this machine, file is the name the store keeps for it

These are the rows of the install source (the check tools, the programs, the manifest and its signature): they are
built outside ingest.sh, so nothing here is proven by a smoke test of the ingest. The text of "smoke" says what was
done instead. The files are linked, not copied. A row is stored as it is (identity): its kind is "archive" for upload.py.
Then upload.py --dry-run --list LIST OUT_DIR shows the rows, and upload.py --list LIST OUT_DIR writes them.
"""
import hashlib
import json
import os
import pathlib
import re
import sys


def main(argv):
    if len(argv) != 2:
        print(__doc__)
        return 2
    out, spec = pathlib.Path(argv[0]), json.loads(pathlib.Path(argv[1]).read_text())
    if out.exists():
        print(f"{out} exists: store-rows.py never writes into a folder that is there")
        return 2
    if not re.fullmatch(r"[0-9a-f]{40}", spec["commit"]):
        print("commit must be 40 hex digits")
        return 2
    keys, files, tools = set(), set(), []
    for row in spec["rows"]:
        key = (row["name"], row["version"], row["target"])
        if key in keys or row["file"] in files or "/" in row["file"]:
            print(f"{key}: the key or the file name is there twice")
            return 2
        keys.add(key)
        files.add(row["file"])
        path = pathlib.Path(row["path"])
        if not path.is_file():
            print(f"{path}: no such file")
            return 2
        data = path.read_bytes()
        tools.append({
            "name": row["name"], "version": row["version"], "target": row["target"], "file": row["file"],
            "source": "build", "ok": True, "sha256": hashlib.sha256(data).hexdigest(), "smoke": row["smoke"],
            "provenance": {"base": {"repo": spec["repo"], "ref": spec["ref"], "commit": spec["commit"]}, "patches": []},
        })
    out.mkdir(parents=True)
    for row in spec["rows"]:
        os.symlink(os.path.abspath(row["path"]), out / row["file"])
    (out / "ingest.json").write_text(json.dumps({"tools": tools}, indent=1) + "\n")
    print(f"{out}: {len(tools)} rows")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
