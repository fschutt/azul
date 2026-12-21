#!/usr/bin/env python3
"""Check that every tool (and artifact) in a store index is signed in tools-list.

Catches the "uploaded but not signed" drift where objects land in Turso
(`/v1/index.json` or `store-held.json`) before `sign-tools-list.sh` publishes
a new signed `tools-list` serial.

Usage:
  python3 libs/azci-tools/check_tools_list_signed.py \
      --index libs/azci-tools/store-held.json \
      --list libs/azci-tools/tools-list/tools-list-2026121901

  python3 libs/azci-tools/check_tools_list_signed.py \
      --index https://tools.azlin.io/v1/index.json \
      --list https://tools.azlin.io/v1/tools-list

Exit codes:
  0  every store entry matches the signed list (no missing, unsigned, or mismatched entries)
  1  drift detected (uploaded-but-not-signed, digest mismatch, or signed-but-missing)
  2  usage or fetch/parse error
"""

from __future__ import annotations

import argparse
import json
import pathlib
import sys
import urllib.request
from typing import Any

# Self-referential metadata rows that live in the `tools` table but are not listed
# inside `azlin-tools-list` itself.
SELF_ROWS = frozenset({"azci-install", "azlin-tools-list"})
# Native release binaries uploaded by server-tools.yml rather than tools-store.yml
# (present in live /v1/index.json, absent from repo store-held.json).
RELEASE_BINARIES = frozenset({"azci", "azlin-verify"})
USER_AGENT = "azci-tools-check/1"


def read_source(target: str, timeout: int = 15) -> bytes:
    if target.startswith(("https://", "http://")):
        req = urllib.request.Request(target, headers={"User-Agent": USER_AGENT})
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.read()
    return pathlib.Path(target).read_bytes()


def latest_local_list(tools_list_dir: pathlib.Path) -> pathlib.Path:
    candidates = sorted(
        p for p in tools_list_dir.iterdir() if p.is_file() and p.name.startswith("tools-list-") and not p.name.endswith(".sig")
    )
    if not candidates:
        raise FileNotFoundError(f"no tools-list-* files found in {tools_list_dir}")
    return candidates[-1]


def parse_index_tools_and_artifacts(data: dict[str, Any]) -> tuple[dict[tuple[str, str, str], str], int]:
    """Return ({(name, version, target): digest}, artifact_count) from /v1/index.json or store-held.json."""
    tools: dict[tuple[str, str, str], str] = {}
    artifacts = 0
    if "objects" in data and isinstance(data["objects"], list):
        # store-held.json format
        for obj in data["objects"]:
            key = obj.get("key") or []
            if not isinstance(key, list) or not key:
                continue
            if key[0] == "tools" and len(key) >= 4:
                name, version, target = str(key[1]), str(key[2]), str(key[3])
                if name in SELF_ROWS:
                    continue
                tools[(name, version, target)] = str(obj.get("digest", ""))
            elif key[0] == "artifacts":
                artifacts += 1
        return tools, artifacts

    if "tools" in data and isinstance(data["tools"], list):
        # /v1/index.json format
        for row in data["tools"]:
            name = str(row.get("name", ""))
            version = str(row.get("version", ""))
            target = str(row.get("target", ""))
            if name in SELF_ROWS:
                continue
            tools[(name, version, target)] = str(row.get("digest", ""))
        tables = data.get("tables") or {}
        if isinstance(tables, dict):
            art_table = tables.get("artifacts") or {}
            if isinstance(art_table, dict) and isinstance(art_table.get("rows"), list):
                artifacts = len(art_table["rows"])
        return tools, artifacts

    raise ValueError("unrecognized index format: expected 'tools' (/v1/index.json) or 'objects' (store-held.json)")


def parse_tools_list(text: str) -> tuple[str, dict[tuple[str, str, str], str], int]:
    """Parse `azlin-tools-list 1` text -> (serial, {(name, version, target): digest}, module_count)."""
    serial = ""
    tools: dict[tuple[str, str, str], str] = {}
    modules = 0
    header_seen = False
    for line in text.splitlines():
        if line == "azlin-tools-list 1":
            header_seen = True
        elif line.startswith("serial "):
            serial = line.split(None, 1)[1].strip()
        elif line.startswith("tool "):
            parts = line.split()
            if len(parts) < 5:
                raise ValueError(f"malformed tool line: {line!r}")
            tools[(parts[1], parts[2], parts[3])] = parts[4]
        elif line.startswith(("module ", "artifact ")):
            modules += 1
    if not header_seen:
        raise ValueError("missing 'azlin-tools-list 1' header")
    return serial, tools, modules


