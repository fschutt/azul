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
  python3 scripts/rewrite_api_docs.py lint         # the documentation lints of the CI's clippy job on REWORDINGS (add --clippy to run clippy)

The documentation is linted by the CI's clippy job. REWORDINGS reach the Rust sources (`apply-source --write`) and api.json, and
`azul-doc autofix` mirrors the sources back into api.json, so after ANY edit of a doc comment or of REWORDINGS this must pass
(on a runner or the Linux box, not on the 8 GB Mac: `scripts/remote.sh run <pushed sha> ubuntu-22.04 '<command>'`):

  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets -- -D warnings
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets \\
      --features azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater -- -D warnings

followed by the drift gate (`azul-doc autofix`, `autofix explain`, `patch safe`, `patch`, `normalize`: api.json must not change).
What bites in documentation:
  clippy::doc_markdown                   an identifier, a path (`::`), a snake_case or CamelCase word, `name()`: in backticks. A product,
                                         platform or file-format name that is prose (SQLite, AppKit, ...): `doc-valid-idents` in clippy.toml.
  clippy::too_long_first_doc_paragraph   the first paragraph of a module-level item (fn, struct, enum, mod, macro) is at most 200
                                         characters: a one-sentence summary, an empty doc line, the rest. A `pub mod x;` whose file starts
                                         with `//!` needs an empty `///` after its summary line (rustdoc joins the two otherwise).
  clippy::missing_errors_doc / missing_safety_doc
                                         a `pub fn` that returns a Result needs `# Errors`, a `pub unsafe fn` needs `# Safety`.
`verify`, `lint` and `apply-source` run a quick pre-check of the first two on the text (`lint_doc_lines`, `check_doc_lints`); it is a
pre-check, clippy is the authority.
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
    "RGB8", "RGBA8", "BGRA8", "ARGB32", "R8", "F32", "F64", "U8", "U16", "U32", "U64",
    "I8", "I16", "I32", "I64", "ISIZE", "USIZE", "WCAG", "AA", "AAA", "APCA", "UA",
    "MVT", "FXAA", "PKI", "GET", "HEAD", "POST", "PKCE", "HID", "TGA", "PNM", "TTF",
    "OTF", "TTC", "IEC", "E2E", "FTL", "CLDR", "BCP", "SNI", "CR", "AM", "PM",
    "GB", "MB", "KB", "XSS", "RTT", "ICU", "ZIP", "FFFD", "GLSL", "S256", "RRULE",
    "MAX", "IDR", "IP", "GNOME", "NV12", "SRGB", "HIDPI", "PDF", "JPEG", "PNG", "SVG",
    "MP4", "AAC", "Opus", "KDE", "CSS", "ARIA", "RGB", "HLS", "HSL", "HSV", "RGB",
    "C0", "2D", "3D", "DNS", "UTF-8", "U+FFFD", "HTTP", "HTTPS", "FTL", "JSON",
    "ANSI", "PCM", "WAV", "UTC", "ISO", "GMT", "CRLF", "NAN", "H264", "H265", "H.264",
    # Common C / OpenGL / Win32 / SVG / XML identifiers or constants when backticked
}

SHOUTING_CAPS_RE = re.compile(r"\b([A-Z]{2,}(?:-[A-Z0-9]+)*)\b")
RUSTDOC_LINK_RE = re.compile(r"\[`[^`]+`\]")


