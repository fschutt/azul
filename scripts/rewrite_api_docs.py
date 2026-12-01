#!/usr/bin/env python3
"""
Extract, review, rewrite, and verify API documentation strings in api.json.

Nesting in api.json follows doc/src/api.rs:
  <version> -> api -> <module> -> doc
  <version> -> api -> <module> -> classes -> <class> -> doc
  ... -> struct_fields[*][<field>] -> doc
  ... -> enum_fields[*][<variant>] -> doc
  ... -> constructors[<ctor>] -> doc / returns.doc
  ... -> functions[<fn>] -> doc / returns.doc
  ... -> callback_typedef -> fn_args[*].doc / returns.doc

Usage:
  python3 scripts/rewrite_api_docs.py all          # copy, list, apply to copy, verify, build HTML editor
  python3 scripts/rewrite_api_docs.py list         # list all doc strings in api.json format
  python3 scripts/rewrite_api_docs.py apply        # apply REWORDINGS to the api.json copy
  python3 scripts/rewrite_api_docs.py verify       # verify rewritten copy matches REWORDINGS + style checks
  python3 scripts/rewrite_api_docs.py build-editor # generate interactive HTML editor
  python3 scripts/rewrite_api_docs.py apply-source # dry-run (or --write) sync REWORDINGS into Rust /// comments
"""

from __future__ import annotations

import argparse
import copy
import html
import json
import re
import shutil
import subprocess
from dataclasses import dataclass, asdict
from pathlib import Path
from typing import Any, Callable


REPO_ROOT = Path(__file__).resolve().parent.parent
REAL_API_JSON = REPO_ROOT / "api.json"
WORK_DIR = REPO_ROOT / "target" / "api_docs_review"
COPY_API_JSON = WORK_DIR / "api.copy.json"
REWRITTEN_API_JSON = WORK_DIR / "api.rewritten.json"
LISTING_JSON = WORK_DIR / "all_docs.json"
EDITOR_HTML = WORK_DIR / "editor.html"
DEPLOY_EDITOR_HTML = REPO_ROOT / "doc" / "target" / "deploy" / "api-doc-editor.html"


# Words in ALL CAPS that are valid technical acronyms / identifiers rather than shouting emphasis.
ALLOWED_UPPERCASE_WORDS = {
    "OS", "UI", "API", "CSS", "DOM", "HTML", "XML", "SVG", "PNG", "HVIF",
    "RGB", "RGBA", "ARGB", "BGRA", "BGR", "PDF", "URL", "URI", "HTTP", "HTTPS",
    "QUIC", "SQL", "CORS", "GL", "GPU", "CPU", "DPI", "X11", "ID", "UUID",
    "UTF", "ASCII", "JSON", "FFI", "ABI", "DLL", "IME", "RTL", "LTR", "WIP",
    "TODO", "OK", "IO", "IPC", "TCP", "UDP", "TLS", "DNS", "EOF", "NaN", "NAN",
    "FIFO", "LIFO", "SIMD", "AVX", "SSE", "NEON", "WASM", "JS", "TS", "PHP",
    "CSD", "GTK", "WIN32", "XDG", "EGL", "WGL", "CGL", "DX", "VK", "MSAA",
    "LRU", "UTF8", "UTF16", "C11", "C89", "C99", "POSIX", "BSD", "GNU",
    "GCC", "MSVC", "LLVM", "AST", "IR", "CF", "UN", "RFC", "MIME", "PEM",
    "DER", "SHA", "MD5", "AES", "HMAC", "JWT", "OAuth", "NFC", "USB", "MIDI",
    "RGB8", "RGBA8", "R8", "F32", "F64", "U8", "U16", "U32", "U64", "I8",
    "I16", "I32", "I64", "ISIZE", "USIZE",
    # Common C / OpenGL / Win32 / SVG / XML identifiers or constants when backticked
}

SHOUTING_CAPS_RE = re.compile(r"\b([A-Z]{2,}(?:-[A-Z0-9]+)*)\b")
RUSTDOC_LINK_RE = re.compile(r"\[`[^`]+`\]")


