#!/usr/bin/env python3
"""Check that every tool and artifact in a store index is in the tools-list, with its digest, and that the release key signed the list.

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

The signature is read next to the list (<list>.sig). release_check.py says which key counts: the one whose id is in install/release-key-id.

Exit codes:
  0  every store entry matches the list, and the release key signed the list
  1  drift detected (uploaded-but-not-signed, digest mismatch, or signed-but-missing), or the signature is not good
  2  usage or fetch/parse error
"""

from __future__ import annotations

import argparse
import json
import pathlib
import sys
import urllib.request
from typing import Any

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import release_check  # noqa: E402  (next to this file, from any working folder)
import release_files  # noqa: E402

# Native release binaries uploaded by server-tools.yml rather than tools-store.yml
# (present in live /v1/index.json, absent from repo store-held.json).
RELEASE_BINARIES = frozenset({"azci", "azlin-verify"})
USER_AGENT = "azci-tools-check/1"
# The key of an artifact, as store-held.json, /v1/index.json and a "module" line of the list order it; the digest follows.
ARTIFACT_KEY = ("module", "engine", "patch_set", "compiler", "settings", "target", "cpu")
Artifacts = dict[tuple[str, ...], str]
# The target of a line that says a tool was withdrawn begins with this (libs/azci/src/tools_list.rs).
WITHDRAWN = "withdrawn/"


def off_the_list(name: str, target: str) -> bool:
    """True for a text that is signed by itself, for example the manifest of a release (azci-install, manifest) or the tools list. Same rule as is_signed_text
    in libs/azci/src/tools_list.rs."""
    if name == "azlin-tools-list":
        return target in ("list", "list.sig")
    return name.endswith("-install") and target in ("manifest", "manifest.sig")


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


def parse_index_tools_and_artifacts(data: dict[str, Any]) -> tuple[dict[tuple[str, str, str], str], Artifacts]:
    """Return ({(name, version, target): digest}, {the seven key columns: digest}) from /v1/index.json or store-held.json."""
    tools: dict[tuple[str, str, str], str] = {}
    artifacts: Artifacts = {}
    if "objects" in data and isinstance(data["objects"], list):
        # store-held.json format
        for obj in data["objects"]:
            key = obj.get("key") or []
            if not isinstance(key, list) or not key:
                continue
            if key[0] == "tools" and len(key) >= 4:
                name, version, target = str(key[1]), str(key[2]), str(key[3])
                if off_the_list(name, target):
                    continue
                tools[(name, version, target)] = str(obj.get("digest", ""))
            elif key[0] == "artifacts":
                if len(key) != 1 + len(ARTIFACT_KEY):
                    raise ValueError(f"malformed artifact key: {key!r}")
                artifacts[tuple(str(k) for k in key[1:])] = str(obj.get("digest", ""))
        return tools, artifacts

    if "tools" in data and isinstance(data["tools"], list):
        # /v1/index.json format
        for row in data["tools"]:
            name = str(row.get("name", ""))
            version = str(row.get("version", ""))
            target = str(row.get("target", ""))
            if off_the_list(name, target):
                continue
            tools[(name, version, target)] = str(row.get("digest", ""))
        tables = data.get("tables") or {}
        if isinstance(tables, dict):
            art_table = tables.get("artifacts") or {}
            if isinstance(art_table, dict) and isinstance(art_table.get("rows"), list):
                for row in art_table["rows"]:
                    artifacts[tuple(str(row.get(k, "")) for k in ARTIFACT_KEY)] = str(row.get("digest", ""))
        return tools, artifacts

    raise ValueError("unrecognized index format: expected 'tools' (/v1/index.json) or 'objects' (store-held.json)")