# Key format: "<version>|<module>|<class>|<kind>|<item>"
# where kind is one of:
#   module, class, field, variant, constructor, constructor_return,
#   function, function_return, callback_arg, callback_return
REWORDINGS: dict[str, list[str]] = {
    "0.2.0|window|WindowCreateOptions|constructor|create": [
        "Creates window options with the given layout callback.",
    ],
    "0.2.0|window|FullWindowState|function|is_window_active": [
        "Returns whether this window currently holds OS keyboard focus (the active window).",
        "Defaults to `true` when no focus state has been reported (for example, in headless or test runs).",
    ],
    "0.2.0|window|IconProviderHandle|constructor|create": [
        "Creates an empty icon provider with the default resolver.",
    ],
    "0.2.0|window|IconProviderHandle|constructor|with_resolver": [
        "Creates an icon provider with a custom resolver callback.",
    ],
    "0.2.0|window|IconProviderHandle|function|set_resolver": [
        "Sets the resolver callback for this icon provider.",
    ],
    "0.2.0|window|IconProviderHandle|function|register_icon": [
        "Registers an icon in `pack_name` under `icon_name`, creating the pack if needed.",
    ],
    "0.2.0|window|IconProviderHandle|function|unregister_icon": [
        "Removes `icon_name` from `pack_name`.",
    ],
    "0.2.0|window|IconProviderHandle|function|unregister_pack": [
        "Removes all icons in `pack_name`.",
    ],
    "0.2.0|window|IconProviderHandle|function|lookup": [
        "Looks up `icon_name` across all packs and returns the first match.",
    ],
    "0.2.0|window|IconProviderHandle|function|has_icon": [
        "Returns whether `icon_name` exists in any pack.",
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
        "Registers a font glyph (`icon_char` from `font`) as an icon in `pack_name`.",
    ],
    "0.2.0|window|IconProviderHandle|function|register_dom_icon": [
        "Registers a custom `Dom` subtree as an icon in `pack_name`.",
        "The subtree is spliced wherever `icon_name` is used (such as `<icon>` nodes, tray icons, or app icons) and keeps its inline styles and stylesheets.",
    ],
    "0.2.0|window|IconProviderHandle|function|debug_lookup": [
        "Returns a debug description of the resolved entry for `icon_name`.",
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
        "Sets the application name matched by `app=` terms in icon remap and pack conditions.",
    ],
    "0.2.0|window|IconProviderHandle|function|register_image_icon_with_meta": [
        "Registers a bitmap image icon in `pack_name` with explicit `IconMeta` (recoloring rules and color-mode variants), using the image's pixel dimensions as its layout size.",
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
        "Checks whether WebTransport networking is available (in-process QUIC natively, browser WebTransport API on web).",
    ],
    "0.2.0|window|PlatformCapability|constructor|thread": [
        "Checks whether background threads (`Thread::create`) are supported on the current platform.",
    ],
    "0.2.0|window|PlatformCapability|constructor|file_system": [
        "Checks whether file system access (`FilePath`) is available (native OS file system or browser origin-private storage on web).",
    ],
    "0.2.0|window|PlatformCapability|constructor|dialogs": [
        "Checks whether system dialogs (`FileDialog`, `ColorPickerDialog`, `MsgBox`) are available.",
    ],
    "0.2.0|window|PlatformCapability|constructor|http": [
        "Checks whether the HTTP client (`HttpRequestConfig`) is available on the current target.",
    ],
    "0.2.0|window|PlatformCapability|constructor|multi_window": [
        "Checks whether opening additional windows (`CallbackInfo::create_window`) is supported (desktop only; single-window targets treat it as a no-op).",
    ],
    "0.2.0|window|PlatformCapability|constructor|sql": [
        "Checks raw SQL access availability. Always returns unavailable because `Db` exposes a key/value and index API rather than raw SQL.",
    ],
    "0.2.0|window|PlatformCapability|constructor|sync": [
        "Checks whether database backup sync (`DbConfig::with_backup_sync_url`) is available (requires HTTP client support).",
    ],
    "0.2.0|window|PlatformCapability|constructor|camera": [
        "Checks whether camera capture is available and reports the active backend.",
    ],
    "0.2.0|window|PlatformCapability|constructor|screen_capture": [
        "Checks whether screen capture is available and reports the active backend.",
    ],
    "0.2.0|window|PlatformCapability|constructor|microphone": [
        "Checks whether microphone input is available and reports the active backend.",
    ],
    "0.2.0|window|PlatformCapability|constructor|audio_output": [
        "Checks whether audio output (`AudioSink`) is available and reports the active backend.",
    ],
    "0.2.0|window|PlatformCapability|constructor|sensors": [
        "Checks whether device motion sensors are available and reports the active backend.",
    ],
    "0.2.0|window|PlatformCapability|constructor|gamepad": [
        "Checks whether a gamepad input backend is available.",
    ],
    "0.2.0|window|PlatformCapability|constructor|geolocation": [
        "Checks whether geolocation is available on this platform (geoclue D-Bus on Linux,",
        "CoreLocation on macOS/iOS, Windows Location API, and LocationManager on Android).",
    ],
    "0.2.0|window|PlatformCapability|constructor|keyring": [
        "Checks whether the OS credential keyring backend is available.",
    ],
    "0.2.0|window|PlatformCapability|constructor|biometric": [
        "Checks whether biometric authentication is available and enrolled on this device.",
    ],
    "0.2.0|window|PlatformCapability|constructor|video_codec": [
        "Checks whether hardware video codec support is available and reports the active backend.",
    ],
    "0.2.0|window|PlatformCapability|constructor|global_hotkeys": [
        "Checks whether system-wide hotkeys (registered with `AppConfig::add_global_hotkey`) are supported on this platform.",
        "Individual key combinations can still be rejected at registration if already claimed by another application.",
    ],
    "0.2.0|window|PlatformCapability|constructor|notifications": [
        "Checks whether native desktop notifications (`CallbackInfo::post_notification`) are available.",
        "On macOS, requires running from a `.app` bundle with a `CFBundleIdentifier`.",
    ],
    "0.2.0|window|PlatformCapability|constructor|iroh": [
        "Checks whether peer-to-peer QUIC networking (`IrohEndpoint`) is available in this build.",
    ],
    "0.2.0|window|PlatformCapability|constructor|scheduled_notifications": [
        "Checks whether scheduled notifications (`Notification::deliver_at`) can be queued with the OS for delivery while the app is closed.",
    ],
    "0.2.0|window|TransientWindowConfig|constructor|closed": [
        "Creates a closed transient window configuration with default settings.",
    ],
    "0.2.0|window|TransientWindowConfig|constructor|opened": [
        "Creates an open transient window configuration with default settings.",
    ],
    "0.2.0|window|TransientWindowConfig|function|apply_attr": [
        "Applies an XML/HTML attribute to this configuration, returning `true` if the attribute name was recognized.",
        "Supports `size=\"WxH\"` in logical pixels; invalid values for known attributes fall back to defaults, and unknown keys return `false`.",
    ],
    "0.2.0|window|IconMeta|constructor|create_for_font": [
        "Creates default icon metadata for font icons, tinting the glyph to match the current text color.",
    ],
    "0.2.0|window|IconMeta|constructor|create_for_image": [
        "Creates default icon metadata for bitmap images, preserving original colors without recoloring.",
    ],
    "0.2.0|widgets|Button|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Button|function|with_form_action": [
        "Builder method for `set_form_action`.",
    ],
    "0.2.0|widgets|FileInput|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|FileInput|function|with_paths": [
        "Builder method for `set_paths`.",
    ],
    "0.2.0|widgets|FileInput|function|with_accept": [
        "Builder method for `set_accept`.",
    ],
    "0.2.0|widgets|FileInput|function|with_multiple": [
        "Builder method for `set_multiple`.",
    ],
    "0.2.0|widgets|CheckBox|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|DropDown|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|DropDown|function|with_optgroup": [
        "Builder method for `add_optgroup`.",
    ],
    "0.2.0|widgets|ColorInput|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TextInput|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TextInput|function|with_kind": [
        "Builder method for `set_kind`.",
    ],
    "0.2.0|widgets|TextInput|function|with_name": [
        "Builder method for `set_name`.",
    ],
    "0.2.0|widgets|TextInput|function|with_pattern": [
        "Builder method for `set_pattern`.",
    ],
    "0.2.0|widgets|NumberInput|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TabHeader|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TabHeader|function|with_style": [
        "Builder method for `set_style`.",
    ],
    "0.2.0|widgets|TabHeader|function|with_reveal": [
        "Builder method for `set_reveal`.",
    ],
    "0.2.0|widgets|Frame|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ListView|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Ribbon|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Ribbon|function|with_tabs_in_titlebar": [
        "Builder method for `set_tabs_in_titlebar`.",
    ],
    "0.2.0|widgets|Ribbon|function|with_available_width": [
        "Builder method for `set_available_width`.",
    ],
    "0.2.0|widgets|Ribbon|function|with_reveal": [
        "Builder method for `set_reveal`.",
    ],
    "0.2.0|widgets|Ribbon|function|with_strip_end": [
        "Builder method for `set_strip_end`.",
    ],
    "0.2.0|widgets|Ribbon|function|with_tab_style": [
        "Builder method for `set_tab_style`.",
    ],
    "0.2.0|widgets|TreeView|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TreeViewNode|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|widgets|TreeViewNode|function|with_unloaded_children": [
        "Builder method for `set_unloaded_children`.",
    ],
    "0.2.0|widgets|TreeViewNode|function|with_badge": [
        "Builder method for `set_badge`.",
    ],
    "0.2.0|widgets|Titlebar|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|VideoWidget|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Switch|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Divider|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Card|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Badge|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Segmented|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|RadioGroup|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Tooltip|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TextArea|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Alert|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|AccordionSection|function|with_count": [
        "Builder method for `set_count`.",
    ],
    "0.2.0|widgets|Accordion|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Accordion|function|with_variant": [
        "Builder method for `set_variant`.",
    ],
    "0.2.0|widgets|Chip|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Spinner|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Popover|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ComboBox|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ComboBox|function|with_item_details": [
        "Builder method for `set_item_details`.",
    ],
    "0.2.0|widgets|ComboBox|function|with_open_on_type": [
        "Builder method for `set_open_on_type`.",
    ],
    "0.2.0|widgets|ComboBox|function|with_status": [
        "Builder method for `set_status`.",
    ],
    "0.2.0|widgets|Modal|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Toast|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Toast|function|with_auto_dismiss": [
        "Builder method for `set_auto_dismiss`.",
    ],
    "0.2.0|widgets|Toast|function|with_action": [
        "Builder method for `set_action`.",
    ],
    "0.2.0|widgets|Breadcrumb|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Breadcrumb|function|with_on_segment_menu": [
        "Builder method for `set_on_segment_menu`.",
    ],
    "0.2.0|widgets|Pagination|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Stepper|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|SplitPane|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|SplitPane|function|with_fixed_first": [
        "Builder method for `set_fixed_first`.",
    ],
    "0.2.0|widgets|SplitPane|function|with_fixed_second": [
        "Builder method for `set_fixed_second`.",
    ],
    "0.2.0|widgets|DatePicker|function|with_mode": [
        "Builder method for `set_mode`.",
    ],
    "0.2.0|widgets|DatePicker|function|with_name": [
        "Builder method for `set_name`.",
    ],
    "0.2.0|widgets|DatePicker|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|DatePicker|function|with_inline": [
        "Builder method for `set_inline`.",
    ],
    "0.2.0|widgets|DatePicker|function|with_today": [
        "Builder method for `set_today`.",
    ],
    "0.2.0|widgets|DatePicker|function|with_range": [
        "Builder method for `set_range`.",
    ],
    "0.2.0|widgets|DatePicker|function|with_week_start": [
        "Builder method for `set_week_start`.",
    ],
    "0.2.0|widgets|TimePicker|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|QuickAccessBar|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|StatusBar|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Backstage|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Dialog|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|DateTimeLocalPicker|function|with_name": [
        "Builder method for `set_name`.",
    ],
    "0.2.0|widgets|DateTimeLocalPicker|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Form|function|with_children": [
        "Builder method for `set_children`.",
    ],
    "0.2.0|widgets|Form|function|with_container_style": [
        "Builder method for `set_container_style`.",
    ],
    "0.2.0|widgets|Form|function|with_on_reset": [
        "Builder method for `set_on_reset`.",
    ],
    "0.2.0|widgets|Form|function|with_on_submit": [
        "Builder method for `set_on_submit`.",
    ],
    "0.2.0|widgets|Form|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|HiddenInput|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|HiddenInput|function|with_value": [
        "Builder method for `set_value`.",
    ],
    "0.2.0|widgets|Tile|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|widgets|Tile|function|with_detail": [
        "Builder method for `set_detail`.",
    ],
    "0.2.0|widgets|Tile|function|with_capacity": [
        "Builder method for `set_capacity`.",
    ],
    "0.2.0|widgets|Tile|function|with_selected": [
        "Builder method for `set_selected`.",
    ],
    "0.2.0|widgets|Tile|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Tile|function|with_on_click": [
        "Builder method for `set_on_click`.",
    ],
    "0.2.0|widgets|Tile|function|with_on_double_click": [
        "Builder method for `set_on_double_click`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_path": [
        "Builder method for `set_path`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_search": [
        "Builder method for `set_search`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_search_placeholder": [
        "Builder method for `set_search_placeholder`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_can_go": [
        "Builder method for `set_can_go`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_editing": [
        "Builder method for `set_editing`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_recent": [
        "Builder method for `set_recent`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_available_width": [
        "Builder method for `set_available_width`.",
    ],
    "0.2.0|widgets|AddressBar|function|with_search_shortcut": [
        "Builder method for `set_search_shortcut`.",
    ],
    "0.2.0|widgets|DetailsPane|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|widgets|DetailsPane|function|with_subtitle": [
        "Builder method for `set_subtitle`.",
    ],
    "0.2.0|widgets|DetailsPane|function|with_properties": [
        "Builder method for `set_properties`.",
    ],
    "0.2.0|widgets|DetailsPane|function|with_property": [
        "Builder method for `add_property`.",
    ],
    "0.2.0|widgets|DetailsPane|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|StatusBarSync|function|with_on_click": [
        "Builder method for `set_on_click`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_page": [
        "Builder method for `set_page`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_current_step": [
        "Builder method for `set_current_step`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_labels": [
        "Builder method for `set_labels`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_can_go_next": [
        "Builder method for `set_can_go_next`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_can_go_back": [
        "Builder method for `set_can_go_back`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_validation": [
        "Builder method for `set_validation`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_subtitle": [
        "Builder method for `set_subtitle`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_style": [
        "Builder method for `set_style`.",
    ],
    "0.2.0|widgets|WizardLayout|function|with_size": [
        "Builder method for `set_size`.",
    ],
    "0.2.0|widgets|InfoBar|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|widgets|InfoBar|function|with_action": [
        "Builder method for `set_action`.",
    ],
    "0.2.0|widgets|InfoBar|function|with_kind": [
        "Builder method for `set_kind`.",
    ],
    "0.2.0|widgets|InfoBar|function|with_on_action": [
        "Builder method for `set_on_action`.",
    ],
    "0.2.0|widgets|InfoBar|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_today": [
        "Builder method for `set_today`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_appointments": [
        "Builder method for `set_appointments`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_appointments_empty": [
        "Builder method for `set_appointments_empty`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_task_line": [
        "Builder method for `set_task_line`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_tasks": [
        "Builder method for `set_tasks`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_on_pick": [
        "Builder method for `set_on_pick`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_on_task": [
        "Builder method for `set_on_task`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_on_appointment": [
        "Builder method for `set_on_appointment`.",
    ],
    "0.2.0|widgets|ToDoBar|function|with_week_start": [
        "Builder method for `set_week_start`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_window": [
        "Builder method for `set_window`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_row_height": [
        "Builder method for `set_row_height`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_scopes": [
        "Builder method for `set_scopes`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_search": [
        "Builder method for `set_search`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_search_placeholder": [
        "Builder method for `set_search_placeholder`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_sort": [
        "Builder method for `set_sort`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_sort_direction_label": [
        "Builder method for `set_sort_direction_label`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_on_select": [
        "Builder method for `set_on_select`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_on_open": [
        "Builder method for `set_on_open`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_on_flag": [
        "Builder method for `set_on_flag`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_on_delete": [
        "Builder method for `set_on_delete`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_on_sort": [
        "Builder method for `set_on_sort`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_on_search": [
        "Builder method for `set_on_search`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_on_scope": [
        "Builder method for `set_on_scope`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_on_scroll": [
        "Builder method for `set_on_scroll`.",
    ],
    "0.2.0|widgets|SummaryList|function|with_mark": [
        "Builder method for `set_mark`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_date": [
        "Builder method for `set_date`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_fields": [
        "Builder method for `set_fields`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_field": [
        "Builder method for `add_field`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_attachments": [
        "Builder method for `set_attachments`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_info_bar": [
        "Builder method for `set_info_bar`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_body": [
        "Builder method for `set_body`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_people": [
        "Builder method for `set_people`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_on_link": [
        "Builder method for `set_on_link`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_on_load_images": [
        "Builder method for `set_on_load_images`.",
    ],
    "0.2.0|widgets|ReadingPane|function|with_on_attachment": [
        "Builder method for `set_on_attachment`.",
    ],
    "0.2.0|widgets|LoginDialog|function|with_message": [
        "Builder method for `set_message`.",
    ],
    "0.2.0|widgets|LoginDialog|function|with_credentials": [
        "Builder method for `set_credentials`.",
    ],
    "0.2.0|widgets|LoginDialog|function|with_remember": [
        "Builder method for `set_remember`.",
    ],
    "0.2.0|widgets|LoginDialog|function|with_error": [
        "Builder method for `set_error`.",
    ],
    "0.2.0|widgets|LoginDialog|function|with_labels": [
        "Builder method for `set_labels`.",
    ],
    "0.2.0|widgets|LoginDialog|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|LoginDialog|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|AboutDialog|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|widgets|AboutDialog|function|with_description": [
        "Builder method for `set_description`.",
    ],
    "0.2.0|widgets|AboutDialog|function|with_copyright": [
        "Builder method for `set_copyright`.",
    ],
    "0.2.0|widgets|AboutDialog|function|with_credit": [
        "Builder method for `add_credit`.",
    ],
    "0.2.0|widgets|AboutDialog|function|with_labels": [
        "Builder method for `set_labels`.",
    ],
    "0.2.0|widgets|AboutDialog|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|AboutDialog|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_items": [
        "Builder method for `set_items`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_item": [
        "Builder method for `add_item`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_scale": [
        "Builder method for `set_scale`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_guides": [
        "Builder method for `set_guides`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_marquee": [
        "Builder method for `set_marquee`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_editing": [
        "Builder method for `set_editing`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_snap": [
        "Builder method for `set_snap`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_snap_distance": [
        "Builder method for `set_snap_distance`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_nudge": [
        "Builder method for `set_nudge`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|SelectionAdorner|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ShortcutRecorder|function|with_hotkey": [
        "Builder method for `set_hotkey`.",
    ],
    "0.2.0|widgets|ShortcutRecorder|function|with_recording": [
        "Builder method for `set_recording`.",
    ],
    "0.2.0|widgets|ShortcutRecorder|function|with_texts": [
        "Builder method for `set_texts`.",
    ],
    "0.2.0|widgets|ShortcutRecorder|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|ShortcutRecorder|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|ShortcutRecorder|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Timeline|function|with_playhead": [
        "Builder method for `set_playhead`.",
    ],
    "0.2.0|widgets|Timeline|function|with_view": [
        "Builder method for `set_view`.",
    ],
    "0.2.0|widgets|Timeline|function|with_view_width": [
        "Builder method for `set_view_width`.",
    ],
    "0.2.0|widgets|Timeline|function|with_fps": [
        "Builder method for `set_fps`.",
    ],
    "0.2.0|widgets|Timeline|function|with_header_width": [
        "Builder method for `set_header_width`.",
    ],
    "0.2.0|widgets|Timeline|function|with_snapping": [
        "Builder method for `set_snapping`.",
    ],
    "0.2.0|widgets|Timeline|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|Timeline|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|Timeline|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_view": [
        "Builder method for `set_view`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_id": [
        "Builder method for `set_id`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_column_widths": [
        "Builder method for `set_column_widths`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_row_heights": [
        "Builder method for `set_row_heights`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_data_source": [
        "Builder method for `set_data_source`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_style_source": [
        "Builder method for `set_style_source`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_viewport": [
        "Builder method for `set_viewport`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_default_sizes": [
        "Builder method for `set_default_sizes`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_header_sizes": [
        "Builder method for `set_header_sizes`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_zoom": [
        "Builder method for `set_zoom`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_font_size": [
        "Builder method for `set_font_size`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_content_extent": [
        "Builder method for `set_content_extent`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_frozen": [
        "Builder method for `set_frozen`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_show_headers": [
        "Builder method for `set_show_headers`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_show_grid_lines": [
        "Builder method for `set_show_grid_lines`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_fill_handle": [
        "Builder method for `set_fill_handle`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_read_only": [
        "Builder method for `set_read_only`.",
    ],
    "0.2.0|widgets|CellGrid|function|with_merges": [
        "Builder method for `set_merges`.",
    ],
    "0.2.0|widgets|WizardFinishPage|function|with_logo": [
        "Builder method for `set_logo`.",
    ],
    "0.2.0|widgets|WizardFinishPage|function|with_options": [
        "Builder method for `set_options`.",
    ],
    "0.2.0|widgets|WizardFinishPage|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|WizardFinishPage|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|WizardOptionsPage|function|with_intro": [
        "Builder method for `set_intro`.",
    ],
    "0.2.0|widgets|WizardOptionsPage|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|WizardOptionsPage|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|MessageBox|function|with_buttons": [
        "Builder method for `set_buttons`.",
    ],
    "0.2.0|widgets|MessageBox|function|with_detail": [
        "Builder method for `set_detail`.",
    ],
    "0.2.0|widgets|MessageBox|function|with_dont_ask": [
        "Builder method for `set_dont_ask`.",
    ],
    "0.2.0|widgets|MessageBox|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|MessageBox|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|MessageBox|function|with_destructive_button": [
        "Builder method for `set_destructive_button`.",
    ],
    "0.2.0|widgets|MessageBox|function|with_steps": [
        "Builder method for `set_steps`.",
    ],
    "0.2.0|widgets|WizardDestinationPage|function|with_available": [
        "Builder method for `set_available`.",
    ],
    "0.2.0|widgets|WizardDestinationPage|function|with_intro": [
        "Builder method for `set_intro`.",
    ],
    "0.2.0|widgets|WizardDestinationPage|function|with_labels": [
        "Builder method for `set_labels`.",
    ],
    "0.2.0|widgets|WizardDestinationPage|function|with_reasons": [
        "Builder method for `set_reasons`.",
    ],
    "0.2.0|widgets|WizardDestinationPage|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|WizardDestinationPage|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|PathInput|function|with_placeholder": [
        "Builder method for `set_placeholder`.",
    ],
    "0.2.0|widgets|PathInput|function|with_browse_label": [
        "Builder method for `set_browse_label`.",
    ],
    "0.2.0|widgets|PathInput|function|with_dialog_title": [
        "Builder method for `set_dialog_title`.",
    ],
    "0.2.0|widgets|PathInput|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|PathInput|function|with_directory": [
        "Builder method for `set_directory`.",
    ],
    "0.2.0|widgets|PathInput|function|with_on_change": [
        "Builder method for `set_on_change`.",
    ],
    "0.2.0|widgets|PathInput|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ProgressDialog|function|with_text": [
        "Builder method for `set_text`.",
    ],
    "0.2.0|widgets|ProgressDialog|function|with_detail": [
        "Builder method for `set_detail`.",
    ],
    "0.2.0|widgets|ProgressDialog|function|with_percent": [
        "Builder method for `set_percent`.",
    ],
    "0.2.0|widgets|ProgressDialog|function|with_indeterminate": [
        "Builder method for `set_indeterminate`.",
    ],
    "0.2.0|widgets|ProgressDialog|function|with_cancel": [
        "Builder method for `set_cancel`.",
    ],
    "0.2.0|widgets|ProgressDialog|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ProgressDialog|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|WizardWelcomePage|function|with_logo": [
        "Builder method for `set_logo`.",
    ],
    "0.2.0|widgets|WizardWelcomePage|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TimelineTrack|function|with_clip": [
        "Builder method for `add_clip`.",
    ],
    "0.2.0|widgets|FindReplaceDialog|function|with_replace": [
        "Builder method for `set_replace`.",
    ],
    "0.2.0|widgets|FindReplaceDialog|function|with_status": [
        "Builder method for `set_status`.",
    ],
    "0.2.0|widgets|FindReplaceDialog|function|with_options": [
        "Builder method for `set_options`.",
    ],
    "0.2.0|widgets|FindReplaceDialog|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|FindReplaceDialog|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|ThumbnailStrip|function|with_item": [
        "Builder method for `add_item`.",
    ],
    "0.2.0|widgets|ThumbnailStrip|function|with_active": [
        "Builder method for `set_active`.",
    ],
    "0.2.0|widgets|ThumbnailStrip|function|with_thumb_size": [
        "Builder method for `set_thumb_size`.",
    ],
    "0.2.0|widgets|ThumbnailStrip|function|with_layout": [
        "Builder method for `set_layout`.",
    ],
    "0.2.0|widgets|ThumbnailStrip|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|ThumbnailStrip|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|ThumbnailStrip|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|WizardComponentsPage|function|with_intro": [
        "Builder method for `set_intro`.",
    ],
    "0.2.0|widgets|WizardComponentsPage|function|with_total_label": [
        "Builder method for `set_total_label`.",
    ],
    "0.2.0|widgets|WizardComponentsPage|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|WizardComponentsPage|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|WizardProgressPage|function|with_status": [
        "Builder method for `set_status`.",
    ],
    "0.2.0|widgets|WizardProgressPage|function|with_current_item": [
        "Builder method for `set_current_item`.",
    ],
    "0.2.0|widgets|WizardProgressPage|function|with_log": [
        "Builder method for `set_log`.",
    ],
    "0.2.0|widgets|WizardProgressPage|function|with_show_log": [
        "Builder method for `set_show_log`.",
    ],
    "0.2.0|widgets|WizardProgressPage|function|with_details_labels": [
        "Builder method for `set_details_labels`.",
    ],
    "0.2.0|widgets|WizardProgressPage|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|WizardProgressPage|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|WizardLicensePage|function|with_intro": [
        "Builder method for `set_intro`.",
    ],
    "0.2.0|widgets|WizardLicensePage|function|with_labels": [
        "Builder method for `set_labels`.",
    ],
    "0.2.0|widgets|WizardLicensePage|function|with_accepted": [
        "Builder method for `set_accepted`.",
    ],
    "0.2.0|widgets|WizardLicensePage|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|WizardLicensePage|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|WizardSummaryPage|function|with_row": [
        "Builder method for `add_row`.",
    ],
    "0.2.0|widgets|WizardSummaryPage|function|with_intro": [
        "Builder method for `set_intro`.",
    ],
    "0.2.0|widgets|WizardSummaryPage|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ListSelection|function|with_keep_one": [
        "Builder method for `set_keep_one`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_id": [
        "Builder method for `set_id`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_image": [
        "Builder method for `add_image`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_on_change": [
        "Builder method for `set_on_change`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_on_link": [
        "Builder method for `set_on_link`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_font_size": [
        "Builder method for `set_font_size`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_paragraph_spacing": [
        "Builder method for `set_paragraph_spacing`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_toolbar": [
        "Builder method for `set_toolbar`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_markdown_shortcuts": [
        "Builder method for `set_markdown_shortcuts`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_read_only": [
        "Builder method for `set_read_only`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_line_height": [
        "Builder method for `set_line_height`.",
    ],
    "0.2.0|widgets|RichTextEditor|function|with_body_points": [
        "Builder method for `set_body_points`.",
    ],
    "0.2.0|widgets|CloseGuard|function|with_dirty": [
        "Builder method for `set_dirty`.",
    ],
    "0.2.0|widgets|CloseGuard|function|with_asking": [
        "Builder method for `set_asking`.",
    ],
    "0.2.0|widgets|CloseGuard|function|with_title": [
        "Builder method for `set_title`.",
    ],
    "0.2.0|widgets|CloseGuard|function|with_question": [
        "Builder method for `set_question`.",
    ],
    "0.2.0|widgets|CloseGuard|function|with_labels": [
        "Builder method for `set_labels`.",
    ],
    "0.2.0|widgets|CloseGuard|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|CloseGuard|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|CloseGuard|function|with_dirty_check": [
        "Builder method for `set_dirty_check`.",
    ],
    "0.2.0|widgets|DateRepeatPicker|function|with_completion_option": [
        "Builder method for `set_completion_option`.",
    ],
    "0.2.0|widgets|DateRepeatPicker|function|with_end_option": [
        "Builder method for `set_end_option`.",
    ],
    "0.2.0|widgets|DateRepeatPicker|function|with_month_weekday_option": [
        "Builder method for `set_month_weekday_option`.",
    ],
    "0.2.0|widgets|DateRepeatPicker|function|with_on_change": [
        "Builder method for `set_on_change`.",
    ],
    "0.2.0|widgets|DateRepeatPicker|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|DateRepeatPicker|function|with_week_start": [
        "Builder method for `set_week_start`.",
    ],
    "0.2.0|widgets|Chart|function|with_accent": [
        "Builder method for `set_accent`.",
    ],
    "0.2.0|widgets|Chart|function|with_added_series": [
        "Builder method for `add_series`.",
    ],
    "0.2.0|widgets|Chart|function|with_axis_titles": [
        "Builder method for `set_axis_titles`.",
    ],
    "0.2.0|widgets|Chart|function|with_categories": [
        "Builder method for `set_categories`.",
    ],
    "0.2.0|widgets|Chart|function|with_kind": [
        "Builder method for `set_kind`.",
    ],
    "0.2.0|widgets|Chart|function|with_on_select": [
        "Builder method for `set_on_select`.",
    ],
    "0.2.0|widgets|Chart|function|with_selected": [
        "Builder method for `set_selected`.",
    ],
    "0.2.0|widgets|Chart|function|with_series": [
        "Builder method for `set_series`.",
    ],
    "0.2.0|widgets|Chart|function|with_shell_accent": [
        "Builder method for `set_shell_accent`.",
    ],
    "0.2.0|widgets|Chart|function|with_show_grid": [
        "Builder method for `set_show_grid`.",
    ],
    "0.2.0|widgets|Chart|function|with_show_legend": [
        "Builder method for `set_show_legend`.",
    ],
    "0.2.0|widgets|Chart|function|with_show_table": [
        "Builder method for `set_show_table`.",
    ],
    "0.2.0|widgets|Chart|function|with_size": [
        "Builder method for `set_size`.",
    ],
    "0.2.0|widgets|Chart|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Chart|function|with_title": [
        "Builder method for `set_title`.",
    ],
    "0.2.0|widgets|Chart|function|with_y_range": [
        "Builder method for `set_y_range`.",
    ],
    "0.2.0|widgets|ChartSeries|function|with_color": [
        "Builder method for `set_color`.",
    ],
    "0.2.0|widgets|DataTable|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|DataTable|function|with_data_source": [
        "Builder method for `set_data_source`.",
    ],
    "0.2.0|widgets|DataTable|function|with_font_size": [
        "Builder method for `set_font_size`.",
    ],
    "0.2.0|widgets|DataTable|function|with_frozen_columns": [
        "Builder method for `set_frozen_columns`.",
    ],
    "0.2.0|widgets|DataTable|function|with_id": [
        "Builder method for `set_id`.",
    ],
    "0.2.0|widgets|DataTable|function|with_on_edit": [
        "Builder method for `set_on_edit`.",
    ],
    "0.2.0|widgets|DataTable|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|DataTable|function|with_read_only": [
        "Builder method for `set_read_only`.",
    ],
    "0.2.0|widgets|DataTable|function|with_row_count": [
        "Builder method for `set_row_count`.",
    ],
    "0.2.0|widgets|DataTable|function|with_row_height": [
        "Builder method for `set_row_height`.",
    ],
    "0.2.0|widgets|DataTable|function|with_show_filter_row": [
        "Builder method for `set_show_filter_row`.",
    ],
    "0.2.0|widgets|DataTable|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|DataTable|function|with_view": [
        "Builder method for `set_view`.",
    ],
    "0.2.0|widgets|DataTable|function|with_viewport": [
        "Builder method for `set_viewport`.",
    ],
    "0.2.0|widgets|DataTable|function|with_rows_draggable": [
        "Builder method for `set_rows_draggable`.",
    ],
    "0.2.0|widgets|DataTableColumn|function|with_align": [
        "Builder method for `set_align`.",
    ],
    "0.2.0|widgets|DataTableColumn|function|with_editable": [
        "Builder method for `set_editable`.",
    ],
    "0.2.0|widgets|DataTableColumn|function|with_filterable": [
        "Builder method for `set_filterable`.",
    ],
    "0.2.0|widgets|DataTableColumn|function|with_sortable": [
        "Builder method for `set_sortable`.",
    ],
    "0.2.0|widgets|DataTableCell|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|widgets|CodeView|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|CodeView|function|with_data_source": [
        "Builder method for `set_data_source`.",
    ],
    "0.2.0|widgets|CodeView|function|with_font_size": [
        "Builder method for `set_font_size`.",
    ],
    "0.2.0|widgets|CodeView|function|with_highlight_current_line": [
        "Builder method for `set_highlight_current_line`.",
    ],
    "0.2.0|widgets|CodeView|function|with_id": [
        "Builder method for `set_id`.",
    ],
    "0.2.0|widgets|CodeView|function|with_line_count": [
        "Builder method for `set_line_count`.",
    ],
    "0.2.0|widgets|CodeView|function|with_line_height": [
        "Builder method for `set_line_height`.",
    ],
    "0.2.0|widgets|CodeView|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|CodeView|function|with_read_only": [
        "Builder method for `set_read_only`.",
    ],
    "0.2.0|widgets|CodeView|function|with_show_line_numbers": [
        "Builder method for `set_show_line_numbers`.",
    ],
    "0.2.0|widgets|CodeView|function|with_tab_width": [
        "Builder method for `set_tab_width`.",
    ],
    "0.2.0|widgets|CodeView|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|CodeView|function|with_view": [
        "Builder method for `set_view`.",
    ],
    "0.2.0|widgets|CodeView|function|with_viewport": [
        "Builder method for `set_viewport`.",
    ],
    "0.2.0|widgets|CodeViewView|function|with_cursor": [
        "Builder method for `set_cursor`.",
    ],
    "0.2.0|widgets|DateRangePicker|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|DateRangePicker|function|with_presets": [
        "Builder method for `set_presets`.",
    ],
    "0.2.0|widgets|DateRangePicker|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|DateRangePicker|function|with_view": [
        "Builder method for `set_view`.",
    ],
    "0.2.0|widgets|DateRangePicker|function|with_week_start": [
        "Builder method for `set_week_start`.",
    ],
    "0.2.0|widgets|Gauge|function|with_accent": [
        "Builder method for `set_accent`.",
    ],
    "0.2.0|widgets|Gauge|function|with_band": [
        "Builder method for `add_band`.",
    ],
    "0.2.0|widgets|Gauge|function|with_bands": [
        "Builder method for `set_bands`.",
    ],
    "0.2.0|widgets|Gauge|function|with_kind": [
        "Builder method for `set_kind`.",
    ],
    "0.2.0|widgets|Gauge|function|with_label": [
        "Builder method for `set_label`.",
    ],
    "0.2.0|widgets|Gauge|function|with_range": [
        "Builder method for `set_range`.",
    ],
    "0.2.0|widgets|Gauge|function|with_show_bands": [
        "Builder method for `set_show_bands`.",
    ],
    "0.2.0|widgets|Gauge|function|with_size": [
        "Builder method for `set_size`.",
    ],
    "0.2.0|widgets|Gauge|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Gauge|function|with_thickness": [
        "Builder method for `set_thickness`.",
    ],
    "0.2.0|widgets|Gauge|function|with_unit": [
        "Builder method for `set_unit`.",
    ],
    "0.2.0|widgets|Gauge|function|with_value": [
        "Builder method for `set_value`.",
    ],
    "0.2.0|widgets|Gauge|function|with_value_text": [
        "Builder method for `set_value_text`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_cell_size": [
        "Builder method for `set_cell_size`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_count": [
        "Builder method for `set_count`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_data_source": [
        "Builder method for `set_data_source`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_id": [
        "Builder method for `set_id`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_view": [
        "Builder method for `set_view`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_viewport": [
        "Builder method for `set_viewport`.",
    ],
    "0.2.0|widgets|IconGrid|function|with_groups": [
        "Builder method for `set_groups`.",
    ],
    "0.2.0|widgets|IconGridView|function|with_selection": [
        "Builder method for `set_selection`.",
    ],
    "0.2.0|widgets|IconGridView|function|with_top_row": [
        "Builder method for `set_top_row`.",
    ],
    "0.2.0|widgets|IconGridItem|function|with_badge": [
        "Builder method for `set_badge`.",
    ],
    "0.2.0|widgets|IconGridItem|function|with_image": [
        "Builder method for `set_image`.",
    ],
    "0.2.0|widgets|IconGridItem|function|with_name": [
        "Builder method for `set_name`.",
    ],
    "0.2.0|widgets|IconGridItem|function|with_lines": [
        "Builder method for `set_lines`.",
    ],
    "0.2.0|widgets|IconGridItem|function|with_placeholder": [
        "Builder method for `set_placeholder`.",
    ],
    "0.2.0|widgets|LevelMeter|function|with_level": [
        "Builder method for `set_level`.",
    ],
    "0.2.0|widgets|LevelMeter|function|with_orientation": [
        "Builder method for `set_orientation`.",
    ],
    "0.2.0|widgets|LevelMeter|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|MediaControls|function|with_on_action": [
        "Builder method for `set_on_action`.",
    ],
    "0.2.0|widgets|MediaControls|function|with_show_skip": [
        "Builder method for `set_show_skip`.",
    ],
    "0.2.0|widgets|MediaControls|function|with_shuffle_repeat": [
        "Builder method for `set_shuffle_repeat`.",
    ],
    "0.2.0|widgets|MediaControls|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|MediaControls|function|with_volume": [
        "Builder method for `set_volume`.",
    ],
    "0.2.0|widgets|MediaControls|function|with_size": [
        "Builder method for `set_size`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_allow_negative": [
        "Builder method for `set_allow_negative`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_amount": [
        "Builder method for `set_amount`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_locale": [
        "Builder method for `set_locale`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_max": [
        "Builder method for `set_max`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_min": [
        "Builder method for `set_min`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_on_change": [
        "Builder method for `set_on_change`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_on_commit": [
        "Builder method for `set_on_commit`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_placeholder": [
        "Builder method for `set_placeholder`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_show_currency": [
        "Builder method for `set_show_currency`.",
    ],
    "0.2.0|widgets|MoneyInput|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_create_label": [
        "Builder method for `set_create_label`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_debounce_ms": [
        "Builder method for `set_debounce_ms`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_filter": [
        "Builder method for `set_filter`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_items": [
        "Builder method for `set_items`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_loading": [
        "Builder method for `set_loading`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_max_rows": [
        "Builder method for `set_max_rows`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_placeholder": [
        "Builder method for `set_placeholder`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_query": [
        "Builder method for `set_query`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_selected": [
        "Builder method for `set_selected`.",
    ],
    "0.2.0|widgets|ReferencePicker|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|SeekBar|function|with_buffered": [
        "Builder method for `set_buffered`.",
    ],
    "0.2.0|widgets|SeekBar|function|with_chapters": [
        "Builder method for `set_chapters`.",
    ],
    "0.2.0|widgets|SeekBar|function|with_on_seek": [
        "Builder method for `set_on_seek`.",
    ],
    "0.2.0|widgets|SeekBar|function|with_show_times": [
        "Builder method for `set_show_times`.",
    ],
    "0.2.0|widgets|SeekBar|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|SeekBar|function|with_chapter_titles": [
        "Builder method for `set_chapter_titles`.",
    ],
    "0.2.0|widgets|SeekBar|function|with_thumbnails": [
        "Builder method for `set_thumbnails`.",
    ],
    "0.2.0|widgets|TerminalView|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|TerminalView|function|with_data_source": [
        "Builder method for `set_data_source`.",
    ],
    "0.2.0|widgets|TerminalView|function|with_font_size": [
        "Builder method for `set_font_size`.",
    ],
    "0.2.0|widgets|TerminalView|function|with_id": [
        "Builder method for `set_id`.",
    ],
    "0.2.0|widgets|TerminalView|function|with_line_height": [
        "Builder method for `set_line_height`.",
    ],
    "0.2.0|widgets|TerminalView|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|TerminalView|function|with_palette": [
        "Builder method for `set_palette`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_accessibility_name": [
        "Builder method for `set_accessibility_name`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_allow_duplicates": [
        "Builder method for `set_allow_duplicates`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_max_suggestions": [
        "Builder method for `set_max_suggestions`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_on_validate": [
        "Builder method for `set_on_validate`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_placeholder": [
        "Builder method for `set_placeholder`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_state": [
        "Builder method for `set_state`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_suggestions": [
        "Builder method for `set_suggestions`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_text": [
        "Builder method for `set_text`.",
    ],
    "0.2.0|widgets|TokenInput|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TokenInputState|function|with_active": [
        "Builder method for `set_active`.",
    ],
    "0.2.0|widgets|TokenInputState|function|with_text": [
        "Builder method for `set_text`.",
    ],
    "0.2.0|widgets|Toolbar|function|with_available_width": [
        "Builder method for `set_available_width`.",
    ],
    "0.2.0|widgets|Toolbar|function|with_item": [
        "Builder method for `add_item`.",
    ],
    "0.2.0|widgets|Toolbar|function|with_items": [
        "Builder method for `set_items`.",
    ],
    "0.2.0|widgets|Toolbar|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|Toolbar|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|Toolbar|function|with_measured_widths": [
        "Builder method for `set_measured_widths`.",
    ],
    "0.2.0|widgets|ToolbarItem|function|with_disabled": [
        "Builder method for `set_disabled`.",
    ],
    "0.2.0|widgets|ToolbarItem|function|with_never_overflow": [
        "Builder method for `set_never_overflow`.",
    ],
    "0.2.0|widgets|ToolbarItem|function|with_pressed": [
        "Builder method for `set_pressed`.",
    ],
    "0.2.0|widgets|ToolbarItem|function|with_show_label": [
        "Builder method for `set_show_label`.",
    ],
    "0.2.0|widgets|ToolbarItem|function|with_tooltip": [
        "Builder method for `set_tooltip`.",
    ],
    "0.2.0|widgets|Waveform|function|with_on_seek": [
        "Builder method for `set_on_seek`.",
    ],
    "0.2.0|widgets|Waveform|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|RibbonFileMenuCommand|function|with_description": [
        "Builder method for `set_description`.",
    ],
    "0.2.0|widgets|RibbonFileMenuCommand|function|with_disabled": [
        "Builder method for `set_disabled`.",
    ],
    "0.2.0|widgets|RibbonFileMenuCommand|function|with_child": [
        "Builder method for `add_child`.",
    ],
    "0.2.0|widgets|RibbonFileMenuCommand|function|with_separator_before": [
        "Builder method for `set_separator_before`.",
    ],
    "0.2.0|widgets|RibbonFileMenuPlace|function|with_detail": [
        "Builder method for `set_detail`.",
    ],
    "0.2.0|widgets|RibbonFileMenuPlace|function|with_pinned": [
        "Builder method for `set_pinned`.",
    ],
    "0.2.0|widgets|RibbonFileMenu|function|with_command": [
        "Builder method for `add_command`.",
    ],
    "0.2.0|widgets|RibbonFileMenu|function|with_places": [
        "Builder method for `set_places`.",
    ],
    "0.2.0|widgets|RibbonFileMenu|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|RibbonFileMenu|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TabContent|function|with_switch": [
        "Builder method for `set_switch`.",
    ],
    "0.2.0|widgets|TabContent|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TabContent|function|with_reveal": [
        "Builder method for `set_reveal`.",
    ],
    "0.2.0|widgets|PieMarker|function|with_label": [
        "Builder method for `set_label`.",
    ],
    "0.2.0|widgets|PieMarker|function|with_on_click": [
        "Builder method for `set_on_click`.",
    ],
    "0.2.0|widgets|TabOverview|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|widgets|TabOverview|function|with_words": [
        "Builder method for `set_words`.",
    ],
    "0.2.0|widgets|TabOverview|function|with_highlighted": [
        "Builder method for `set_highlighted`.",
    ],
    "0.2.0|widgets|TabOverview|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|widgets|TabOverviewButton|function|with_on_click": [
        "Builder method for `set_on_click`.",
    ],
    "0.2.0|widgets|ToastStack|function|with_bottom_inset": [
        "Builder method for `set_bottom_inset`.",
    ],
    "0.2.0|widgets|ToastStack|function|with_max_visible": [
        "Builder method for `set_max_visible`.",
    ],
    "0.2.0|widgets|ToastStack|function|with_toast": [
        "Builder method for `add_toast`.",
    ],
    "0.2.0|app|AppConfig|function|set_global_hotkeys_callback": [
        "In-place version of `with_global_hotkeys_callback`.",
    ],
    "0.2.0|app|AppConfig|function|set_theme": [
        "In-place version of `with_theme`.",
    ],
    "0.2.0|app|AppConfig|function|set_text_antialiasing": [
        "In-place version of `with_text_antialiasing`.",
    ],
    "0.2.0|app|AppConfig|function|set_mode": [
        "In-place version of `with_mode`.",
    ],
    "0.2.0|app|AppConfig|function|set_light": [
        "In-place version of `with_light`.",
    ],
    "0.2.0|app|AppConfig|function|set_theme_font": [
        "In-place version of `with_theme_font`.",
    ],
    "0.2.0|app|AppConfig|function|set_trust_roots": [
        "In-place version of `with_trust_roots`.",
    ],
    "0.2.0|shells|ShellCommandPalette|function|with_command": [
        "Builder method for `add_command`.",
    ],
    "0.2.0|shells|ShellCommandPalette|function|with_commands": [
        "Builder method for `set_commands`.",
    ],
    "0.2.0|shells|ShellCommandPalette|function|with_query": [
        "Builder method for `set_query`.",
    ],
    "0.2.0|shells|ShellCommandPalette|function|with_placeholder": [
        "Builder method for `set_placeholder`.",
    ],
    "0.2.0|shells|ShellCommandPalette|function|with_open": [
        "Builder method for `set_open`.",
    ],
    "0.2.0|shells|ShellCommandPalette|function|with_on_query": [
        "Builder method for `set_on_query`.",
    ],
    "0.2.0|shells|ShellCommandPalette|function|with_on_run": [
        "Builder method for `set_on_run`.",
    ],
    "0.2.0|shells|ShellCommandPalette|function|with_on_close": [
        "Builder method for `set_on_close`.",
    ],
    "0.2.0|shells|ShellCommandPalette|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|ShellSettingsSection|function|with_keywords": [
        "Builder method for `set_keywords`.",
    ],
    "0.2.0|shells|MediaShell|function|with_sidebar_ratio": [
        "Builder method for `set_sidebar_ratio`.",
    ],
    "0.2.0|shells|ShellPaletteCommand|function|with_shortcut": [
        "Builder method for `set_shortcut`.",
    ],
    "0.2.0|shells|ShellPaletteCommand|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|shells|ShellPaletteCommand|function|with_category": [
        "Builder method for `set_category`.",
    ],
    "0.2.0|shells|BrowserShell|function|with_ribbon": [
        "Builder method for `set_ribbon`.",
    ],
    "0.2.0|shells|BrowserShell|function|with_preview": [
        "Builder method for `set_preview`.",
    ],
    "0.2.0|shells|BrowserShell|function|with_details": [
        "Builder method for `set_details`.",
    ],
    "0.2.0|shells|BrowserShell|function|with_tree_ratio": [
        "Builder method for `set_tree_ratio`.",
    ],
    "0.2.0|shells|BrowserShell|function|with_content_ratio": [
        "Builder method for `set_content_ratio`.",
    ],
    "0.2.0|shells|BrowserShell|function|with_details_ratio": [
        "Builder method for `set_details_ratio`.",
    ],
    "0.2.0|shells|BrowserShell|function|with_tree_visible": [
        "Builder method for `set_tree_visible`.",
    ],
    "0.2.0|shells|BrowserShell|function|with_preview_width": [
        "Builder method for `set_preview_width`.",
    ],
    "0.2.0|shells|BrowserShell|function|with_tree_width": [
        "Builder method for `set_tree_width`.",
    ],
    "0.2.0|shells|ShellNavigationGroup|function|with_count": [
        "Builder method for `set_count`.",
    ],
    "0.2.0|shells|ShellNavigationGroup|function|with_open": [
        "Builder method for `set_open`.",
    ],
    "0.2.0|shells|ShellNavigationModule|function|with_badge": [
        "Builder method for `set_badge`.",
    ],
    "0.2.0|shells|CallShell|function|with_header": [
        "Builder method for `set_header`.",
    ],
    "0.2.0|shells|CallShell|function|with_tile": [
        "Builder method for `add_tile`.",
    ],
    "0.2.0|shells|CallShell|function|with_side_panel": [
        "Builder method for `set_side_panel`.",
    ],
    "0.2.0|shells|CallShell|function|with_devices": [
        "Builder method for `set_devices`.",
    ],
    "0.2.0|shells|CallShell|function|with_tiles_ratio": [
        "Builder method for `set_tiles_ratio`.",
    ],
    "0.2.0|shells|CallShell|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|CallShell|function|with_stage": [
        "Builder method for `set_stage`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_section": [
        "Builder method for `add_section`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_sections": [
        "Builder method for `set_sections`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_search": [
        "Builder method for `set_search`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_search_placeholder": [
        "Builder method for `set_search_placeholder`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_active_category": [
        "Builder method for `set_active_category`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_on_category": [
        "Builder method for `set_on_category`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_on_search": [
        "Builder method for `set_on_search`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_category_icons": [
        "Builder method for `set_category_icons`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_category_badges": [
        "Builder method for `set_category_badges`.",
    ],
    "0.2.0|shells|ShellSettingsLayout|function|with_footer": [
        "Builder method for `set_footer`.",
    ],
    "0.2.0|shells|ShellEmptyState|function|with_icon": [
        "Builder method for `set_icon`.",
    ],
    "0.2.0|shells|ShellEmptyState|function|with_detail": [
        "Builder method for `set_detail`.",
    ],
    "0.2.0|shells|ShellEmptyState|function|with_action_label": [
        "Builder method for `set_action_label`.",
    ],
    "0.2.0|shells|ShellEmptyState|function|with_on_action": [
        "Builder method for `set_on_action`.",
    ],
    "0.2.0|shells|ShellEmptyState|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_title_row": [
        "Builder method for `set_title_row`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_ribbon": [
        "Builder method for `set_ribbon`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_backstage": [
        "Builder method for `set_backstage`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_pane": [
        "Builder method for `add_pane`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_panes": [
        "Builder method for `set_panes`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_bottom": [
        "Builder method for `set_bottom`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_right_bar": [
        "Builder method for `set_right_bar`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_right_bar_label": [
        "Builder method for `set_right_bar_label`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_status_bar": [
        "Builder method for `set_status_bar`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_on_pane_focus": [
        "Builder method for `set_on_pane_focus`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_on_pane_resize": [
        "Builder method for `set_on_pane_resize`.",
    ],
    "0.2.0|shells|OfficeShell|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_header": [
        "Builder method for `set_header`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_group": [
        "Builder method for `add_group`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_groups": [
        "Builder method for `set_groups`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_module": [
        "Builder method for `add_module`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_modules": [
        "Builder method for `set_modules`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_active_module": [
        "Builder method for `set_active_module`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_label": [
        "Builder method for `set_label`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_collapsed": [
        "Builder method for `set_collapsed`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|ShellNavigationPane|function|with_trees_only": [
        "Builder method for `set_trees_only`.",
    ],
    "0.2.0|shells|ShellPane|function|with_label": [
        "Builder method for `set_label`.",
    ],
    "0.2.0|shells|ShellPane|function|with_kind": [
        "Builder method for `set_kind`.",
    ],
    "0.2.0|shells|ShellPane|function|with_ratio": [
        "Builder method for `set_ratio`.",
    ],
    "0.2.0|shells|ShellPane|function|with_width": [
        "Builder method for `set_width`.",
    ],
    "0.2.0|shells|ShellPane|function|with_visible": [
        "Builder method for `set_visible`.",
    ],
    "0.2.0|shells|ShellPane|function|with_size": [
        "Builder method for `set_size`.",
    ],
    "0.2.0|shells|UtilityShell|function|with_title_row": [
        "Builder method for `set_title_row`.",
    ],
    "0.2.0|shells|UtilityShell|function|with_modes": [
        "Builder method for `set_modes`.",
    ],
    "0.2.0|shells|UtilityShell|function|with_label": [
        "Builder method for `set_label`.",
    ],
    "0.2.0|shells|UtilityShell|function|with_min_size": [
        "Builder method for `set_min_size`.",
    ],
    "0.2.0|shells|UtilityShell|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|DeveloperShell|function|with_panel": [
        "Builder method for `set_panel`.",
    ],
    "0.2.0|shells|DeveloperShell|function|with_side_bar_ratio": [
        "Builder method for `set_side_bar_ratio`.",
    ],
    "0.2.0|shells|DeveloperShell|function|with_panel_ratio": [
        "Builder method for `set_panel_ratio`.",
    ],
    "0.2.0|shells|MobileShell|function|with_page": [
        "Builder method for `add_page`.",
    ],
    "0.2.0|shells|MobileShell|function|with_pages": [
        "Builder method for `set_pages`.",
    ],
    "0.2.0|shells|MobileShell|function|with_actions": [
        "Builder method for `set_actions`.",
    ],
    "0.2.0|shells|MobileShell|function|with_fab": [
        "Builder method for `set_fab`.",
    ],
    "0.2.0|shells|MobileShell|function|with_tab": [
        "Builder method for `add_tab`.",
    ],
    "0.2.0|shells|MobileShell|function|with_tabs": [
        "Builder method for `set_tabs`.",
    ],
    "0.2.0|shells|MobileShell|function|with_active_tab": [
        "Builder method for `set_active_tab`.",
    ],
    "0.2.0|shells|MobileShell|function|with_top_inset": [
        "Builder method for `set_top_inset`.",
    ],
    "0.2.0|shells|MobileShell|function|with_back": [
        "Builder method for `set_back`.",
    ],
    "0.2.0|shells|MobileShell|function|with_on_back": [
        "Builder method for `set_on_back`.",
    ],
    "0.2.0|shells|MobileShell|function|with_on_tab": [
        "Builder method for `set_on_tab`.",
    ],
    "0.2.0|shells|MobileShell|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|PimShell|function|with_todo_bar": [
        "Builder method for `set_todo_bar`.",
    ],
    "0.2.0|shells|PimShell|function|with_list_label": [
        "Builder method for `set_list_label`.",
    ],
    "0.2.0|shells|PimShell|function|with_navigation_ratio": [
        "Builder method for `set_navigation_ratio`.",
    ],
    "0.2.0|shells|PimShell|function|with_list_ratio": [
        "Builder method for `set_list_ratio`.",
    ],
    "0.2.0|shells|DocumentShell|function|with_navigation": [
        "Builder method for `set_navigation`.",
    ],
    "0.2.0|shells|DocumentShell|function|with_side_pane": [
        "Builder method for `set_side_pane`.",
    ],
    "0.2.0|shells|DocumentShell|function|with_navigation_ratio": [
        "Builder method for `set_navigation_ratio`.",
    ],
    "0.2.0|shells|DocumentShell|function|with_document_ratio": [
        "Builder method for `set_document_ratio`.",
    ],
    "0.2.0|shells|RecordsShell|function|with_cards": [
        "Builder method for `set_cards`.",
    ],
    "0.2.0|shells|RecordsShell|function|with_form": [
        "Builder method for `set_form`.",
    ],
    "0.2.0|shells|RecordsShell|function|with_table_ratio": [
        "Builder method for `set_table_ratio`.",
    ],
    "0.2.0|shells|ShellThemeScope|function|with_accent": [
        "Builder method for `set_accent`.",
    ],
    "0.2.0|shells|ShellThemeScope|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|TimelineShell|function|with_menu_bar": [
        "Builder method for `set_menu_bar`.",
    ],
    "0.2.0|shells|TimelineShell|function|with_meters": [
        "Builder method for `set_meters`.",
    ],
    "0.2.0|shells|TimelineShell|function|with_timeline_ratio": [
        "Builder method for `set_timeline_ratio`.",
    ],
    "0.2.0|shells|ShellBottomTab|function|with_badge": [
        "Builder method for `set_badge`.",
    ],
    "0.2.0|shells|CanvasShell|function|with_menu_bar": [
        "Builder method for `set_menu_bar`.",
    ],
    "0.2.0|shells|CanvasShell|function|with_tool_options": [
        "Builder method for `set_tool_options`.",
    ],
    "0.2.0|shells|CanvasShell|function|with_tool_palette": [
        "Builder method for `set_tool_palette`.",
    ],
    "0.2.0|shells|CanvasShell|function|with_document_tabs": [
        "Builder method for `set_document_tabs`.",
    ],
    "0.2.0|shells|CanvasShell|function|with_panels": [
        "Builder method for `set_panels`.",
    ],
    "0.2.0|shells|CanvasShell|function|with_drawer": [
        "Builder method for `set_drawer`.",
    ],
    "0.2.0|shells|CanvasShell|function|with_canvas_ratio": [
        "Builder method for `set_canvas_ratio`.",
    ],
    "0.2.0|shells|CanvasShell|function|with_drawer_ratio": [
        "Builder method for `set_drawer_ratio`.",
    ],
    "0.2.0|shells|CanvasShell|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_category_icons": [
        "Builder method for `set_category_icons`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_setting": [
        "Builder method for `add_setting`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_settings": [
        "Builder method for `set_settings`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_search": [
        "Builder method for `set_search`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_active_category": [
        "Builder method for `set_active_category`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_apply_mode": [
        "Builder method for `set_apply_mode`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_labels": [
        "Builder method for `set_labels`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_texts": [
        "Builder method for `set_texts`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_on_event": [
        "Builder method for `set_on_event`.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|with_theme": [
        "Builder method for `set_theme`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|keyring_delete_in": [
        "`keyring_delete` in `namespace`.",
    ],
    "0.2.0|dom|NodeData|constructor|create_webview": [
        "A `<webview>` showing the page `src`, its cookies and storage in the",
        "app's ephemeral store (see `NodeType::WebView`). The page is the",
        "node's `src` attribute, as on an iframe.",
    ],
    "0.2.0|widgets|TextInput|function|set_pattern": [
        "HTML `pattern`: the whole value must match `pattern` (see",
        "`TextInputState::pattern`).",
    ],
    "0.2.0|widgets|ListView|function|with_selected_row": [
        "Builder form of `set_selected_row`.",
    ],
    "0.2.0|widgets|Titlebar|function|with_border_bottom_inactive": [
        "The line's color while the window is unfocused (`:backdrop`).",
    ],
    "0.2.0|widgets|ScreenCaptureWidget|function|with_on_frame": [
        "Builder form of `set_on_frame`.",
    ],
    "0.2.0|widgets|VideoWidget|function|with_on_frame": [
        "Builder form of `set_on_frame`.",
    ],
    "0.2.0|widgets|VideoWidget|function|with_on_status": [
        "Builder form of `set_on_status`.",
    ],
    "0.2.0|widgets|Badge|constructor|with_kind": [
        "Creates a new badge with the given text and color variant.",
    ],
    "0.2.0|widgets|Spinner|constructor|create": [
        "Creates a new spinner with the default size (24px) and accent color.",
    ],
    "0.2.0|widgets|Modal|function|dom": [
        "Renders the modal into a `Dom` subtree with the `__azul-native-modal`",
        "class (the backdrop).",
    ],
    "0.2.0|widgets|DatePicker|function|set_today": [
        "Today's date, ringed in the grid when its month is displayed (see",
        "`today`).",
    ],
    "0.2.0|widgets|RibbonGallery|function|with_columns": [
        "Builder method: `set_columns`.",
    ],
    "0.2.0|widgets|RibbonButton|function|set_disabled": [
        "Disables the button: `reason` says why the command cannot run now",
        "(an empty reason enables it again). See `disabled_reason`.",
    ],
    "0.2.0|widgets|RibbonStyle|constructor|from_system": [
        "Derives the ribbon style from the OS theme (see",
        "`RibbonTheme::from_system`). Pass `SystemStyle::detect()` for the",
        "live system look, e.g. to render a \"system native\" ribbon.",
    ],
    "0.2.0|widgets|QuickAccessStyle|constructor|from_theme": [
        "Derives every part style from the given palette. Pair with `QuickAccessTheme.from_system` to take the desktop's neutrals and then re-assert an app's own brand colors.",
    ],
    "0.2.0|widgets|ListSelection|function|select": [
        "A click on row `key` of a positional list with the modifiers held:",
        "plain = `click`, `ctrl` = `toggle`, `shift` =",
        "`extend`, both = `add_range`.",
    ],
    "0.2.0|widgets|RichTextDoc|constructor|create_from_blocks": [
        "`blocks`, normalized (`normalize`).",
    ],
    "0.2.0|widgets|CodeViewLine|constructor|create": [
        "A line of `text` with the colors `spans`.",
    ],
    "0.2.0|widgets|Gauge|function|set_accent": [
        "The value's color outside every band (default: the theme's accent).",
    ],
    "0.2.0|widgets|MoneyInput|constructor|create": [
        "A money input holding `amount` minor units of `currency` (written in",
        "English until `with_locale`).",
    ],
    "0.2.0|widgets|TerminalPalette|function|ansi": [
        "ANSI color `index` (0..15; past 15 the last bright one).",
    ],
    "0.2.0|widgets|Waveform|function|encode_wav": [
        "`samples` (interleaved, `channels` of them, `-1.0..=1.0`) as a 16-bit",
        "PCM WAV file at `sample_rate` Hz (`wav_pcm16`): a recording, a test",
        "tone, a sample sound.",
    ],
    "0.2.0|widgets|RibbonFileMenuPlace|function|set_detail": [
        "Where the place is (see `detail`).",
    ],
    "0.2.0|app|HotkeyModifiers|constructor|primary": [
        "`primary_for` for the host this process runs on.",
    ],
    "0.2.0|app|GlobalHotkeysCallbackInfo|function|add_global_hotkey_with_description": [
        "`add_global_hotkey` with the text the desktop shows for it.",
    ],
    "0.2.0|task|Thread|function|set_frame_ticks": [
        "`with_frame_ticks` on a thread that exists.",
    ],
    "0.2.0|misc|PaginationSnapshot|function|break_line_start_byte": [
        "The byte (in `break_line_start_run`) the first line of break",
        "`index`'s next page starts at. `None` when the break splits no block.",
    ],
    "0.2.0|misc|Keyring|function|delete_quietly_in": [
        "`delete_blocking_in` without ever showing a prompt (`Denied`",
        "where the system would have to ask).",
    ],
    "0.2.0|audio|AudioSink|function|resume": [
        "Plays on after `pause`.",
    ],
    "0.2.0|uuid|Uuid|function|short_from_seed": [
        "`Uuid::from_seed` as a 22-character flickrBase58 string: the same",
        "128 bits, spelled like `Uuid::short`. Same seed, same id; see",
        "`Uuid::from_seed` for where the seed comes from.",
    ],
    "0.2.0|sensor|PowerState|constructor|headless": [
        "`PowerState::HEADLESS`.",
    ],
    "0.2.0|shells|MediaShell|function|office_shell": [
        "The `OfficeShell` this shell is: sidebar | content, the",
        "now-playing bar as the footer.",
    ],
    "0.2.0|shells|ShellPane|function|set_size": [
        "The size the pane keeps on its splitter (see `size`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_picked_screen_color": [
        "The outcome of the most recent `pick_screen_color` in this window: the color under the",
        "pointer when the user clicked, or `None` if they cancelled (or no pick has completed yet).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|clear_selection_owner_color": [
        "Drop a participant's color, so their caret falls back to the node's",
        "`caret-color` (U1).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|keyring_get_in": [
        "`keyring_get` in `namespace`.",
    ],
    "0.2.0|dom|Dom|constructor|create_webview_with_config": [
        "`create_webview` with an explicit configuration, e.g. the",
        "app's persistent store (`WebViewConfig::persistent()`).",
    ],
    "0.2.0|dom|Dom|function|with_part_of_parent": [
        "Draws this node as part of its parent: it takes the parent's hover,",
        "press and focus (see `NodeData::set_part_of_parent`).",
    ],
    "0.2.0|dom|NodeData|constructor|create_webview_with_config": [
        "`create_webview` with an explicit configuration (a persistent",
        "store: `WebViewConfig::persistent()`).",
    ],
    "0.2.0|css|IconModeColors|constructor|create_same": [
        "The same color in both modes.",
    ],
    "0.2.0|widgets|Button|function|set_form_action": [
        "What the button does to its form (see `ButtonFormAction`).",
    ],
    "0.2.0|widgets|MapWidget|function|with_on_viewport_changed": [
        "Builder form of `set_on_viewport_changed`.",
    ],
    "0.2.0|widgets|MapWidget|function|with_overlays": [
        "Builder form of `set_overlays`.",
    ],
    "0.2.0|widgets|ListView|function|with_on_lazy_load_scroll": [
        "Builder form of `set_on_lazy_load_scroll`.",
    ],
    "0.2.0|widgets|Titlebar|constructor|from_system_style": [
        "Create from a live `SystemStyle` (for title-only mode, padding",
        "reserves space for OS-drawn buttons).",
    ],
    "0.2.0|widgets|CameraWidget|function|with_on_frame": [
        "Builder form of `set_on_frame`.",
    ],
    "0.2.0|widgets|MicrophoneWidget|function|with_on_frame": [
        "Builder form of `set_on_frame`.",
    ],
    "0.2.0|widgets|Badge|function|set_kind": [
        "Sets the color variant, recomputing the style.",
    ],
    "0.2.0|widgets|Alert|constructor|with_kind": [
        "Creates a new alert with the given message and color variant.",
    ],
    "0.2.0|widgets|Accordion|function|set_variant": [
        "How the sections are drawn: one bordered panel or borderless groups",
        "(see `AccordionVariant`).",
    ],
    "0.2.0|widgets|Spinner|constructor|with_size": [
        "Creates a new spinner with the given diameter (logical px) and the",
        "default colors.",
    ],
    "0.2.0|widgets|Popover|function|dom": [
        "Renders the popover into a `Dom` subtree with the `__azul-native-popover`",
        "class.",
    ],
    "0.2.0|widgets|Toast|constructor|with_kind": [
        "Creates a new toast with the given message and color variant.",
    ],
    "0.2.0|widgets|DatePicker|function|with_on_change": [
        "Builder variant of `set_on_change`.",
    ],
    "0.2.0|widgets|TimePicker|function|with_pm": [
        "Builder variant of `set_pm`.",
    ],
    "0.2.0|widgets|RibbonRow|function|add_items": [
        "Appends every item of `items`, in order (what folding",
        "`with_item` over a list does).",
    ],
    "0.2.0|widgets|RibbonButton|function|set_alt": [
        "Names an icon-only button for assistive technology (see",
        "`alt`).",
    ],
    "0.2.0|widgets|QuickAccessStyle|function|resolved_bar_style": [
        "The `bar_style` this bundle renders with: the caller's override if there is",
        "one, else derived from `theme`.",
    ],
    "0.2.0|widgets|StatusBarZoom|function|with_range": [
        "Builder method: sets the slider's window (see `set_range`).",
    ],
    "0.2.0|widgets|DateTimeLocalPicker|function|with_on_change": [
        "Builder variant of `set_on_change`.",
    ],
    "0.2.0|widgets|WizardLicensePage|function|blocked_reason": [
        "The validation hook: empty once accepted, else `reason`.",
    ],
    "0.2.0|widgets|ListSelection|function|select_in": [
        "`select` for a keyed list shown in `order`.",
    ],
    "0.2.0|widgets|RichTextDoc|constructor|create_from_html": [
        "HTML (a mail body, a paste) as a document (see `html_to_doc`).",
    ],
    "0.2.0|widgets|RichTextEditorState|function|host_node": [
        "The editing host in the window `info` runs in (looked up by",
        "`host_id`), if the editor is there.",
    ],
    "0.2.0|widgets|CodeViewLine|constructor|create_plain": [
        "A plain line of `text` (no colors).",
    ],
    "0.2.0|widgets|Gauge|function|set_size": [
        "The diameter (radial) or width (linear) in px, at least",
        "`MIN_SIZE`.",
    ],
    "0.2.0|widgets|IconGridItem|function|set_placeholder": [
        "The color of the tile the glyph sits on while there is no",
        "thumbnail.",
    ],
    "0.2.0|widgets|TerminalPalette|function|color_of": [
        "The color `color` is drawn in (`foreground` for the default ink,",
        "`background` for the default ground).",
    ],
    "0.2.0|app|AppConfig|function|set_notification_handler": [
        "Install the app-level notification handler (see",
        "`AppConfig::notification_handler`), replacing any earlier one.",
    ],
    "0.2.0|app|GlobalHotkey|constructor|create": [
        "A combination from its parts. Not validated - see `validate`.",
    ],
    "0.2.0|task|Thread|function|wants_frame_ticks": [
        "Whether this worker asked for a `Tick` every frame (`with_frame_ticks`).",
    ],
    "0.2.0|misc|PaginationSnapshot|function|break_line_start_run": [
        "The text run (of the block `break_line_path` names) the first",
        "line of break `index`'s next page starts in. `None` when the break",
        "splits no block.",
    ],
    "0.2.0|url|AuthRequest|function|effective_timeout_secs": [
        "The seconds the session waits: `timeout_secs`, or the default for `0`.",
    ],
    "0.2.0|sensor|BatteryState|constructor|headless": [
        "`BatteryState::HEADLESS`.",
    ],
    "0.2.0|shells|BrowserShell|function|office_shell": [
        "The `OfficeShell` this shell is: the ribbon over the address bar,",
        "tree | content | preview, the details pane under the row.",
    ],
    "0.2.0|shells|TimelineShell|function|office_shell": [
        "The `OfficeShell` this shell is: the menu bar as the title row,",
        "the four panes in the row, the timeline (with the meters) under it.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|log": [
        "Emit an informational message. Same destinations as `CallbackInfo::warn`;",
        "use it for things worth seeing in a trace but not worth alarming anyone.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|keyring_store_in": [
        "`keyring_store` in `namespace`: the entries apps share (the",
        "apps that name `com.example.shared`) live in the namespace they all name.",
    ],
    "0.2.0|dom|Dom|constructor|create_icon_view_with_css": [
        "`create_icon_view` whose icon is styled with `css` (a",
        "declaration list, as `with_css` takes it), on the icon inside the",
        "view: a swappable icon drawn at the size its page asks for.",
    ],
    "0.2.0|css|ColorU|function|to_hex": [
        "The color as CSS writes it, lower case: `#rrggbb`, or `#rrggbbaa`",
        "when it is not fully opaque. `parse_hex` reads it back.",
    ],
    "0.2.0|css|IconModeColors|function|for_mode": [
        "The color for the given mode.",
    ],
    "0.2.0|widgets|Button|function|set_disabled": [
        "Disables the button: `reason` says why the command cannot run now",
        "(an empty reason enables it again). See `disabled_reason`.",
    ],
    "0.2.0|widgets|MapWidget|function|with_on_pin_tap": [
        "Builder form of `set_on_pin_tap`.",
    ],
    "0.2.0|widgets|MapWidget|function|with_on_marker_tap": [
        "Builder form of `set_on_marker_tap`.",
    ],
    "0.2.0|widgets|FileInput|function|set_accept": [
        "HTML `accept`: the kinds of file the dialog offers (see",
        "`FileInputStateWrapper::accept`).",
    ],
    "0.2.0|widgets|ColorInput|function|dom": [
        "Converts this `ColorInput` into a styled `Dom` node with a click callback.",
    ],
    "0.2.0|widgets|Ribbon|function|set_available_width": [
        "The width the ribbon is laid out in, px (see",
        "`available_width`); 0 or a width that is not a number: the",
        "window's.",
    ],
    "0.2.0|widgets|Badge|function|with_badge_kind": [
        "Builder-style setter for the color variant.",
    ],
    "0.2.0|widgets|Alert|function|set_kind": [
        "Sets the color variant, recomputing the container style.",
    ],
    "0.2.0|widgets|Chip|constructor|with_kind": [
        "Creates a new chip with the given label and color variant.",
    ],
    "0.2.0|widgets|Spinner|function|set_color": [
        "Sets the active-arc color, recomputing the style.",
    ],
    "0.2.0|widgets|ComboBox|function|dom": [
        "Renders the combobox into a `Dom` subtree with the `__azul-native-combobox`",
        "class.",
    ],
    "0.2.0|widgets|Toast|function|set_kind": [
        "Sets the color variant, recomputing the container style.",
    ],
    "0.2.0|widgets|DatePicker|function|set_mode": [
        "Switch what the picker picks (see `DatePickerMode`).",
    ],
    "0.2.0|widgets|DatePicker|function|set_range": [
        "Light the days from `start` to `end`, both included, where the",
        "displayed month has them (see `range_start`): a calendar's",
        "date navigator showing which days the calendar shows.",
    ],
    "0.2.0|widgets|TimePicker|function|with_on_change": [
        "Builder variant of `set_on_change`.",
    ],
    "0.2.0|widgets|RibbonColumn|function|add_items": [
        "Appends every item of `items`, in order (what folding",
        "`with_item` over a list does).",
    ],
    "0.2.0|widgets|RibbonButton|function|with_alt": [
        "Builder method: `set_alt`.",
    ],
    "0.2.0|widgets|StatusBarStyle|constructor|from_theme": [
        "Derives every part style from the given palette. Pair with `StatusBarTheme.from_system` to take the desktop's neutrals and then re-assert an app's own brand colors.",
    ],
    "0.2.0|widgets|RichBlock|constructor|create_paragraph": [
        "A paragraph of plain `text` (the API constructor of",
        "`paragraph`: a reply's header line, a forward's fields).",
    ],
    "0.2.0|widgets|ListSelection|function|apply": [
        "`select` for the builder chain: the selection after a click",
        "on row `key` with the modifiers held.",
    ],
    "0.2.0|widgets|ChartColor|constructor|same": [
        "The same color in both modes.",
    ],
    "0.2.0|widgets|LevelMeter|constructor|create": [
        "A horizontal meter at `level` percent (see `rms_percent` / `peak_percent`).",
    ],
    "0.2.0|widgets|TerminalModes|function|encode_text": [
        "The bytes typed `text` sends: its UTF-8, the control characters left",
        "out (they come from `encode_key`).",
    ],
    "0.2.0|widgets|TerminalView|constructor|create": [
        "A view at 13 px with the app theme's colors, no data until",
        "`with_data_source`.",
    ],
    "0.2.0|str|String|function|is_secret": [
        "Whether this string holds a secret (`set_secret`).",
    ],
    "0.2.0|misc|Keyring|function|store_quietly_in": [
        "`store_blocking_in` without ever showing a prompt (`Denied` where",
        "the system would have to ask).",
    ],
    "0.2.0|uuid|Uuid|constructor|create": [
        "Returns a zero-initialized handle. The struct only exists so the FFI layer can hang static methods off it.",
    ],
    "0.2.0|uuid|Uuid|function|code_from_seed": [
        "`Uuid::code` as a pure function of `seed` (randomness from outside,",
        "as for `Uuid::from_seed`): the same seed gives the same code; it never",
        "touches the marker tick.",
    ],
    "0.2.0|shells|BrowserShell|function|set_preview_width": [
        "The preview pane keeps `px` while the window resizes (see",
        "`preview_width`).",
    ],
    "0.2.0|shells|ShellNavigationPane|function|set_trees_only": [
        "Every group is its tree, headed by the tree's root (see",
        "`trees_only`).",
    ],
    "0.2.0|shells|DeveloperShell|function|office_shell": [
        "The `OfficeShell` this shell is: the activity bar rail, side bar |",
        "editor, the panel under the row.",
    ],
    "0.2.0|shells|CanvasShell|function|office_shell": [
        "The `OfficeShell` this shell is, its own rows (the tool options)",
        "built in the shell's theme. The chrome the presets share (the status",
        "bar, the F6 / splitter hooks) is set on it.",
    ],
    "0.2.0|window|WebViewNavigation|function|get_query_param": [
        "The query parameter `name` of `url`, decoded",
        "(`url_query_param`); `None` when the query has none of that name.",
        "What a sign-in callback reads the `code` (or the `error`) with.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|is_media_playing": [
        "Whether `node` is currently playing. `false` for a node no transport",
        "call has ever named. The scalar shortcut for",
        "`CallbackInfo::get_media_state`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|remove_thread": [
        "Removes a thread from this window (applied after the callback returns): the",
        "same as `stop_thread`, so its last write-backs still arrive.",
    ],
    "0.2.0|widgets|Button|function|set_toggled": [
        "Makes this a toggle button, on or off (see `toggled`).",
    ],
    "0.2.0|widgets|MapWidget|function|with_theme": [
        "Pick a look for the tile layer (see `MapTheme`); `System` follows",
        "the window's light / dark theme.",
    ],
    "0.2.0|widgets|DropDown|function|with_on_choice_change": [
        "Builder variant of `set_on_choice_change`.",
    ],
    "0.2.0|widgets|ScreenCaptureWidget|function|with_consumer": [
        "Builder form of `add_consumer`.",
    ],
    "0.2.0|widgets|VideoWidget|function|with_on_mount": [
        "Builder form of `set_on_mount`.",
    ],
    "0.2.0|widgets|Alert|function|with_alert_kind": [
        "Builder-style setter for the color variant.",
    ],
    "0.2.0|widgets|Chip|function|set_kind": [
        "Sets the color variant, recomputing the container style.",
    ],
    "0.2.0|widgets|Spinner|function|with_color": [
        "Builder-style setter for the active-arc color.",
    ],
    "0.2.0|widgets|ComboBox|function|set_item_details": [
        "A second line under each option (`details[i]` under item `i`; see",
        "`ComboBoxStateWrapper::item_details`).",
    ],
    "0.2.0|widgets|Toast|function|with_toast_kind": [
        "Builder-style setter for the color variant.",
    ],
    "0.2.0|widgets|DatePicker|function|set_week_start": [
        "The weekday the date grid's rows start on (see `week_start`).",
    ],
    "0.2.0|widgets|RibbonGallery|function|set_visible": [
        "Shows `visible` cells in the ribbon (0: every cell); see",
        "`visible`.",
    ],
    "0.2.0|widgets|RibbonGroup|function|add_items": [
        "Appends every item of `items`, in order (what folding",
        "`with_item` over a list does).",
    ],
    "0.2.0|widgets|RibbonButton|function|with_on_arrow_click": [
        "Builder method: `set_on_arrow_click`.",
    ],
    "0.2.0|widgets|BackstageStyle|constructor|from_theme": [
        "Derives every part style from the given palette. Pair with `BackstageTheme.from_system` to take the desktop's neutrals and then re-assert an app's own brand colors.",
    ],
    "0.2.0|widgets|CellGrid|function|set_merges": [
        "Sets the merged ranges (see `merges`).",
    ],
    "0.2.0|widgets|RichBlock|constructor|create_text": [
        "A block of `kind` holding plain `text` (the API constructor of",
        "`text`).",
    ],
    "0.2.0|widgets|RichTextDoc|function|to_html": [
        "The document as an HTML fragment (a mail's `text/html` body goes",
        "inside `<html><body>`; see `doc_to_html`).",
    ],
    "0.2.0|widgets|ChartSeries|function|set_color": [
        "The series' own color instead of its palette slot.",
    ],
    "0.2.0|widgets|LevelMeter|function|level_of": [
        "The level of an audio frame's samples (`rms_percent`), for the API.",
    ],
    "0.2.0|widgets|TerminalPalette|constructor|flat": [
        "Flat's terminal: dark text on the page white by day, the desktop's",
        "night console at night (Windows Terminal's Campbell colors) -",
        "`themes::flat::terminal_palette`.",
    ],
    "0.2.0|widgets|MapMarker|constructor|create": [
        "A marker `id` showing `icon` on `position`, the icon's top-left corner",
        "on the place (see `with_anchor`).",
    ],
    "0.2.0|app|AppConfig|function|with_font": [
        "`add_font` for a builder chain.",
    ],
    "0.2.0|notification|Notification|function|with_icon": [
        "See `Notification::icon`.",
    ],
    "0.2.0|shells|BrowserShell|function|set_tree_width": [
        "The tree keeps `px` while the window resizes (see `tree_width`).",
    ],
    "0.2.0|shells|ShellPane|constructor|create": [
        "A visible, flexible region pane with `id`, named by its id until",
        "`with_label`.",
    ],
    "0.2.0|shells|PimShell|function|office_shell": [
        "The `OfficeShell` this shell is: navigation | list | reading, the",
        "To-Do bar at the right.",
    ],
    "0.2.0|dialog|MsgBox|constructor|create": [
        "Returns a zero-initialized handle. The struct only exists so the FFI layer can hang static methods off it.",
    ],
    "0.2.0|dialog|ColorPickerDialog|constructor|create": [
        "Returns a zero-initialized handle. The struct only exists so the FFI layer can hang static methods off it.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|add_global_hotkey_with_description": [
        "`add_global_hotkey` with the text the desktop shows for it:",
        "the Wayland portal asks the user with it and lists it in the",
        "desktop's shortcut settings.",
    ],
    "0.2.0|widgets|DropDown|function|with_selected": [
        "Builder variant of `set_selected`.",
    ],
    "0.2.0|widgets|CameraWidget|function|with_consumer": [
        "Builder form of `add_consumer`.",
    ],
    "0.2.0|widgets|ScreenCaptureWidget|function|with_on_consumer_frame": [
        "Builder form of `set_on_consumer_frame`.",
    ],
    "0.2.0|widgets|Chip|function|with_chip_kind": [
        "Builder-style setter for the color variant.",
    ],
    "0.2.0|widgets|Spinner|function|set_track_color": [
        "Sets the inactive \"track\" color, recomputing the style.",
    ],
    "0.2.0|widgets|ComboBox|function|set_open_on_type": [
        "Typing opens the closed list (see",
        "`ComboBoxStateWrapper::open_on_type`).",
    ],
    "0.2.0|widgets|RibbonGallery|function|with_visible": [
        "Builder method: `set_visible`.",
    ],
    "0.2.0|widgets|RibbonGroup|function|set_icon": [
        "Sets the icon the group's button shows when the group collapses",
        "(see `icon`).",
    ],
    "0.2.0|widgets|RibbonButton|function|set_on_arrow_click": [
        "Makes this a split button: `on_arrow_click` runs when its arrow part",
        "is clicked (see `on_arrow_click`); the arrow becomes",
        "`RibbonArrow::Split`.",
    ],
    "0.2.0|widgets|RibbonStyle|function|resolved_container_style": [
        "The `container_style` this bundle renders with: the caller's override if there is one,",
        "else derived from `theme`.",
    ],
    "0.2.0|widgets|StatusBarZoom|constructor|create": [
        "A zoom cluster at `percent` over the slider window `[min, max]`",
        "(see `set_range`), label shown, no hooks yet.",
    ],
    "0.2.0|widgets|StatusBarStyle|function|resolved_bar_style": [
        "The `bar_style` this bundle renders with: the caller's override if there is one,",
        "else derived from `theme`.",
    ],
    "0.2.0|widgets|RichBlock|function|get_text": [
        "The block's text, every run in order (the API form of",
        "`flat`).",
    ],
    "0.2.0|widgets|ListSelection|function|step_in": [
        "`step` over the keys of `order`.",
    ],
    "0.2.0|widgets|RichTextDoc|function|to_plain_text": [
        "The document as plain text (see `doc_to_plain_text`).",
    ],
    "0.2.0|widgets|RichTextEditorState|constructor|create": [
        "The state of an editor showing `doc` (an empty history, the host id",
        "`DEFAULT_HOST_ID`).",
    ],
    "0.2.0|widgets|DataTable|constructor|create": [
        "A table of `columns` over `row_count` rows: 26 px rows, a filter row,",
        "no data until `with_data_source`.",
    ],
    "0.2.0|widgets|CodeView|constructor|create": [
        "A view over `line_count` lines: 13 px text on 19 px lines, a gutter,",
        "no data until `with_data_source`.",
    ],
    "0.2.0|widgets|GaugeBand|function|with_color": [
        "The band in its own color instead of its kind's.",
    ],
    "0.2.0|widgets|LevelMeter|function|peak_level": [
        "A peak magnitude (`0.0..=1.0`, e.g. `AudioPlayerState::peak_left`) as a level",
        "(`peak_percent`), for the API.",
    ],
    "0.2.0|widgets|SeekBar|function|media_time": [
        "`seconds` as a media clock (\"1:12\", \"1:02:11\", \"--:--\"): `media_time` for the API, the",
        "one format for an app's lists of durations too.",
    ],
    "0.2.0|widgets|TabReveal|constructor|create": [
        "A strip following `behavior`, its content on the first tab: closed,",
        "unless it is always open.",
    ],
    "0.2.0|image|TextRasterStyle|function|with_max_width": [
        "Wraps the lines in `max_width` image pixels (`max_width`).",
    ],
    "0.2.0|str|String|function|zeroize": [
        "Zero this string's bytes now and empty it (`U8Vec::zeroize`).",
    ],
    "0.2.0|app|AppConfig|function|with_light": [
        "Light every window of the app with `light` (see `light`).",
    ],
    "0.2.0|task|RequestId|constructor|invalid": [
        "A `RequestId` that never matches a real request - use it to initialize state.",
    ],
    "0.2.0|task|ThreadPool|function|create_thread": [
        "Like `Thread::create`, but the body runs on one of this pool's workers",
        "instead of a new OS thread. Hand the result to `CallbackInfo::add_thread`",
        "exactly like any other `Thread`.",
    ],
    "0.2.0|file|FilePath|function|disk_space": [
        "The size and free space of the volume this path is on; `None` when the",
        "path does not exist or the platform cannot tell. See `disk_space`.",
    ],
    "0.2.0|notification|Notification|function|with_payload": [
        "See `Notification::payload`.",
    ],
    "0.2.0|shells|CallShell|function|office_shell": [
        "The `OfficeShell` this shell is, its own parts (the tiles, the",
        "controls row, the devices) built in the shell's theme. The chrome",
        "the presets share (the F6 / splitter hooks) is set on it.",
    ],
    "0.2.0|shells|ShellPane|function|set_ratio": [
        "The pane's share of its splitter (see `ratio`).",
    ],
    "0.2.0|shells|DocumentShell|function|office_shell": [
        "The `OfficeShell` this shell is: navigation | document | side pane.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|dom": [
        "The dialog's DOM: a `ShellSettingsLayout` of the rows.",
    ],
    "0.2.0|dialog|FileDialog|constructor|create": [
        "Returns a zero-initialized handle. The struct only exists so the FFI layer can hang static methods off it.",
    ],
    "0.2.0|dom|AccessibilityInfo|function|assigned": [
        "`AccessibilityInfo::assign` as a builder: returns the merged value.",
    ],
    "0.2.0|css|SystemStyleDependency|variant|Colors": [
        "The color palette: text, background, accent, button, selection.",
    ],
    "0.2.0|widgets|MapWidget|function|with_on_mount": [
        "Builder form of `set_on_mount`.",
    ],
    "0.2.0|widgets|TreeViewNode|function|set_unloaded_children": [
        "Mark the node as having children that are not loaded yet (see",
        "`has_unloaded_children`).",
    ],
    "0.2.0|widgets|Titlebar|function|with_background": [
        "The bar with its own background color.",
    ],
    "0.2.0|widgets|CameraWidget|function|with_on_consumer_frame": [
        "Builder form of `set_on_consumer_frame`.",
    ],
    "0.2.0|widgets|Accordion|function|dom": [
        "Renders the accordion into a `Dom` subtree.",
    ],
    "0.2.0|widgets|Spinner|function|with_track_color": [
        "Builder-style setter for the inactive \"track\" color.",
    ],
    "0.2.0|widgets|ComboBox|function|set_status": [
        "A line at the end of the list that is not an option (see",
        "`status`).",
    ],
    "0.2.0|widgets|Breadcrumb|function|set_on_segment_menu": [
        "The segment menus: every crumb, the current page too, is followed by",
        "a chevron that reports the crumb's index (see",
        "`BreadcrumbStateWrapper::on_segment_menu`).",
    ],
    "0.2.0|widgets|DatePicker|function|set_inline": [
        "Show the calendar itself, always open, in place of the field and its",
        "popup (see `inline`).",
    ],
    "0.2.0|widgets|TimePicker|function|with_24h": [
        "Builder variant of `set_24h`.",
    ],
    "0.2.0|widgets|RibbonGallery|function|set_columns": [
        "Lays the gallery out as a list of commands in `columns` columns",
        "(0: the classic strip); see `columns`.",
    ],
    "0.2.0|widgets|RibbonGroup|function|with_icon": [
        "Builder method: `set_icon`.",
    ],
    "0.2.0|widgets|RibbonAppButton|function|set_menu": [
        "Sets the drop-down the button opens (see `menu`).",
    ],
    "0.2.0|widgets|QuickAccessBar|function|with_top_inset": [
        "Sets the safe-area inset above the band - see `top_inset`.",
    ],
    "0.2.0|widgets|StatusBarZoom|function|set_on_slider_change": [
        "Sets the slider's callback: it reports the raw slider value, inside",
        "the window `set_range` gave.",
    ],
    "0.2.0|widgets|BackstageStyle|function|resolved_root_style": [
        "The `root_style` this bundle renders with: the caller's override if there is",
        "one, else derived from `theme`.",
    ],
    "0.2.0|widgets|InfoBar|function|set_kind": [
        "The strip's color (the alert palette).",
    ],
    "0.2.0|widgets|TimelineClip|function|with_tint": [
        "The color family.",
    ],
    "0.2.0|widgets|RichTextEditor|function|set_id": [
        "The editing host's DOM id (default `DEFAULT_HOST_ID`; unique in",
        "its window).",
    ],
    "0.2.0|widgets|Chart|function|set_accent": [
        "The accent of the selection ring and the focus ring (never of a",
        "series: an accent is one color, a palette many).",
    ],
    "0.2.0|widgets|IconGrid|constructor|create": [
        "A grid of `count` items in a `width` x `height` px viewport: 96 x",
        "104 px cells with 48 px icons, nothing selected, no data until",
        "`with_data_source`.",
    ],
    "0.2.0|widgets|TerminalPalette|constructor|uniform": [
        "Every color `c` (a starting point for a palette built in code).",
    ],
    "0.2.0|widgets|TerminalView|function|set_palette": [
        "The colors (a user's color scheme).",
    ],
    "0.2.0|widgets|RibbonFileMenuCommand|function|add_child": [
        "Appends a sub-command (see `children`).",
    ],
    "0.2.0|widgets|TabReveal|function|get_behaviour": [
        "The behavior the strip follows.",
    ],
    "0.2.0|app|AppConfig|function|with_text_antialiasing": [
        "Returns the config whose windows anti-alias their text as `settings` say",
        "(see `text_antialiasing`).",
    ],
    "0.2.0|app|AppConfig|function|with_theme_font": [
        "Set the theme's words and capitals in `families`, a CSS `font-family`",
        "list (see `theme_font`).",
    ],
    "0.2.0|tray|TrayIconData|function|with_icon": [
        "Use an explicit RGBA bitmap. Prefer `with_named_icon` unless the",
        "icon genuinely is not in a pack.",
    ],
    "0.2.0|video|VideoEncoder|function|frames_encoded": [
        "Frames submitted to `encode` so far (stub progress).",
    ],
    "0.2.0|sensor|NetworkState|constructor|headless": [
        "`NetworkState::HEADLESS`.",
    ],
    "0.2.0|notification|Notification|function|with_deliver_at": [
        "Show it at `unix_ms` (milliseconds since 1970, UTC) instead of now -",
        "see `Notification::deliver_at`.",
    ],
    "0.2.0|shells|RecordsShell|function|office_shell": [
        "The `OfficeShell` this shell is: the tab row as the ribbon row,",
        "cards over the table as the main pane, the form beside it.",
    ],
    "0.2.0|shells|ShellSettingValue|function|display_text": [
        "The value as a person reads it: the text or path, the chosen",
        "option's label, the number with its unit, the shortcut, the color",
        "as `#rrggbb`, \"On\" / \"Off\".",
    ],
    "0.2.0|window|MimeTypeData|class|MimeTypeData": [
        "Pair of MIME type and raw byte payload stored in `MimeTypeDataVec` for `DragData`.",
    ],
    "0.2.0|http|HttpRequestConfig|function|http_request": [
        "Sends an HTTP request using this configuration and invokes `on_result` with an `HttpGetResult`.",
        "An empty `body` sends no request body, and `content_type` is only applied when a body is present.",
    ],
    "0.2.0|http|TrustRoots|constructor|public_roots": [
        "Returns the default public web certificate authorities.",
    ],
    "0.2.0|dialog|FileDialog|function|open_file": [
        "Opens a single-file picker and invokes `on_result` with a `FileOpenResult` (`path` is `None` if cancelled).",
        "On web, pickers require a user gesture; requests outside one resolve with `path: None`.",
    ],
    "0.2.0|dialog|SaveTarget|class|SaveTarget": [
        "Opaque write target returned by `FileDialog::save_file`.",
        "Represents a file path on desktop, or a browser file handle on web (`as_path` returns `None` when unsupported). Use `FileDialog::save_bytes` for simple byte exports.",
    ],
    "0.2.0|menu|MenuItemIcon|class|MenuItemIcon": [
        "Optional icon shown next to a menu item, either a checkbox state or a custom image (typically 16x16 px).",
    ],
    "0.2.0|css|Css|constructor|parse_inline": [
        "Parses inline CSS declarations, pseudo-class blocks, and `@`-rule blocks into a `Css` value.",
        "Rules are evaluated against the node's own conditions (`NodeData::set_css`); use `parse_scoped` for selector matching over a subtree.",
    ],
    "0.2.0|css|ColorU|function|contrast_ratio": [
        "Computes the WCAG 2.1 contrast ratio between this color and `other` (ranging from `1.0` to `21.0`).",
        "WCAG thresholds: 4.5:1 (AA normal), 3.0:1 (AA large), 7.0:1 (AAA normal), and 4.5:1 (AAA large).",
    ],
    "0.2.0|css|PixelValueOrSystem|class|PixelValueOrSystem": [
        "Pixel value that resolves either to a fixed CSS length (such as `10px` or `1.5em`) or a runtime system metric (`system:...`).",
    ],
    "0.2.0|css|LayoutBorderSpacing|class|LayoutBorderSpacing": [
        "Distance between borders of adjacent table cells when `border-collapse` is `separate`.",
        "Represents a single spacing axis (horizontal or vertical).",
    ],
    "0.2.0|css|StyleEmptyCells|class|StyleEmptyCells": [
        "Controls whether borders and backgrounds are drawn on empty table cells when `border-collapse` is `separate`.",
    ],
    "0.2.0|css|ScrollPhysics|class|ScrollPhysics": [
        "Configuration for momentum scrolling physics (scroll weight and friction).",
    ],
    "0.2.0|css|SystemAnimations|class|SystemAnimations": [
        "Configuration for platform-driven animations, including momentum scrolling physics and caret/selection tweens.",
        "A duration of `0` disables a tween; caret blinking is paused while a caret tween is active.",
    ],
    "0.2.0|css|StyleAnimation|field|delay": [
        "Wait time before the first animation iteration starts (defaults to zero; the second time value in the CSS shorthand).",
    ],
    "0.2.0|css|SystemLanguage|constructor|resolve": [
        "Resolves an OS locale name to a `SystemLanguage`, normalizing to a BCP 47 tag and determining text direction from `known`.",
        "Falls back from an exact match to a matching primary language subtag, and defaults to left-to-right.",
    ],
    "0.2.0|gl|GlContextPtr|function|get_usable_glsl_version": [
        "Returns the GLSL `#version` string supported by this context (for example `150` or `300 es`), or an empty string for software or unusable contexts.",
    ],
    "0.2.0|image|RawImage|constructor|create_rgba8": [
        "Creates a top-to-bottom 8-bit RGBA image (`width` x `height`) from tightly packed `pixels` (`width * height * 4` bytes).",
        "Set `premultiplied_alpha` to indicate whether color channels are already multiplied by alpha.",
    ],
    "0.2.0|image|RawImage|function|resized": [
        "Returns an RGBA8 copy resampled to exact `width` x `height` dimensions without preserving aspect ratio (`thumbnail` preserves aspect ratio).",
        "Returns `None` for zero sizes, empty images, or unsupported pixel formats (such as 16-bit, float, or two-channel images).",
    ],
    "0.2.0|font|FontRef|constructor|create": [
        "Creates a `FontRef` from a parsed font pointer and cleanup destructor callback.",
    ],
    "0.2.0|svg|SvgMultiPolygon|constructor|create": [
        "Creates an `SvgMultiPolygon` from a list of ring paths. Reverse a ring's point order to represent a hole.",
    ],
    "0.2.0|str|String|function|from_utf8_lossy": [
        "Creates a `String` from UTF-8 bytes, replacing invalid sequences with the Unicode replacement character (U+FFFD).",
    ],
    "0.2.0|app|AppConfig|function|add_route": [
        "Registers a route mapping a URL pattern to a layout callback; the first route (or `/`) is the initial route.",
        "Registering the same pattern again replaces the previous entry. Switch active routes with `CallbackInfo::switch_route`.",
    ],
    "0.2.0|app|AppConfig|function|with_mode": [
        "Pins the app to light or dark mode (`Some(mode)`), or follows the system setting (`None`, the default).",
        "See `mode`; switch at runtime with `CallbackInfo::set_mode`.",
    ],
    "0.2.0|app|AppConfig|function|with_trust_roots": [
        "Sets default TLS trust roots for all app connections unless overridden per request config (see `trust_roots`).",
    ],
    "0.2.0|fluent|IcuLocalizerHandle|function|load_data_blob": [
        "Loads extra locale data generated by `icu4x-datagen --format blob`, returning `true` on success.",
    ],
    "0.2.0|fluent|IcuLocalizerHandle|function|format_time": [
        "Formats `time` according to `locale`, optionally including seconds.",
    ],
    "0.2.0|fluent|FluentSyntaxCheckResult|constructor|checkSyntaxBytes": [
        "Validates Fluent (FTL) syntax from raw bytes, returning errors if invalid.",
    ],
    "0.2.0|misc|ReleaseInfo|field|release_statement_sig": [
        "Minisign signature of the release statement signed by the named signing key (`.minisig` text).",
    ],
    "0.2.0|zip|Zip|function|get_file": [
        "Returns the bytes of the entry at `path`, or an empty vector if missing (use `contains` to distinguish missing entries from zero-byte files).",
    ],
    "0.2.0|tray|TrayIconData|function|with_named_icon": [
        "Uses a registered icon by spec (`\"settings\"`, `\"mypack:logo\"`, or a fallback list), rendering at the platform's requested size.",
    ],
    "0.2.0|pdf|Pdf|function|from_dom": [
        "Renders `dom` to multi-page PDF bytes at the given logical pixel page dimensions. Returns empty bytes if unavailable or on failure.",
    ],
    "0.2.0|pdf|Pdf|function|render_pages_with_policy": [
        "Renders `page_count` pages starting at `first_page` from `styled_dom` stacked vertically into a single `RawImage` at `dpi_factor` over `background`.",
        "Pages past the end of the document are omitted; returns `None` if nothing could be rendered.",
    ],
    "0.2.0|db|Db|class|Db": [
        "Reference-counted handle to a local-first key/value and secondary-index store with optional remote backup sync.",
        "Clones share the underlying store until the last handle is dropped or `close` is called.",
    ],
    "0.2.0|db|Db|function|subscribe": [
        "Subscribes to local and synced changes within `scope`, invoking `on_change` with a `DbChangeResult` until the handle closes.",
    ],
    "0.2.0|db|DbSyncStatus|class|DbSyncStatus": [
        "Snapshot of database synchronization progress, including local scope coverage (`working_set_coverage_x1000`, 1000 = complete), Unix millisecond timestamps (0 = never), and available local quota bytes (0 = unknown).",
    ],
    "0.2.0|audio|EchoCanceller|constructor|create": [
        "Creates a mono acoustic echo canceller at `sample_rate` with `tail_ms` echo tail length (returns a closed handle if either value is zero).",
    ],
    "0.2.0|audio|AudioPlayer|function|load_bytes": [
        "Starts playing an audio track from `bytes` (with an optional format hint such as `\"mp3\"` or `\"flac\"`) and returns its track ID, or `0` if closed.",
    ],
    "0.2.0|video|VideoDecoder|function|set_output_size": [
        "Requests decoded frames scaled to `width` x `height` (`0` x `0` keeps the stream size). Applies from the next keyframe when scaling is supported.",
    ],
    "0.2.0|video|Mp4Muxer|function|finish": [
        "Finalizes the MP4 container and returns its bytes, or an empty vector on failure (check `error`). Subsequent calls return empty.",
    ],
    "0.2.0|uuid|Uuid|function|from_seed": [
        "Generates a canonical 36-character lowercase UUID deterministically from `seed`, without modifying `Uuid::v4` or `Uuid::short` state.",
        "Suitable for cross-process identifiers; do not derive from secrets, as `seed` can be recovered from the UUID.",
    ],
    "0.2.0|file|FilePath|function|disk_space_for_new": [
        "Returns the total and free disk space on the volume of this path's nearest existing ancestor.",
    ],
    "0.2.0|url|AuthPkce|function|authorize_url": [
        "Builds an OAuth authorization URL at `endpoint` with `response_type=code`, `client_id`, optional `scope`, S256 PKCE challenge, and `state`.",
    ],
    "0.2.0|iroh|IrohLoadBalancer|function|set_mesh_cap": [
        "Sets the full-mesh threshold to `room_size` peers (default 8); larger rooms select `max(ceil(sqrt(N)), ceil(N / 8))` forwarders ordered by capacity.",
    ],
    "0.2.0|shells|ShellThemeAccent|function|colors": [
        "Returns the accent color tokens for light (`dark = false`) or dark (`dark = true`) mode.",
    ],
    "0.2.0|shells|ShellPane|function|set_width": [
        "Sets a fixed rail width for the pane (see `width`).",
    ],
    "0.2.0|text|TextLayout|function|visual_order_of_pieces": [
        "Returns indices into `starts` ordered left-to-right visually after applying the Unicode bidirectional algorithm over `text`.",
    ],
    "0.2.0|http|TrustRoots|function|is_public_roots": [
        "Returns whether connections currently trust only the unmodified public certificate authorities.",
    ],
    "0.2.0|dialog|FileDialog|function|save_bytes": [
        "Prompts the user to save `bytes` under `suggested_name` with MIME type `mime` (triggers a browser download on web). Returns `false` if cancelled or failed.",
    ],
    "0.2.0|menu|Menu|class|Menu": [
        "Menu definition containing items, popup positioning, and trigger mouse button for context menus, dropdowns, or window menu bars.",
    ],
    "0.2.0|css|CssRuleBlock|field|conditions": [
        "Enclosing `@`-rule conditions (`@media`, `@lang`, etc.) that must all match for this rule block to apply (empty means unconditional).",
    ],
    "0.2.0|css|ColorU|constructor|bootstrap_warning": [
        "Returns the warning yellow button background color (designed for dark text).",
    ],
    "0.2.0|css|PixelValue|function|is_absolute": [
        "Returns `true` if this value resolves to pixels without layout context (`px`, `pt`, `in`, `cm`, `mm`), and `false` for relative units (`em`, `rem`, `%`, viewport units).",
    ],
    "0.2.0|css|StyleUserSelect|class|StyleUserSelect": [
        "Controls whether text within an element can be selected by the user.",
    ],
    "0.2.0|css|StyleBorderCollapse|class|StyleBorderCollapse": [
        "Controls whether adjacent table cell borders are separated (`separate`, using `border-spacing`) or merged into a single border (`collapse`).",
    ],
    "0.2.0|css|SystemStyle|function|create_csd_stylesheet": [
        "Generates a CSS stylesheet for client-side window titlebars using the platform's colors, fonts, and metrics.",
    ],
    "0.2.0|css|BoxOrStatic|class|BoxOrStatic": [
        "Pointer wrapper storing either a heap-allocated value or a static reference to compile-time constant CSS data.",
    ],
    "0.2.0|css|AnimationTiming|class|AnimationTiming": [
        "Timing curve for CSS and native animations (keywords, spring presets, or `cubic-bezier(...)` control points in permille).",
    ],
    "0.2.0|css|AnimationIterationCount|class|AnimationIterationCount": [
        "Number of animation iterations (`Infinite` loops continuously; exit animations clamp to one run).",
    ],
    "0.2.0|css|RiceStatus|function|is_beyond_base": [
        "Returns whether any loaded theme rule overrides the base system style.",
    ],
    "0.2.0|gl|Texture|function|paint_stroke": [
        "Draws a soft-brush stroke from `(x0, y0)` to `(x1, y1)` onto this texture on the GPU. No-op if the GL context is unusable.",
    ],
    "0.2.0|image|ImageRef|function|get_size": [
        "Returns the image's logical dimensions, or `(0, 0)` for callback-backed images.",
    ],
    "0.2.0|image|RawImage|function|encode_pnm": [
        "Encodes the raw image in PNM format.",
    ],
    "0.2.0|image|ImageCacheSnapshot|class|ImageCacheSnapshot": [
        "Reference-counted snapshot of registered images (`id -> ImageRef`) safe to pass across threads.",
    ],
    "0.2.0|font|NamedFont|class|NamedFont": [
        "Font bytes paired with the family name used to reference it in CSS (`font-family`).",
    ],
    "0.2.0|xml|Xml|function|encode_text": [
        "Escapes `text` for XML/HTML element content (`&`, `<`, `>`), stripping characters forbidden by XML 1.0.",
    ],
    "0.2.0|str|String|function|set_secret": [
        "Marks this string as sensitive so its buffer and future clones are zeroed in memory before being freed.",
    ],
    "0.2.0|app|AppConfig|function|with_global_hotkeys_callback": [
        "Sets a callback (`GlobalHotkeysCallbackType`) that derives app-wide global hotkeys from application state.",
    ],
    "0.2.0|app|App|function|set_app_icon": [
        "Sets the application icon (macOS Dock tile or default window icon) from an icon spec when `run()` starts.",
        "Accepts an icon name, `pack:name`, or comma-separated fallback list. Runtime changes are temporary on macOS and unsupported on Windows.",
    ],
    "0.2.0|app|GlobalHotkey|constructor|from_combo": [
        "Converts a `VirtualKeyCodeCombo` into a platform `GlobalHotkey` (see `from_combo_for`).",
    ],
    "0.2.0|task|RequestId|class|RequestId": [
        "Unique identifier for an in-flight asynchronous API request.",
        "`RequestId::invalid()` provides a sentinel initial value that matches no request.",
    ],
    "0.2.0|task|ThreadPool|class|ThreadPool": [
        "Reference-counted worker thread pool for bounding concurrent background tasks.",
        "Workers stop automatically once the queue is empty and all clones are dropped.",
    ],
    "0.2.0|fluent|IcuLocalizerHandle|function|get_plural_category": [
        "Returns the CLDR plural category for `value` in `locale`.",
    ],
    "0.2.0|fluent|FluentLocalizerHandle|function|add_resource": [
        "Adds a Fluent (FTL) translation resource for `locale`, returning `true` on success.",
    ],
    "0.2.0|misc|PaginationSnapshot|function|page_of_y": [
        "Returns the zero-based page index containing document Y coordinate `y`.",
    ],
    "0.2.0|misc|PaginationSnapshot|function|break_line_text_path": [
        "Returns the DOM child-index path to the text node where page break `index` splits a block (`break_line_path` names the enclosing block).",
        "Empty if the break falls between blocks, is out of range, or lacks structural mapping.",
    ],
    "0.2.0|misc|ReleaseInfo|function|stage": [
        "Downloads, signature-verifies, and stages an update for `app` into `staging_dir` while persisting state in `state_dir`. Blocking: call from a background thread.",
    ],
    "0.2.0|zip|Zip|constructor|from_bytes": [
        "Parses a ZIP archive from `bytes`, rejecting path-traversal entries (`..`). Returns an empty handle on malformed input or without the `zip` feature.",
    ],
    "0.2.0|tray|TrayIconImage|function|create": [
        "Creates a tray icon image from RGBA8 pixel data (`width * height * 4` bytes), returning `None` if the buffer length does not match.",
    ],
    "0.2.0|json|Json|function|jq": [
        "Queries a nested value using an RFC 6901 JSON Pointer (such as `/users/0/name`), returning `Json::null()` if the path is missing.",
    ],
    "0.2.0|pdf|Pdf|function|compute_pagination": [
        "Computes page count, Y positions, and page break points for `styled_dom` without rendering page bitmaps.",
        "Returns an empty snapshot (0 pages) on failure or when built without the `pdf` feature.",
    ],
    "0.2.0|pdf|ParsedPdf|function|fill_form": [
        "Fills PDF form fields (`values`) and applies page `stamps`, optionally flattening them into static page content (`flatten`).",
        "Unknown field names are ignored. Call from a background thread for large documents.",
    ],
    "0.2.0|db|Db|function|set": [
        "Writes `value` under `key` in `store` locally and queues it for sync. Returns `false` if the store, key, or handle is invalid.",
    ],
    "0.2.0|db|DbSchema|class|DbSchema": [
        "Declarative database schema defining stores, secondary indexes, and conflict resolution policies.",
        "Stores not declared in advance are created on first write with `LastWriteWins` and no indexes.",
    ],
    "0.2.0|audio|AudioSink|function|error_message": [
        "Returns a user-facing reason why the audio sink failed to open, or `None` while open, after `close`, or on a default handle.",
    ],
    "0.2.0|audio|AudioSink|function|frames_played": [
        "Returns the number of sample frames accepted by the output device so far (`0` on a closed handle).",
    ],
    "0.2.0|audio|AudioFileDecoder|constructor|create": [
        "Opens an audio file decoder from `bytes` with an optional format `extension` hint (`\"mp3\"`, `\"m4a\"`, `\"flac\"`, ...). Reports failures via `error_message` as in `open`.",
    ],
    "0.2.0|video|VideoStartupCheck|function|remediate": [
        "Applies the driver or boot repairs identified by `run` after user consent, using elevated privileges.",
    ],
    "0.2.0|video|VideoEncoder|constructor|open": [
        "Opens a hardware or platform video encoder (`width` x `height`, H.265 if `h265` else H.264, at `bitrate_kbps`). Returns a closed handle (`is_open() == false`) if unavailable.",
    ],
    "0.2.0|video|DecodedVideo|function|decode_mp4_h264": [
        "Demuxes and decodes an in-memory H.264 MP4 clip and invokes `on_result` with a `VideoDecodeResult`.",
    ],
    "0.2.0|uuid|Uuid|function|v4": [
        "Generates a canonical 36-character lowercase UUID unique within the current process.",
        "Deterministic across runs; use `from_seed` with external entropy for cross-process identifiers.",
    ],
    "0.2.0|file|FilePath|function|read_bytes": [
        "Reads the entire file as bytes and invokes `on_result` with a `FileReadBytesResult`.",
    ],
    "0.2.0|url|Url|function|open_path": [
        "Opens a file in its default application or reveals a folder in the system file manager, returning `true` if launched.",
    ],
    "0.2.0|screen|ScreenRecorder|constructor|start": [
        "Starts recording `width` x `height` RGBA frames at `fps` to an MP4 at `path` (used as the download filename on web). Returns an invalid handle if the backend is unavailable.",
    ],
    "0.2.0|iroh|IrohEndpoint|function|set_allowed_peers": [
        "Restricts incoming connections to `peers` (an empty list rejects all peers). Returns `false` if any peer ID fails to parse or the endpoint is unbound.",
    ],
    "0.2.0|shells|ShellSettingsDialog|function|apply_event": [
        "Applies a `ShellSettingsEvent` to update dialog state, instant values, category filters, defaults restoration, or pending restart notices.",
    ],
    "0.2.0|text|TextGlyph|field|offset_x": [
        "Horizontal glyph offset relative to the pen position in pixels.",
    ],
    "0.2.0|http|HttpRequestConfig|function|http_get": [
        "Sends an HTTP GET request using this configuration and invokes `on_result` with an `HttpGetResult`.",
        "On web builds, requests are subject to browser CORS rules.",
    ],
    "0.2.0|http|HttpClient|class|HttpClient": [
        "Reference-counted HTTP connection pool shared across requests configured with `HttpRequestConfig::with_client`.",
    ],
    "0.2.0|menu|MenuPopupPosition|class|MenuPopupPosition": [
        "Placement for popup context menus and dropdowns relative to the cursor or anchor element (ignored for window menu bars).",
    ],
    "0.2.0|css|CssRuleBlock|field|priority": [
        "Cascade layer priority (0 = framework, 10 = system, 20 = author, 30 = inline, 50 = runtime), sorted with specificity by `Css::sort_by_specificity`.",
    ],
    "0.2.0|css|ColorU|constructor|parse_css": [
        "Parses any CSS color value (keyword, hex, `rgb(...)`, `hsl(...)`, etc.), returning `None` if the input is invalid.",
    ],
    "0.2.0|css|PixelValue|function|to_pixels_absolute": [
        "Resolves an absolute CSS length to pixels without layout context, returning `None` for relative or viewport units.",
    ],
    "0.2.0|css|StyleVerticalAlign|class|StyleVerticalAlign": [
        "Vertical alignment mode for inline content (defaults to `Baseline`).",
    ],
    "0.2.0|css|LayoutTableLayout|class|LayoutTableLayout": [
        "Algorithm used to size table columns (`auto` fits content; `fixed` uses the first row and explicit column widths).",
    ],
    "0.2.0|css|SystemStyle|function|get_rice_status": [
        "Returns theme-loading diagnostics, including the active theme chain, file priorities, matched rules, and warnings (`RiceStatus::to_report` formats them).",
    ],
    "0.2.0|css|SystemStyleDependency|class|SystemStyleDependency": [
        "Identifies which aspects of `SystemStyle` a layout callback reads (`LayoutCallbackInfo::depends_on_system_style`) to avoid unnecessary full DOM rebuilds on unrelated theme changes.",
    ],
    "0.2.0|css|AnimationTiming|function|evaluate": [
        "Evaluates the easing curve at normalized linear progress `t`.",
    ],
    "0.2.0|css|AnimationTimingBezier|class|AnimationTimingBezier": [
        "Control points `(x1, y1, x2, y2)` for `cubic-bezier(...)` stored in permille (`x` in `0..=1000`, signed `y` may overshoot).",
    ],
    "0.2.0|css|SharedBytes|class|SharedBytes": [
        "Reference-counted immutable byte buffer (`Arc<[u8]>`) shared across clones without copying.",
    ],
    "0.2.0|gl|Texture|function|copy_to_raw_image": [
        "Reads texture pixels back into an RGBA8 `RawImage` with top-left origin.",
    ],
    "0.2.0|image|RawImage|constructor|decode_image_bytes_any": [
        "Synchronously decodes a `RawImage` from `bytes` by inspecting its file header (for asynchronous hardware-accelerated decoding on web, prefer `decode_image_bytes`).",
    ],
    "0.2.0|image|RawImage|function|paint_dot": [
        "Composites a soft radial brush dab centered at `(cx, cy)` onto an 8-bit `RGBA8` or `BGRA8` image (other formats are left unchanged).",
    ],
    "0.2.0|font|NamedFont|field|bytes": [
        "Raw TTF or OTF font file bytes.",
    ],
    "0.2.0|time|CssDuration|class|CssDuration": [
        "CSS time duration storing both a numeric value (`inner`) and its unit.",
    ],
    "0.2.0|app|AppConfig|function|with_theme": [
        "Starts the application in the named theme (`\"flat\"`, `\"flora\"`, etc.); see `theme` and `CallbackInfo::set_theme`.",
    ],
    "0.2.0|app|App|function|run_tray_only": [
        "Runs a tray-only application without opening an initial main window (requires `set_tray()`; currently macOS only).",
    ],
    "0.2.0|app|GlobalHotkey|function|matches": [
        "Returns whether `keyboard` matches this hotkey's key and exact modifier set (see `parse` and `to_display_string`).",
    ],
    "0.2.0|fluent|IcuLocalizerHandle|function|pluralize": [
        "Selects a localized string based on the CLDR plural rule for `value` in `locale`.",
    ],
    "0.2.0|fluent|FluentLocalizerHandle|function|load_from_zip": [
        "Loads `.fluent` translation files (`{locale}.fluent` or `{locale}/{filename}.fluent`) from a ZIP archive.",
    ],
    "0.2.0|misc|PaginationSnapshot|function|break_path": [
        "Returns the DOM child-index path to the node immediately following page break `index` (usable with `DomSplit::at_path`), or empty if out of range or unmapped.",
    ],
    "0.2.0|misc|InstallKind|class|InstallKind": [
        "Describes how the running binary was installed to determine whether self-update is supported.",
    ],
    "0.2.0|misc|ReleaseInfo|function|verify_staged": [
        "Re-verifies a staged update file against its signature chain or digest pin before installation. Blocking: call from a background thread.",
    ],
    "0.2.0|zip|Zip|function|add_file": [
        "Appends a file entry at `path` (allows duplicate paths per the ZIP specification).",
    ],
    "0.2.0|tray|TrayIconImage|function|to_argb32_be": [
        "Converts image pixels to big-endian ARGB32 byte order for `StatusNotifierItem` icon payloads.",
    ],
    "0.2.0|json|Json|function|jq_all": [
        "Queries all values matching an RFC 6901 JSON Pointer with `*` wildcards over arrays and objects.",
    ],
    "0.2.0|pdf|Pdf|function|to_svg_pages": [
        "Converts PDF bytes into one standalone SVG document string per page, or returns empty on failure or without the `pdf` feature.",
    ],
    "0.2.0|pdf|ParsedPdf|function|page_to_svg_with": [
        "Converts page `index` to an SVG document using `options` (for example, to include or omit form field values).",
    ],
    "0.2.0|db|Db|function|iterate": [
        "Iterates up to `limit` rows (`0` for unlimited) in `store` within `range` in key order, invoking `on_result` with a `DbRowsResult`.",
    ],
    "0.2.0|db|DbAutoSync|class|DbAutoSync": [
        "Automatic database synchronization schedule driven by a periodic interval and/or idle time after local writes, reporting via `Db::set_on_sync_status`.",
    ],
    "0.2.0|audio|AudioSink|function|clear": [
        "Discards queued unplayed audio frames without resetting `samples_played`, returning `false` if unsupported.",
    ],
    "0.2.0|audio|AudioDecoder|function|decode": [
        "Decodes an Opus packet into an `AudioFrame` at the configured sample rate and channel count, returning `None` if closed or invalid.",
    ],
    "0.2.0|audio|AudioFileDecoder|function|waveform": [
        "Computes `buckets` peak amplitude samples (`0.0..=1.0`) across the audio file; decodes the full stream (call from a background thread).",
    ],
    "0.2.0|video|VideoDecoder|function|decode": [
        "Submits an encoded Annex-B H.264 chunk to the decoder and returns `true` if accepted; retrieve output frames with `recv_frame`.",
    ],
    "0.2.0|video|VideoEncoder|function|encode": [
        "Submits an RGBA `VideoFrame` for encoding (requesting an IDR keyframe when `force_keyframe` is `true`); retrieve encoded chunks via `recv_packet`.",
    ],
    "0.2.0|video|Mp4Muxer|function|write_annexb": [
        "Appends one Annex-B H.264 access unit to the MP4 stream, returning `false` on error (check `error`).",
    ],
    "0.2.0|uuid|Uuid|function|short": [
        "Generates a process-unique 22-character base58 identifier suitable for markers, logs, and URLs.",
        "Deterministic across runs; use `short_from_seed` for cross-process identifiers.",
    ],
    "0.2.0|url|AuthPkce|constructor|create": [
        "Generates a fresh PKCE verifier/challenge pair and state parameter from OS randomness.",
    ],
    "0.2.0|screen|ScreenRecorder|function|finish": [
        "Finalizes the recording, closes the encoder, and invokes `on_result` with a `ScreenRecordingResult`.",
    ],
    "0.2.0|iroh|IrohPeerCapacity|field|stability": [
        "Ratio of recent intervals without packet loss spikes or RTT jumps (`0.0` to `1.0`).",
    ],
    "0.2.0|text|TextLayout|constructor|create": [
        "Shapes and wraps `text` across font fallback chain `fonts` using `options`, applying Unicode bidirectional reordering and line breaking.",
        "Returns `None` if `fonts` is empty or shaping fails.",
    ],
    "0.2.0|http|HttpRequestConfig|function|is_url_reachable": [
        "Checks whether `url` responds with a 2xx status to an HTTP HEAD request and invokes `on_result` with an `HttpReachableResult`.",
    ],
    "0.2.0|http|HttpClient|function|add_fallback_address": [
        "Registers a fallback IP address (`ip:port` or `[ipv6]:port`) for `host` when DNS resolution fails (up to 16 per host), keeping TLS SNI and `Host` headers.",
    ],
    "0.2.0|dialog|ColorPickerDialog|function|open": [
        "Opens the system color picker and invokes `on_result` with a `ColorPickResult` (`color` is `None` if cancelled).",
    ],
    "0.2.0|menu|StringMenuItem|class|StringMenuItem": [
        "Clickable menu item with a label and optional keyboard accelerator, callback, icon, state, and submenu children.",
    ],
    "0.2.0|css|Css|class|Css": [
        "Parsed CSS stylesheet stored as a list of `CssRuleBlock` entries with per-rule cascade layer priorities.",
    ],
    "0.2.0|css|ColorU|constructor|parse_hex": [
        "Parses a hex color string (`#rgb`, `#rgba`, `#rrggbb`, or `#rrggbbaa`, with optional `#`), returning `None` if invalid.",
    ],
    "0.2.0|css|PixelValue|function|to_pixels": [
        "Resolves this value to pixels using `percent_resolve`, `em_resolve`, and `rem_resolve` (`vw`/`vh`/`vmin`/`vmax` return `0.0` without viewport context; use `to_pixels_absolute` for context-free values).",
    ],
    "0.2.0|css|StyleTextIndent|field|each_line": [
        "Applies `text-indent` to both the first line of a block and lines following forced breaks.",
    ],
    "0.2.0|css|LayoutTableLayout|variant|Fixed": [
        "Fixed table layout using the first row and explicit column widths.",
    ],
    "0.2.0|css|SystemColorRef|function|to_color_token": [
        "Returns a placeholder color token resolved at render time to this system color by the active theme.",
    ],
    "0.2.0|css|StyleAnimation|class|StyleAnimation": [
        "Parsed `animation`, `-azul-animation-in`, or `-azul-animation-out` rule specifying name, duration, delay, timing, iteration count, and optional `no-clip`.",
    ],
    "0.2.0|css|DocumentPosition|class|DocumentPosition": [
        "Grapheme-aligned logical byte offset (`text_byte`) within the flattened text content of `node`.",
    ],
    "0.2.0|gl|GlShaderPrecisionFormatReturn|class|GlShaderPrecisionFormatReturn": [
        "FFI-safe return struct for `get_gl_shader_precision_format`.",
    ],
    "0.2.0|image|RawImage|constructor|decode_image_bytes": [
        "Decodes an image from `bytes` asynchronously and invokes `on_result` with an `ImageDecodeResult` (uses browser hardware decoders on web).",
    ],
    "0.2.0|image|RawImage|function|thumbnail": [
        "Returns an RGBA8 copy scaled down to fit within `max_w` x `max_h` while preserving aspect ratio, or `None` for empty or unsupported formats.",
    ],
    "0.2.0|font|FontRef|class|FontRef": [
        "Reference-counted handle to parsed font data shared safely across threads without copying.",
    ],
    "0.2.0|svg|TessellatedSvgNode|constructor|from_nodes": [
        "Merges `nodes` into a single vertex/index buffer separated by `GL_RESTART_INDEX` (`u32::MAX`) for single-draw-call rendering.",
    ],
    "0.2.0|str|String|constructor|tr": [
        "Creates a localizable translation key resolved against the active locale during layout.",
    ],
    "0.2.0|app|AppConfig|function|add_component_library": [
        "Registers a named component library by invoking `register_fn` once (replacing any existing library with the same name).",
    ],
    "0.2.0|app|App|function|is_tray_available": [
        "Returns whether the current desktop session can display system-tray icons (`org.kde.StatusNotifierWatcher` with an active host on Linux).",
    ],
    "0.2.0|app|GlobalHotkeysCallbackInfo|function|add_global_hotkey": [
        "Registers an app-level system-wide `hotkey` for the current state (unchanged accelerators are kept active across updates).",
    ],
    "0.2.0|task|Thread|constructor|create": [
        "Creates a background worker thread executing `callback` with initial data and writeback state.",
    ],
    "0.2.0|icu||module|icu": [
        "Internationalization helpers for locale-aware date, time, plural, and list formatting.",
    ],
    "0.2.0|fluent|IcuLocalizerHandle|function|format_date": [
        "Formats `date` according to `locale` and `length`.",
    ],
    "0.2.0|fluent|FluentSyntaxCheckResult|constructor|checkSyntax": [
        "Validates Fluent (FTL) syntax in `source`, returning line/column errors if invalid.",
    ],
    "0.2.0|misc|PaginationSnapshot|function|break_line_path": [
        "Returns the DOM child-index path of the block split by page break `index` (pair with `break_line_start_run` / `break_line_start_byte`), or empty if between blocks (`break_path`).",
    ],
    "0.2.0|misc|ReleaseInfo|field|signing_key_statement_sig": [
        "Minisign signature of the delegated signing-key statement by the root key (`.minisig` text).",
    ],
    "0.2.0|misc|ReleaseInfo|function|within_maintenance_window": [
        "Returns whether `now_unix` falls inside the UTC maintenance schedule `rule` (empty allows any time).",
    ],
    "0.2.0|zip|Zip|function|add_directory": [
        "Appends an explicit empty directory entry (optional; file paths may already include `/` separators).",
    ],
    "0.2.0|json|Json|function|deserialize_to_refany": [
        "Deserializes this `Json` value into a `RefAny` using a function pointer obtained from `RefAny::get_deserialize_fn`.",
    ],
    "0.2.0|pdf|Pdf|function|compute_pagination_with_policy": [
        "Computes pagination for `styled_dom` obeying `policy` line, widow/orphan, `break-inside: avoid`, and table-row rules without rendering page bitmaps.",
    ],
    "0.2.0|gesture|TabletDeviceInfo|class|TabletDeviceInfo": [
        "Identity and capability details for a stylus or graphics tablet device (zero/empty for fields the backend cannot query).",
    ],
    "0.2.0|db|Db|function|query_index": [
        "Queries up to `limit` rows (`0` for unlimited) in `store` whose secondary `index` key falls within `range`, invoking `on_result` with a `DbRowsResult`.",
    ],
    "0.2.0|db|DbConfig|class|DbConfig": [
        "Database configuration builder (`DbConfig::create(local_name)` plus `with_*` setters); pass `\":memory:\"` for an ephemeral store.",
    ],
    "0.2.0|audio|AudioSink|function|queued_frames": [
        "Returns the number of sample frames queued in the output device and not yet played (`0` if closed or unreported by the backend).",
    ],
    "0.2.0|audio|AudioEncoder|function|encode": [
        "Submits an interleaved `f32` `AudioFrame` for Opus encoding (retrieve packets with `recv_packet`), returning `false` if closed or mismatched.",
    ],
    "0.2.0|audio|AudioPlayer|constructor|create": [
        "Creates an audio player for the default platform audio output (output opens when the first track loads).",
    ],
    "0.2.0|video|VideoEncoder|function|encode_at": [
        "Submits a `VideoFrame` with explicit presentation timestamp `timestamp_us` (in microseconds from stream start) and optional keyframe flag.",
    ],
    "0.2.0|video|Mp4Demuxer|constructor|create": [
        "Parses an MP4 file from `bytes` and extracts its H.264 track; returns an invalid handle on error (check `error`).",
    ],
    "0.2.0|file|FileTypeList|class|FileTypeList": [
        "File extension filters and a display label used by file dialogs.",
    ],
    "0.2.0|url|AuthPkce|function|read_redirect": [
        "Parses an OAuth callback `redirect_url`, verifying `state` (`AuthCodeStatus::StateMismatch` on mismatch) and returning the authorization `code` or provider error.",
    ],
    "0.2.0|iroh|IrohEndpoint|function|connect": [
        "Dials the peer identified by `ticket` or endpoint ID; queues `PeerConnected` or `Error` events and returns `false` if dialing cannot start.",
    ],
    "0.2.0|shells|ShellEmptyState|function|dom": [
        "Builds the empty-state DOM subtree (`[icon, title, detail, action]`).",
    ],
    "0.2.0|shells|ShellThemeScope|function|body": [
        "Builds the shell theme scope as a full-height `<body>` root element.",
    ],
    "0.2.0|speech|Speech|function|listen_blocking": [
        "Listens on the microphone for speech in `language` (empty uses system default) for up to `timeout_ms`. Blocking: call from a background thread.",
    ],
    "0.2.0|window|IconMeta|constructor|create_for_svg": [
        "Infers `IconMeta` from an SVG document: tints via `currentColor` when present and marks monochrome if all paints are `currentColor` or `none`; otherwise preserves full color.",
    ],
    "0.2.0|http|HttpRequestConfig|function|http_post": [
        "Sends an HTTP POST request with `body` using this configuration and invokes `on_result` with an `HttpGetResult`.",
    ],
    "0.2.0|http|TrustRoots|constructor|public_roots_except": [
        "Returns the public certificate authorities excluding any roots listed in `pems`.",
    ],
    "0.2.0|dialog|FileDialog|function|open_directory": [
        "Opens a directory picker and invokes `on_result` with a `FileOpenResult` (`path` is `None` if cancelled).",
        "On web, non-Chromium browsers fall back to a read-only virtual snapshot of the selected directory.",
    ],
    "0.2.0|menu|MenuItemState|class|MenuItemState": [
        "Interactive state of a menu item: clickable (`Normal`), disabled and greyed out (`Greyed`), or disabled with normal appearance (`Disabled`).",
    ],
    "0.2.0|css|Css|constructor|parse_scoped": [
        "Parses inline CSS declarations, pseudo-classes, and `@`-rules into a scoped stylesheet (`Dom::set_css`) matched across the owner's subtree.",
    ],
    "0.2.0|css|ColorU|function|apca_contrast": [
        "Computes the APCA perceptual contrast against `background`, returning roughly `-108` (white on black) to `106` (black on white).",
    ],
    "0.2.0|css|StyleMixBlendMode|function|blend_premultiplied": [
        "Composites premultiplied RGBA8 `source` pixels over `backdrop` at `opacity` (`0.0..=1.0`) using this blend mode.",
    ],
    "0.2.0|css|StyleExclusionMargin|class|StyleExclusionMargin": [
        "`-azul-exclusion-margin` CSS property controlling spacing between text and shape exclusions.",
    ],
    "0.2.0|css|CssPropertyWithConditions|function|is_layout_affecting": [
        "Returns whether this property affects layout geometry (width, height, margin, etc.).",
    ],
    "0.2.0|css|ScrollPhysics|field|wheel_animate_bounce_ms": [
        "Spring duration in milliseconds for target-seeking mouse-wheel scrolls.",
    ],
    "0.2.0|css|SystemAnimations|field|focus_ring_duration_ms": [
        "Glide duration in milliseconds for animated focus rings (`0` disables focus-ring animation).",
    ],
    "0.2.0|css|StyleAnimation|field|clip": [
        "Whether exit animations clip to the node's retained bounds (defaults to `true`; cleared by `no-clip`).",
    ],
    "0.2.0|gl|Texture|function|apply_fxaa": [
        "Applies an FXAA anti-aliasing filter to the texture.",
    ],
    "0.2.0|gl|GlContextPtr|function|is_gl_usable": [
        "Returns `true` if this hardware GL context compiled the renderer shaders; `false` for software contexts or drivers where callers should fall back to CPU rendering.",
    ],
    "0.2.0|image|RawImage|constructor|from_svg": [
        "Rasterizes an SVG document `svg_bytes` using `options` into premultiplied RGBA8, returning `None` if invalid or zero-sized.",
    ],
    "0.2.0|image|RawImage|function|fit_within": [
        "Scales `width` x `height` down (never up) to fit within `max_w` x `max_h` while keeping aspect ratio (`0` x `0` for empty inputs).",
    ],
    "0.2.0|font|FontCacheSnapshot|class|FontCacheSnapshot": [
        "Reference-counted snapshot of a window's font cache (`CallbackInfo::get_font_cache_clone`) for off-thread layout or PDF export.",
    ],
    "0.2.0|xml|Xml|constructor|create_from_html": [
        "Parses HTML markup leniently like a browser (handling unquoted attributes, void tags, implied end tags, and named entities), wrapping fragments in `<html>` / `<body>`.",
    ],
    "0.2.0|str|String|function|is_localizable": [
        "Returns whether this string was created with `tr` or marked localizable with `set_localizable`.",
    ],
    "0.2.0|app|AppConfig|function|with_app_id": [
        "Sets the reverse-DNS application identifier (such as `org.example.Editor`) used for platform window classes, desktop entries, and notifications.",
    ],
    "0.2.0|app|AppConfig|function|add_e2e_command": [
        "Registers an automated test/debug command handler under `name` with schema `op_def` (replaces any earlier command with the same name).",
    ],
    "0.2.0|app|GlobalHotkeysCallbackInfo|function|get_global_hotkey_status": [
        "Returns the registration status of `hotkey` and subscribes this callback to future status changes.",
    ],
    "0.2.0|fluent|IcuLocalizerHandle|function|format_integer": [
        "Formats an integer with locale-appropriate digit grouping.",
    ],
    "0.2.0|fluent|IcuLocalizerHandle|function|compare_strings": [
        "Compares `a` and `b` using locale collation rules, returning `-1`, `0`, or `1`.",
    ],
    "0.2.0|component|RegisterComponentLibraryFnType|class|RegisterComponentLibraryFnType": [
        "Callback pointer invoked once at registration to construct a `ComponentLibrary` for `AppConfig::add_component_library`.",
    ],
    "0.2.0|misc|ReleaseInfo|field|download_headers": [
        "Extra HTTP headers required when downloading restricted artifacts (empty for public downloads).",
    ],
    "0.2.0|misc|Keyring|function|get_quietly_in": [
        "Reads a credential from `namespace` without triggering interactive OS unlock or biometric prompts (returns `Denied` if user interaction would be required).",
    ],
    "0.2.0|zip|Zip|function|to_bytes": [
        "Compresses the archive into ZIP bytes using deflate level 6 (returns empty on failure or without the `zip` feature).",
    ],
    "0.2.0|tray|TrayIconData|function|best_icon": [
        "Selects the `Rgba` tray icon image closest to `target_px` (preferring the smallest size >= `target_px`, or `None` for named icons).",
    ],
    "0.2.0|pdf|Pdf|function|from_dom_in_callback": [
        "Renders `dom` to PDF bytes using the running window's active fonts and images (returns empty on failure or without the `pdf` feature).",
    ],
    "0.2.0|pdf|ParsedPdf|function|page_text": [
        "Extracts text blocks from page `index` (0-based) in content order, returning empty if out of range or without selectable text.",
    ],
    "0.2.0|db|Db|function|open": [
        "Opens or creates the local database described by `config` and invokes `on_open` with a `DbOpenResult`.",
    ],
    "0.2.0|db|Db|function|sync_now": [
        "Pushes pending local writes to the remote sync endpoint, refreshes `scope`, and invokes `on_result` with a `DbSyncStatusResult`.",
    ],
    "0.2.0|audio|AudioDeviceList|function|enumerate": [
        "Enumerates available audio input and output devices and invokes `on_result` with an `AudioDeviceListResult`.",
    ],
    "0.2.0|audio|AudioSink|function|samples_played": [
        "Returns the number of sample frames per channel played so far (`0` on a closed handle).",
    ],
    "0.2.0|audio|EchoCanceller|function|far_end": [
        "Feeds a mono playback reference `AudioFrame` into the echo canceller before output, returning `false` if closed or mismatched.",
    ],
    "0.2.0|audio|AudioPlayer|function|preload_file": [
        "Prepares `path` for playback at `position_s` without starting audio output until `play` is called. Returns the track ID (`0` if closed).",
    ],
    "0.2.0|video|VideoDecoder|function|next_frame": [
        "Returns the next decoded `VideoFrame` already queued by the decoder, or `None` when none are ready.",
    ],
    "0.2.0|video|VideoEncoder|function|flush": [
        "Blocks until all frames submitted to `encode` have been encoded and can be read via `recv_packet`.",
    ],
    "0.2.0|uuid|Uuid|class|Uuid": [
        "Namespace for generating deterministic process-local or seed-based UUIDs and short identifiers (`Uuid::v4`, `Uuid::short`, `Uuid::from_seed`).",
    ],
    "0.2.0|uuid|Uuid|function|code": [
        "Generates a process-unique 10-character readable code (`xxx-xxxx-xxx`, excluding ambiguous characters); use `Uuid::code_from_seed` for shared codes.",
    ],
    "0.2.0|file|DiskSpace|function|format_bytes": [
        "Formats `bytes` as a human-readable IEC size string (for example, `\"500 B\"`, `\"1.5 KB\"`, `\"324 GB\"`).",
    ],
    "0.2.0|iroh|IrohEndpoint|function|set_track_priority": [
        "Sets send priority for `track` across connected peers (higher values take precedence; returns `false` if unbound).",
    ],
    "0.2.0|shells|OfficeShell|function|dom": [
        "Builds the office shell DOM with themed chrome and content.",
    ],
    "0.2.0|shells|UtilityShell|function|dom": [
        "Builds the utility shell DOM (`[title row, modes, main content]`).",
    ],
    "0.2.0|speech|Speech|function|speak": [
        "Queues `text` for text-to-speech in BCP 47 `language` (empty uses system voice).",
    ],
    "0.2.0|window|IconMeta|function|is_mask_artwork": [
        "Returns whether this icon is a monochrome alpha mask that can be tinted with text color.",
    ],
    "0.2.0|http|HttpRequestConfig|function|http_request_blocking": [
        "Sends a synchronous HTTP request on the calling thread and returns `HttpResponse` or `HttpError` (for worker threads only; fails on the UI event-loop thread).",
    ],
    "0.2.0|http|TrustRoots|function|get_certificates_pem": [
        "Exports the active trusted root certificates as PEM strings.",
    ],
    "0.2.0|dialog|FileDialog|function|save_file": [
        "Opens a save-file dialog proposing `suggested_name` and invokes `on_result` with a `SaveTargetResult` (for simple byte exports, prefer `save_bytes`).",
    ],
    "0.2.0|menu|MenuItemState|variant|Disabled": [
        "Menu item is non-clickable while keeping its normal appearance.",
    ],
    "0.2.0|css|DynamicCssProperty|class|DynamicCssProperty": [
        "CSS property whose runtime value can be updated dynamically per frame (for interactive states or animations).",
    ],
    "0.2.0|css|Direction|class|Direction": [
        "Gradient direction expressed either as an angle or a named direction (such as `to right`).",
    ],
    "0.2.0|css|StyleHyphenationLanguage|class|StyleHyphenationLanguage": [
        "`-azul-hyphenation-language` CSS property specifying the BCP 47 language tag (such as `\"en-US\"`) for automatic hyphenation.",
    ],
    "0.2.0|css|SystemStyle|constructor|detect": [
        "Detects the platform's system UI style and optional application overrides (returns a static OS baseline when built without I/O support).",
    ],
    "0.2.0|css|TitlebarMetrics|constructor|linux_gnome": [
        "Returns default titlebar metrics for Linux GNOME.",
    ],
    "0.2.0|css|SystemAnimations|field|caret_scroll_glide": [
        "Animates scroll-to-caret jumps with scroll physics when `true`, or jumps immediately when `false`.",
    ],
    "0.2.0|css|AnimationFunction|class|AnimationFunction": [
        "Node-local animation callback attached via `Dom::with_animation_callback` and referenced by name from `-azul-animation-in` / `-azul-animation-out`.",
    ],
    "0.2.0|gl|Texture|function|paint_dot": [
        "Draws a soft-brush dot centered at texture coordinates `(cx, cy)` on the GPU (no-op if GL is unusable).",
    ],
    "0.2.0|image|ImageRef|function|get_raw_image": [
        "Returns a copy of the underlying `RawImage` if this `ImageRef` wraps raw pixel data.",
    ],
    "0.2.0|image|RawImage|function|encode_tga": [
        "Encodes the raw image in TGA format.",
    ],
    "0.2.0|image|RawImage|function|rgba_to_nv12": [
        "Converts tightly packed RGBA8 or BGRA8 pixels to NV12 (`dst` specifies color matrix and range), returning `None` on invalid inputs.",
    ],
    "0.2.0|font|FontCacheSnapshot|constructor|from_layout_info": [
        "Creates a `FontCacheSnapshot` from `LayoutCallbackInfo` using the window's active system and registered fonts (suitable for off-thread pagination).",
    ],
    "0.2.0|xml|Xml|function|scan_external_resources": [
        "Traverses the parsed XML/HTML tree and extracts external resource URLs from media tags, links, scripts, stylesheets, and CSS `url()` rules.",
    ],
    "0.2.0|app|AppConfig|function|add_global_hotkey": [
        "Registers an application-wide `hotkey` that invokes `callback` with `data`, replacing any earlier entry for the same shortcut.",
    ],
    "0.2.0|app|AppConfig|function|add_font": [
        "Registers a TrueType or OpenType font face (`bytes`) under CSS `family` name across all windows (installed system copies take precedence).",
    ],
    "0.2.0|app|App|function|set_tray": [
        "Configures a system-tray icon applied when `run()` starts (best-effort; check `is_tray_available` to detect desktop tray support).",
    ],
    "0.2.0|app|GlobalHotkey|constructor|parse": [
        "Parses a keyboard shortcut string (such as `\"CmdOrCtrl+Shift+Space\"` or `\"F13\"`) for the host platform (see `parse_for`).",
    ],
    "0.2.0|app|GlobalHotkeysCallbackInfo|function|get_global_hotkeys": [
        "Returns all active or failed app global hotkeys and subscribes this callback to status updates.",
    ],
    "0.2.0|task|Thread|function|with_frame_ticks": [
        "Controls whether this worker receives a `ThreadSendMsg::Tick` message on each rendered frame (disabled by default).",
    ],
    "0.2.0|fluent|IcuLocalizerHandle|function|format_decimal": [
        "Formats an integer scaled by `10^(-decimal_places)` as a localized decimal number.",
    ],
    "0.2.0|fluent|IcuLocalizerHandle|function|format_plural": [
        "Formats a localized count string by selecting `zero`, `one`, or `other` and replacing `{}` with `value`.",
    ],
    "0.2.0|misc|PaginationSnapshot|class|PaginationSnapshot": [
        "Layout pagination summary (page count, Y offsets, and break paths) computed without rendering page bitmaps (`0` pages if empty).",
    ],
    "0.2.0|misc|PaginationSnapshot|function|break_line_text_byte": [
        "Returns the byte offset inside the text node named by `break_line_text_path` where page break `index` begins, or `None` if not inside text.",
    ],
    "0.2.0|misc|ReleaseInfo|function|check_program": [
        "Checks `manifest_url` for updates to an application, persisting rollout state in `state_dir`. Blocking: call from a background thread.",
    ],
    "0.2.0|zip|Zip|function|to_bytes_with_level": [
        "Compresses the archive into ZIP bytes (`level` 0 stores uncompressed; 1-9 deflates).",
    ],
    "0.2.0|tray|TrayIconData|function|with_callback": [
        "Sets the callback invoked with `data` for tray icon clicks and unhandled events (inspect via `CallbackInfo::get_tray_event`).",
    ],
    "0.2.0|pdf|Pdf|function|from_styled_dom_with_resources": [
        "Renders an already-styled `StyledDom` to PDF bytes using supplied font and image snapshots (falls back to system resources if empty).",
    ],
    "0.2.0|pdf|ParsedPdf|function|page_to_svg": [
        "Converts page `index` (0-based) to a standalone SVG string in point coordinates, or `None` if out of range.",
    ],
    "0.2.0|db|Db|function|get": [
        "Reads `key` from `store` and invokes `on_result` with a `DbValueResult` (`value` is `None` if absent).",
    ],
    "0.2.0|db|DbIndexSchema|class|DbIndexSchema": [
        "Secondary index definition over JSON object values in a database store, extracting top-level field `key_path`.",
    ],
    "0.2.0|audio|AudioSink|constructor|open": [
        "Opens an audio output stream for `config`; returns a closed handle on failure (`error_message` explains why).",
    ],
    "0.2.0|audio|AudioSink|function|try_play": [
        "Submits an interleaved `f32` `AudioFrame` to the output device without blocking, returning `false` if closed or full.",
    ],
    "0.2.0|audio|EchoCanceller|function|process": [
        "Removes far-end echo from a mono microphone `AudioFrame`, returning the input frame unchanged if closed or mismatched (latency: `latency_samples`).",
    ],
    "0.2.0|audio|AudioPlayer|function|preload_url": [
        "Streams and prepares audio from an HTTP(S) `url` starting at `position_s` without playing until `play` is called. Returns the track ID (`0` if closed).",
    ],
    "0.2.0|video|VideoDecoder|function|flush": [
        "Flushes buffered frames at end-of-stream and returns the first remaining `VideoFrame` (drain the rest with `next_frame`).",
    ],
    "0.2.0|video|VideoEncoder|function|set_bitrate": [
        "Updates target encoder bitrate to `kbps` from the next frame without resetting the stream (`false` if closed).",
    ],
    "0.2.0|url|Url|constructor|parse": [
        "Parses a URL string, returning `Url` or a `UrlParseError`.",
    ],
    "0.2.0|url|AuthSession|function|start": [
        "Starts an OAuth sign-in flow for `request` and invokes `on_result` with an `AuthSessionResult` when completed.",
    ],
    "0.2.0|sensor|BatteryState|function|runs_low": [
        "Returns `true` if the device is running on battery (not charging) with a known charge below `below_percent`.",
    ],
    "0.2.0|iroh|IrohEndpoint|function|request": [
        "Sends `data` over a bidirectional stream to `endpoint_id` (using `addresses` and optional `relay_url`) and returns the peer's response. Blocking: call from a background thread.",
    ],
    "0.2.0|text||module|text": [
        "Standalone text shaping, bidirectional reordering, and line-measurement utilities outside the DOM.",
    ],
    "0.2.0|http|HttpReachableResult|class|HttpReachableResult": [
        "Result of `HttpRequestConfig::is_url_reachable` (`reachable` is `true` for 2xx HEAD responses; `error` records transport failures).",
    ],
    "0.2.0|dom|Dom|constructor|create_icon": [
        "Creates an `<icon>` node resolved during styling by the active icon provider.",
    ],
    "0.2.0|dom|Dom|constructor|create_section": [
        "Creates a `<section>` thematic grouping element.",
    ],
    "0.2.0|dom|Dom|constructor|create_figure": [
        "Creates a `<figure>` element for self-contained content such as diagrams or code listings.",
    ],
    "0.2.0|dom|Dom|constructor|create_p": [
        "Creates an empty `<p>` paragraph element.",
    ],
    "0.2.0|dom|Dom|constructor|create_h3_with_text": [
        "Creates an `<h3>` heading element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_strong": [
        "Creates an empty `<strong>` strong-importance element.",
    ],
    "0.2.0|dom|Dom|constructor|create_pre": [
        "Creates an empty `<pre>` preformatted text element.",
    ],
    "0.2.0|dom|Dom|constructor|create_abbr": [
        "Creates an empty `<abbr>` abbreviation element.",
    ],
    "0.2.0|dom|Dom|constructor|create_var": [
        "Creates an empty `<var>` variable element.",
    ],
    "0.2.0|dom|Dom|constructor|create_mark_with_text": [
        "Creates a `<mark>` highlighted text element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_bdo_with_text": [
        "Creates a `<bdo>` bidirectional override element containing `text` (pair with `dir` attribute).",
    ],
    "0.2.0|dom|Dom|constructor|create_label_no_a11y": [
        "Creates a `<label>` element for control `for_id` with `text` and no extra accessibility metadata (prefer `create_label`).",
    ],
    "0.2.0|dom|Dom|constructor|create_select_no_a11y": [
        "Creates a `<select>` dropdown named `name` with `label` and no extra accessibility metadata (prefer `create_select`).",
    ],
    "0.2.0|dom|Dom|constructor|create_table": [
        "Creates a `<table>` element with `caption` and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_th": [
        "Creates an empty `<th>` table header cell (set `scope` to `\"col\"` or `\"row\"` for accessibility).",
    ],
    "0.2.0|dom|Dom|constructor|create_dl": [
        "Creates a `<dl>` description list element.",
    ],
    "0.2.0|dom|Dom|constructor|create_menu": [
        "Creates a `<menu>` command list element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_meter": [
        "Creates a `<meter>` gauge element with range and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_param": [
        "Creates a `<param>` element with `name` and `value` attributes.",
    ],
    "0.2.0|dom|Dom|constructor|create_map": [
        "Creates a `<map>` image map container element.",
    ],
    "0.2.0|dom|Dom|constructor|create_script": [
        "Creates a `<script>` element.",
    ],
    "0.2.0|dom|Dom|constructor|create_i": [
        "Creates an empty `<i>` italic element (prefer `create_em` for stress emphasis).",
    ],
    "0.2.0|dom|Dom|constructor|create_wbr": [
        "Creates a self-closing `<wbr>` line-break opportunity element.",
    ],
    "0.2.0|dom|Dom|constructor|create_rp_with_text": [
        "Creates an `<rp>` ruby fallback parenthesis element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_th_with_text": [
        "Creates a `<th>` table header cell containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_webview": [
        "Creates a `<webview>` element displaying `src` (defaults to 300x150 unless sized via CSS or attributes).",
        "Emits navigation, load, and title events readable via `CallbackInfo::get_webview_event`; updating `src` or calling `CallbackInfo::webview_navigate` navigates the view.",
    ],
    "0.2.0|dom|Dom|function|with_merge_callback": [
        "Registers `callback` to transfer heavy dataset state (such as decoders or connections) from the previous frame's matching node during reconciliation.",
    ],
    "0.2.0|dom|Dom|function|with_accessibility_assign": [
        "Merges specified fields from `patch` into this node's `AccessibilityInfo` while preserving unspecified fields (see `AccessibilityInfo::assign`).",
    ],
    "0.2.0|dom|NodeData|function|get_attribute": [
        "Returns the string value of HTML attribute `name` (boolean flags return `\"true\"`, `contenteditable`/`tabindex` match HTML spelling), or `None` if absent.",
    ],
    "0.2.0|dom|AccessibilityRole|class|AccessibilityRole": [
        "Standard accessibility role exposed to assistive technologies (matching platform control types and ARIA roles).",
    ],
    "0.2.0|dom|KeyboardState|function|ctrl_down": [
        "Returns whether either Ctrl key is held (use `primary_down` for cross-platform Cmd/Ctrl shortcuts).",
    ],
    "0.2.0|dom|NodeId|constructor|create": [
        "Creates a `NodeId` from a zero-based node index.",
    ],
    "0.2.0|dom|DomSplit|constructor|at_path": [
        "Splits `dom` at child-index `path` (such as a path from `PaginationSnapshot::break_path`).",
    ],
    "0.2.0|dom|Dom|constructor|create_icon_view": [
        "Creates a `VirtualView`-backed icon that can be swapped at runtime via `CallbackInfo::set_icon` without rebuilding the parent layout.",
        "Sizes like a replaced element (`auto` uses the icon's natural dimensions).",
    ],
    "0.2.0|dom|Dom|constructor|create_nav": [
        "Creates a `<nav>` navigation section element.",
    ],
    "0.2.0|dom|Dom|constructor|create_figcaption": [
        "Creates a `<figcaption>` caption element for `<figure>`.",
    ],
    "0.2.0|dom|Dom|constructor|create_h1": [
        "Creates an empty `<h1>` top-level heading element.",
    ],
    "0.2.0|dom|Dom|constructor|create_h4_with_text": [
        "Creates an `<h4>` heading element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_strong_with_text": [
        "Creates a `<strong>` strong-importance element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_pre_with_text": [
        "Creates a `<pre>` preformatted text element preserving whitespace and line breaks.",
    ],
    "0.2.0|dom|Dom|constructor|create_abbr_with_title": [
        "Creates an `<abbr>` element displaying `abbr_text` with full expansion in its `title` attribute.",
    ],
    "0.2.0|dom|Dom|constructor|create_var_with_text": [
        "Creates a `<var>` variable element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_del_with_text": [
        "Creates a `<del>` deleted text element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_a": [
        "Creates an `<a>` hyperlink element pointing to `href` with `text` and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_input": [
        "Creates an `<input>` form element with `input_type`, `name`, `label`, and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_option": [
        "Creates an `<option>` item for `<select>` with `value`, `text`, and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_table_no_a11y": [
        "Creates an empty `<table>` element without extra accessibility metadata (prefer `create_table`).",
    ],
    "0.2.0|dom|Dom|constructor|create_form": [
        "Creates a `<form>` element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_dt": [
        "Creates a `<dt>` description-term element (used inside `<dl>`).",
    ],
    "0.2.0|dom|Dom|constructor|create_menuitem": [
        "Creates an empty `<menuitem>` element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_meter_no_a11y": [
        "Creates a `<meter>` gauge element (`value`, `min`, `max`) without accessibility metadata (prefer `create_meter`).",
    ],
    "0.2.0|dom|Dom|constructor|create_embed": [
        "Creates an `<embed>` element for external content.",
    ],
    "0.2.0|dom|Dom|constructor|create_area": [
        "Creates an `<area>` image-map region element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_style": [
        "Creates an empty `<style>` element (prefer `with_component_css` for component stylesheets).",
    ],
    "0.2.0|dom|Dom|constructor|create_i_with_text": [
        "Creates an `<i>` italic text element containing `text` (prefer `create_em_with_text` for stress emphasis).",
    ],
    "0.2.0|dom|Dom|constructor|create_ruby": [
        "Creates an empty `<ruby>` annotation container element.",
    ],
    "0.2.0|dom|Dom|constructor|create_data": [
        "Creates a `<data>` element with machine-readable `value` attribute.",
    ],
    "0.2.0|dom|Dom|constructor|create_li_with_text": [
        "Creates an `<li>` list item element containing `text`.",
    ],
    "0.2.0|dom|Dom|function|with_transient_content": [
        "Registers a lazy content builder for `<transient-window>`, invoked only when the popup or window becomes visible.",
    ],
    "0.2.0|dom|NodeData|function|get_attributes": [
        "Returns an owned list of this node's attributes (`href`, `alt`, `data-*`, etc.).",
    ],
    "0.2.0|dom|AccessibilityState|class|AccessibilityState": [
        "Dynamic accessibility state flags exposed to assistive technologies (such as focused, checked, or expanded).",
    ],
    "0.2.0|dom|KeyboardState|function|shift_down": [
        "Returns whether either Shift key is held.",
    ],
    "0.2.0|dom|DocumentSelectionSpan|class|DocumentSelectionSpan": [
        "Normalized logical byte range `[start_byte, end_byte)` within `node`'s text content (`start_byte <= end_byte`).",
    ],
    "0.2.0|dom|KeyModifiers|function|primary_down": [
        "Returns whether the platform primary shortcut modifier is held (Cmd on macOS, Ctrl on other platforms).",
    ],
    "0.2.0|dom|Dom|constructor|create_from_parsed_xml": [
        "Creates a `Dom` from a parsed `Xml` document, attaching `<style>` stylesheets to `Dom::css`.",
    ],
    "0.2.0|dom|Dom|constructor|create_aside": [
        "Creates an `<aside>` complementary content element.",
    ],
    "0.2.0|dom|Dom|constructor|create_details": [
        "Creates a `<details>` disclosure element with accessibility metadata `aria` (should contain a `<summary>`).",
    ],
    "0.2.0|dom|Dom|constructor|create_h1_with_text": [
        "Creates an `<h1>` top-level heading element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_h5_with_text": [
        "Creates an `<h5>` heading element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_em": [
        "Creates an empty `<em>` stress-emphasis element.",
    ],
    "0.2.0|dom|Dom|constructor|create_blockquote": [
        "Creates an empty `<blockquote>` quotation element.",
    ],
    "0.2.0|dom|Dom|constructor|create_kbd": [
        "Creates an empty `<kbd>` keyboard-input element.",
    ],
    "0.2.0|dom|Dom|constructor|create_sub_with_text": [
        "Creates a `<sub>` subscript element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_ins_with_text": [
        "Creates an `<ins>` inserted-text element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_a_no_a11y": [
        "Creates an `<a>` hyperlink element pointing to `href` with optional `label` and no extra accessibility metadata (prefer `create_a`).",
    ],
    "0.2.0|dom|Dom|constructor|create_input_no_a11y": [
        "Creates an `<input>` form element with `input_type`, `name`, and `label` without extra accessibility metadata (prefer `create_input`).",
    ],
    "0.2.0|dom|Dom|constructor|create_option_no_a11y": [
        "Creates an `<option>` item (`value`, `text`) without extra accessibility metadata (prefer `create_option`).",
    ],
    "0.2.0|dom|Dom|constructor|create_caption": [
        "Creates a `<caption>` table caption element.",
    ],
    "0.2.0|dom|Dom|constructor|create_fieldset": [
        "Creates a `<fieldset>` form-group element with accessibility metadata `aria` (should start with a `<legend>`).",
    ],
    "0.2.0|dom|Dom|constructor|create_dd": [
        "Creates a `<dd>` description-details element (used inside `<dl>`).",
    ],
    "0.2.0|dom|Dom|constructor|create_menuitem_with_text": [
        "Creates a `<menuitem>` element with `text` and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_datalist": [
        "Creates a `<datalist>` autocomplete options element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_audio": [
        "Creates an `<audio>` element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_title": [
        "Creates an empty `<title>` document-title element.",
    ],
    "0.2.0|dom|Dom|constructor|create_style_with_text": [
        "Creates a `<style>` element containing CSS `text` (prefer `with_component_css` for component stylesheets).",
    ],
    "0.2.0|dom|Dom|constructor|create_small": [
        "Creates an empty `<small>` fine-print element.",
    ],
    "0.2.0|dom|Dom|constructor|create_rt": [
        "Creates an empty `<rt>` ruby text annotation element.",
    ],
    "0.2.0|dom|Dom|constructor|create_data_with_text": [
        "Creates a `<data>` element with machine-readable `value` and visible `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_p_with_text": [
        "Creates a `<p>` paragraph element containing `text`.",
    ],
    "0.2.0|dom|Dom|function|set_css": [
        "Parses and applies inline CSS declarations, pseudo-selectors, and nested `@`-rules on this node.",
    ],
    "0.2.0|dom|Dom|function|with_virtual_view_version": [
        "Associates a `version` number with a `VirtualView` node; rebuilds with matching callback and version reuse the existing view without re-invoking its callback.",
    ],
    "0.2.0|dom|NodeData|function|with_marker": [
        "Attaches an app-defined marker string resolvable to `(DomId, NodeId)` via `CallbackInfo::get_node_id_by_marker` without affecting CSS matching (`None` clears it).",
    ],
    "0.2.0|dom|NodeType|function|get_text": [
        "Returns an owned copy of the string if this node is a text node, or `None` otherwise.",
    ],
    "0.2.0|dom|TabIndex|variant|Auto": [
        "Participates in automatic sequential keyboard focus order (`tabindex = 0`).",
    ],
    "0.2.0|dom|KeyboardState|function|is_key_down": [
        "Returns whether `key` is currently pressed.",
    ],
    "0.2.0|dom|DropEffect|class|DropEffect": [
        "Drop outcome allowed or chosen for a drag-and-drop operation (`None`, `Copy`, `Link`, or `Move`).",
    ],
    "0.2.0|dom|StyledDom|constructor|create_from_dom": [
        "Flattens `dom`, merges its CSS stylesheets, resolves the cascade and UA defaults, and returns a styled `StyledDom`.",
    ],
    "0.2.0|dom|Dom|field|css": [
        "Ordered list of CSS stylesheets applied to this DOM subtree during styling (later entries take precedence).",
    ],
    "0.2.0|dom|Dom|constructor|create_html": [
        "Creates the root `<html>` document element.",
    ],
    "0.2.0|dom|Dom|constructor|create_header": [
        "Creates a `<header>` introductory or navigation section element.",
    ],
    "0.2.0|dom|Dom|constructor|create_summary": [
        "Creates an empty `<summary>` element (used as the first child heading of `<details>`) with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_h2": [
        "Creates an empty `<h2>` section heading element.",
    ],
    "0.2.0|dom|Dom|constructor|create_h6_with_text": [
        "Creates an `<h6>` heading element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_em_with_text": [
        "Creates an `<em>` stress-emphasis element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_blockquote_with_text": [
        "Creates a `<blockquote>` quotation element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_kbd_with_text": [
        "Creates a `<kbd>` keyboard-input element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_sup_with_text": [
        "Creates a `<sup>` superscript element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_dfn_with_text": [
        "Creates a `<dfn>` term-definition element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_button": [
        "Creates a `<button>` element with label `text` and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_textarea": [
        "Creates a `<textarea>` form control with `name`, `label`, and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_ul": [
        "Creates a `<ul>` unordered list element.",
    ],
    "0.2.0|dom|Dom|constructor|create_thead": [
        "Creates a `<thead>` table header group element.",
    ],
    "0.2.0|dom|Dom|constructor|create_legend": [
        "Creates a `<legend>` element (used as the first child of `<fieldset>`) with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_optgroup": [
        "Creates an `<optgroup>` element with visible `label` and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_output": [
        "Creates an `<output>` calculation/result element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_canvas": [
        "Creates a `<canvas>` graphics element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_video": [
        "Creates a `<video>` media element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_title_with_text": [
        "Creates a `<title>` document-title element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_base": [
        "Creates a `<base>` element setting the document base URL to `href`.",
    ],
    "0.2.0|dom|Dom|constructor|create_small_with_text": [
        "Creates a `<small>` fine-print element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_rt_with_text": [
        "Creates an `<rt>` ruby text annotation element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_svg": [
        "Creates an empty `<svg>` container element.",
    ],
    "0.2.0|dom|Dom|constructor|create_div_with_text": [
        "Creates a `<div>` block container containing `text`. Attach styling, callbacks, and `tab_index` to this container rather than bare text leaves.",
    ],
    "0.2.0|dom|Dom|function|with_marker": [
        "Attaches an app-defined marker string to the root node, resolvable via `CallbackInfo::get_node_id_by_marker` (`None` clears it).",
    ],
    "0.2.0|dom|Dom|function|with_animation_callback": [
        "Attaches a node-local animation callback named `name`, resolved by `-azul-animation-in` / `-azul-animation-out` after stylesheet `@keyframes`.",
    ],
    "0.2.0|dom|Dom|function|with_key": [
        "Assigns a stable reconciliation key to the root node so its dataset, focus, and scroll state persist across list reorderings.",
    ],
    "0.2.0|dom|NodeData|function|set_merge_callback": [
        "Sets a callback invoked during reconciliation to transfer state from a previous frame's dataset to the new node's dataset when their runtime types match.",
    ],
    "0.2.0|dom|AccessibilityInfo|constructor|named": [
        "Creates an `AccessibilityInfo` with `name` and `role`, leaving all other fields at default.",
    ],
    "0.2.0|dom|TabIndex|variant|OverrideInParent": [
        "Overrides sequential focus order within the parent container using the given priority.",
    ],
    "0.2.0|dom|KeyboardState|function|super_down": [
        "Returns whether either Super key (Cmd on macOS, Windows key elsewhere) is held.",
    ],
    "0.2.0|dom|DragEffect|class|DragEffect": [
        "Allowed drop operations on a drag source (`Copy`, `Link`, `Move`, combined variants, or `Uninitialized`).",
    ],
    "0.2.0|dom|Dom|constructor|create_div": [
        "Creates an empty `<div>` block container element.",
    ],
    "0.2.0|dom|Dom|constructor|create_head": [
        "Creates a `<head>` document metadata element.",
    ],
    "0.2.0|dom|Dom|constructor|create_footer": [
        "Creates a `<footer>` section footer element.",
    ],
    "0.2.0|dom|Dom|constructor|create_summary_with_text": [
        "Creates a `<summary>` element with `text` and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_h2_with_text": [
        "Creates an `<h2>` section heading element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_span": [
        "Creates an empty `<span>` inline container element.",
    ],
    "0.2.0|dom|Dom|constructor|create_code": [
        "Creates an empty `<code>` inline code element.",
    ],
    "0.2.0|dom|Dom|constructor|create_cite": [
        "Creates an empty `<cite>` citation element.",
    ],
    "0.2.0|dom|Dom|constructor|create_samp": [
        "Creates an empty `<samp>` sample-output element.",
    ],
    "0.2.0|dom|Dom|constructor|create_u_with_text": [
        "Creates a `<u>` underlined text element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_time": [
        "Creates a `<time>` element displaying `text` with optional machine-readable `datetime`.",
    ],
    "0.2.0|dom|Dom|constructor|create_button_no_a11y": [
        "Creates a `<button>` element with label `text` and no extra accessibility metadata (prefer `create_button`).",
    ],
    "0.2.0|dom|Dom|constructor|create_textarea_no_a11y": [
        "Creates a `<textarea>` form control with `name` and `label` without extra accessibility metadata (prefer `create_textarea`).",
    ],
    "0.2.0|dom|Dom|constructor|create_ol": [
        "Creates an `<ol>` ordered list element.",
    ],
    "0.2.0|dom|Dom|constructor|create_tbody": [
        "Creates a `<tbody>` table body group element.",
    ],
    "0.2.0|dom|Dom|constructor|create_hr": [
        "Creates an `<hr>` thematic break element.",
    ],
    "0.2.0|dom|Dom|constructor|create_optgroup_no_a11y": [
        "Creates an `<optgroup>` element with visible `label` and no extra accessibility metadata (prefer `create_optgroup`).",
    ],
    "0.2.0|dom|Dom|constructor|create_progress": [
        "Creates a `<progress>` indicator element with progress values and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_canvas_no_a11y": [
        "Creates an empty `<canvas>` element without accessibility metadata (prefer `create_canvas`).",
    ],
    "0.2.0|dom|Dom|constructor|create_source": [
        "Creates a `<source>` media element with `src` URL and `media_type` MIME type.",
    ],
    "0.2.0|dom|Dom|constructor|create_meta": [
        "Creates a `<meta>` document metadata element.",
    ],
    "0.2.0|dom|Dom|constructor|create_b": [
        "Creates an empty `<b>` bold text element (prefer `create_strong` for semantic importance).",
    ],
    "0.2.0|dom|Dom|constructor|create_bdi": [
        "Creates an empty `<bdi>` bidirectional-isolate element.",
    ],
    "0.2.0|dom|Dom|constructor|create_rtc": [
        "Creates an empty `<rtc>` ruby text container element.",
    ],
    "0.2.0|dom|Dom|constructor|create_th_with_scope": [
        "Creates a `<th>` table header cell with `scope` (`\"col\"`, `\"row\"`, `\"colgroup\"`, or `\"rowgroup\"`) and `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_geolocation_probe": [
        "Creates an invisible probe node that starts platform geolocation updates while present in the active DOM.",
    ],
    "0.2.0|dom|Dom|function|with_component_css": [
        "Attaches a parsed `Css` stylesheet to this subtree and returns `self` (see `with_css` for unparsed CSS strings).",
    ],
    "0.2.0|dom|Dom|function|with_accessibility_name": [
        "Sets this node's accessible name while keeping its existing role, value, and state fields.",
    ],
    "0.2.0|dom|DomBuilder|class|DomBuilder": [
        "Arena-backed streaming DOM builder (`open` -> attributes/classes/children -> `close` -> `finish`) for constructing flat `Dom` trees without per-node heap allocations.",
    ],
    "0.2.0|dom|NodeData|function|set_transient_content": [
        "Registers a lazy content builder for `<transient-window>`, invoked only when the popup or window becomes visible.",
    ],
    "0.2.0|dom|AccessibilityInfo|function|assign": [
        "Overlays explicitly set fields from `patch` onto `self` without clearing unspecified fields (`None`, empty vectors, `Unknown`, and `false` live-region flags).",
    ],
    "0.2.0|dom|NodeHierarchyItemId|constructor|from_raw": [
        "Creates a `NodeHierarchyItemId` from a raw 1-based encoded index (`0` means none).",
    ],
    "0.2.0|dom|KeyboardState|function|alt_down": [
        "Returns whether either Alt (Option) key is held.",
    ],
    "0.2.0|dom|SelectionTweenInfo|class|SelectionTweenInfo": [
        "Interpolation inputs for animated text selection transitions: previous band rectangles, target rectangles, and linear progress (`0.0..=1.0`).",
    ],
    "0.2.0|dom|Dom|constructor|create_text_do_not_use_without_block_level_wrapper": [
        "Creates a raw text leaf node for use inside a block-level container (`div`, `p`, `h1`, ...).",
        "Bare text nodes have no layout box and ignore styles, callbacks, `tab_index`, and `dataset`; prefer `create_*_with_text` constructors.",
    ],
    "0.2.0|dom|Dom|constructor|create_article": [
        "Creates an `<article>` self-contained content element.",
    ],
    "0.2.0|dom|Dom|constructor|create_main": [
        "Creates a `<main>` primary content element (use at most one per page).",
    ],
    "0.2.0|dom|Dom|constructor|create_dialog": [
        "Creates a `<dialog>` element with accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_h3": [
        "Creates an empty `<h3>` subsection heading element.",
    ],
    "0.2.0|dom|Dom|constructor|create_span_with_text": [
        "Creates a `<span>` inline container containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_code_with_text": [
        "Creates a `<code>` inline code element containing `code`.",
    ],
    "0.2.0|dom|Dom|constructor|create_cite_with_text": [
        "Creates a `<cite>` citation element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_samp_with_text": [
        "Creates a `<samp>` sample-output element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_s_with_text": [
        "Creates an `<s>` strikethrough text element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_bdo": [
        "Creates an empty `<bdo>` bidirectional override element (pair with `dir` attribute).",
    ],
    "0.2.0|dom|Dom|constructor|create_label": [
        "Creates a `<label>` element for control `for_id` with `text` and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_select": [
        "Creates a `<select>` dropdown with `name`, `label`, and accessibility metadata `aria`.",
    ],
    "0.2.0|dom|Dom|constructor|create_li": [
        "Creates an empty `<li>` list item element.",
    ],
    "0.2.0|dom|Dom|constructor|create_tfoot": [
        "Creates a `<tfoot>` table footer group element.",
    ],
    "0.2.0|dom|Dom|constructor|create_address": [
        "Creates an `<address>` contact-information element.",
    ],
    "0.2.0|dom|Dom|constructor|create_q": [
        "Creates an empty `<q>` inline quotation element.",
    ],
    "0.2.0|dom|Dom|constructor|create_progress_no_a11y": [
        "Creates a `<progress>` indicator (`value`, `max`) without accessibility metadata (prefer `create_progress`).",
    ],
    "0.2.0|dom|Dom|constructor|create_object": [
        "Creates an empty `<object>` embedded-content element.",
    ],
    "0.2.0|dom|Dom|constructor|create_track": [
        "Creates a `<track>` media caption/subtitle element with WebVTT `src` URL and `kind`.",
    ],
    "0.2.0|dom|Dom|constructor|create_link": [
        "Creates an empty `<link>` external-resource element.",
    ],
    "0.2.0|dom|Dom|constructor|create_b_with_text": [
        "Creates a `<b>` bold text element containing `text` (prefer `create_strong_with_text` for semantic importance).",
    ],
    "0.2.0|dom|Dom|constructor|create_bdi_with_text": [
        "Creates a `<bdi>` bidirectional-isolate element containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_rp": [
        "Creates an empty `<rp>` ruby fallback parenthesis element.",
    ],
    "0.2.0|dom|Dom|constructor|create_td_with_text": [
        "Creates a `<td>` table data cell containing `text`.",
    ],
    "0.2.0|dom|Dom|constructor|create_from_parsed_xml_fragment": [
        "Creates a `Dom` from the `<body>` contents of a parsed `Xml` document without wrapping it in `<html>` or `<body>`.",
    ],
    "0.2.0|dom|Dom|function|with_attribute": [
        "Adds `attr` to this DOM element.",
    ],
    "0.2.0|dom|Dom|function|with_accessibility_labelled_by": [
        "Links this node's accessible label to an existing DOM node (`label`) while keeping its other accessibility fields.",
    ],
    "0.2.0|dom|NodeData|constructor|create_text_do_not_use_without_block_level_wrapper": [
        "Creates a raw text leaf node for use inside a block-level container (`div`, `p`, `h1`, ...).",
        "Bare text nodes have no layout box and ignore styles, callbacks, `tab_index`, and `dataset`; prefer `Dom::create_*_with_text` constructors.",
    ],
    "0.2.0|dom|NodeData|function|with_merge_callback": [
        "Sets a callback invoked during reconciliation to transfer state from a previous frame's dataset to the new node's dataset when their runtime types match.",
    ],
    "0.2.0|dom|NodeHierarchyItemId|function|into_raw": [
        "Returns the raw 1-based encoded value (`0` means none; do not use directly as a zero-based array index).",
    ],
    "0.2.0|dom|KeyboardState|function|primary_down": [
        "Returns whether the platform primary shortcut modifier is held (Cmd on macOS, Ctrl on other platforms).",
    ],
    "0.2.0|dom|CustomE2eOpCallback|class|CustomE2eOpCallback": [
        "Application handler for custom E2E automation operations together with their JSON schema metadata.",
    ],
    "0.2.0|video|VideoDecoder|function|set_output_format": [
        "Sets the output pixel format for decoded frames (`NV12`, `BGRA8`, or `RGBA8`), taking effect at the next keyframe (falls back to `RGBA8` if unsupported).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|stop_propagation": [
        "Stops the current event from propagating to parent or child nodes after remaining handlers on the current node run.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|show_tooltip_at": [
        "Displays a tooltip with `text` at window coordinates `position`, flipping left or above if needed to stay on screen (see `show_tooltip`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|update_all_image_callbacks": [
        "Re-renders all image callbacks across all DOMs after the callback returns without rebuilding DOMs or display lists.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|open_menu_for_node": [
        "Opens `menu` anchored relative to `node_id` (below the node by default). Returns `false` if the node is missing or unlaid out.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_paste_target_range": [
        "Returns the selection range in `target` that a paste would replace, or `None` if nothing is selected.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_cut_content": [
        "Sets clipboard content to write when the queued cut operation completes.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_redo_operation": [
        "Returns the pending `UndoableOperation` that would be re-applied by a redo on `node_id`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_delete": [
        "Returns the range and text that pressing Delete would remove in `target`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_node_tag_name": [
        "Returns the HTML tag name (such as `\"div\"` or `\"input\"`) of `node_id`, or `None` if missing.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|take_native_screenshot_base64": [
        "Captures a native OS screenshot and returns it as a Base64 `data:image/png;base64,...` URI.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_drop_effect": [
        "Sets the drag-and-drop `DropEffect` for the active drag operation (call from `DragOver` or `DragEnter`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_keyring_result": [
        "Returns the latest completed keyring operation result (`KeyringResult`), or `None` if none has completed yet.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_loaded_font_bytes": [
        "Returns the raw font file bytes (TTF, OTF, or TTC) for `font_hash` from `get_loaded_fonts`, or `None` if unavailable.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_route_pattern": [
        "Returns the active route pattern (such as `\"/user/:id\"`), or an empty string if no route is active.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|override_css_property": [
        "Overrides a single CSS `property` on `node_id` after the callback returns (panics if `node_id.node` is `None`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_node_ids_and_classes": [
        "Replaces the IDs and CSS classes on `(dom_id, node_id)` after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_selection": [
        "Sets the cursor or selection range on `(dom_id, node_id)` after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_plural_category": [
        "Returns the CLDR cardinal `PluralCategory` for `value` in BCP 47 `locale`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|compare_strings": [
        "Compares `a` and `b` using locale-specific collation in BCP 47 `locale`, returning `-1`, `0`, or `1`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_dropped_files": [
        "Returns all file paths dropped in the current frame (one-shot).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_font_cache_clone": [
        "Returns a reference-counted `FontCacheSnapshot` of the window's resolved fonts.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|invoke_system_dialog": [
        "Opens a built-in system dialog (`ReportProblem` or `UpdateVersion`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_accessibility_state": [
        "Updates a node's accessibility states or values in place without rebuilding the DOM.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|pick_screen_color": [
        "Starts an interactive screen color picker; notifies `WindowEventFilter::ScreenColorPicked` handlers on completion (read via `get_picked_screen_color`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_node_child_index_path": [
        "Returns the child-index path from `ancestor` down to `node` (empty if equal, `None` if `node` is not a descendant).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_keyboard_inset": [
        "Returns the height in logical pixels covered by the on-screen keyboard at the bottom of the window (`0.0` when hidden).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|request_soft_keyboard": [
        "Requests the OS to show or hide the on-screen keyboard on platforms that support soft keyboards (ignored on desktop).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_pen_hover_distance": [
        "Returns normalized stylus hover distance (`0.0` to `1.0` in device units) when hovering, or `None` if no pen is active (use `is_pen_in_contact` to check surface contact).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_coalesced_touches": [
        "Returns intermediate high-rate touch samples captured since the previous frame, ordered oldest first.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_last_input_sample": [
        "Returns the latest raw pointer/touch/pen sample during an active press, or `None` when no input is active.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_selection_owner_color": [
        "Sets the caret color used for a specific `SelectionOwner` in collaborative sessions (falls back to CSS `caret-color` when unset).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_system_audio_change": [
        "Returns the payload of the latest `SystemAudioChange` event, or `None` if none occurred.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|media_set_duration": [
        "Sets the media duration in seconds for `node` (`0.0` means unknown; `Ended` only fires when duration is known).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_spatial_navigation_container": [
        "Returns the nearest ancestor scroll or spatial-navigation container of `node_id` (falling back to its DOM root, or `None` if missing).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|is_default_prevented": [
        "Returns whether `prevent_default` has been called within the current callback.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_mode": [
        "Sets the app's color scheme (`Some(DarkLightMode)` or `None` to follow the system), applied across all windows after the callback returns (see `set_theme` for structural themes).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|toggle_text_format": [
        "Toggles `format` at the active caret in editing `host` (or records typing formatting for the next inserted text).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_copy_content": [
        "Queues `content` to be written to the system clipboard after the callback returns (pair with `prevent_default` in `FocusEventFilter::Copy` to override default selection copying).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|register_font": [
        "Registers font `bytes` under CSS `family` name across all windows, returning `false` if the bytes are not a valid font.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_text_halo_stats": [
        "Returns GPU text-halo cache statistics for the current thread (all zeros on the CPU backend).",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|window_width_less_than": [
        "Returns whether the window width is narrower than `px` logical pixels.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|log": [
        "Writes a diagnostic log entry at `level` to the application log sink.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_global_hotkeys": [
        "Returns all registered global hotkeys with their current status and owner, and subscribes this callback to status updates.",
    ],
    "0.2.0|callbacks|TimerCallbackInfo|function|trigger_virtual_view_rerender": [
        "Triggers a `VirtualView` at `(dom_id, node_id)` to re-invoke its callback after this timer returns.",
    ],
    "0.2.0|callbacks|VirtualViewReturn|field|materialized": [
        "Sub-rectangle of virtual space materialized by this callback (`origin` is the top-left offset in virtual space; `size` is the rendered extent).",
    ],
    "0.2.0|callbacks|UpdateSettings|field|channel": [
        "Release channel followed by this build (`stable` by default when empty, `beta`, `nightly`, etc.).",
    ],
    "0.2.0|callbacks|ValidityState|function|is_valid": [
        "Returns `true` if no validation constraints failed.",
    ],
    "0.2.0|callbacks|CoreCallbackType|class|CoreCallbackType": [
        "Type-erased function pointer representation for callbacks stored inside DOM nodes.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|stop_immediate_propagation": [
        "Stops event propagation immediately after the callback returns, skipping even remaining handlers on the current node.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|hide_tooltip": [
        "Hides any currently visible tooltip.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|trigger_virtual_view_rerender": [
        "Schedules a `VirtualView` at `(dom_id, node_id)` to re-run its layout callback after this callback returns without relayouting the parent DOM.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_node_rect": [
        "Returns the bounding rectangle of `node_id` in window coordinates, or `None` if unavailable.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_delete_changeset": [
        "Previews the range and text that a Delete (`forward = true`) or Backspace (`forward = false`) operation would remove in `target`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_select_all_range": [
        "Overrides the selection range applied by a select-all action in `target`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_move_cursor_left": [
        "Returns the cursor position resulting from moving left in `target`, or `None` if already at the start.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|move_cursor_left": [
        "Moves the text cursor left in `target` (extending the selection when `extend_selection` is `true`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_node_attribute": [
        "Returns the value of HTML/ARIA/data attribute `attr_name` on `node_id`, or `None` if absent.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|take_screenshot_base64": [
        "Captures a CPU-rendered screenshot of `dom_id` (without window chrome) encoded as a Base64 PNG data URI.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_swipe_direction": [
        "Returns the dominant direction of the current swipe gesture, if detected.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_sensor_reading": [
        "Returns the latest platform motion-sensor reading for `kind` (accelerometer, gyroscope, or magnetometer), or `None` if unavailable.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|measure_dom": [
        "Styles and lays out `dom` off-screen against `available` constraints without modifying the live tree, returning its bounding size (`LogicalSize::zero()` if unsupported).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_route_param": [
        "Returns the value of route parameter `key` (for example `\"id\"` in `/user/:id`), or an empty string if missing.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|scroll_node_into_view": [
        "Scrolls `node_id` into the visible viewport of its enclosing scroll container after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_cursor_visibility": [
        "Sets the text caret blink visibility state.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_multi_cursor_selections": [
        "Returns all active cursor and range selections in `dom_id`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|pluralize": [
        "Selects a localized string for `value` using CLDR plural rules in BCP 47 `locale`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|sort_strings": [
        "Sorts `strings` using locale-aware collation rules in BCP 47 `locale`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_deepest_hovered_node": [
        "Returns the deepest node currently under the mouse pointer, or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_styled_dom_clone": [
        "Returns a clone of the current fully styled root `StyledDom`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|check_for_updates": [
        "Checks `AppConfig::updates` asynchronously on a background thread and invokes `callback` on the main thread, returning the thread ID.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|warn": [
        "Emits a diagnostic warning message to the configured log and telemetry sinks.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|mark_document_edit_applied_with_inverse": [
        "Confirms document edit `id` was applied and attaches its `inverse` operation so it can be undone.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_scroll_node_info": [
        "Returns container dimensions, content dimensions, and current scroll offset for `(dom_id, node_id)`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_composition_text": [
        "Returns the active IME composition string on the focused node (or the committed text during `CompositionEnd`), or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_pen_tool_kind": [
        "Returns the active tablet tool kind (stylus, eraser, etc.), `Unknown` if unclassified, or `None` if no pen is active.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_predicted_touches": [
        "Returns OS-predicted future touch points for low-latency visual previews (never commit predicted points as real input).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_validity_state": [
        "Returns the validation constraint bitset explaining why the hit control failed its last form validation.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|is_system_audio_active": [
        "Returns whether the application currently holds the system audio focus session.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|media_advance": [
        "Advances the media playback clock for `node` by `dt_s` seconds, emitting throttled `TimeUpdate` events and `Ended` at the known duration.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|post_notification": [
        "Posts a native desktop notification immediately; events on it are delivered to `Notification::with_callback` and read via `get_notification_event`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|is_transient_window_open": [
        "Returns whether `<transient-window>` node `node` is currently open or queued to open in this window.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_theme": [
        "Returns the theme name used to build the current DOM (`LayoutCallbackInfo::get_theme` inside `layout()`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|is_node_visible": [
        "Returns whether `node_id` is currently visible within a non-minimized window after ancestor clipping and scrolling.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_webview_event": [
        "Returns the latest `<webview>` event payload when running inside a webview callback, or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|register_font_shared": [
        "Registers a shared `SharedBytes` font buffer under `family` without copying, returning `false` if invalid.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_scroll_momentum_phase": [
        "Returns the OS scroll-momentum phase (`Began`, `Changed`, `Ended`, or `None`) for the current `Scroll` event.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_route_pattern": [
        "Returns the active route pattern (such as `\"/user/:id\"`, defaulting to `\"/\"` when no routes are configured).",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_locale": [
        "Returns the active BCP 47 locale and subscribes this layout callback to re-run when the locale changes.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_mode": [
        "Returns the window's effective light/dark mode and subscribes this layout callback to re-run on mode changes (see `get_theme` for theme names).",
    ],
    "0.2.0|callbacks|TimerCallbackInfo|function|log": [
        "Writes a diagnostic log entry at `level` to the application log sink.",
    ],
    "0.2.0|callbacks|VirtualViewReturn|field|virtual_rect": [
        "Full virtual document bounds represented by the scrollbars (typically `origin` at `(0, 0)` and total virtual `size`).",
    ],
    "0.2.0|callbacks|UpdateSettings|field|root_public_key": [
        "Compiled-in Base64 minisign root public key(s) (comma-separated for key rotation) used to verify update manifests.",
    ],
    "0.2.0|callbacks|DbMergeCallbackType|class|DbMergeCallbackType": [
        "Pure conflict-resolution callback invoked during database sync; returns the merged `DbValue` (or `DbValue::Null` to delete).",
    ],
    "0.2.0|callbacks|VirtualViewCallbackInfo|function|measure_dom": [
        "Styles and lays out `dom` off-screen against `available` constraints without touching the live tree (`LogicalSize::zero()` if unsupported).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|prevent_default": [
        "Prevents the engine's default action for the current event (such as inserting typed text, following a link, or closing a dialog).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|open_menu_for_hit_node": [
        "Opens `menu` anchored relative to the node that triggered this callback (`false` if unavailable).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_icon": [
        "Updates the icon spec rendered by a `Dom::create_icon_view` node (`node_id`) without rebuilding the parent layout; returns `false` if invalid or unchanged.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_hit_node_rect": [
        "Returns the bounding rectangle of the hit node in window coordinates, or `None` if unavailable.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_clipboard_content": [
        "Returns clipboard data during paste callbacks, or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|node_has_selection": [
        "Returns whether `target` currently has an active text selection (see `has_selection` to check an entire DOM).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_move_cursor_right": [
        "Returns the cursor position resulting from moving right in `target`, or `None` if already at the end.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|delete_backward": [
        "Queues a backward character deletion (Backspace) on `target` after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_node_id": [
        "Returns the `id` attribute of `node_id`, or `None` if unset.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_text_changeset": [
        "Returns the pending text edit changeset during a text input callback, or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_location_fix": [
        "Returns the latest geolocation fix while a `GeolocationProbe` is mounted, or `None` if unavailable.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_gamepad_state": [
        "Returns the current button and axis state of gamepad `id`, or `None` if disconnected (use `get_primary_gamepad` for single-controller apps).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|measure_dom_shrink_to_fit": [
        "Measures `dom` off-screen at its intrinsic content size bounded by `bound` (`LogicalSize::zero()` if unsupported).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_route_param": [
        "Updates route parameter `key` to `value` and triggers a DOM refresh (updates browser history URL on web).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_text_changeset": [
        "Replaces the pending text edit changeset for the current text input event.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|reset_cursor_blink": [
        "Resets the caret blink timer so the cursor stays visible immediately after input.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_node_hit_test_bounds": [
        "Returns the rendered hit-test bounds of `node_id` from the display list, or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|format_list": [
        "Formats `items` into a localized list string (using `And`, `Or`, or `Unit` conjunctions) for BCP 47 `locale`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|strings_equal": [
        "Compares `a` and `b` for equality according to collation rules in BCP 47 `locale`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_drag_data": [
        "Returns drag-and-drop payload bytes for `mime_type`, or `None` if absent.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_dom_subtree": [
        "Reconstructs an owned `Dom` subtree rooted at `node_id` with its retained CSS attached (prefer `get_styled_dom_clone` for exact cascade parity).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|record_counter": [
        "Records a named telemetry counter metric with optional key/value labels (no-op unless telemetry is enabled and consented).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|capture_pointer": [
        "Captures mouse move and release events for `node` until the mouse button is released.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_tablet_devices": [
        "Enumerates connected graphics tablet devices and their capabilities (empty if none or unsupported).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|scroll_to_animated": [
        "Smoothly scrolls `(dom_id, node_id)` to `target` using scroll spring physics, preserving velocity if retargeted mid-scroll.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_pointer_source": [
        "Returns the hardware device category (`Mouse`, `Touchpad`, `Trackball`, `Pen`, or `Unknown`) for the current pointer event.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|settle_scroll_gesture": [
        "Marks the active scroll gesture as completed and emits `ScrollEnd`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_composition_cursor": [
        "Returns `(begin, end)` byte offsets of the caret or selection inside `get_composition_text`, or `None` when inactive.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_validity_state_of": [
        "Returns the validation `ValidityState` of any form control `node`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_pointer_seat_state": [
        "Returns the mouse state for pointer seat `seat_id` (see `get_current_mouse_state` for the primary seat), or `None` if unseen.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_natural_scroll": [
        "Returns whether natural (inverted) scrolling is enabled (`AppConfig::natural_scroll` or `AZ_NATURAL_SCROLL`; see `get_system_natural_scroll` for OS preference).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_media_state": [
        "Returns the current `PlaybackState` for media node `node`, or `None` if `node` has no media state.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|raise_window": [
        "Requests the OS window manager to bring this window and application to the foreground.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_global_hotkey_event": [
        "Returns the triggered `GlobalHotkeyEvent` when invoked from a global hotkey callback, or `None` otherwise.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_theme": [
        "Switches the active UI theme (`\"flat\"`, `\"flora\"`, etc.) across all windows, triggering a DOM rebuild (`RelayoutReason::ThemeChange`). See `set_mode` for light/dark mode.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|change_node_image_rect": [
        "Updates the image of `(dom_id, node_id)` and restricts GPU texture upload to `dirty_rect` in pixel coordinates when dimensions and format match.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|translate": [
        "Looks up and formats Fluent message `message_id` with `args` in the window's active locale (returns `message_id` if missing).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|stop_thread": [
        "Signals background worker `thread_id` to stop after this callback returns without blocking the UI thread.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_scroll_phase": [
        "Returns the finger gesture phase (`Began`, `Changed`, `Ended`, or `None`) of the current `Scroll` event (see `get_scroll_momentum_phase`).",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_route_param": [
        "Returns the value of route parameter `key` (for example `\"id\"` in `/user/:id`), or an empty string if missing.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|is_rtl": [
        "Returns whether the active locale uses right-to-left text direction and subscribes this layout callback to direction changes.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_theme": [
        "Returns the active UI theme name (`\"flat\"`, `\"flora\"`, etc.; distinct from `get_mode` for light/dark polarity).",
    ],
    "0.2.0|callbacks|RefAny|function|replace_contents": [
        "Replaces the inner value shared across all clones of this `RefAny`, returning `false` if any borrows are active.",
    ],
    "0.2.0|callbacks|VirtualViewReturn|constructor|with_dom": [
        "Creates a `VirtualViewReturn` with `dom`, materialized region `materialized`, and total virtual bounds `virtual_rect`.",
    ],
    "0.2.0|callbacks|UpdateSettings|field|allow_unsigned": [
        "Allows digest-pinned unsigned updates when `root_public_key` is empty (defaults to `false`).",
    ],
    "0.2.0|callbacks|RelayoutReason|class|RelayoutReason": [
        "Reason the layout callback was invoked (`Resize`, `ThemeChange`, `RouteChange`, etc.).",
    ],
    "0.2.0|callbacks|VirtualViewCallbackInfo|function|measure_dom_shrink_to_fit": [
        "Measures `dom` off-screen at its intrinsic content size bounded by `bound` (`LogicalSize::zero()` if unsupported).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|open_menu": [
        "Displays `menu` as a native or DOM popup menu using the position configured on `menu`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_scroll_offset": [
        "Returns the current scroll offset of the hit node if scrollable (`get_scroll_offset_for_node` queries any node).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_node_id_by_id_attribute": [
        "Finds the first node in `dom_id` with HTML `id` attribute `id`, or returns `None` if absent.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_node_id_by_marker": [
        "Finds the first node across the current window carrying `marker` (set via `Dom::with_marker`), or `None` if absent.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_copy_changeset": [
        "Returns the clipboard content that would be copied from `target`'s active selection.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_undo_text": [
        "Returns the text that undoing the latest edit on `node_id` would restore, or `None` if nothing can be undone.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_move_cursor_up": [
        "Returns the cursor position resulting from moving up one line in `target`, or `None` if already on the first line.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|delete_forward": [
        "Queues a forward character deletion (Delete) on `target` after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|take_screenshot": [
        "Captures a CPU-rendered PNG screenshot of `dom_id` without window decorations.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|accept_drop": [
        "Marks the current node as accepting the active drag-and-drop operation (call from `DragOver` or `DragEnter` so `Drop` fires).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_biometric_result": [
        "Returns the latest completed `request_biometric_auth` result, or `None` if none has arrived yet.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_primary_gamepad": [
        "Returns the state of the first connected gamepad, or `None` if none is connected.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|redo_app_state": [
        "Re-applies an undone application state change and re-runs layout across all windows.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|queue_window_state_sequence": [
        "Queues a sequence of `FullWindowState` updates, each processed as its own event cycle.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|create_text_input": [
        "Dispatches synthetic text input of `text` to the currently focused editable element.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|start_cursor_blink_timer": [
        "Starts the caret blink timer for the active editable element (~530 ms interval).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_icu_localizer": [
        "Returns the shared `IcuLocalizerHandle` cache for locale-aware formatting.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|format_date": [
        "Formats `date` according to `length` in BCP 47 `locale`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inject_native_gesture": [
        "Queues a `NativeGestureEvent` to be dispatched after this callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|find_scroll_parent": [
        "Returns the closest scrollable ancestor of `(dom_id, node_id)`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|update_virtual_view": [
        "Updates a `VirtualView`'s `materialized` and/or `virtual_rect` bounds (`Some` updates, `None` preserves) without re-invoking its callback or re-laying out its child DOM.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|record_histogram": [
        "Records a named telemetry histogram observation with optional key/value labels.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_transient_window_open": [
        "Opens or closes the `<transient-window>` at `node` in this window after the next layout pass (`ComponentEventFilter::Dismissed` fires on dismissal).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_unsynced_text_edits": [
        "Returns revision-stamped text edits on editable nodes not yet acknowledged via `mark_text_revision_synced`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_pointer_lock": [
        "Requests locking and hiding the pointer (`true`) to report unbounded relative motion deltas, or releases it (`false`).",
        "Read `MouseState::is_cursor_locked` to check whether the platform granted the lock.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|record_document_edit": [
        "Records a structural `DocumentChangeset` programmatically (applied after the callback returns).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_dial_state": [
        "Returns the latest rotary-dial input state (`delta_rad` is rotation since the previous frame), or `None` if none has reported.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|perform_accessibility_action": [
        "Dispatches an `AccessibilityAction` on `(dom_id, node_id)` after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_raw_mouse_motion": [
        "Returns unbounded raw pointer motion deltas in device units since the previous frame while pointer lock is active, or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_hovered_nodes": [
        "Returns all regular hit nodes currently under the pointer, ordered front-to-back by z-depth.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_media_control_request": [
        "Returns the latest platform media control request (`SeekRelative`, `SeekAbsolute`, `OpenUri`, or `SetVolume`), or `None` if none has been delivered.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_system_natural_scroll": [
        "Returns the platform's natural-scrolling preference (or `false` if unreported; check `has_system_natural_scroll` to distinguish).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_focusable_areas": [
        "Returns focusable descendants of `node_id` in document order (excluding `tabindex=\"-1\"`), filtered by `mode`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|retry_global_hotkey": [
        "Retries registering `hotkey` with the OS after a previous registration failure.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_form_data": [
        "Returns the current field values of the `<form>` enclosing `node` (may be the form, a field, or a button), or `None` if outside a form.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_typing_formats": [
        "Returns the active formatting attributes for newly typed text at the caret inside `node` (combining run style with `toggle_text_format`), or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_app_light": [
        "Updates the application's shared `Light` source across all windows that do not specify a per-window `set_material_light`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|keyring_get": [
        "Asynchronously reads the secret stored under `key` in the application's keyring namespace; outcome arrives via `get_keyring_result`.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|depends_on_system_style": [
        "Declares that the DOM built by this layout callback depends on `dep` so unrelated system style changes only trigger a restyle instead of a full DOM rebuild.",
        "Calling this narrows tracking; callbacks that never call it are rebuilt on every system-style change.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|viewport_bigger_than": [
        "Returns whether the window's logical viewport width exceeds `width_px` (layout callbacks re-run automatically when window size changes).",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|add_global_hotkey": [
        "Declares a system-wide `hotkey` for this layout pass, releasing any previously declared hotkeys omitted from the pass.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_window_id": [
        "Returns the `window_id` identifier configured in `WindowCreateOptions` (empty if unset).",
    ],
    "0.2.0|callbacks|RenderImageCallbackInfo|function|log": [
        "Writes a diagnostic log entry at `level` to the application log sink.",
    ],
    "0.2.0|callbacks|VirtualViewReturn|constructor|keep_current": [
        "Returns a `VirtualViewReturn` keeping the existing DOM unchanged while updating `materialized` and `virtual_rect` bounds.",
    ],
    "0.2.0|callbacks|UpdateOptions|class|UpdateOptions": [
        "Options for an update check (`download_automatically` downloads and stages updates in the background before asking to install).",
    ],
    "0.2.0|callbacks|VirtualViewCallbackInfo|function|log": [
        "Writes a diagnostic log entry at `level` to the application log sink.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|open_menu_at": [
        "Opens `menu` at window coordinates `position`, overriding `menu`'s configured position.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|change_node_text": [
        "Changes the text content of `node_id` after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_css_property": [
        "Sets a single CSS property override on `node_id` after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_computed_css_property": [
        "Returns the resolved CSS property value for `property_type` on `node_id`, or `None` if unset.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_cut_changeset": [
        "Returns the clipboard content that would be cut from `target`'s active selection.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_redo_text": [
        "Returns the text that redoing the latest undone edit on `node_id` would restore, or `None` if unavailable.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_move_cursor_down": [
        "Returns the cursor position resulting from moving down one line in `target`, or `None` if already on the last line.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_all_children_nodes": [
        "Returns all direct child node IDs of `(dom_id, node_id)` (non-recursive).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|take_screenshot_of_node": [
        "Renders the window on the CPU and returns the PNG-encoded bounding box of `node_id` with full ancestor clipping and overlap intact.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_drag_types": [
        "Returns the MIME types advertised by the active drag operation (empty if no drag is active).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_biometric_kind": [
        "Returns the device's available biometric authentication method (`Face`, `Fingerprint`, `Iris`, or `NotAvailable`) without showing a prompt.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_safe_area_insets": [
        "Returns the window's safe-area insets (notches, rounded corners, status bars) in logical pixels (`0` where absent).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|has_pending_relayout_change": [
        "Returns whether queued callback changes require running a layout pass before continuing.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|trigger_all_virtual_view_rerender": [
        "Schedules every `VirtualView` in the current window to re-run its callback in place without rebuilding the parent DOM.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|insert_child_node": [
        "Inserts a new child node (tag name or `\"text:...\"`) under `(dom_id, parent_node_id)` at `position` (`None` appends) after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|scroll_active_cursor_into_view": [
        "Scrolls the focused text element's caret into the visible area of its scrollable ancestors.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|format_integer": [
        "Formats `value` as an integer with grouping separators for BCP 47 `locale`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|format_time": [
        "Formats `time` for BCP 47 `locale`, optionally including seconds.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_permission_status": [
        "Returns the most recently observed `PermissionState` for `capability` (subscribed via probe nodes in the DOM).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|request_hit_test_update": [
        "Schedules a hit-test refresh at `position` on the next frame update.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_animation_momentum": [
        "Returns the current velocity in logical px/s of `node_id`'s in-flight animation, or `None` if idle.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|record_gauge": [
        "Records a named telemetry gauge value with optional key/value labels.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_transient_window_torn": [
        "Detaches an open `<transient-window>` at `node` into a standalone window (`torn = true`) or re-docks it (`false`), firing `TornOff` / `Docked`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_document_text_revision": [
        "Returns the monotonic text-edit revision counter (`0` if no character edits have occurred).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_tablet_pad": [
        "Returns the latest tablet pad button/ring state (`ExpressKeys`), or `None` if unavailable (use `get_pen_state` for stylus data).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|undo_structural_edit": [
        "Produces the inverse `DocumentChangeset` for the most recent structural edit without mutating the tree directly.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_key_locks": [
        "Returns the current toggle state of Caps Lock, Num Lock, and Scroll Lock.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_hid_devices": [
        "Returns an owned list of HID devices enumerated by the platform.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|find_scroll_target": [
        "Returns the nearest scrollable node for `(dom_id, node_id)` including itself, or `None` if not inside a scroll container.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_hovered_nodes_frames_ago": [
        "Returns the front-to-back hovered nodes from `frames_ago` frames back (`0` is current; buffered for the last 5 frames, empty if older).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_proximity": [
        "Returns the proximity sensor reading (`Near`, `Far`, or `Distance`), or `None` if unavailable.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_focus_for_seat": [
        "Sets keyboard focus for input seat `seat_id` to `target` (seat `0` matches `set_focus`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_tab_index": [
        "Updates `node_id`'s `TabIndex` after the callback returns (`TabIndex::NoKeyboardFocus` excludes it from Tab order while remaining programmatically focusable).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_tray_event": [
        "Returns the triggering `TrayEvent` when inside a tray callback, or `None` otherwise.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_global_hotkey_status": [
        "Returns the live registration status (`Active`, `Pending`, `Failed`, or `NotRegistered`) of `hotkey`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_node_style": [
        "Replaces the inline `Css` stylesheet stored on `node_id` after the callback returns, re-evaluating cascade rules including dark mode and pseudo-classes.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|prevent_window_close": [
        "Cancels a pending window close when called from a `CloseRequested` callback.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_drag_image": [
        "Uses the DOM element with `id` as the live drag ghost following the pointer at `offset` until the drag ends (call from `DragStart`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_system_clipboard": [
        "Reads current system clipboard content outside a paste event, or `None` if empty or unsupported (use `get_clipboard_content` inside `FocusEventFilter::Paste`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|keyring_store": [
        "Asynchronously stores `secret` under `key` in the OS keyring in the application's namespace (readable while unlocked); outcome arrives via `get_keyring_result`. For biometric/passcode-guarded entries, use `keyring_store_protected`.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_system_style": [
        "Returns the window's `SystemStyle` and registers a dependency on all system style changes (use `depends_on_system_style` + `get_system_style_untracked` to narrow).",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_max_monitor_size": [
        "Returns the largest connected monitor size in physical pixels to bound initial virtualized layouts, or `None` if unavailable.",
    ],
    "0.2.0|callbacks|ResumeCallbackType|class|ResumeCallbackType": [
        "Callback invoked on the main loop when an async API request completes (`data` is user context, `result` is downcast via `<ResultType>::downcast`).",
    ],
    "0.2.0|callbacks|VirtualViewReturn|class|VirtualViewReturn": [
        "Return value of a `VirtualView` callback pairing optional updated DOM content with its `materialized` region and total `virtual_rect` bounds.",
    ],
    "0.2.0|callbacks|SelectionTweenCallbackType|class|SelectionTweenCallbackType": [
        "Custom selection animation callback returning interpolated rectangles for progress `info.t` (must return `info.current.len()` items).",
    ],
    "0.2.0|callbacks|DocumentChangeset|function|apply_to_dom": [
        "Applies this structural changeset to `model` at `host_path`, returning the resume point and inverse operation (leaves `model` unchanged on error).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_ctx": [
        "Returns the callable context `RefAny` for FFI bindings, or `None` for native Rust callbacks.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|show_tooltip": [
        "Displays a wrapping text tooltip near the mouse cursor, flipping above the cursor if needed to stay on screen.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|update_image_callback": [
        "Schedules the `RenderImageCallback` on `(dom_id, node_id)` to re-render.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|insert_text": [
        "Inserts `text` at the caret position (or replaces the selection) in `(dom_id, node_id)` after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_dropped_file": [
        "Returns the path of a file dropped in the current frame (one-shot), or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_clipboard_content": [
        "Sets custom clipboard content written when `FocusEventFilter::Copy` or `FocusEventFilter::Cut` completes.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_undo_operation": [
        "Returns the pending `UndoableOperation` that would be undone on `node_id`, or `None`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|inspect_backspace": [
        "Returns the range and text that pressing Backspace would remove in `target`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_children_count": [
        "Returns the number of direct children of `(dom_id, node_id)`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|take_native_screenshot_bytes": [
        "Captures a native OS screenshot and returns its PNG bytes.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_drag_data": [
        "Attaches `data` under `mime_type` to the active drag operation (call from `DragStart`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|request_biometric_auth": [
        "Shows an asynchronous OS biometric prompt configured by `prompt`; read the result later via `CallbackInfo::get_biometric_result`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_loaded_fonts": [
        "Returns metadata for all fonts currently loaded in the layout cache (including resolved fallbacks), matching `font_hash` on text glyph runs.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|switch_route": [
        "Navigates to `pattern` with `params` after the callback returns, updating browser history on web and triggering a DOM refresh.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|override_node_css_properties": [
        "Applies transient CSS property overrides on `(dom_id, node_id)` without re-cascading stylesheets (a property whose value is `Initial` clears a prior override).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|delete_node": [
        "Removes `(dom_id, node_id)` from the DOM after the callback returns while keeping sibling node IDs stable.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|move_cursor": [
        "Moves the text caret in `(dom_id, node_id)` to `cursor` after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|format_decimal": [
        "Formats `integer_part` scaled by `10^(-decimal_places)` with grouping and decimal separators for BCP 47 `locale`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|format_datetime": [
        "Formats `datetime` at `length` for BCP 47 `locale`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_hovered_files": [
        "Returns all file paths currently hovering over the window during a file drag.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|process_text_selection_click": [
        "Synthesizes a text selection click at `position` and `time_ms` for automated testing.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_animation_momentum": [
        "Sets the velocity in logical px/s for `node_id`'s presence/move spring animation after the callback returns.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_accessibility_value": [
        "Updates a node's accessibility value string in place without rebuilding the DOM.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_transient_window_zone": [
        "Returns the drop zone node ID where `<transient-window>` node `node` is currently docked, or `None` if undocked or closed.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_document_selection": [
        "Returns normalized logical byte spans covering the current text selection (empty when only a caret is present).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|play_haptic_request": [
        "Queues a haptic feedback `HapticRequest` with explicit intensity and duration (for continuous motors and strength-capable actuators).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|play_haptic": [
        "Queues a haptic feedback `pattern` on `target`, coalescing repeated identical requests per frame.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_physical_key": [
        "Returns the keyboard-layout-independent `PhysicalKey` currently pressed, or `None` (use `current_virtual_keycode` for character keys).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_hid_reports": [
        "Returns raw input reports from attached HID devices.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_now_playing": [
        "Publishes playback metadata (`NowPlayingInfo`) to the OS media controls when `AppConfig::expose_system_media_controls` is enabled.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_remote_selections": [
        "Replaces the rendered cursors and selections for remote `owner` in the focused editable node (no-op for `SelectionOwner::LOCAL`; set colors via `set_selection_owner_color`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|set_system_audio_takeover": [
        "Acquires (`true`) or releases (`false`) exclusive OS media playback audio focus; status changes arrive as `SystemAudioChange` events.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|query_pagination": [
        "Speculatively computes pagination bounds and break positions for `styled_dom` at `page_size` using the window's live caches without committing layout changes.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|spatial_navigation_search": [
        "Finds the next focusable candidate from `node_id` in `direction` within `options.container` without scrolling.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|request_notification_permission": [
        "Requests OS permission to post notifications; results arrive via `PermissionChanged` and `get_permission_status(Capability::Notifications)`.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_mode": [
        "Returns the app's configured light/dark preference (`None` follows system; see `get_resolved_mode` for the active window appearance).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|reset_editor_content": [
        "Clears an editing host's unsynced text buffer and undo history before replacing its DOM content via `Update::RefreshDom` (placing the caret at the end if `caret_at_end` is `true`).",
    ],
    "0.2.0|callbacks|CallbackInfo|function|text_image": [
        "Renders `text` in `style` into an RGBA8 `RawImage` using the current window's font cache, returning `None` if empty or invalid.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|paste_from_clipboard": [
        "Pastes system clipboard content into the currently focused node after dispatching `FocusEventFilter::Paste` callbacks.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_session_change": [
        "Returns the latest OS session state change (screen lock/unlock, sleep/wake), or `None` if none has occurred.",
    ],
    "0.2.0|callbacks|CallbackInfo|function|get_frame_timings": [
        "Returns frame presentation counts and layout/frame duration timings in microseconds.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_system_style_untracked": [
        "Returns `SystemStyle` without automatically adding `SystemStyleDependency::Everything` (pair with explicit `depends_on_system_style` calls).",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_safe_area_insets": [
        "Returns safe-area insets (system bars, notches, and on-screen keyboard) in logical pixels for layout positioning.",
    ],
    "0.2.0|callbacks|LayoutCallbackInfo|function|get_global_hotkey_status": [
        "Returns `hotkey`'s registration status and subscribes this layout callback to status updates.",
    ],
    "0.2.0|callbacks|TimerCallbackInfo|function|update_all_image_callbacks": [
        "Re-renders all image callbacks across all DOMs after this timer returns.",
    ],
    "0.2.0|callbacks|VirtualViewReturn|field|dom": [
        "Optional new `Dom` (`Some(dom)` replaces content; `None` keeps existing DOM and only updates scroll bounds).",
    ],
    "0.2.0|callbacks|CaretTweenInfo|class|CaretTweenInfo": [
        "Interpolation inputs for animated text caret movement: previous rect, target rect, and linear progress (`0.0..=1.0`).",
    ],
    "0.2.0|callbacks|ValidityState|function|has": [
        "Returns whether validation failed with `reason`.",
    ],
    "0.2.0|widgets|Button|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|MapWidget|function|dom": [
        "Builds the interactive map DOM with a `VirtualView` tile grid, mouse pan and pinch-zoom handlers, and a retained `MapTileCache`.",
        "Configure shared `HttpClient` or `ThreadPool` resources in `set_on_mount`.",
    ],
    "0.2.0|widgets|MapWidget|function|set_on_mount": [
        "Sets a callback invoked when the map mounts to customize its `MapSetup` (for example, to supply a shared `HttpClient` or `ThreadPool`).",
    ],
    "0.2.0|widgets|MapWidget|function|update_overlays": [
        "Replaces lines, polygons, and markers on a mounted map at `node` in place without rebuilding the parent DOM (`false` if `node` is not a map root).",
    ],
    "0.2.0|widgets|DropDown|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|ProgressBar|function|update_progress": [
        "Updates the progress percentage (clamped to `0.0..=100.0`) of the progress bar at `node_id` in place without rebuilding the parent DOM.",
        "Returns `false` if `node_id` is not a mounted `ProgressBar` root.",
    ],
    "0.2.0|widgets|Ribbon|function|set_theme": [
        "Pins the widget theme for the ribbon and its embedded controls (follows the app theme when unset).",
    ],
    "0.2.0|widgets|Titlebar|constructor|create": [
        "Creates a titlebar using compile-time platform defaults (use `Titlebar::from_system_style` for system-matched metrics).",
    ],
    "0.2.0|widgets|TextArea|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|Accordion|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|Spinner|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|DatePicker|constructor|create_week": [
        "Creates an ISO 8601 week picker (`YYYY-Www`) initialized to `year` and `week` (clamped to valid weeks in `year`).",
    ],
    "0.2.0|widgets|TimePicker|function|set_pm": [
        "Sets the AM/PM state (applies in 12-hour mode).",
    ],
    "0.2.0|widgets|RibbonTheme|field|content_bg": [
        "Background color of the tab-content band behind ribbon groups (defaults to `chrome_bg`).",
    ],
    "0.2.0|widgets|StatusBarZoom|function|set_range": [
        "Sets the zoom slider bounds `[min, max]` (`[10, 190]` in `office_2013`); values outside the range clamp at the thumb ends.",
    ],
    "0.2.0|widgets|StatusBarTheme|constructor|office_2010": [
        "Returns the default Office 2010 silver palette for the flat theme status bar.",
    ],
    "0.2.0|widgets|Backstage|function|set_theme": [
        "Pins the widget theme for the backstage view (follows the app theme when unset).",
    ],
    "0.2.0|widgets|VideoSetup|class|VideoSetup": [
        "Resource configuration passed to `VideoWidget::set_on_mount` (by default each widget creates its own HTTP connection and decode thread).",
    ],
    "0.2.0|widgets|DateTimeLocalPicker|function|with_24h": [
        "Configures 24-hour (`true`) or 12-hour AM/PM (`false`) time display without altering the underlying 24-hour value.",
    ],
    "0.2.0|widgets|AddressBar|function|set_icon": [
        "Sets the leading Material icon name shown in the breadcrumb bar (empty hides the icon; see `icon`).",
    ],
    "0.2.0|widgets|InfoBar|function|dom": [
        "Builds the info bar DOM styled for the configured or active app theme.",
    ],
    "0.2.0|widgets|Timeline|function|dom": [
        "Builds the timeline DOM styled for the configured or active app theme.",
    ],
    "0.2.0|widgets|WizardComponentsPage|function|toggle": [
        "Checks or unchecks component `index`, propagating selection to child parts and ancestor groups (required components remain checked).",
    ],
    "0.2.0|widgets|RichTextEditor|function|dom": [
        "Builds the rich text editor DOM with toolbar and editable document host.",
    ],
    "0.2.0|widgets|RichTextEditorState|function|replace_doc": [
        "Replaces the live editor's document as a single undoable step and returns `Update::RefreshDom`.",
    ],
    "0.2.0|widgets|CloseGuard|function|set_dirty_check": [
        "Sets a callback evaluated on window close to check dynamically whether unsaved changes exist (takes precedence over `set_dirty`).",
    ],
    "0.2.0|widgets|Chart|function|set_y_range": [
        "Fixes the Y axis range to `[min, max]` (rounded to clean ticks) across data updates.",
    ],
    "0.2.0|widgets|DataTable|function|start_query": [
        "Starts asynchronous sorting and filtering against `self.view` and delivers the result as an `OrderReady` event.",
    ],
    "0.2.0|widgets|IconGridItem|function|set_name": [
        "Sets an explicit accessible name when the visible label alone is insufficient (for example, `\"Holiday.jpg, photo, 3 MB\"`).",
    ],
    "0.2.0|widgets|TerminalModes|function|encode_key": [
        "Encodes a non-text key press with `modifiers` into terminal escape bytes (returns empty for printable keys or OS/command shortcuts).",
    ],
    "0.2.0|widgets|RichFont|function|style_attr": [
        "Formats this font's CSS declarations for an HTML `style` attribute in points (empty for the editor default).",
    ],
    "0.2.0|widgets|FileInput|function|set_paths": [
        "Sets the selected file paths for a multi-file input (the first entry updates `path`).",
    ],
    "0.2.0|widgets|DropDown|function|add_optgroup": [
        "Appends a non-selectable `<optgroup>` heading `label` followed by `options` without shifting option indexes.",
    ],
    "0.2.0|widgets|TextInput|function|set_text_in": [
        "Replaces the live text of the input hosted at `container` from a callback, overwriting user input.",
    ],
    "0.2.0|widgets|ProgressBar|function|set_theme": [
        "Sets the widget theme.",
    ],
    "0.2.0|widgets|Ribbon|function|set_tabs_in_titlebar": [
        "Merges the ribbon tab strip into the window titlebar for `WindowDecorations::NoTitle` windows, keeping drag and double-click maximize areas.",
    ],
    "0.2.0|widgets|ScreenCaptureWidget|function|set_on_frame": [
        "Sets a callback invoked with each captured frame.",
    ],
    "0.2.0|widgets|VideoWidget|function|with_frames": [
        "Plays pre-decoded frames (`RefAny` wrapping `Vec<VideoFrame>`) instead of streaming from a source (falls back to test pattern on type mismatch).",
    ],
    "0.2.0|widgets|DatePicker|function|resolved_container_style": [
        "Returns the flat-theme container CSS properties for this date picker.",
    ],
    "0.2.0|widgets|RibbonStyle|constructor|from_theme_handed": [
        "Derives a `RibbonStyle` from `theme` with explicit `Handedness` for mobile group-list placement.",
    ],
    "0.2.0|widgets|RibbonTheme|constructor|from_system": [
        "Builds a `RibbonTheme` palette from `SystemStyle`, falling back to Word 2013 colors for metrics the platform does not report.",
    ],
    "0.2.0|widgets|StatusBarSegment|field|marker": [
        "Optional `Dom::with_marker` identifier enabling live text updates via `StatusBar::update_segment_label` (ignored for interactive segments).",
    ],
    "0.2.0|widgets|BackstageTheme|constructor|from_system": [
        "Builds a `BackstageTheme` palette from `SystemStyle`, falling back to Office 2013 values for unreported platform colors.",
    ],
    "0.2.0|widgets|NodeGraph|function|dom": [
        "Builds the full `NodeGraph` DOM eagerly (prefer `dom_in_view` for large graphs with hundreds of nodes).",
    ],
    "0.2.0|widgets|AddressBar|function|set_available_width": [
        "Sets available width in pixels so leading breadcrumb segments fold into an overflow menu (`0` disables folding; see `available_width`).",
    ],
    "0.2.0|widgets|ToDoBar|function|dom": [
        "Builds the to-do bar DOM styled for the configured or active app theme.",
    ],
    "0.2.0|widgets|CellGrid|function|column_label": [
        "Converts a zero-based column index to its spreadsheet column label (`\"A\"`..`\"Z\"`, `\"AA\"`..`\"XFD\"`).",
    ],
    "0.2.0|widgets|RichTextEditor|function|page_doms": [
        "Builds editing host DOMs for pages `first_page..first_page + page_count` partitioned at block indices `page_starts`, sharing one editor state and undo history.",
    ],
    "0.2.0|widgets|DateRepeatPicker|function|dom": [
        "Builds the repeat-rule picker DOM styled for the configured or active app theme.",
    ],
    "0.2.0|widgets|Chart|function|summary": [
        "Returns a spoken accessibility summary describing the chart type, series, and value ranges.",
    ],
    "0.2.0|widgets|DataTableFilter|constructor|parse": [
        "Parses filter `text` for `column` according to `DataTableSortKind`, falling back to substring matching for invalid numeric or date syntax.",
    ],
    "0.2.0|widgets|MoneyLocale|constructor|from_sample": [
        "Infers decimal separator, grouping separator, and currency placement from a formatted sample of `1234567.89`.",
    ],
    "0.2.0|widgets|TerminalModes|function|encode_paste": [
        "Encodes pasted `text` for the terminal (wrapping in bracketed-paste sequences with `ESC` stripped when enabled, or translating newlines to CR).",
    ],
    "0.2.0|widgets|TabsInTitlebar|constructor|from_system_style": [
        "Computes titlebar tab-strip insets from `SystemStyle` window controls (`TitlebarMetrics`) and display safe areas.",
    ],
    "0.2.0|widgets|RibbonFileMenu|function|dom": [
        "Builds the ribbon file menu DOM inside a closed `<transient-window>` for `RibbonAppButton::with_menu`.",
    ],
    "0.2.0|widgets|TextInputState|function|compute_validity": [
        "Evaluates HTML `email`/`url` type syntax and whole-string `pattern` constraints (ignoring empty values and password masking).",
    ],
    "0.2.0|widgets|ProgressBar|function|with_accessibility_name": [
        "Sets the accessible name for the progress bar.",
    ],
    "0.2.0|widgets|ListView|function|set_on_lazy_load_scroll": [
        "Sets a callback invoked when scrolling settles so the application can load rows entering `visible_row_range`.",
    ],
    "0.2.0|widgets|Titlebar|constructor|from_system_style_csd": [
        "Creates a full client-side-decorated titlebar from `SystemStyle` (window control buttons are rendered inside the DOM).",
    ],
    "0.2.0|widgets|CameraWidget|function|set_on_frame": [
        "Sets a callback invoked with each captured camera frame.",
    ],
    "0.2.0|widgets|ScreenCaptureWidget|function|add_consumer": [
        "Registers a frame consumer with its own output dimensions and callback (replacing any existing consumer with the same ID).",
    ],
    "0.2.0|widgets|VideoWidget|function|set_on_frame": [
        "Sets a callback invoked with each decoded video frame.",
    ],
    "0.2.0|widgets|MicrophoneWidget|function|set_on_frame": [
        "Sets a callback invoked with each captured audio chunk.",
    ],
    "0.2.0|widgets|RibbonStyle|constructor|office_2010": [
        "Returns the default Office 2010 flat-theme `RibbonStyle` (see `RibbonTheme::office_2010`).",
    ],
    "0.2.0|widgets|RibbonTheme|constructor|office_2010": [
        "Returns the default Office 2010 silver palette for the flat ribbon theme.",
    ],
    "0.2.0|widgets|StatusBar|function|update_segment_label": [
        "Updates the text of a marked `VirtualView` status bar segment at `node_id` in place without rebuilding the parent DOM (`false` if invalid).",
    ],
    "0.2.0|widgets|StatusBarSegment|function|with_marker": [
        "Assigns a unique marker string enabling live updates via `StatusBar::update_segment_label` (builder method for `marker`).",
    ],
    "0.2.0|widgets|BackstageTheme|constructor|office_2010": [
        "Returns the default Office 2010 palette for the flat backstage theme.",
    ],
    "0.2.0|widgets|NodeGraph|function|dom_in_view": [
        "Builds the `NodeGraph` DOM culled to nodes and connections within or near `view_size` (falls back to full `dom` if `view_size` is non-positive).",
    ],
    "0.2.0|widgets|FormData|function|get": [
        "Returns the first submitted value for field `name`, or `None` if absent.",
    ],
    "0.2.0|widgets|DetailsPane|function|dom": [
        "Builds the details pane DOM styled for the configured or active app theme.",
    ],
    "0.2.0|widgets|SummaryList|function|dom": [
        "Builds the summary list DOM styled for the configured or active app theme.",
    ],
    "0.2.0|widgets|CellGrid|function|dom": [
        "Builds the virtualized cell grid DOM, querying data and style callbacks once per visible cell.",
    ],
    "0.2.0|widgets|RichTextDoc|function|normalize": [
        "Normalizes document blocks, merges adjacent runs, enforces valid heading levels (`1..=6`), and clamps list nesting steps.",
    ],
    "0.2.0|widgets|RichTextEditor|function|page_doms_at": [
        "Builds paginated editing host DOMs split at byte positions `page_starts`, sharing one editor state and undo history across all pages.",
    ],
    "0.2.0|widgets|RichTextEditorState|function|sync": [
        "Flushes pending typed edits into `doc` (call before reading `doc` from external callbacks) and returns whether the document changed.",
    ],
    "0.2.0|widgets|DateRepeatRule|function|from_rrule": [
        "Parses an RFC 5545 `RRULE` string relative to `start`, returning `None` if empty or using unsupported recurrence rules.",
    ],
    "0.2.0|widgets|DataTableView|function|click_sort": [
        "Cycles sort order on `column` (ascending -> descending -> unsorted); when `add` is `true`, appends or updates `column` in a multi-column sort.",
    ],
    "0.2.0|widgets|DateRangePicker|function|dom": [
        "Builds the date-range picker DOM (presets, dual calendars, and summary line) styled for the active theme.",
    ],
    "0.2.0|widgets|Gauge|function|set_unit": [
        "Sets the unit suffix appended after the numeric value (for example `\"%\"` or `\" GB\"`).",
    ],
    "0.2.0|widgets|MoneyLocale|constructor|from_tag": [
        "Returns number formatting separators and currency placement for a BCP 47 tag (falling back to English if unknown; prefer `from_sample` for exact OS formatting).",
    ],
    "0.2.0|widgets|TabsInTitlebar|constructor|platform": [
        "Returns compile-time default titlebar tab-strip insets when no `SystemStyle` is available (use `from_system_style` when possible).",
    ],
    "0.2.0|widgets|TabContent|function|set_switch": [
        "Triggers a directional slide/fade transition when switching from tab `from` to `to` (pass the last switch consistently on rebuilds; `from == to` disables transition).",
    ],
    "0.2.0|widgets|MapWidget|function|latlon_at_px": [
        "Projects container pixel `px` to geographic `(lat, lon)` under `viewport` using Web Mercator inverse math (inverse of `px_at_latlon`).",
    ],
    "0.2.0|widgets|ColorInput|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|TextInputState|function|is_constrained": [
        "Returns whether this field enforces validation constraints (`email`, `url`, or a non-empty `pattern`).",
    ],
    "0.2.0|widgets|TabHeader|function|set_reveal": [
        "Connects this tab header to a shared `TabReveal` handle controlling panel open/close and pin behavior alongside `TabContent`.",
    ],
    "0.2.0|widgets|Ribbon|function|set_app_button": [
        "Sets the ribbon's left-side application button (such as \"File\").",
    ],
    "0.2.0|widgets|Ribbon|function|set_reveal": [
        "Connects this ribbon to a shared `TabReveal` handle controlling collapsible band reveal and reporting switches via `on_tab_click`.",
    ],
    "0.2.0|widgets|Titlebar|function|dom": [
        "Builds a title-only draggable titlebar DOM leaving native OS window buttons intact.",
    ],
    "0.2.0|widgets|CameraWidget|function|add_consumer": [
        "Registers a frame consumer sized independently from the preview (the camera captures at the smallest size covering all consumers; ID `0` and zero sizes are ignored).",
    ],
    "0.2.0|widgets|MicrophoneWidget|function|dom": [
        "Builds an invisible mount node that runs background microphone capture while present in the DOM.",
    ],
    "0.2.0|widgets|Badge|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|DatePicker|function|set_name": [
        "Sets the form submission field name used inside a `Form`.",
    ],
    "0.2.0|widgets|RibbonStyle|function|styled_combo_box": [
        "Creates a `ComboBox` styled to match this ribbon's inline picker fields at `width` px.",
    ],
    "0.2.0|widgets|ZombieFrame|class|ZombieFrame": [
        "Per-frame animation output (`translation`, `opacity`, optional `width`, and clip toggle) returned by native presence animation callbacks.",
    ],
    "0.2.0|widgets|StatusBar|function|set_theme": [
        "Pins the widget theme for the status bar (follows the app theme when unset).",
    ],
    "0.2.0|widgets|StatusBarStyle|constructor|office_2010": [
        "Returns the default Office 2010 flat-theme `StatusBarStyle` (see `StatusBarTheme::office_2010`).",
    ],
    "0.2.0|widgets|MapSetup|class|MapSetup": [
        "Resource configuration passed to `MapWidget::set_on_mount` (by default each tile request opens its own HTTP connection and thread).",
    ],
    "0.2.0|widgets|Dialog|function|close_from": [
        "Closes the enclosing `<dialog>` containing `node` with `return_value` without firing `cancel` (returns `false` if `node` is not inside a dialog).",
    ],
    "0.2.0|widgets|FormData|function|get_all": [
        "Returns all submitted values for field `name` in document order.",
    ],
    "0.2.0|widgets|MapTheme|function|credit": [
        "Returns the map license attribution string required for `window_theme` (empty for custom or authored themes).",
    ],
    "0.2.0|widgets|ReadingPane|function|dom": [
        "Builds the reading pane DOM styled for the configured or active app theme.",
    ],
    "0.2.0|widgets|ListSelection|function|step": [
        "Moves row focus by `delta` across `0..count` rows (`extend` extends selection; `keep` moves focus without replacing selection).",
    ],
    "0.2.0|widgets|RichTextHistory|function|record": [
        "Records an undo snapshot `before` for an edit, coalescing consecutive edits with the same `group` and clearing the redo stack.",
    ],
    "0.2.0|widgets|RichTextEditorState|function|get_selection": [
        "Returns the editor's active text selection spans (empty for a caret), suitable for toolbar commands such as `set_link_on`.",
    ],
    "0.2.0|widgets|DateRepeatRule|function|to_rrule": [
        "Formats this recurrence rule as an RFC 5545 `RRULE` value (empty if non-repeating).",
    ],
    "0.2.0|widgets|DataTableView|function|invalidate_order": [
        "Marks cached sort/filter row indices stale after underlying rows change so they are recomputed on the next build or `DataTable::start_query`.",
    ],
    "0.2.0|widgets|DateRangePicker|function|set_on_event": [
        "Sets the event callback receiving user changes (`event.view` holds the updated view).",
    ],
    "0.2.0|widgets|Gauge|function|shown_value": [
        "Returns the formatted display string combining the current value and its unit.",
    ],
    "0.2.0|widgets|ReferencePicker|function|dom": [
        "Builds the reference-picker combobox DOM styled for the active theme.",
    ],
    "0.2.0|widgets|TerminalView|function|dom": [
        "Builds the terminal view DOM filling its positioned container (`VirtualView` renders rows from the data source).",
    ],
    "0.2.0|widgets|TabsInTitlebar|constructor|button_row": [
        "Returns titlebar insets for a 28px pill-tab row placed directly in the window titlebar.",
    ],
    "0.2.0|widgets|MapTileLayer|function|with_theme": [
        "Selects a `MapTheme` and appends its required light/dark license attributions to the layer credit.",
    ],
    "0.2.0|widgets|MapWidget|function|with_pitch": [
        "Sets the map camera tilt in degrees (`0` is top-down, clamped to `MAX_PITCH_DEG`).",
    ],
    "0.2.0|widgets|MapWidget|function|px_at_latlon": [
        "Projects geographic `coord` to container pixel coordinates under `viewport` (inverse of `latlon_at_px`).",
    ],
    "0.2.0|widgets|TextInput|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|ProgressBar|function|dom": [
        "Builds a `VirtualView`-backed progress bar DOM supporting in-place progress updates via `update_progress`.",
    ],
    "0.2.0|widgets|Frame|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|Ribbon|function|dom_desktop": [
        "Builds the desktop ribbon DOM (tab strip and content band) without mobile nodes; pair with `dom_mobile` and `LayoutCallbackInfo::viewport_bigger_than`.",
    ],
    "0.2.0|widgets|Ribbon|function|set_tab_style": [
        "Sets the visual shape of the ribbon tabs (`Auto`, Aurora, square tabs, or `Pills`).",
    ],
    "0.2.0|widgets|Titlebar|function|dom_with_buttons": [
        "Builds a full client-side-decorated titlebar DOM with interactive close, minimize, and maximize buttons.",
    ],
    "0.2.0|widgets|VideoWidget|function|set_on_mount": [
        "Sets a callback invoked when mounted to customize its `VideoSetup` (for example, to supply a shared `HttpClient` or `ThreadPool`).",
    ],
    "0.2.0|widgets|Divider|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|Slider|function|with_accessibility_name": [
        "Sets the accessible name for the slider.",
    ],
    "0.2.0|widgets|Alert|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|Breadcrumb|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|DatePicker|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|TimePicker|function|set_24h": [
        "Switches between 24-hour and 12-hour AM/PM display, clamping hours into range.",
    ],
    "0.2.0|widgets|QuickAccessTheme|constructor|from_system": [
        "Builds a `QuickAccessTheme` palette from `SystemStyle`, checking titlebar colors first and falling back to Office 2013 values.",
    ],
    "0.2.0|widgets|BackstageStyle|constructor|office_2010": [
        "Returns the default Office 2010 flat-theme `BackstageStyle` (see `BackstageTheme::office_2010`).",
    ],
    "0.2.0|widgets|MapSetup|function|with_disk_cache": [
        "Caches downloaded map tiles in `dir` up to `max_bytes` (`0` uses 256 MB).",
    ],
    "0.2.0|widgets|Dialog|function|request_close_from": [
        "Fires `cancel` on the enclosing `<dialog>` containing `node`, closing it with `return_value` unless `prevent_default` was called.",
    ],
    "0.2.0|widgets|TileCapacity|function|label": [
        "Returns a formatted capacity label (for example `\"324 GB free of 456 GB\"`).",
    ],
    "0.2.0|widgets|WizardLayout|function|dom": [
        "Builds the wizard layout DOM styled for the configured or active app theme.",
    ],
    "0.2.0|widgets|LoginDialog|function|set_remember": [
        "Configures the optional \"Remember me\" checkbox label (empty hides it) and initial checked state.",
    ],
    "0.2.0|widgets|MessageBox|function|set_destructive_button": [
        "Styles button `index` as destructive and assigns assistive `warning` description text (defaults to `\"This cannot be undone.\"` if empty).",
    ],
    "0.2.0|widgets|RichTextEditorState|function|set_link_on": [
        "Applies link `url` to `spans` (or inserts a linked URL at the caret if `spans` is empty; empty `url` removes links) and returns `Update::RefreshDom` on change.",
    ],
    "0.2.0|widgets|Chart|function|dom": [
        "Builds the chart DOM (title, axes, plot, legend, and optional accessible data table) styled for the active theme.",
    ],
    "0.2.0|widgets|DateRangePickerView|constructor|with_range": [
        "Creates a `DateRangePickerView` preselected to `range` with visible calendar months scrolled to display it.",
    ],
    "0.2.0|widgets|TerminalPalette|constructor|flora_ink": [
        "Returns Flora's ink terminal palette with ANSI colors matched to Flora accents.",
    ],
    "0.2.0|widgets|TerminalView|function|set_data_source": [
        "Sets the render callback supplying cell content for the visible terminal grid dimensions.",
    ],
    "0.2.0|widgets|TabsInTitlebar|function|traffic_light_position": [
        "Computes `MacWindowOptions::traffic_light_position` centered vertically on a tab row of `row_height` (unused outside macOS).",
    ],
    "0.2.0|widgets|Button|constructor|create_submit": [
        "Creates a primary submit button (`type=submit`) for submitting an enclosing `Form`.",
    ],
    "0.2.0|widgets|MapWidget|class|MapWidget": [
        "Interactive slippy map widget rendering vector map tiles onto a `VirtualView` canvas with pan and zoom support.",
    ],
    "0.2.0|widgets|MapWidget|function|update_camera": [
        "Moves the mounted map at `node` to `viewport` in place, clamping zoom/tilt/bearing without rebuilding the parent DOM (`false` if invalid).",
    ],
    "0.2.0|widgets|DropDown|function|set_selected": [
        "Sets the selected option index (`0`-based; out-of-range indices display an empty selection).",
    ],
    "0.2.0|widgets|TextInput|function|set_name": [
        "Sets the form submission field name used inside a `Form`.",
    ],
    "0.2.0|widgets|ProgressBar|function|render_bar": [
        "Renders the inner progress bar DOM subtree (use `dom()` for normal usage supporting `update_progress`).",
    ],
    "0.2.0|widgets|ListView|function|set_selected_row": [
        "Sets the selected row index that holds the list's single Tab stop (defaults to the first row when `None` or out of range).",
    ],
    "0.2.0|widgets|Ribbon|function|dom_mobile": [
        "Builds the compact touch ribbon DOM showing one group at a time; pair with `dom_desktop` and `LayoutCallbackInfo::viewport_bigger_than`.",
    ],
    "0.2.0|widgets|VideoWidget|function|dom": [
        "Builds the video widget DOM rendering either `with_frames` or decoded `config.source` frames.",
    ],
    "0.2.0|widgets|VideoWidget|function|set_on_status": [
        "Sets a callback invoked on `VideoStatus` changes (loading, playback position, end of stream, or error).",
    ],
    "0.2.0|widgets|Card|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|Slider|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|Chip|function|set_theme": [
        "Sets the widget theme (uses the default UI theme when unset).",
    ],
    "0.2.0|widgets|RibbonStyle|constructor|from_theme": [
        "Derives a `RibbonStyle` from `theme` so individual `*_style` fields can be customized.",
    ],
    "0.2.0|widgets|StatusBarTheme|constructor|from_system": [
        "Builds a `StatusBarTheme` palette from `SystemStyle` accent colors, falling back to Office 2013 values where unreported.",
    ],
    "0.2.0|widgets|MapSetup|function|with_seed_tile": [
        "Bundles an offline fallback tile for `tile` used immediately before network fetches complete.",
    ],
    "0.2.0|widgets|Dialog|function|set_open": [
        "Sets whether the dialog is open (`open` attribute; re-triggers open on `false` -> `true` transitions).",
    ],
    "0.2.0|widgets|AddressBar|function|dom": [
        "Builds the address bar DOM styled for the configured or active app theme.",
    ],
    "0.2.0|widgets|MessageBox|function|set_steps": [
        "Sets an optional numbered list of action steps shown and announced to assistive technologies.",
    ],
    "0.2.0|widgets|ListSelection|function|extend_in": [
        "Extends selection across a keyed list in `order` from the anchor item to `key` (keeping the anchor unchanged).",
    ],
    "0.2.0|widgets|ListSelection|function|key_of": [
        "Computes the process-stable `u64` selection key for item name `name` (not stable across processes).",
    ],
    "0.2.0|widgets|RichTextEditorState|function|set_doc": [
        "Replaces the editor document and resets undo history (for a live editor callback, use `replace_doc` or `CallbackInfo::reset_editor_content`).",
    ],
    "0.2.0|widgets|RichTextEditorState|function|current_font": [
        "Returns the active font at the caret (from pending typing style or preceding run; empty family or `0` size indicates editor default).",
    ],
    "0.2.0|widgets|DataTable|function|dom": [
        "Builds the virtualized data table DOM, querying row/cell callbacks once per visible row.",
    ],
    "0.2.0|widgets|CodeView|function|dom": [
        "Builds the virtualized code view DOM, querying line callbacks once per visible line.",
    ],
    "0.2.0|widgets|Gauge|function|dom": [
        "Builds the gauge DOM (dial, ring, or bar) styled for the active theme.",
    ],
    "0.2.0|widgets|LevelMeter|function|update_level": [
        "Updates a mounted `LevelMeter` at `node` to `level` percent in place without rebuilding the parent DOM (`false` if invalid).",
    ],
    "0.2.0|widgets|SeekBar|function|update_position": [
        "Updates a mounted `SeekBar` at `node` to `position_s` seconds in place (skipped while dragging; `false` if invalid).",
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

    # 4. clippy::doc_markdown: an identifier outside backticks fails the CI's clippy job once the text is in the Rust sources
    words = clippy_doc_markdown_words(text)
    if words:
        warnings.append("identifier outside backticks (clippy::doc_markdown): " + ", ".join(words[:6]))

    return warnings


# ---- the documentation lints of the CI's clippy job: a quick pre-check, clippy is the authority ------------------------------

CLIPPY_FEATURES = "azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater"
CLIPPY_COMMANDS = [
    "cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets -- -D warnings",
    f"cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets --features {CLIPPY_FEATURES} -- -D warnings",
]
# clippy 1.91's own `doc-valid-idents` (clippy_config/src/conf.rs, DEFAULT_DOC_VALID_IDENTS); the repo's clippy.toml extends it
CLIPPY_DEFAULT_VALID_IDENTS = {
    "KiB", "MiB", "GiB", "TiB", "PiB", "EiB", "MHz", "GHz", "THz", "AccessKit", "CoAP", "CoreFoundation", "CoreGraphics",
    "CoreText", "DevOps", "Direct2D", "Direct3D", "DirectWrite", "DirectX", "ECMAScript", "GPLv2", "GPLv3", "GitHub", "GitLab",
    "IPv4", "IPv6", "InfiniBand", "RoCE", "ClojureScript", "CoffeeScript", "JavaScript", "PostScript", "PureScript",
    "TypeScript", "PowerPC", "WebAssembly", "NaN", "NaNs", "OAuth", "GraphQL", "OCaml", "OpenAL", "OpenDNS", "OpenGL", "OpenMP",
    "OpenSSH", "OpenSSL", "OpenStreetMap", "OpenTelemetry", "OpenType", "WebGL", "WebGL2", "WebGPU", "WebRTC", "WebSocket",
    "WebTransport", "WebP", "OpenExr", "YCbCr", "sRGB", "TensorFlow", "TrueType", "iOS", "macOS", "FreeBSD", "NetBSD",
    "OpenBSD", "NixOS", "TeX", "LaTeX", "BibTeX", "BibLaTeX", "MinGW", "CamelCase",
}
CLIPPY_FIRST_PARAGRAPH_MAX = 200


def clippy_valid_idents() -> set[str]:
    """clippy's default `doc-valid-idents` plus the ones of the repo's clippy.toml."""
    idents = set(CLIPPY_DEFAULT_VALID_IDENTS)
    conf = REPO_ROOT / "clippy.toml"
    if conf.is_file():
        text = re.sub(r"(?m)#.*$", "", conf.read_text(encoding="utf-8"))
        m = re.search(r"doc-valid-idents\s*=\s*\[(.*?)\]", text, re.S)
        if m:
            idents |= set(re.findall(r'"([^"]+)"', m.group(1))) - {".."}
    return idents


def _is_camel_case(word: str) -> bool:
    """clippy's `is_camel_case` (doc/markdown.rs): two capitals, a lower-case letter, no plural `s`."""
    if word[:1].isascii() and (word[:1].isdigit() or word[:1].islower()):
        return False
    stem = word[:-1] if word.endswith("s") else word
    if word.endswith("es") and word[:-2].isascii() and word[:-2].isupper() and word[:-2][-1:] in ("S", "X"):
        stem = word[:-2]
    elif word.endswith("ified") and word[:-5].isascii() and word[:-5].isupper():
        stem = word[:-5]
    return (
        stem.isalnum()
        and sum(1 for c in stem if c.isupper()) > 1
        and any(c.islower() for c in stem)
    )


def clippy_doc_markdown_words(text: str, valid: set[str] | None = None) -> list[str]:
    """The words clippy::doc_markdown would ask backticks for (snake_case, `::` paths, CamelCase, `name()`), outside code spans,
    fenced code, link targets and quoted lines. A port of clippy_lints/src/doc/markdown.rs (1.91), not of its Markdown parser."""
    if valid is None:
        valid = clippy_valid_idents()
    text = re.sub(r"(?s)```.*?```|~~~.*?~~~", " ", text)
    text = "\n".join(line for line in text.split("\n") if not line.lstrip().startswith(">"))
    text = re.sub(r"`[^`]*`", " ", text)
    text = re.sub(r"\]\([^)]*\)", " ", text)
    text = re.sub(r"<[A-Za-z/][^>\n]*>", " ", text)

    def keep(c: str) -> bool:
        return c.isalnum() or c == ":"

    found: list[str] = []
    for orig in re.split(r"[\s']+", text):
        end = len(orig)
        while end > 0 and not keep(orig[end - 1]):
            end -= 1
        word = orig[:end]
        if orig[end : end + 2] == "()":
            word = orig[: end + 2]
        start = 0
        while start < len(word) and not keep(word[start]):
            start += 1
        word = word[start:]
        if word.startswith(":") and not word.startswith("::"):
            word = word.lstrip(":")
        if word.endswith(":") and not word.endswith("::"):
            word = word.rstrip(":")
        if not word or word in valid or set(word) == {":"}:
            continue
        if re.match(r"^[A-Za-z][A-Za-z0-9+.-]*://", word):
            continue
        has_underscore = word != "_" and "\\_" not in word and "_" in word
        if has_underscore and "-" in word:
            continue
        if has_underscore or "::" in word or _is_camel_case(word) or word.endswith("()"):
            found.append(word)
    return found


def first_paragraph_len(lines: list[str]) -> int:
    """The length clippy::too_long_first_doc_paragraph measures: the first paragraph, up to the first empty doc line."""
    para: list[str] = []
    for line in lines:
        if not line.strip():
            break
        para.append(line)
    return len("\n".join(para))


def check_doc_lints(lines: list[str], module_level: bool) -> list[str]:
    """The documentation lints of one doc comment (the lines without their `/// `): identifiers outside backticks and, for
    an item of a module (not a method) in a crate that enforces it (css, core), a first paragraph over 200 characters."""
    problems: list[str] = []
    words = clippy_doc_markdown_words("\n".join(lines))
    if words:
        problems.append("clippy::doc_markdown: " + ", ".join(words[:8]))
    n = first_paragraph_len(lines)
    if module_level and n > CLIPPY_FIRST_PARAGRAPH_MAX:
        problems.append(
            f"clippy::too_long_first_doc_paragraph: the first paragraph is {n} characters (limit {CLIPPY_FIRST_PARAGRAPH_MAX}): "
            "a one-sentence summary, an empty doc line, the rest"
        )
    return problems


def print_clippy_reminder() -> None:
    print("\nThe documentation lints are enforced by the CI's clippy job: after this, on a runner or the Linux box (not on the 8 GB Mac):")
    for c in CLIPPY_COMMANDS:
        print("  " + c)
    print("then `azul-doc autofix` (+ explain, patch safe, patch, normalize): api.json must not change.")


def run_clippy_commands() -> int:
    """`--clippy`: run the two clippy commands (heavy: for a runner or the Linux box)."""
    rc = 0
    for c in CLIPPY_COMMANDS:
        print("$ " + c)
        rc |= subprocess.run(c, shell=True, cwd=REPO_ROOT).returncode
    return rc


def cmd_lint(run_clippy: bool = False) -> int:
    """The documentation lints on every REWORDINGS entry (a pre-check of clippy), then the clippy commands (run with --clippy)."""
    valid = clippy_valid_idents()
    bad = 0
    for key, lines in REWORDINGS.items():
        words = clippy_doc_markdown_words("\n".join(lines), valid)
        if words:
            bad += 1
            print(f"  {key}: identifier outside backticks (clippy::doc_markdown): {', '.join(words[:6])}")
    print(f"lint: {len(REWORDINGS)} rewordings, {bad} with an identifier outside backticks")
    print_clippy_reminder()
    rc = 1 if bad else 0
    if run_clippy:
        rc |= run_clippy_commands()
    return rc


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
        # Also check desktop counterpart for azul_dll::unified::* modules (unified/*.rs holds wasm stubs)
        if parts[:2] == ["azul_dll", "unified"] and len(parts) >= 3:
            extra_base = REPO_ROOT / "dll" / "src" / "desktop" / "extra" / "/".join(parts[2:])
            for cand in (extra_base.with_suffix(".rs"), extra_base / "mod.rs"):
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
    # Track #[cfg(test)] modules/items so we never touch test code
    in_cfg_test = False
    cfg_test_pending = False
    cfg_test_depth = 0
    brace_depth = 0

    def update_cfg_test(line_str: str, opens: int, closes: int) -> None:
        nonlocal in_cfg_test, cfg_test_pending, cfg_test_depth, brace_depth
        stripped = line_str.strip()
        if not in_cfg_test and stripped.startswith("#[cfg(test)]"):
            cfg_test_pending = True
        if cfg_test_pending and opens > 0:
            in_cfg_test = True
            cfg_test_depth = brace_depth + 1
            cfg_test_pending = False

    if impl_class is None:
        for i, line in enumerate(lines):
            code_part = re.sub(r"//.*", "", line)
            code_part = re.sub(r'"(?:\\.|[^"\\])*"', '""', code_part)
            opens = code_part.count("{")
            closes = code_part.count("}")
            update_cfg_test(line, opens, closes)
            if not in_cfg_test and line.startswith("pub") and fn_re.match(line):
                if not (avoid_lines and i in avoid_lines):
                    matches.append(i)
            brace_depth += opens - closes
            if in_cfg_test and brace_depth < cfg_test_depth:
                in_cfg_test = False
        return matches

    # Track brace depth for inherent impl blocks of `impl_class`
    in_target_impl = False
    impl_depth = 0
    pending_impl = False

    for i, line in enumerate(lines):
        # Strip line comments and string literals crudely for brace counting
        code_part = re.sub(r"//.*", "", line)
        code_part = re.sub(r'"(?:\\.|[^"\\])*"', '""', code_part)
        opens = code_part.count("{")
        closes = code_part.count("}")

        update_cfg_test(line, opens, closes)

        if not in_cfg_test and not in_target_impl and impl_re and impl_re.match(line):
            pending_impl = True

        if not in_cfg_test and pending_impl and opens > 0:
            in_target_impl = True
            impl_depth = brace_depth + 1
            pending_impl = False

        if not in_cfg_test and in_target_impl and brace_depth == impl_depth and fn_re.match(line):
            if not (avoid_lines and i in avoid_lines):
                matches.append(i)

        brace_depth += opens - closes
        if in_target_impl and brace_depth < impl_depth:
            in_target_impl = False
        if in_cfg_test and brace_depth < cfg_test_depth:
            in_cfg_test = False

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
            if attr_bracket_balance >= 0:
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


def cmd_apply_source(write: bool = False, keys_filter: set[str] | None = None, run_clippy: bool = False) -> int:
    """
    Locate matching Rust function definitions via external + fn_body and replace ONLY
    their `///` doc comment lines with REWORDINGS entries.
    Asserts that every removed/inserted line is strictly a `///` comment line.
    Runs as dry-run unless `write=True`. Ends with the documentation lints of the CI's clippy job on the text it wrote
    (a pre-check) and the clippy commands to run (`run_clippy`: it runs them).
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
    doc_lint_problems: list[str] = []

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
            if not hits:
                continue
            first = entry.current_doc[0] if entry.current_doc else ""
            best_with_doc = None
            for h in hits:
                ds, de = find_doc_span_above_fn(lines, h)
                if ds < de:
                    block = "\n".join(lines[ds:de])
                    if first and first in block:
                        best_with_doc = h
                        break
                    if best_with_doc is None:
                        best_with_doc = h
            if best_with_doc is not None:
                found = (cand, best_with_doc)
                break

        if not found:
            unmatched.append(f"{key} (mod={mod_path}, class={impl_class}, fn={rust_fn_name})")
            continue

        fpath, fn_idx = found
        lines = fpath.read_text(encoding="utf-8").splitlines()
        doc_start, doc_end = find_doc_span_above_fn(lines, fn_idx)
        # Prefer only replacing functions that actually carry existing `///` doc comments in Rust source
        if doc_start == doc_end:
            unmatched.append(f"{key} (no existing /// block at {fpath.relative_to(REPO_ROOT)}:{fn_idx + 1})")
            continue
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
            # azul-layout allows too_long_first_doc_paragraph crate-wide (layout/src/lib.rs: the deferred docs pass); css and core do not
            first_paragraph_enforced = indent == "" and fpath.relative_to(REPO_ROOT).parts[0] in ("css", "core")
            for problem in check_doc_lints(new_doc, module_level=first_paragraph_enforced):
                doc_lint_problems.append(f"{key} ({fpath.relative_to(REPO_ROOT)}:{fn_line}): {problem}")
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
    # The documentation lints of the CI's clippy job: the text now in the sources must pass them (quick pre-check; clippy decides).
    for problem in doc_lint_problems:
        print(f"  doc lint: {problem}")
    print(f"doc lints (pre-check of clippy::doc_markdown, too_long_first_doc_paragraph): {len(doc_lint_problems)} problem(s)")
    print_clippy_reminder()
    if write and run_clippy:
        if run_clippy_commands() != 0:
            return 1
    return 0 if not unmatched and not doc_lint_problems else 1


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
      <button class="tab active" data-tab="processed">Processed (Rewritten)</button>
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
        choices=["all", "list", "apply", "verify", "build-editor", "apply-source", "lint"],
        help="Action to perform",
    )
    parser.add_argument("--fresh-copy", action="store_true", help="Re-copy api.json before processing")
    parser.add_argument("--write-real", action="store_true", help="Write directly to api.json (with apply)")
    parser.add_argument("--write", action="store_true", help="Modify Rust source files in apply-source")
    parser.add_argument(
        "--clippy",
        action="store_true",
        help="run the CI's clippy commands at the end of lint / apply-source --write (heavy: a runner or the Linux box, not the 8 GB Mac)",
    )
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
        return cmd_apply_source(write=args.write, run_clippy=args.clippy)
    if args.command == "lint":
        return cmd_lint(run_clippy=args.clippy)
    if args.command == "all":
        cmd_list(fresh_copy=True)
        rc = cmd_apply(fresh_copy=False, write_real=False)
        if rc != 0:
            return rc
        rc = cmd_verify(REWRITTEN_API_JSON)
        if rc != 0:
            return rc
        cmd_build_editor()
        print_clippy_reminder()
        return 0

    return 1


if __name__ == "__main__":
    raise SystemExit(main())