def compare_store_and_list(index_data: dict[str, Any], list_text: str, *, allow_missing_release_rows: bool = False) -> dict[str, Any]:
    index_tools, index_artifacts = parse_index_tools_and_artifacts(index_data)
    serial, list_tools, list_artifacts = parse_tools_list(list_text)

    unsigned = [
        {"name": k[0], "version": k[1], "target": k[2], "digest": index_tools[k]}
        for k in sorted(index_tools.keys() - list_tools.keys())
    ]
    missing_from_store = [
        {"name": k[0], "version": k[1], "target": k[2], "digest": list_tools[k]}
        for k in sorted(list_tools.keys() - index_tools.keys())
        if not (allow_missing_release_rows and k[0] in RELEASE_BINARIES)
    ]
    mismatched = [
        {
            "name": k[0],
            "version": k[1],
            "target": k[2],
            "index_digest": index_tools[k],
            "list_digest": list_tools[k],
        }
        for k in sorted(index_tools.keys() & list_tools.keys())
        if index_tools[k] != list_tools[k]
    ]
    artifact_count_mismatch = index_artifacts != list_artifacts
    ok = not unsigned and not missing_from_store and not mismatched and not artifact_count_mismatch
    return {
        "ok": ok,
        "serial": serial,
        "index_tools": len(index_tools),
        "list_tools": len(list_tools),
        "index_artifacts": index_artifacts,
        "list_artifacts": list_artifacts,
        "uploaded_not_signed": unsigned,
        "signed_not_in_store": missing_from_store,
        "digest_mismatches": mismatched,
        "artifact_count_mismatch": artifact_count_mismatch,
    }


def main(argv: list[str] | None = None) -> int:
    here = pathlib.Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description="Fail if uploaded tools are missing from the signed tools-list.")
    parser.add_argument("--index", default=str(here / "store-held.json"), help="Path or URL to store-held.json or /v1/index.json")
    parser.add_argument("--list", dest="tools_list", default=None, help="Path or URL to tools-list (defaults to newest libs/azci-tools/tools-list/tools-list-*)")
    parser.add_argument("--allow-missing-release-rows", action="store_true", help="Ignore azci/azlin-verify missing from store-held.json (never set for live /v1/index.json)")
    parser.add_argument("--json", action="store_true", help="Print result as JSON")
    args = parser.parse_args(argv)

    try:
        list_target = args.tools_list or str(latest_local_list(here / "tools-list"))
        index_data = json.loads(read_source(args.index).decode("utf-8"))
        list_text = read_source(list_target).decode("utf-8")
        report = compare_store_and_list(index_data, list_text, allow_missing_release_rows=args.allow_missing_release_rows)
    except Exception as exc:  # noqa: BLE001
        print(f"check_tools_list_signed: error: {exc}", file=sys.stderr)
        return 2

    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(
            f"tools-list serial {report['serial']}: "
            f"index={report['index_tools']} tools / {report['index_artifacts']} artifacts, "
            f"list={report['list_tools']} tools / {report['list_artifacts']} artifacts"
        )
        if report["uploaded_not_signed"]:
            print(f"UPLOADED BUT NOT SIGNED ({len(report['uploaded_not_signed'])}):")
            for row in report["uploaded_not_signed"]:
                print(f"  - {row['name']} {row['version']} {row['target']} {row['digest']}")
        if report["digest_mismatches"]:
            print(f"DIGEST MISMATCHES ({len(report['digest_mismatches'])}):")
            for row in report["digest_mismatches"]:
                print(f"  - {row['name']} {row['version']} {row['target']}: index={row['index_digest']} list={row['list_digest']}")
        if report["signed_not_in_store"]:
            print(f"SIGNED BUT MISSING FROM STORE ({len(report['signed_not_in_store'])}):")
            for row in report["signed_not_in_store"]:
                print(f"  - {row['name']} {row['version']} {row['target']} {row['digest']}")
        if report["artifact_count_mismatch"]:
            print(f"ARTIFACT COUNT MISMATCH: index={report['index_artifacts']} list={report['list_artifacts']}")
        if report["ok"]:
            print("ok: every tool and artifact matches the signed tools-list")
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