# Key format: "<version>|<module>|<class>|<kind>|<item>"
# where kind is one of:
#   module, class, field, variant, constructor, constructor_return,
#   function, function_return, callback_arg, callback_return
REWORDINGS: dict[str, list[str]] = {
    # --- First 50 documented API functions/constructors (in api.json order) ---
    "0.2.0|window|WindowCreateOptions|constructor|create": [
        "Creates window options with the given layout callback."
    ],
    "0.2.0|window|FullWindowState|function|is_window_active": [
        "Returns whether this window currently holds OS keyboard focus (the active window).",
        "Defaults to `true` when no focus state has been reported (for example, in headless or test runs).",
    ],
    "0.2.0|window|IconProviderHandle|constructor|create": [
        "Creates an empty icon provider with the default resolver."
    ],
    "0.2.0|window|IconProviderHandle|constructor|with_resolver": [
        "Creates an icon provider with a custom resolver callback."
    ],
    "0.2.0|window|IconProviderHandle|function|set_resolver": [
        "Sets the resolver callback for this icon provider."
    ],
    "0.2.0|window|IconProviderHandle|function|register_icon": [
        "Registers an icon in `pack_name` under `icon_name`, creating the pack if needed."
    ],
    "0.2.0|window|IconProviderHandle|function|unregister_icon": [
        "Removes `icon_name` from `pack_name`."
    ],
    "0.2.0|window|IconProviderHandle|function|unregister_pack": [
        "Removes all icons in `pack_name`."
    ],
    "0.2.0|window|IconProviderHandle|function|lookup": [
        "Looks up `icon_name` across all packs and returns the first match."
    ],
    "0.2.0|window|IconProviderHandle|function|has_icon": [
        "Returns whether `icon_name` exists in any pack."
    ],
    "0.2.0|window|IconProviderHandle|function|register_image_icon": [
        "Registers a bitmap image as an icon in `pack_name` using the image's pixel size as its layout size.",
        "For high-DPI images whose logical layout size differs from their pixel dimensions, use `register_image_icon_sized`.",
    ],
    "0.2.0|window|IconProviderHandle|function|register_image_icon_sized": [
        "Registers a bitmap image as an icon in `pack_name` with an explicit logical layout size (`width` x `height` px).",
        "",
        "Useful for high-DPI bitmaps whose pixel dimensions are larger than their intended layout size.",
        "Non-finite or non-positive dimensions fall back to the image's own size.",
    ],
    "0.2.0|window|IconProviderHandle|function|register_font_icon": [
        "Registers a font glyph (`icon_char` from `font`) as an icon in `pack_name`."
    ],
    "0.2.0|window|IconProviderHandle|function|register_dom_icon": [
        "Registers a custom `Dom` subtree as an icon in `pack_name`.",
        "The subtree is spliced wherever `icon_name` is used (such as `<icon>` nodes, tray icons, or app icons) and keeps its inline styles and stylesheets.",
    ],
    "0.2.0|window|IconProviderHandle|function|debug_lookup": [
        "Returns a debug description of the resolved entry for `icon_name`."
    ],
    "0.2.0|window|IconProviderHandle|function|set_pack_rank": [
        "Sets the search priority (`rank`) for `pack_name`.",
        "Lower ranks are searched first, equal ranks follow registration order, and unranked packs are searched last.",
    ],
    "0.2.0|window|IconProviderHandle|function|add_icon_remap_rule": [
        "Adds a global remap rule that renders `icon_name` as `target_spec` while `apply_if` matches (empty applies unconditionally).",
        "Rules are evaluated in insertion order against the live window context, and the first matching target wins.",
    ],
    "0.2.0|window|IconProviderHandle|function|add_theme_icon_remap_rule": [
        "Adds an icon remap rule scoped to `theme`, matching while that theme is in the window's active theme chain.",
        "Rules for earlier themes in the chain take precedence over later themes and global rules.",
    ],
    "0.2.0|window|IconProviderHandle|function|set_app_name": [
        "Sets the application name matched by `app=` terms in icon remap and pack conditions."
    ],
    "0.2.0|window|IconProviderHandle|function|register_image_icon_with_meta": [
        "Registers a bitmap image icon in `pack_name` with explicit `IconMeta` (recoloring rules and color-mode variants), using the image's pixel dimensions as its layout size."
    ],
    "0.2.0|window|IconProviderHandle|function|register_svg_icon": [
        "Registers an SVG icon from `svg_bytes` in `pack_name` with `meta` (use `IconMeta::create_for_svg` to infer tinting from `currentColor`).",
        "Returns `false` if the input is too large or not valid SVG.",
    ],
    "0.2.0|window|IconProviderHandle|function|register_hvif_icon": [
        "Registers an HVIF (Haiku Vector Icon Format) icon from `hvif_bytes` in `pack_name` with `meta` (use `IconMeta::create_for_image` for full-color artwork).",
        "Returns `false` if the input is too large or not a valid HVIF icon.",
    ],
    "0.2.0|window|IconProviderHandle|function|set_pack_condition": [
        "Restricts unqualified icon lookups for `pack_name` to contexts where `apply_if` matches (empty removes the condition).",
        "",
        "Conditions use comma-separated `key=value` terms where all terms must match (such as `theme=flora`, `mode=dark`, `os=...`, `contrast=high`, or `app=...`).",
        "Unrecognized terms evaluate to `false`, pack-qualified lookups (`pack:name`) bypass conditions, and lookups without a window context skip conditional packs.",
    ],
    "0.2.0|window|PlatformCapability|constructor|webtransport": [
        "Checks whether WebTransport networking is available (in-process QUIC natively, browser WebTransport API on web)."
    ],
    "0.2.0|window|PlatformCapability|constructor|thread": [
        "Checks whether background threads (`Thread::create`) are supported on the current platform."
    ],
    "0.2.0|window|PlatformCapability|constructor|file_system": [
        "Checks whether file system access (`FilePath`) is available (native OS file system or browser origin-private storage on web)."
    ],
    "0.2.0|window|PlatformCapability|constructor|dialogs": [
        "Checks whether system dialogs (`FileDialog`, `ColorPickerDialog`, `MsgBox`) are available."
    ],
    "0.2.0|window|PlatformCapability|constructor|http": [
        "Checks whether the HTTP client (`HttpRequestConfig`) is available on the current target."
    ],
    "0.2.0|window|PlatformCapability|constructor|multi_window": [
        "Checks whether opening additional windows (`CallbackInfo::create_window`) is supported (desktop only; single-window targets treat it as a no-op)."
    ],
    "0.2.0|window|PlatformCapability|constructor|sql": [
        "Checks raw SQL access availability. Always returns unavailable because `Db` exposes a key/value and index API rather than raw SQL."
    ],
    "0.2.0|window|PlatformCapability|constructor|sync": [
        "Checks whether database backup sync (`DbConfig::with_backup_sync_url`) is available (requires HTTP client support)."
    ],
    "0.2.0|window|PlatformCapability|constructor|camera": [
        "Checks whether camera capture is available and reports the active backend."
    ],
    "0.2.0|window|PlatformCapability|constructor|screen_capture": [
        "Checks whether screen capture is available and reports the active backend."
    ],
    "0.2.0|window|PlatformCapability|constructor|microphone": [
        "Checks whether microphone input is available and reports the active backend."
    ],
    "0.2.0|window|PlatformCapability|constructor|audio_output": [
        "Checks whether audio output (`AudioSink`) is available and reports the active backend."
    ],
    "0.2.0|window|PlatformCapability|constructor|sensors": [
        "Checks whether device motion sensors are available and reports the active backend."
    ],
    "0.2.0|window|PlatformCapability|constructor|gamepad": [
        "Checks whether a gamepad input backend is available."
    ],
    "0.2.0|window|PlatformCapability|constructor|geolocation": [
        "Checks whether geolocation is available (currently unimplemented on all platforms)."
    ],
    "0.2.0|window|PlatformCapability|constructor|keyring": [
        "Checks whether the OS credential keyring backend is available."
    ],
    "0.2.0|window|PlatformCapability|constructor|biometric": [
        "Checks whether biometric authentication is available and enrolled on this device."
    ],
    "0.2.0|window|PlatformCapability|constructor|video_codec": [
        "Checks whether hardware video codec support is available (currently unimplemented on all platforms)."
    ],
    "0.2.0|window|PlatformCapability|constructor|global_hotkeys": [
        "Checks whether system-wide hotkeys (`CallbackInfo::register_global_hotkey`) are supported on this platform.",
        "Individual key combinations can still be rejected at registration if already claimed by another application.",
    ],
    "0.2.0|window|PlatformCapability|constructor|notifications": [
        "Checks whether native desktop notifications (`CallbackInfo::post_notification`) are available.",
        "On macOS, requires running from a `.app` bundle with a `CFBundleIdentifier`.",
    ],
    "0.2.0|window|PlatformCapability|constructor|iroh": [
        "Checks whether peer-to-peer QUIC networking (`IrohEndpoint`) is available in this build."
    ],
    "0.2.0|window|PlatformCapability|constructor|scheduled_notifications": [
        "Checks whether scheduled notifications (`Notification::deliver_at`) can be queued with the OS for delivery while the app is closed."
    ],
    "0.2.0|window|TransientWindowConfig|constructor|closed": [
        "Creates a closed transient window configuration with default settings."
    ],
    "0.2.0|window|TransientWindowConfig|constructor|opened": [
        "Creates an open transient window configuration with default settings."
    ],
    "0.2.0|window|TransientWindowConfig|function|apply_attr": [
        "Applies an XML/HTML attribute to this configuration, returning `true` if the attribute name was recognized.",
        "Supports `size=\"WxH\"` in logical pixels; invalid values for known attributes fall back to defaults, and unknown keys return `false`.",
    ],
    "0.2.0|window|IconMeta|constructor|create_for_font": [
        "Creates default icon metadata for font icons, tinting the glyph to match the current text color."
    ],
    "0.2.0|window|IconMeta|constructor|create_for_image": [
        "Creates default icon metadata for bitmap images, preserving original colors without recoloring."
    ],
}


@dataclass
class DocEntry:
    index: int
    fn_index: int | None
    key: str
    version: str
    module: str
    class_name: str
    kind: str
    item: str
    json_path: str
    signature: str
    external: str | None
    fn_body: str | None
    current_doc: list[str]
    desired_doc: list[str]
    processed: bool
    warnings: list[str]


def make_key(version: str, module: str, cls: str, kind: str, item: str) -> str:
    return f"{version}|{module}|{cls}|{kind}|{item}"