def parse_tools_list(text: str) -> tuple[str, dict[tuple[str, str, str], str], Artifacts]:
    """Parse `azlin-tools-list 1` text -> (serial, {(name, version, target): digest}, {the seven key columns: digest})."""
    serial = ""
    tools: dict[tuple[str, str, str], str] = {}
    modules: Artifacts = {}
    header_seen = False
    for line in text.splitlines():
        if line == "azlin-tools-list 1":
            header_seen = True
        elif line.startswith("serial "):
            serial = line.split(None, 1)[1].strip()
        elif line.startswith("tool "):
            parts = line.split()
            if len(parts) != 6:
                raise ValueError(f"malformed tool line: {line!r}")
            # a node takes the first line of a key: a second one would be checked here and never used there
            if tuple(parts[1:4]) in tools:
                raise ValueError(f"two lines for one tool: {line!r}")
            tools[(parts[1], parts[2], parts[3])] = parts[4]
        elif line.startswith("module "):
            parts = line.split()
            if len(parts) != 2 + len(ARTIFACT_KEY):
                raise ValueError(f"malformed module line: {line!r}")
            if tuple(parts[1:-1]) in modules:
                raise ValueError(f"two lines for one module: {line!r}")
            modules[tuple(parts[1:-1])] = parts[-1]
    if not header_seen:
        raise ValueError("missing 'azlin-tools-list 1' header")
    return serial, tools, modules


def tool_variables(text: str) -> dict[tuple[str, str, str], set[str]]:
    """The names of the variables that azci fills from the secret store for a tool, the last word of its line ("-" for none)."""
    lines = (line.split() for line in text.splitlines() if line.startswith("tool "))
    return {tuple(w[1:4]): set() if w[5] == "-" else set(w[5].split(",")) for w in lines}


def index_variables(data: dict[str, Any]) -> dict[tuple[str, str, str], set[str]]:
    """The same from /v1/index.json; store-held.json does not have them."""
    out = {}
    for row in data.get("tools") or []:
        env = row.get("env") or "[]"
        out[(str(row["name"]), str(row["version"]), str(row["target"]))] = set(json.loads(env) if isinstance(env, str) else env)
    return out


def withdrawn_digests() -> set[str]:
    record = pathlib.Path(__file__).resolve().parent / "tools-withdrawn.json"
    return {entry["digest"] for entry in json.loads(record.read_text())["withdrawn"]}


def left_off(file: pathlib.Path = pathlib.Path(__file__).resolve().parent / "tools-gone.json") -> dict[tuple[str, str, str], dict[str, str]]:
    """{(name, version, target): entry} of tools-gone.json: the tools of the store that the list does not name, each with the reason and with the line
    that takes its place. An entry that does not say both is an error."""
    out: dict[tuple[str, str, str], dict[str, str]] = {}
    for entry in json.loads(file.read_text())["gone"]:
        key = (entry["name"], entry["version"], entry["target"])
        if key in out:
            raise ValueError(f"{file.name} names {' '.join(key)} twice")
        if not entry["reason"].strip() or len(entry["instead"].split()) != 3 or not entry["digest"].startswith("sha384:"):
            raise ValueError(f"{file.name}: {' '.join(key)} needs a digest, a reason and `instead` (name, version and target of the line in its place)")
        out[key] = entry
    return out


def pinned_patch_sets() -> set[str]:
    """The patch sets of the engines that tools.json pins: a compiled module of another one is loaded by no azci of this commit."""
    tools = json.loads((pathlib.Path(__file__).resolve().parent / "tools.json").read_text())["tools"]
    sets = {str(engine["patch_set"]) for tool in tools if tool["name"] == "wasmer" for engine in tool["engines"].values()}
    if not sets:
        raise ValueError("tools.json pins no engine: every compiled module would count as one of an engine before")
    return sets


def rows_by_key(index_data: dict[str, Any]) -> dict[tuple[str, str, str], dict[str, Any]]:
    """The rows of the tools by (name, version, target), from the index of the live store or from store-held.json."""
    if "objects" in index_data:
        found = [dict(zip(("name", "version", "target"), o["key"][1:4]), digest=o["digest"], size=o.get("size")) for o in index_data["objects"] if o["key"][0] == "tools"]
    else:
        found = index_data.get("tools", [])
    return {(str(r["name"]), str(r["version"]), str(r["target"])): r for r in found}