def normalize_doc_value(raw: Any) -> list[str] | None:
    """Match doc visitor in doc/src/api.rs: String or Vec<String>, ignoring empty."""
    if raw is None:
        return None
    if isinstance(raw, str):
        return [raw] if raw else None
    if isinstance(raw, list):
        return raw if len(raw) > 0 else None
    return None


def format_fn_signature(fn_data: dict[str, Any], kind: str, class_name: str) -> str:
    args = []
    for arg_map in fn_data.get("fn_args") or []:
        for k, v in arg_map.items():
            if k == "self":
                if v == "value":
                    args.append("self")
                elif v == "ref":
                    args.append("&self")
                elif v == "refmut":
                    args.append("&mut self")
                else:
                    args.append(f"self: {v}")
            else:
                args.append(f"{k}: {v}")
    ret = (fn_data.get("returns") or {}).get("type")
    if ret is None:
        ret = class_name if kind == "constructor" else "void"
    return f"({', '.join(args)}) -> {ret}"


def lint_doc_lines(lines: list[str]) -> list[str]:
    warnings: list[str] = []
    text = "\n".join(lines)

    # 1. Check ASCII printable characters matching doc/src/autofix/mod.rs
    for ch in text:
        if not (0x20 <= ord(ch) <= 0x7E or ch in ("\n", "\r", "\t")):
            warnings.append(f"non-ascii char U+{ord(ch):04X} ({ch!r})")
            break

    # 2. Check shouting ALL-CAPS outside backticks
    outside_backticks = re.sub(r"`[^`]*`", " ", text)
    shouts = []
    for m in SHOUTING_CAPS_RE.finditer(outside_backticks):
        w = m.group(1)
        if w in ALLOWED_UPPERCASE_WORDS or w.startswith("AZ"):
            continue
        # Ignore hyphenated words whose segments are all allowed acronyms (e.g. X11-IPC)
        parts = w.split("-")
        if all(p in ALLOWED_UPPERCASE_WORDS or p.isdigit() for p in parts):
            continue
        if w not in shouts:
            shouts.append(w)
    if shouts:
        warnings.append("uppercase emphasis: " + ", ".join(shouts[:6]))

    # 3. Broken rustdoc intra-doc link syntax [`Foo`] that renders raw brackets in HTML
    if RUSTDOC_LINK_RE.search(text):
        warnings.append("raw rustdoc link [`...`]")

    return warnings


def walk_api_docs(
    data: dict[str, Any],
    on_doc: Callable[[dict[str, Any], str, str, str, str, str, str, str, str | None, str | None], None] | None = None,
) -> list[DocEntry]:
    """
    Walk every `doc` field across api.json using the nesting from doc/src/api.rs.
    Returns all existing non-empty doc entries in deterministic api.json order.
    """
    entries: list[DocEntry] = []
    doc_idx = 0
    fn_idx = 0

    def record(
        parent_obj: dict[str, Any],
        version: str,
        module: str,
        cls_name: str,
        kind: str,
        item: str,
        json_path: str,
        signature: str,
        external: str | None,
        fn_body: str | None,
    ) -> None:
        nonlocal doc_idx, fn_idx
        doc = normalize_doc_value(parent_obj.get("doc"))
        if doc is None:
            return
        doc_idx += 1
        cur_fn_idx = None
        if kind in ("constructor", "function"):
            fn_idx += 1
            cur_fn_idx = fn_idx

        key = make_key(version, module, cls_name, kind, item)
        processed = key in REWORDINGS
        desired = copy.deepcopy(REWORDINGS[key]) if processed else copy.deepcopy(doc)

        entries.append(
            DocEntry(
                index=doc_idx,
                fn_index=cur_fn_idx,
                key=key,
                version=version,
                module=module,
                class_name=cls_name,
                kind=kind,
                item=item,
                json_path=json_path,
                signature=signature,
                external=external,
                fn_body=fn_body,
                current_doc=doc,
                desired_doc=desired,
                processed=processed,
                warnings=lint_doc_lines(doc),
            )
        )
        if on_doc is not None:
            on_doc(parent_obj, version, module, cls_name, kind, item, json_path, signature, external, fn_body)

    for version, vdata in data.items():
        if not isinstance(vdata, dict):
            continue
        api = vdata.get("api") or {}
        for mname, mdata in api.items():
            record(
                mdata, version, mname, "", "module", mname,
                f"{version}.api.{mname}.doc", f"mod {mname}", None, None,
            )
            for cname, cdata in (mdata.get("classes") or {}).items():
                ext = cdata.get("external")
                record(
                    cdata, version, mname, cname, "class", cname,
                    f"{version}.api.{mname}.classes.{cname}.doc", f"type {cname}", ext, None,
                )
                for f_idx, fmap in enumerate(cdata.get("struct_fields") or []):
                    for fname, fdata in fmap.items():
                        record(
                            fdata, version, mname, cname, "field", fname,
                            f"{version}.api.{mname}.classes.{cname}.struct_fields[{f_idx}].{fname}.doc",
                            f"{fname}: {fdata.get('type', '')}", ext, None,
                        )
                for v_idx, vmap in enumerate(cdata.get("enum_fields") or []):
                    for vname, vdata_item in vmap.items():
                        vty = vdata_item.get("type")
                        sig = f"{vname}({vty})" if vty else vname
                        record(
                            vdata_item, version, mname, cname, "variant", vname,
                            f"{version}.api.{mname}.classes.{cname}.enum_fields[{v_idx}].{vname}.doc",
                            sig, ext, None,
                        )
                cb = cdata.get("callback_typedef")
                if isinstance(cb, dict):
                    for a_idx, arg in enumerate(cb.get("fn_args") or []):
                        aname = arg.get("name") or f"arg{a_idx}"
                        record(
                            arg, version, mname, cname, "callback_arg", aname,
                            f"{version}.api.{mname}.classes.{cname}.callback_typedef.fn_args[{a_idx}].doc",
                            f"{aname}: {arg.get('type', '')}", ext, None,
                        )
                    ret = cb.get("returns")
                    if isinstance(ret, dict):
                        record(
                            ret, version, mname, cname, "callback_return", "returns",
                            f"{version}.api.{mname}.classes.{cname}.callback_typedef.returns.doc",
                            f"-> {ret.get('type', '')}", ext, None,
                        )
                for ctor_name, ctor_data in (cdata.get("constructors") or {}).items():
                    sig = format_fn_signature(ctor_data, "constructor", cname)
                    record(
                        ctor_data, version, mname, cname, "constructor", ctor_name,
                        f"{version}.api.{mname}.classes.{cname}.constructors.{ctor_name}.doc",
                        sig, ext, ctor_data.get("fn_body"),
                    )
                    ret = ctor_data.get("returns")
                    if isinstance(ret, dict):
                        record(
                            ret, version, mname, cname, "constructor_return", f"{ctor_name}.returns",
                            f"{version}.api.{mname}.classes.{cname}.constructors.{ctor_name}.returns.doc",
                            f"-> {ret.get('type', '')}", ext, ctor_data.get("fn_body"),
                        )
                for fn_name, fn_data in (cdata.get("functions") or {}).items():
                    sig = format_fn_signature(fn_data, "function", cname)
                    record(
                        fn_data, version, mname, cname, "function", fn_name,
                        f"{version}.api.{mname}.classes.{cname}.functions.{fn_name}.doc",
                        sig, ext, fn_data.get("fn_body"),
                    )
                    ret = fn_data.get("returns")
                    if isinstance(ret, dict):
                        record(
                            ret, version, mname, cname, "function_return", f"{fn_name}.returns",
                            f"{version}.api.{mname}.classes.{cname}.functions.{fn_name}.returns.doc",
                            f"-> {ret.get('type', '')}", ext, fn_data.get("fn_body"),
                        )

    return entries