def settle_release_files(report: dict[str, Any], index_data: dict[str, Any], fault_of: Any) -> None:
    """Checks every row of "uploaded_not_signed" against the signed manifest of its release and sorts it.

    Example: azproxy 2026122401 with a good manifest moves to "files_of_a_signed_release". A file whose release has no manifest stays in
    "uploaded_not_signed" and gets the reason under "why". `fault_of(row, rows)` returns None for a good file, see release_files.fault_of()."""
    store, left, good = rows_by_key(index_data), [], []
    for row in report["uploaded_not_signed"]:
        fault = fault_of(store[(row["name"], row["version"], row["target"])], store)
        if fault is None:
            good.append(f"{row['name']} {row['version']} {row['target']}")
        else:
            left.append({**row, "why": fault.value})
    report["uploaded_not_signed"], report["files_of_a_signed_release"] = left, good
    report["ok"] = not any(report[part] for part in ("uploaded_not_signed", "signed_not_in_store", "digest_mismatches", "artifact_differences", "variable_differences"))


def compare_store_and_list(
    index_data: dict[str, Any], list_text: str, *, allow_missing_release_rows: bool = False, withdrawn: frozenset[str] | set[str] = frozenset(),
    patch_sets: frozenset[str] | set[str] | None = None, gone: dict[tuple[str, str, str], dict[str, str]] | None = None,
) -> dict[str, Any]:
    index_tools, index_artifacts = parse_index_tools_and_artifacts(index_data)
    serial, list_tools, list_artifacts = parse_tools_list(list_text)
    # a withdrawn tool stays in the store and is off the list, or on it with the reason
    kept = sorted(" ".join(k) for k, d in index_tools.items() if d in withdrawn)
    index_tools = {k: d for k, d in index_tools.items() if d not in withdrawn}
    list_tools = {k: d for k, d in list_tools.items() if not k[2].startswith(WITHDRAWN)}
    # one that tools-gone.json names, with this digest, may be off the list
    off = {k for k in index_tools.keys() - list_tools.keys() if k in (gone or {}) and gone[k]["digest"] == index_tools[k]}
    index_tools = {k: d for k, d in index_tools.items() if k not in off}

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
    # a compiled module of an engine that is not pinned any more stays in the store and may be off the list; None: every module has to be on it
    at = ARTIFACT_KEY.index("patch_set")
    retired = {k for k in index_artifacts.keys() - list_artifacts.keys() if patch_sets is not None and k[at] not in patch_sets}
    artifact_differences = [
        {"key": list(k), "index_digest": index_artifacts.get(k), "list_digest": list_artifacts.get(k)}
        for k in sorted(index_artifacts.keys() | list_artifacts.keys())
        if k not in retired and index_artifacts.get(k) != list_artifacts.get(k)
    ]
    listed, stored = tool_variables(list_text), index_variables(index_data)
    variable_differences = [
        {"name": k[0], "version": k[1], "target": k[2], "index": sorted(stored[k]), "list": sorted(listed[k])}
        for k in sorted(listed.keys() & stored.keys())
        if k in list_tools and listed[k] != stored[k]
    ]
    ok = not unsigned and not missing_from_store and not mismatched and not artifact_differences and not variable_differences
    return {
        "ok": ok,
        "serial": serial,
        "index_tools": len(index_tools),
        "list_tools": len(list_tools),
        "index_artifacts": len(index_artifacts),
        "list_artifacts": len(list_artifacts),
        "uploaded_not_signed": unsigned,
        "signed_not_in_store": missing_from_store,
        "digest_mismatches": mismatched,
        "artifact_differences": artifact_differences,
        "variable_differences": variable_differences,
        "withdrawn_in_store": kept,
        "left_off_the_list": sorted(" ".join(k) for k in off),
        "retired_artifacts_in_store": len(retired),
    }