def ensure_copy(fresh: bool = False) -> Path:
    WORK_DIR.mkdir(parents=True, exist_ok=True)
    if fresh or not COPY_API_JSON.exists():
        shutil.copy2(REAL_API_JSON, COPY_API_JSON)
    return COPY_API_JSON


def cmd_list(fresh_copy: bool = False) -> list[DocEntry]:
    copy_path = ensure_copy(fresh=fresh_copy)
    with open(copy_path, "r", encoding="utf-8") as f:
        data = json.load(f)

    entries = walk_api_docs(data)
    counts_by_kind: dict[str, int] = {}
    warn_count = 0
    for e in entries:
        counts_by_kind[e.kind] = counts_by_kind.get(e.kind, 0) + 1
        if e.warnings:
            warn_count += 1

    WORK_DIR.mkdir(parents=True, exist_ok=True)
    with open(LISTING_JSON, "w", encoding="utf-8") as f:
        json.dump(
            {
                "source": str(copy_path),
                "total_docs": len(entries),
                "processed_count": sum(1 for e in entries if e.processed),
                "warnings_count": warn_count,
                "counts_by_kind": counts_by_kind,
                "entries": [asdict(e) for e in entries],
            },
            f,
            indent=2,
        )

    print(f"Listed {len(entries)} doc entries into {LISTING_JSON}")
    print(f"  By kind: {counts_by_kind}")
    print(f"  Processed (REWORDINGS): {sum(1 for e in entries if e.processed)}")
    print(f"  Style/lint warnings in current api.json: {warn_count}")
    return entries


def cmd_apply(fresh_copy: bool = False, write_real: bool = False) -> int:
    copy_path = ensure_copy(fresh=fresh_copy)
    with open(copy_path, "r", encoding="utf-8") as f:
        data = json.load(f)

    seen_keys: set[str] = set()
    replaced = 0

    def apply_one(
        parent_obj: dict[str, Any],
        version: str,
        module: str,
        cls_name: str,
        kind: str,
        item: str,
        *_rest: Any,
    ) -> None:
        nonlocal replaced
        key = make_key(version, module, cls_name, kind, item)
        if key in REWORDINGS:
            seen_keys.add(key)
            parent_obj["doc"] = list(REWORDINGS[key])
            replaced += 1

    walk_api_docs(data, on_doc=apply_one)

    missing_keys = set(REWORDINGS.keys()) - seen_keys
    if missing_keys:
        print(f"ERROR: {len(missing_keys)} REWORDINGS key(s) not found in api.json:")
        for k in sorted(missing_keys):
            print(f"  - {k}")
        return 1

    out_path = REAL_API_JSON if write_real else REWRITTEN_API_JSON
    # 4-space indentation matches doc/src/main.rs (azul-doc formatting)
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(data, f, indent=4, ensure_ascii=False)
        f.write("\n")

    print(f"Applied {replaced} rewordings -> {out_path}")
    return 0


def cmd_verify(target_path: Path | None = None) -> int:
    path = target_path or REWRITTEN_API_JSON
    if not path.exists():
        print(f"ERROR: {path} does not exist. Run 'apply' first.")
        return 1

    with open(path, "r", encoding="utf-8") as f:
        data = json.load(f)

    entries = walk_api_docs(data)
    by_key = {e.key: e for e in entries}

    errors: list[str] = []
    for key, expected in REWORDINGS.items():
        entry = by_key.get(key)
        if entry is None:
            errors.append(f"Missing key in {path.name}: {key}")
            continue
        if entry.current_doc != expected:
            errors.append(f"Doc mismatch for {key}:\n  expected: {expected!r}\n  actual:   {entry.current_doc!r}")
        lint_issues = lint_doc_lines(entry.current_doc)
        if lint_issues:
            errors.append(f"Style lint failed on rewritten {key}: {lint_issues}")

    if errors:
        print(f"VERIFY FAILED ({len(errors)} issue(s)):")
        for err in errors[:30]:
            print(" -", err)
        return 1

    print(
        f"VERIFY OK: all {len(REWORDINGS)} rewritten doc entries in {path.name} "
        "match REWORDINGS and pass ASCII + uppercase/link checks."
    )
    return 0


def external_to_source_path(external: str | None) -> Path | None:
    if not external:
        return None
    parts = external.split("::")
    if len(parts) < 2:
        return None
    crate_map = {
        "azul_core": "core",
        "azul_impl": "core",
        "azul_css": "css",
        "azul_layout": "layout",
        "azul_dll": "dll",
    }
    crate_dir = crate_map.get(parts[0])
    if not crate_dir:
        return None
    mods = parts[1:-1]
    if not mods:
        return None
    base = REPO_ROOT / crate_dir / "src" / "/".join(mods)
    if base.with_suffix(".rs").is_file():
        return base.with_suffix(".rs")
    mod_rs = base / "mod.rs"
    if mod_rs.is_file():
        return mod_rs
    return None


def parse_fn_target(entry: DocEntry) -> tuple[str | None, str | None, str]:
    """
    Determine (module_path, impl_class_name, rust_fn_name) for a function/constructor
    using fn_body and external from api.json.
    """
    fb = (entry.fn_body or "").strip()
    rust_fn_name = entry.item
    mod_path: str | None = None
    impl_class: str | None = entry.class_name or None

    # Pattern 1: free/associated call in fn_body: `azul_crate::mod::[Type::]func(...)`
    m_call = re.match(r"^(azul_[a-zA-Z0-9_]+(?:::[a-zA-Z0-9_]+)+)\s*\(", fb)
    if m_call:
        full_call = m_call.group(1)
        parts = full_call.split("::")
        # PlatformCapability on desktop lives in dll/src/desktop/extra/capability.rs
        if parts[:3] == ["azul_dll", "unified", "capability"]:
            parts = ["azul_dll", "desktop", "extra", "capability"] + parts[3:]
        rust_fn_name = parts[-1]
        # If second-to-last segment starts with uppercase, it's Type::method
        if len(parts) >= 3 and parts[-2][0].isupper():
            impl_class = parts[-2]
            mod_path = "::".join(parts[:-2])
        else:
            impl_class = None
            mod_path = "::".join(parts[:-1])
        return mod_path, impl_class, rust_fn_name

    # Pattern 2: `object.method_name(...)`
    m_obj = re.match(r"^object\.([a-zA-Z0-9_]+)\s*\(", fb)
    if m_obj:
        rust_fn_name = m_obj.group(1)

    if entry.external:
        ext_parts = entry.external.split("::")
        if ext_parts[:3] == ["azul_dll", "unified", "capability"]:
            mod_path = "azul_dll::desktop::extra::capability"
            impl_class = ext_parts[-1]
        elif len(ext_parts) >= 2:
            mod_path = "::".join(ext_parts[:-1])
            impl_class = ext_parts[-1]

    return mod_path, impl_class, rust_fn_name