def main(argv: list[str] | None = None) -> int:
    here = pathlib.Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description="Fail if uploaded tools are missing from the signed tools-list.")
    parser.add_argument("--index", default=str(here / "store-held.json"), help="Path or URL to store-held.json or /v1/index.json")
    parser.add_argument("--list", dest="tools_list", default=None, help="Path or URL to tools-list (defaults to newest libs/azci-tools/tools-list/tools-list-*)")
    parser.add_argument("--allow-missing-release-rows", action="store_true", help="Ignore azci/azlin-verify missing from store-held.json (never set for live /v1/index.json)")
    parser.add_argument("--key", default=None, help="File with the release public key (default: the key of the live install script; its id is checked either way)")
    parser.add_argument("--json", action="store_true", help="Print result as JSON")
    args = parser.parse_args(argv)

    try:
        list_target = args.tools_list or str(latest_local_list(here / "tools-list"))
        index_data = json.loads(read_source(args.index).decode("utf-8"))
        list_bytes = read_source(list_target)
        list_text = list_bytes.decode("utf-8")
        report = compare_store_and_list(index_data, list_text, allow_missing_release_rows=args.allow_missing_release_rows, withdrawn=withdrawn_digests(),
                                        patch_sets=pinned_patch_sets(), gone=left_off())
        report["signature"], keys = "good", []

        def verify(text: bytes, signature: bytes) -> None:
            if not keys:
                keys.append(release_check.release_key(args.key))
            release_check.verify(keys[0], text, signature)

        settle_release_files(report, index_data, lambda row, store: release_files.fault_of(row, store, release_files.reader(store), verify))
        try:
            verify(list_bytes, read_source(list_target + ".sig"))
        except release_check.Refused as why:
            report.update(ok=False, signature=str(why))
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
        if report["withdrawn_in_store"]:
            print(f"withdrawn, no node takes them: {', '.join(report['withdrawn_in_store'])}")
        if report["left_off_the_list"]:
            print(f"in the store and left off the list, each named with its reason in tools-gone.json: {len(report['left_off_the_list'])}")
        if report["retired_artifacts_in_store"]:
            print(f"not on the list and not compared: {report['retired_artifacts_in_store']} modules of engines that are not pinned")
        if report["files_of_a_signed_release"]:
            print(f"not on the list, each read and found in the signed manifest of its release: {len(report['files_of_a_signed_release'])}")
        if report["uploaded_not_signed"]:
            print(f"UPLOADED BUT NOT SIGNED ({len(report['uploaded_not_signed'])}):")
            for row in report["uploaded_not_signed"]:
                print(f"  - {row['name']} {row['version']} {row['target']} {row['digest']} ({row['why']})")
        if report["digest_mismatches"]:
            print(f"DIGEST MISMATCHES ({len(report['digest_mismatches'])}):")
            for row in report["digest_mismatches"]:
                print(f"  - {row['name']} {row['version']} {row['target']}: index={row['index_digest']} list={row['list_digest']}")
        if report["signed_not_in_store"]:
            print(f"SIGNED BUT MISSING FROM STORE ({len(report['signed_not_in_store'])}):")
            for row in report["signed_not_in_store"]:
                print(f"  - {row['name']} {row['version']} {row['target']} {row['digest']}")
        if report["artifact_differences"]:
            print(f"ARTIFACTS THAT DIFFER ({len(report['artifact_differences'])}):")
            for row in report["artifact_differences"]:
                print(f"  - {' '.join(row['key'])}: index={row['index_digest']} list={row['list_digest']}")
        if report["variable_differences"]:
            print(f"VARIABLES THAT DIFFER ({len(report['variable_differences'])}):")
            for row in report["variable_differences"]:
                print(f"  - {row['name']} {row['version']} {row['target']}: index={row['index']} list={row['list']}")
        if report["signature"] != "good":
            print(f"SIGNATURE: {report['signature']}")
        if report["ok"]:
            print("ok: every other tool and artifact matches the tools-list, and the release key signed it")
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