def mod_path_to_files(mod_path: str | None) -> list[Path]:
    if not mod_path:
        return []
    parts = mod_path.split("::")
    crate_map = {
        "azul_core": "core",
        "azul_impl": "core",
        "azul_css": "css",
        "azul_layout": "layout",
        "azul_dll": "dll",
    }
    crate_dir = crate_map.get(parts[0])
    if not crate_dir:
        return []
    sub = parts[1:]
    out: list[Path] = []
    if sub:
        base = REPO_ROOT / crate_dir / "src" / "/".join(sub)
        for cand in (base.with_suffix(".rs"), base / "mod.rs"):
            if cand.is_file() and cand not in out:
                out.append(cand)
        # Also try parent module file if submodule was inline `pub mod ...`
        if len(sub) >= 2:
            parent_base = REPO_ROOT / crate_dir / "src" / "/".join(sub[:-1])
            for cand in (parent_base.with_suffix(".rs"), parent_base / "mod.rs"):
                if cand.is_file() and cand not in out:
                    out.append(cand)
    else:
        lib_rs = REPO_ROOT / crate_dir / "src" / "lib.rs"
        if lib_rs.is_file():
            out.append(lib_rs)
    return out


def find_fn_line_in_file(
    lines: list[str],
    impl_class: str | None,
    rust_fn_name: str,
    avoid_lines: set[int] | None = None,
) -> list[int]:
    """
    Locate matching `pub ... fn <rust_fn_name>` line indices (0-based).
    If `impl_class` is specified, matches only inside inherent `impl ... <impl_class>` blocks.
    If `impl_class` is None, matches module/top-level `pub ... fn <rust_fn_name>`.
    """
    fn_re = re.compile(
        rf"^\s*pub(?:\([^)]*\))?\s+(?:const\s+)?(?:unsafe\s+)?(?:async\s+)?(?:extern\s+\"[^\"]+\"\s+)?fn\s+{re.escape(rust_fn_name)}\b"
    )
    impl_re = (
        re.compile(rf"^\s*impl(?:<[^>]*>)?\s+(?!.*\bfor\b)[^{{]*\b{re.escape(impl_class)}\b")
        if impl_class
        else None
    )

    matches: list[int] = []
    if impl_class is None:
        for i, line in enumerate(lines):
            if line.startswith("pub") and fn_re.match(line):
                if avoid_lines and i in avoid_lines:
                    continue
                matches.append(i)
        return matches

    # Track brace depth for inherent impl blocks of `impl_class`
    in_target_impl = False
    impl_depth = 0
    brace_depth = 0
    pending_impl = False

    for i, line in enumerate(lines):
        # Strip line comments and string literals crudely for brace counting
        code_part = re.sub(r"//.*", "", line)
        code_part = re.sub(r'"(?:\\.|[^"\\])*"', '""', code_part)

        if not in_target_impl and impl_re and impl_re.match(line):
            pending_impl = True

        opens = code_part.count("{")
        closes = code_part.count("}")

        if pending_impl and opens > 0:
            in_target_impl = True
            impl_depth = brace_depth + 1
            pending_impl = False

        if in_target_impl and brace_depth == impl_depth and fn_re.match(line):
            if not (avoid_lines and i in avoid_lines):
                matches.append(i)

        brace_depth += opens - closes
        if in_target_impl and brace_depth < impl_depth:
            in_target_impl = False

    return matches


def find_doc_span_above_fn(lines: list[str], fn_idx: int) -> tuple[int, int]:
    """
    Given the 0-based index of a `pub ... fn` line, walk upwards past `#[...]` attributes
    and return (doc_start, doc_end) covering ONLY contiguous `///` lines directly attached
    to this item. Returns (insert_pos, insert_pos) if the item currently has no `///` lines.
    """
    j = fn_idx - 1
    # Walk backwards over attributes (including multi-line #[...] attributes)
    in_attr = False
    attr_bracket_balance = 0
    while j >= 0:
        stripped = lines[j].strip()
        if not stripped:
            break
        if in_attr:
            attr_bracket_balance += stripped.count("[") - stripped.count("]")
            j -= 1
            if attr_bracket_balance <= 0:
                in_attr = False
            continue
        if stripped.startswith("#["):
            bal = stripped.count("[") - stripped.count("]")
            j -= 1
            if bal > 0:
                # Could be a single-line attr or weird bracket; standard attrs close on same line
                pass
            continue
        # Check if we hit the closing line of a multi-line attribute (e.g. `)]` or `))]`)
        if not stripped.startswith("///") and not stripped.startswith("//") and (stripped.endswith("]") or stripped.endswith("] ;")):
            bal = stripped.count("[") - stripped.count("]")
            if bal < 0:
                in_attr = True
                attr_bracket_balance = bal
                j -= 1
                continue
        break

    doc_end = j + 1
    k = j
    while k >= 0 and lines[k].lstrip().startswith("///"):
        k -= 1
    doc_start = k + 1
    return doc_start, doc_end


def cmd_apply_source(write: bool = False, keys_filter: set[str] | None = None) -> int:
    """
    Locate matching Rust function definitions via external + fn_body and replace ONLY
    their `///` doc comment lines with REWORDINGS entries.
    Asserts that every removed/inserted line is strictly a `///` comment line.
    Runs as dry-run unless `write=True`.
    """
    copy_path = ensure_copy(fresh=False)
    with open(copy_path, "r", encoding="utf-8") as f:
        data = json.load(f)
    entries = walk_api_docs(data)
    by_key = {e.key: e for e in entries}

    # Group edits per file so multiple edits in one file apply cleanly bottom-to-top
    # file_path -> list of (doc_start, doc_end, indent, new_doc, key, fn_line_1based)
    pending_by_file: dict[Path, list[tuple[int, int, str, list[str], str, int]]] = {}
    matched = 0
    unmatched: list[str] = []

    targets = sorted(REWORDINGS.items(), key=lambda kv: by_key[kv[0]].index if kv[0] in by_key else 0)
    for key, new_doc in targets:
        if keys_filter is not None and key not in keys_filter:
            continue
        entry = by_key.get(key)
        if not entry:
            unmatched.append(f"{key} (missing in api.json)")
            continue
        if entry.kind not in ("constructor", "function"):
            unmatched.append(f"{key} (non-function kind={entry.kind})")
            continue

        mod_path, impl_class, rust_fn_name = parse_fn_target(entry)
        candidates = mod_path_to_files(mod_path)
        if not candidates and entry.external:
            candidates = mod_path_to_files("::".join(entry.external.split("::")[:-1]))

        found: tuple[Path, int] | None = None
        for cand in candidates:
            lines = cand.read_text(encoding="utf-8").splitlines()
            hits = find_fn_line_in_file(lines, impl_class, rust_fn_name)
            if len(hits) == 1:
                found = (cand, hits[0])
                break
            if len(hits) > 1:
                # Disambiguate by old doc first line if present
                first = entry.current_doc[0] if entry.current_doc else ""
                best = None
                for h in hits:
                    ds, de = find_doc_span_above_fn(lines, h)
                    block = "\n".join(lines[ds:de])
                    if first and first in block:
                        best = h
                        break
                found = (cand, best if best is not None else hits[0])
                break

        if not found:
            unmatched.append(f"{key} (mod={mod_path}, class={impl_class}, fn={rust_fn_name})")
            continue

        fpath, fn_idx = found
        lines = fpath.read_text(encoding="utf-8").splitlines()
        doc_start, doc_end = find_doc_span_above_fn(lines, fn_idx)
        indent = re.match(r"^([ \t]*)", lines[fn_idx]).group(1)

        # Safety check: every removed line MUST start with ///
        for idx_chk in range(doc_start, doc_end):
            assert lines[idx_chk].lstrip().startswith("///"), (
                f"Refusing to modify non-doc line in {fpath}:{idx_chk + 1}: {lines[idx_chk]!r}"
            )

        pending_by_file.setdefault(fpath, []).append(
            (doc_start, doc_end, indent, new_doc, key, fn_idx + 1)
        )
        matched += 1

    for fpath, edits in sorted(pending_by_file.items()):
        orig_text = fpath.read_text(encoding="utf-8")
        lines = orig_text.splitlines()
        trailing_nl = orig_text.endswith("\n")

        # Apply bottom-to-top to keep line indices valid
        edits_sorted = sorted(edits, key=lambda item: (item[0], item[1]), reverse=True)
        # Ensure non-overlapping spans
        for a, b in zip(edits_sorted, edits_sorted[1:]):
            assert b[1] <= a[0], f"Overlapping doc spans in {fpath}: {a[4]} vs {b[4]}"

        for doc_start, doc_end, indent, new_doc, key, fn_line in edits_sorted:
            replacement = [f"{indent}/// {l}" if l else f"{indent}///" for l in new_doc]
            for rline in replacement:
                assert rline.lstrip().startswith("///"), f"Invalid replacement line: {rline!r}"
            lines[doc_start:doc_end] = replacement
            mode = "WROTE" if write else "DRY-RUN"
            print(
                f"[{mode}] {key} -> {fpath.relative_to(REPO_ROOT)}:{fn_line} "
                f"(replaced {doc_end - doc_start} `///` lines with {len(replacement)})"
            )

        if write:
            new_text = "\n".join(lines) + ("\n" if trailing_nl else "")
            fpath.write_text(new_text, encoding="utf-8")

    print(
        f"\nSource match summary: {matched} matched across {len(pending_by_file)} file(s), "
        f"{len(unmatched)} unmatched."
    )
    for u in unmatched[:20]:
        print(f"  unmatched: {u}")
    return 0 if not unmatched else 1


def cmd_build_editor() -> Path:
    entries = cmd_list(fresh_copy=False)
    payload = [asdict(e) for e in entries]
    # Escape `</script>` defensively inside inline JSON script data.
    payload_json = json.dumps(payload, ensure_ascii=False).replace("</", "<\\/")

    html_text = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Azul API Doc Editor — First 50 Review</title>
<style>
  :root {{
    --bg: #0f1216;
    --panel: #171c22;
    --panel-2: #1e242c;
    --border: #2c3540;
    --text: #e6edf3;
    --muted: #8b98a8;
    --accent: #4c9aff;
    --good: #3fb950;
    --warn: #d29922;
    --bad: #f85149;
    --mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    --sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0;
    background: var(--bg);
    color: var(--text);
    font-family: var(--sans);
    font-size: 14px;
    line-height: 1.45;
  }}
  header {{
    position: sticky;
    top: 0;
    z-index: 20;
    background: rgba(15, 18, 22, 0.96);
    backdrop-filter: blur(8px);
    border-bottom: 1px solid var(--border);
    padding: 12px 20px;
  }}
  .top-row {{
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
  }}
  h1 {{
    margin: 0;
    font-size: 16px;
    font-weight: 600;
  }}
  .stats {{
    color: var(--muted);
    font-size: 12px;
  }}
  .controls {{
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 10px;
    align-items: center;
  }}
  .tabs {{
    display: inline-flex;
    border: 1px solid var(--border);
    border-radius: 6px;
    overflow: hidden;
  }}
  .tab {{
    background: var(--panel);
    color: var(--muted);
    border: 0;
    border-right: 1px solid var(--border);
    padding: 6px 12px;
    cursor: pointer;
    font-size: 12px;
    font-weight: 500;
  }}
  .tab:last-child {{ border-right: 0; }}
  .tab.active {{
    background: var(--accent);
    color: #09111a;
    font-weight: 600;
  }}
  input[type="search"], select {{
    background: var(--panel);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 10px;
    font-size: 13px;
  }}
  input[type="search"] {{ min-width: 240px; flex: 1; max-width: 380px; }}
  button.btn {{
    background: var(--panel-2);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 11px;
    cursor: pointer;
    font-size: 12px;
  }}
  button.btn:hover {{ border-color: var(--accent); }}
  button.btn.primary {{
    background: var(--good);
    color: #08120a;
    border-color: var(--good);
    font-weight: 600;
  }}
  main {{
    max-width: 1380px;
    margin: 0 auto;
    padding: 16px 20px 48px;
  }}
  .card {{
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    margin-bottom: 14px;
    overflow: hidden;
  }}
  .card.is-edited {{ border-color: var(--good); }}
  .card-head {{
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: baseline;
    justify-content: space-between;
    padding: 9px 14px;
    background: var(--panel-2);
    border-bottom: 1px solid var(--border);
  }}
  .title-wrap {{
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
  }}
  .badge {{
    font-family: var(--mono);
    font-size: 11px;
    padding: 2px 6px;
    border-radius: 4px;
    background: #27313d;
    color: #c9d5e3;
  }}
  .badge.processed {{ background: rgba(63, 185, 80, 0.18); color: #7ee787; }}
  .badge.edited {{ background: rgba(76, 154, 255, 0.22); color: #79c0ff; }}
  .badge.warn {{ background: rgba(210, 153, 34, 0.2); color: #f2cc60; }}
  .symbol {{
    font-family: var(--mono);
    font-size: 13px;
    font-weight: 600;
    color: #ffffff;
  }}
  .sig {{
    font-family: var(--mono);
    font-size: 12px;
    color: var(--muted);
  }}
  .meta-right {{
    font-family: var(--mono);
    font-size: 11px;
    color: var(--muted);
    display: flex;
    gap: 10px;
    align-items: center;
  }}
  .cols {{
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0;
  }}
  @media (max-width: 900px) {{
    .cols {{ grid-template-columns: 1fr; }}
  }}
  .col {{
    padding: 12px 14px;
  }}
  .col + .col {{
    border-left: 1px solid var(--border);
  }}
  .col-label {{
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
    margin-bottom: 6px;
  }}
  pre.orig {{
    margin: 0;
    white-space: pre-wrap;
    word-break: break-word;
    font-family: var(--mono);
    font-size: 12.5px;
    line-height: 1.5;
    color: #c5d0dc;
    background: #12161b;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 9px 10px;
    min-height: 76px;
  }}
  textarea.edit {{
    width: 100%;
    min-height: 86px;
    resize: vertical;
    background: #0d1117;
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 9px 10px;
    font-family: var(--mono);
    font-size: 12.5px;
    line-height: 1.5;
  }}
  textarea.edit:focus {{
    outline: none;
    border-color: var(--accent);
  }}
  .pager {{
    display: flex;
    gap: 10px;
    align-items: center;
    justify-content: center;
    margin-top: 18px;
  }}
  dialog {{
    background: var(--panel);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 8px;
    width: min(900px, 92vw);
    padding: 16px;
  }}
  dialog::backdrop {{ background: rgba(0, 0, 0, 0.7); }}
  dialog pre {{
    max-height: 60vh;
    overflow: auto;
    background: #0d1117;
    padding: 12px;
    border-radius: 6px;
    border: 1px solid var(--border);
    font-family: var(--mono);
    font-size: 12px;
  }}
</style>
</head>
<body>
<header>
  <div class="top-row">
    <h1>Azul API Doc Editor</h1>
    <div class="stats" id="stats"></div>
  </div>
  <div class="controls">
    <div class="tabs" id="tabs">
      <button class="tab active" data-tab="processed">Processed (First 50 Fns)</button>
      <button class="tab" data-tab="fns">All Documented Functions</button>
      <button class="tab" data-tab="warnings">Original Lint Warnings</button>
      <button class="tab" data-tab="all">All Doc Entries</button>
    </div>
    <select id="moduleFilter"><option value="">All modules</option></select>
    <input type="search" id="search" placeholder="Filter by class, function, text, or path...">
    <button class="btn primary" id="exportPyBtn">Export Python REWORDINGS</button>
    <button class="btn" id="exportJsonBtn">Download JSON Patch</button>
    <button class="btn" id="clearEditsBtn">Clear Local Edits</button>
  </div>
</header>

<main>
  <div id="list"></div>
  <div class="pager" id="pager"></div>
</main>

<dialog id="exportDialog">
  <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:10px;">
    <strong id="exportTitle">Export</strong>
    <div style="display:flex;gap:8px;">
      <button class="btn primary" id="copyExportBtn">Copy to Clipboard</button>
      <button class="btn" id="closeDialogBtn">Close</button>
    </div>
  </div>
  <pre id="exportOutput"></pre>
</dialog>

<script id="doc-data" type="application/json">{payload_json}</script>
<script>
(() => {{
  const STORAGE_KEY = "azul_api_doc_edits_v1";
  const entries = JSON.parse(document.getElementById("doc-data").textContent);
  let userEdits = {{}};
  try {{
    userEdits = JSON.parse(localStorage.getItem(STORAGE_KEY) || "{{}}");
  }} catch (_) {{}}

  let activeTab = "processed";
  let page = 0;
  const PAGE_SIZE = 50;

  const listEl = document.getElementById("list");
  const pagerEl = document.getElementById("pager");
  const statsEl = document.getElementById("stats");
  const moduleSelect = document.getElementById("moduleFilter");
  const searchInput = document.getElementById("search");

  const modules = Array.from(new Set(entries.map(e => e.module)));
  for (const m of modules) {{
    const opt = document.createElement("option");
    opt.value = m;
    opt.textContent = m;
    moduleSelect.appendChild(opt);
  }}

  function saveEdits() {{
    localStorage.setItem(STORAGE_KEY, JSON.stringify(userEdits));
  }}

  function checkStyleWarnings(text) {{
    const issues = [];
    for (let i = 0; i < text.length; i++) {{
      const code = text.charCodeAt(i);
      if (!(code >= 0x20 && code <= 0x7e) && code !== 10 && code !== 13 && code !== 9) {{
        issues.push("non-ASCII character");
        break;
      }}
    }}
    const allowed = new Set(["OS","UI","API","CSS","DOM","HTML","XML","SVG","PNG","HVIF","RGB","RGBA","PDF","URL","HTTP","HTTPS","QUIC","SQL","CORS","GL","GPU","CPU","DPI","X11","ID","UUID","UTF","ASCII","JSON","FFI","ABI","DLL","IME","RTL","LTR","CSD","JS","WASM","CF"]);
    const stripped = text.replace(/`[^`]*`/g, " ");
    const caps = stripped.match(/\\b[A-Z]{{2,}}(?:-[A-Z0-9]+)*\\b/g) || [];
    const badCaps = caps.filter(w => !allowed.has(w) && !w.startsWith("AZ"));
    if (badCaps.length) issues.push("UPPERCASE: " + Array.from(new Set(badCaps)).join(", "));
    if (/\\[`[^`]+`\\]/.test(text)) issues.push("raw [`...`] rustdoc link");
    return issues;
  }}

  function getFiltered() {{
    const mod = moduleSelect.value;
    const q = searchInput.value.trim().toLowerCase();
    return entries.filter(e => {{
      if (activeTab === "processed" && !e.processed) return false;
      if (activeTab === "fns" && e.kind !== "function" && e.kind !== "constructor") return false;
      if (activeTab === "warnings" && (!e.warnings || e.warnings.length === 0)) return false;
      if (mod && e.module !== mod) return false;
      if (q) {{
        const desired = (userEdits[e.key] ?? e.desired_doc.join("\\n")).toLowerCase();
        const hay = `${{e.module}} ${{e.class_name}} ${{e.item}} ${{e.kind}} ${{e.current_doc.join("\\n").toLowerCase()}} ${{desired}}`;
        if (!hay.includes(q)) return false;
      }}
      return true;
    }});
  }}

  function updateStats(filteredCount) {{
    const processedCount = entries.filter(e => e.processed).length;
    const editedCount = Object.keys(userEdits).length;
    statsEl.textContent = `Total docs: ${{entries.length}} | Processed by script: ${{processedCount}} | Manual browser edits: ${{editedCount}} | Showing: ${{filteredCount}}`;
  }}

  function esc(s) {{
    return s.replace(/[&<>"]/g, c => ({{"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}}[c]));
  }}

  function render() {{
    const filtered = getFiltered();
    updateStats(filtered.length);

    const totalPages = Math.max(1, Math.ceil(filtered.length / PAGE_SIZE));
    if (page >= totalPages) page = totalPages - 1;
    const start = page * PAGE_SIZE;
    const slice = filtered.slice(start, start + PAGE_SIZE);

    listEl.innerHTML = "";
    for (const e of slice) {{
      const origText = e.current_doc.join("\\n");
      const scriptText = e.desired_doc.join("\\n");
      const curEdit = userEdits[e.key] !== undefined ? userEdits[e.key] : scriptText;
      const isCustom = userEdits[e.key] !== undefined && userEdits[e.key] !== scriptText;
      const isChanged = curEdit !== origText;
      const liveWarnings = checkStyleWarnings(curEdit);

      const card = document.createElement("section");
      card.className = "card" + (isCustom ? " is-edited" : "");

      const displaySymbol = e.class_name ? `${{e.class_name}}::${{e.item}}` : e.item;
      const numLabel = e.fn_index ? `fn #${{e.fn_index}}` : `doc #${{e.index}}`;

      card.innerHTML = `
        <div class="card-head">
          <div class="title-wrap">
            <span class="badge">${{esc(numLabel)}}</span>
            <span class="badge">${{esc(e.module)}}</span>
            <span class="badge">${{esc(e.kind)}}</span>
            ${{e.processed ? '<span class="badge processed">rewritten</span>' : ''}}
            ${{isCustom ? '<span class="badge edited">user edited</span>' : ''}}
            <span class="symbol">${{esc(displaySymbol)}}</span>
            <span class="sig">${{esc(e.signature)}}</span>
          </div>
          <div class="meta-right">
            ${{e.external ? `<span>${{esc(e.external)}}</span>` : ''}}
          </div>
        </div>
        <div class="cols">
          <div class="col">
            <div class="col-label">
              <span>Current api.json (${{e.current_doc.length}} line${{e.current_doc.length === 1 ? "" : "s"}})</span>
              <span>${{e.warnings.length ? '<span class="badge warn">' + esc(e.warnings.join("; ")) + '</span>' : ''}}</span>
            </div>
            <pre class="orig">${{esc(origText)}}</pre>
          </div>
          <div class="col">
            <div class="col-label">
              <span>Desired Doc ${{isChanged ? "(changed)" : "(unchanged)"}}</span>
              <span class="live-warn">${{liveWarnings.length ? '<span class="badge warn">' + esc(liveWarnings.join("; ")) + '</span>' : ''}}</span>
            </div>
            <textarea class="edit" spellcheck="true">${{esc(curEdit)}}</textarea>
            <div style="display:flex;justify-content:flex-end;gap:8px;margin-top:6px;">
              <button class="btn reset-btn">Reset</button>
            </div>
          </div>
        </div>
      `;

      const ta = card.querySelector("textarea.edit");
      const warnEl = card.querySelector(".live-warn");
      const resetBtn = card.querySelector(".reset-btn");

      ta.addEventListener("input", () => {{
        const val = ta.value;
        if (val === scriptText) {{
          delete userEdits[e.key];
          card.classList.remove("is-edited");
        }} else {{
          userEdits[e.key] = val;
          card.classList.add("is-edited");
        }}
        saveEdits();
        const lw = checkStyleWarnings(val);
        warnEl.innerHTML = lw.length ? `<span class="badge warn">${{esc(lw.join("; "))}}</span>` : "";
        updateStats(filtered.length);
      }});

      resetBtn.addEventListener("click", () => {{
        delete userEdits[e.key];
        saveEdits();
        ta.value = scriptText;
        card.classList.remove("is-edited");
        const lw = checkStyleWarnings(scriptText);
        warnEl.innerHTML = lw.length ? `<span class="badge warn">${{esc(lw.join("; "))}}</span>` : "";
        updateStats(filtered.length);
      }});

      listEl.appendChild(card);
    }}

    pagerEl.innerHTML = "";
    if (totalPages > 1) {{
      const prev = document.createElement("button");
      prev.className = "btn";
      prev.textContent = "Prev";
      prev.disabled = page === 0;
      prev.onclick = () => {{ page--; render(); window.scrollTo(0, 0); }};

      const info = document.createElement("span");
      info.className = "stats";
      info.textContent = `Page ${{page + 1}} / ${{totalPages}}`;

      const next = document.createElement("button");
      next.className = "btn";
      next.textContent = "Next";
      next.disabled = page + 1 >= totalPages;
      next.onclick = () => {{ page++; render(); window.scrollTo(0, 0); }};

      pagerEl.append(prev, info, next);
    }}
  }}

  document.getElementById("tabs").addEventListener("click", ev => {{
    const btn = ev.target.closest(".tab");
    if (!btn) return;
    document.querySelectorAll(".tab").forEach(b => b.classList.remove("active"));
    btn.classList.add("active");
    activeTab = btn.dataset.tab;
    page = 0;
    render();
  }});

  moduleSelect.addEventListener("change", () => {{ page = 0; render(); }});
  searchInput.addEventListener("input", () => {{ page = 0; render(); }});

  document.getElementById("clearEditsBtn").addEventListener("click", () => {{
    if (!confirm("Discard all manual edits saved in browser localStorage?")) return;
    userEdits = {{}};
    saveEdits();
    render();
  }});

  function buildCombinedMap() {{
    const out = {{}};
    for (const e of entries) {{
      const orig = e.current_doc.join("\\n");
      const val = userEdits[e.key] !== undefined ? userEdits[e.key] : e.desired_doc.join("\\n");
      if (e.processed || val !== orig) {{
        out[e.key] = val.split("\\n");
      }}
    }}
    return out;
  }}

  const dialog = document.getElementById("exportDialog");
  const exportTitle = document.getElementById("exportTitle");
  const exportOutput = document.getElementById("exportOutput");

  document.getElementById("exportPyBtn").addEventListener("click", () => {{
    const combined = buildCombinedMap();
    const lines = ["REWORDINGS: dict[str, list[str]] = {{"];
    for (const [k, v] of Object.entries(combined)) {{
      lines.push(`    ${{JSON.stringify(k)}}: [`);
      for (const l of v) {{
        lines.push(`        ${{JSON.stringify(l)}},`);
      }}
      lines.push("    ],");
    }}
    lines.push("}}");
    exportTitle.textContent = `Python REWORDINGS dict (${{Object.keys(combined).length}} entries)`;
    exportOutput.textContent = lines.join("\\n");
    dialog.showModal();
  }});

  document.getElementById("exportJsonBtn").addEventListener("click", () => {{
    const combined = buildCombinedMap();
    const blob = new Blob([JSON.stringify(combined, null, 2)], {{ type: "application/json" }});
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = "api_doc_rewordings.json";
    a.click();
  }});

  document.getElementById("copyExportBtn").addEventListener("click", async () => {{
    await navigator.clipboard.writeText(exportOutput.textContent);
  }});
  document.getElementById("closeDialogBtn").addEventListener("click", () => dialog.close());

  render();
}})();
</script>
</body>
</html>
"""

    WORK_DIR.mkdir(parents=True, exist_ok=True)
    EDITOR_HTML.write_text(html_text, encoding="utf-8")
    print(f"Generated HTML editor -> {EDITOR_HTML} ({len(entries)} total entries, {sum(1 for e in entries if e.processed)} processed)")

    if DEPLOY_EDITOR_HTML.parent.is_dir():
        shutil.copy2(EDITOR_HTML, DEPLOY_EDITOR_HTML)
        print(f"Copied HTML editor for local server -> {DEPLOY_EDITOR_HTML}")

    return EDITOR_HTML


def main() -> int:
    parser = argparse.ArgumentParser(description="Manage and rewrite api.json documentation strings.")
    parser.add_argument(
        "command",
        choices=["all", "list", "apply", "verify", "build-editor", "apply-source"],
        help="Action to perform",
    )
    parser.add_argument("--fresh-copy", action="store_true", help="Re-copy api.json before processing")
    parser.add_argument("--write-real", action="store_true", help="Write directly to api.json (with apply)")
    parser.add_argument("--write", action="store_true", help="Modify Rust source files in apply-source")
    parser.add_argument("--file", type=Path, default=None, help="Target JSON file for verify")
    args = parser.parse_args()

    if args.command == "list":
        cmd_list(fresh_copy=args.fresh_copy)
        return 0
    if args.command == "apply":
        return cmd_apply(fresh_copy=args.fresh_copy, write_real=args.write_real)
    if args.command == "verify":
        return cmd_verify(args.file)
    if args.command == "build-editor":
        cmd_build_editor()
        return 0
    if args.command == "apply-source":
        return cmd_apply_source(write=args.write)
    if args.command == "all":
        cmd_list(fresh_copy=True)
        rc = cmd_apply(fresh_copy=False, write_real=False)
        if rc != 0:
            return rc
        rc = cmd_verify(REWRITTEN_API_JSON)
        if rc != 0:
            return rc
        cmd_build_editor()
        return 0

    return 1


if __name__ == "__main__":
    raise SystemExit(main())
