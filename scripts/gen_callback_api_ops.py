#!/usr/bin/env python3
"""
gen_callback_api_ops.py: one e2e op per `CallbackInfo` method.

Every public method of `impl CallbackInfo` (layout/src/callbacks.rs) becomes an
op of the same name whose JSON fields are the method's parameter names, so a
scenario reads like the API it tests:

    {"op": "move_cursor_left", "target": "#editor", "extend_selection": true}
    {"op": "get_node_text_length", "target": "#editor"}
    {"op": "assert_response", "path": "result", "equals": 11}

The op runs inside the e2e step's own callback, through the same `CallbackInfo`
an app's callback gets, so a mutator goes down the real `CallbackChange` path.
Its answer is `{"method": "<name>", "result": <return value as JSON>}`.

How a JSON field becomes a Rust argument, and a return value becomes JSON, is
hand-written in layout/src/e2e/callback_api/mod.rs (traits `FromApiArg` and
`ToApiJson`). This script writes only the mechanical part, ops.rs: the op enum,
its docs, the dispatch, the string tables of the plain enums the methods take,
and the table of methods that have no op of their own and why.

Usage:  python3 scripts/gen_callback_api_ops.py           # writes ops.rs
        python3 scripts/gen_callback_api_ops.py --check   # fails if ops.rs is stale
"""

import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CALLBACKS_RS = os.path.join(ROOT, "layout/src/callbacks.rs")
OUT = os.path.join(ROOT, "layout/src/e2e/callback_api/ops.rs")
SOURCE_DIRS = [("core/src", "azul_core"), ("layout/src", "crate"), ("css/src", "azul_css")]

# Methods an existing op already drives (the op calls this very method, or the
# step loop does). They get no second op; the table at the end of ops.rs says
# which op to use.
REACHED_BY = {
    "set_accessibility_override": "set_system_accessibility",
    "get_drag_state": "get_drag_state",
    "get_drag_context": "get_drag_context",
    "commit_undo_snapshot": "commit_undo_snapshot",
    "undo_app_state": "undo_app_state",
    "redo_app_state": "redo_app_state",
    "add_image_to_cache": "add_image_to_cache",
    "remove_image_from_cache": "remove_image_from_cache",
    "add_timer": "add_timer",
    "remove_timer": "remove_timer",
    "change_node_css_properties": "set_node_css_override",
    "change_node_image": "set_node_image",
    "change_node_text": "set_node_text",
    "delete_node": "delete_node",
    "insert_child_node": "insert_node",
    "set_node_ids_and_classes": "set_node_classes",
    "set_focus": "focus_node",
    "get_display_features": "get_display_features",
    "get_mode": "get_mode",
    "set_mode": "set_mode",
    "get_theme": "get_theme",
    "set_theme": "set_theme",
    "perform_accessibility_action": "accessibility_action",
    "take_screenshot": "take_screenshot",
    "render_screenshot": "take_screenshot",
    "close_window": "close",
    "create_text_input": "text_input",
    "simulate_paste": "paste",
    "inject_native_gesture": "swipe / pinch / rotate / long_press",
    "modify_window_state": "resize / move / focus / blur / dpi_changed",
    "queue_window_state_sequence": "resize / move / focus / blur / dpi_changed",
    "get_global_hotkeys": "global_hotkey",
    "scroll_node_into_view": "scroll_into_view",
}

# Methods that cannot be an op, and why. Keep the reason short and concrete:
# it is shown to whoever looks for the op.
NO_OP = {
    "get_ctx": "returns the binding's RefAny handle, which JSON cannot carry",
    "get_gl_context": "returns a native GL context pointer",
    "execute_e2e_json": "runs a nested scenario; the runner itself is the test",
    "stop_e2e_json": "stops a nested scenario started by execute_e2e_json",
    "get_changes_ptr": "internal plumbing of the callback transaction",
    "take_changes": "internal plumbing of the callback transaction",
    "start_http_server": "binds a real TCP port on the test machine",
    "stop_http_server": "pairs with start_http_server",
    "create_window": "opens a second window; a scenario drives one window",
    "invoke_system_dialog": "shows a modal native dialog",
    "get_current_window_handle": "returns a native window handle",
    "get_system_time_fn": "returns a function pointer",
    "get_icu_localizer": "returns the localizer handle; use the format_* ops",
    "get_text_cache": "internal cache; use the get_* text ops",
    "get_renderer_resources": "internal store; use snapshot_resources",
    "get_image_cache_clone": "internal store; use snapshot_resources",
    "get_font_cache_clone": "internal store; use snapshot_resources",
    "get_layout_result": "internal layout result; use get_node_layout / get_all_nodes_layout",
    "get_gpu_cache": "internal GPU value cache; use snapshot_managers",
    "get_styled_dom_clone": "the whole styled DOM; use get_dom",
    "get_scroll_manager": "internal manager; use get_scroll_states / snapshot_managers",
    "get_gesture_drag_manager": "internal manager; use get_drag_context / snapshot_managers",
    "get_focus_manager": "internal manager; use get_focus_state / snapshot_managers",
    "get_undo_redo_manager": "internal manager; use can_undo / get_undo_text",
    "get_hover_manager": "internal manager; use get_hovered_nodes",
    "get_text_input_manager": "internal manager; use get_text_changeset",
    "get_file_drop_manager": "internal manager; use get_hovered_file / get_dropped_file",
    "get_gpu_state_manager": "internal manager; use snapshot_managers",
    "get_virtual_view_manager": "internal manager; use get_virtual_view_states",
    "get_hit_test_history": "the raw hit-test ring; use get_hit_test_frame",
    "query_pagination": "takes a StyledDom, which JSON cannot carry",
    "record_document_edit": "takes an engine edit record (DocumentChangeset)",
    "mark_document_edit_applied_with_inverse": "takes an engine edit record (DocumentOperation)",
    "change_node_image_mask": "takes an ImageMask, which JSON cannot carry",
    "set_material_light": "takes a MaterialLight; no JSON form yet",
    "set_app_light": "takes a Light; no JSON form yet",
    "text_image": "takes a TextRasterStyle; no JSON form yet",
    "measure_dom": "takes a Dom, which JSON cannot carry",
    "measure_dom_shrink_to_fit": "takes a Dom, which JSON cannot carry",
    "stop_thread": "takes a ThreadId, which only the engine mints",
    "remove_thread": "takes a ThreadId, which only the engine mints",
    "get_thread": "takes a ThreadId, which only the engine mints",
    "push_change": "internal plumbing of the callback transaction",
    "get_layout_window": "the engine's whole window state; use the get_* ops",
    "has_pending_relayout_change": "internal plumbing of the callback transaction",
    "retry_global_hotkey": "use the global_hotkey / global_hotkey_answer ops",
    "get_global_hotkey_status": "use the global_hotkey / global_hotkey_answer ops",
}

# Argument types no JSON form exists for: a method that takes one has no op.
UNSUPPORTED_ARG = {
    "RefAny", "Thread", "Timer", "StyledDom", "Dom", "E2eScriptHandle", "Json",
    "UpdateCheckCallback", "UpdateOptions", "WindowCreateOptions", "DocumentChangeset",
    "DocumentOperation", "ImageMask", "TextRasterStyle", "FakePageConfig", "CallbackChange",
    "MaterialLight", "Light", "FullWindowState", "FullWindowStateVec", "ThreadId",
    "GlobalHotkey", "SysDialogType", "E2eExecutionMode",
}

# Plain enums inside a container argument (a `Vec` of them), which the
# signature scan cannot see.
EXTRA_ENUMS = ["AccessibilityState"]

# Ops that would reach the user's own keychain or biometric sensor on a normal
# run. They refuse unless the run's keyring is the scripted stand-in.
STAND_IN_ONLY = re.compile(r"^(keyring_|request_biometric_auth$)")

CURSOR = '{byte, run?, affinity?: "leading"|"trailing"} or <byte>'

# What the prompt shows for a field of each argument type.
SHAPES = [
    (r"^(DomNodeId|NodeId|NodeHierarchyItemId)$", '"<selector>" or <node index>'),
    (r"^Option<(DomNodeId|NodeId)>$", '"<selector>", <node index> or null'),
    (r"^bool$", "true|false"),
    (r"^(u8|u16|u32|u64|usize|i16|i32|i64)$", "<integer>"),
    (r"^(f32|f64)$", '<number> (or "NaN", "inf", "-inf")'),
    (r"^(AzString|String|&str|impl Into<AzString>)$", '"<text>"'),
    (r"^LogicalPosition$", "{x, y}"),
    (r"^LogicalSize$", "{width, height}"),
    (r"^(LogicalRect|LayoutRect)$", "{x, y, width, height}"),
    (r"^OptionLogicalRect$", "{x, y, width, height} or null"),
    (r"^TextCursor$", CURSOR),
    # a cursor is spelled out wherever one appears: a model left to guess
    # wrote affinity "Leading" and "downstream"
    (r"^SelectionRange$", '{start: <cursor>, end: <cursor>}, a cursor being ' + CURSOR),
    (r"^Selection$", '<cursor> or {start: <cursor>, end: <cursor>}, a cursor being ' + CURSOR),
    (r"^SelectionVec$", '[<cursor> or {start, end}, ...], a cursor being ' + CURSOR),
    (r"^DocumentSelectionSpanVec$", '[{node: "<selector>" or <node index>, start_byte: <integer>, end_byte: <integer>}, ...]'),
    (r"^(SelectionId|TimerId|GamepadId)$", "<integer id>"),
    (r"^ColorU$", '"<css color>"'),
    (r"^CssProperty$", '"<property>: <value>"'),
    (r"^CssPropertyVec$", '"<property>: <value>; ..."'),
    (r"^Css$", '"<stylesheet>"'),
    (r"^CssPropertyType$", '"<css property name>"'),
    (r"^CssPath$", '"<css selector>"'),
    (r"^StringVec$", '["<text>", ...]'),
    (r"^StringPairVec$", '{"<key>": "<value>", ...}'),
    (r"^FluentArgKVVec$", '{"<name>": "<text>" or <number>, ...}'),
    (r"^FocusTarget$", '"next"|"previous"|"first"|"last"|"none"|"up"|"down"|"left"|"right" or a node'),
    (r"^SpatialNavigationSearchOptions$", "{candidates?: [<node>, ...], container?: <node>} or null"),
    (r"^TabIndex$", '"auto"|"none" or <integer>'),
    (r"^ImageRef$", '{width, height, color: "<css color>"} (a solid image)'),
    (r"^ShareRequest$", '{items: [{kind: "file"|"text"|"url", value, mime?, name?}, ...], title?, anchor?: {x, y, width, height}, open_with?}'),
    (r"^Menu$", '["<item label>", ...]'),
    (r"^ClipboardContent$", '"<plain text>" or {plain_text, html?, link?, files?}'),
    (r"^KeyringNamespace$", '"<service>"'),
    (r"^(KeyringPrompt)$", '"<reason>" or {reason, cancel_label?}'),
    (r"^BiometricPrompt$", '"<reason>" or {reason, cancel_label?, allow_device_credential?}'),
    (r"^HapticTarget$", '"system"|"pen" or {gamepad: <integer>}'),
    (r"^HapticRequest$", "{pattern, target?, intensity?, duration_ms?}"),
    (r"^Notification$", "{id, title, body?, payload?}"),
    (r"^ServiceConfig$", '{kind: "periodic"|"keepalive", every_minutes?, title?, text?, stop?, ended?}'),
    (r"^NowPlayingInfo$", "{state?, title?, artist?, album?, duration_ms?, position_ms?}"),
    (r"^SelectionOwner$", "<integer> or {high, low}"),
    (r"^IcuDate$", "{year, month, day}"),
    (r"^IcuTime$", "{hour, minute, second}"),
    (r"^IcuDateTime$", "{date: {year, month, day}, time: {hour, minute, second}}"),
    (r"^Vec<u8>$", '"<utf-8 text>" or [<byte>, ...]'),
    (r"^PendingTextEdit$", '{node: <node>, inserted_text, old_text?}'),
    (r"^AccessibilityStateVec$", '["<state>", ...]'),
]


def snake(camel):
    return re.sub(r"(?<!^)(?=[A-Z])", "_", camel).lower()


def camel(name):
    return "".join(p[:1].upper() + p[1:] for p in name.split("_") if p)


def last_segment(ty):
    ty = ty.strip()
    ty = re.sub(r"^&('a |'static )?(mut )?", "", ty)
    return ty.split("::")[-1]


def split_top(s, sep=","):
    out, depth, cur = [], 0, ""
    for ch in s:
        if ch in "<([":
            depth += 1
        elif ch in ">)]":
            depth -= 1
        if ch == sep and depth == 0:
            out.append(cur.strip())
            cur = ""
        else:
            cur += ch
    if cur.strip():
        out.append(cur.strip())
    return out


def impl_block(lines):
    start = next(i for i, l in enumerate(lines) if l.startswith("impl CallbackInfo {"))
    end = next(i for i in range(start + 1, len(lines)) if lines[i].startswith("}"))
    return start, end


def parse_methods():
    lines = open(CALLBACKS_RS).read().split("\n")
    start, end = impl_block(lines)
    methods, doc, attrs, i = [], [], [], start + 1
    while i < end:
        line = lines[i]
        stripped = line.strip()
        if line.startswith("    ///"):
            doc.append(line[7:].rstrip()[1:] if line[7:8] == " " else line[7:].rstrip())
            i += 1
            continue
        if line.startswith("    #["):
            attrs.append(stripped)
            i += 1
            continue
        m = re.match(r"    pub (?:const )?fn (\w+)", line)
        if m:
            sig, j = line, i
            while "{" not in lines[j] and not lines[j].rstrip().endswith(";"):
                j += 1
                sig += " " + lines[j].strip()
            sig = sig.split("{")[0].strip()
            methods.append(parse_signature(m.group(1), sig, doc, attrs))
            doc, attrs, i = [], [], j + 1
            continue
        if stripped and not stripped.startswith("//"):
            doc, attrs = [], []
        i += 1
    return methods


def parse_signature(name, sig, doc, attrs):
    generic = re.search(r"fn \w+<([^>]*)>\(", sig)
    open_paren = sig.index("(", sig.index(name))
    depth, close = 0, None
    for k in range(open_paren, len(sig)):
        if sig[k] == "(":
            depth += 1
        elif sig[k] == ")":
            depth -= 1
            if depth == 0:
                close = k
                break
    params = split_top(sig[open_paren + 1:close])
    ret = sig[close + 1:].strip()
    ret = ret[2:].strip() if ret.startswith("->") else "()"
    ret = re.split(r"\bwhere\b", ret)[0].strip()
    receiver = params[0] if params and "self" in params[0] else None
    args = []
    for p in params[1:] if receiver else []:
        pname, pty = p.split(":", 1)
        args.append((pname.strip(), pty.strip()))
    cfgs = [a for a in attrs if a.startswith("#[cfg(")]
    return {
        "name": name,
        "receiver": receiver,
        "args": args,
        "ret": ret,
        "doc": doc,
        "cfgs": cfgs,
        "generic": generic.group(1) if generic else None,
    }


def find_unit_enum(name):
    """`(module path, [variant, ...])` of a plain enum named `name`, or None."""
    pat = re.compile(r"^pub enum " + re.escape(name) + r"\s*\{", re.M)
    for rel, crate in SOURCE_DIRS:
        base = os.path.join(ROOT, rel)
        for dirpath, _, files in os.walk(base):
            for f in files:
                if not f.endswith(".rs"):
                    continue
                path = os.path.join(dirpath, f)
                src = open(path).read()
                m = pat.search(src)
                if not m:
                    continue
                body = src[m.end():src.index("\n}", m.end())]
                variants = []
                for raw in body.split("\n"):
                    t = raw.strip()
                    if not t or t.startswith("//") or t.startswith("#["):
                        continue
                    vm = re.match(r"^([A-Z]\w*)\s*(=\s*\d+\s*)?,?$", t)
                    if not vm:
                        return None
                    variants.append(vm.group(1))
                modpath = os.path.relpath(path, base)[:-3].replace(os.sep, "::")
                modpath = re.sub(r"(^|::)(lib|mod)$", "", modpath)
                return ("::".join(x for x in [crate, modpath] if x), variants)
    return None


def shape_of(ty):
    seg = last_segment(ty)
    for pat, shape in SHAPES:
        if re.match(pat, ty) or re.match(pat, seg):
            return shape
    return None


def classify(methods):
    ops, skipped, enums, missing = [], [], {}, []
    seen = set()
    for m in methods:
        name = m["name"]
        if m["receiver"] is None or name in seen:
            continue
        if any("not(feature = \"std\")" in c for c in m["cfgs"]):
            continue
        seen.add(name)
        if name in REACHED_BY:
            skipped.append((name, "driven by the `%s` op" % REACHED_BY[name]))
            continue
        if name in NO_OP:
            skipped.append((name, NO_OP[name]))
            continue
        if m["generic"]:
            skipped.append((name, "takes a callback, which JSON cannot carry"))
            continue
        bad = [t for _, t in m["args"] if last_segment(t) in UNSUPPORTED_ARG]
        if bad:
            skipped.append((name, "takes a %s, which JSON cannot carry" % last_segment(bad[0])))
            continue
        fields = []
        for pname, pty in m["args"]:
            seg = last_segment(pty)
            if seg in ("DomId",):
                fields.append(None)
                continue
            shape = shape_of(pty)
            if shape is None:
                found = find_unit_enum(seg)
                if found:
                    path, variants = found
                    cfgs = tuple(m["cfgs"])
                    prev = enums.get(seg)
                    if prev and prev[2] != cfgs:
                        cfgs = ()
                    enums[seg] = (path, variants, cfgs)
                    shape = "|".join('"%s"' % snake(v) for v in found[1])
            if shape is None:
                missing.append("%s(%s: %s)" % (name, pname, pty))
            fields.append((pname.lstrip("_"), pty, shape))
        ops.append(dict(m, fields=fields))
    for seg in EXTRA_ENUMS:
        path, variants = find_unit_enum(seg)
        enums[seg] = (path, variants, ())
    if missing:
        raise SystemExit(
            "gen_callback_api_ops: no JSON shape for these argument types; add each to SHAPES "
            "(and a FromApiArg impl in callback_api/mod.rs), or to UNSUPPORTED_ARG:\n  "
            + "\n  ".join(missing)
        )
    return ops, skipped, enums


def to_json_expr(ret):
    """The JSON of `out`, a value of type `ret`. An `Option` / `Result` is
    unwrapped here, where its inner type is concrete, so the inner value gets
    its own JSON form (or its Debug text) and `None` is `null`."""
    ret = ret.strip()
    seg = last_segment(ret)
    if ret.startswith("Option<"):
        return ("match &out { Some(v) => (&Out(v)).api_json(), "
                "None => serde_json::Value::Null }")
    if ret.startswith("Result<"):
        return ("match &out { Ok(v) => serde_json::json!({ \"ok\": (&Out(v)).api_json() }), "
                "Err(e) => serde_json::json!({ \"err\": (&Out(e)).api_json() }) }")
    if re.match(r"^Option[A-Z]", seg) and "<" not in seg:
        return ("match out.into_option() { Some(v) => (&Out(&v)).api_json(), "
                "None => serde_json::Value::Null }")
    return "(&Out(&out)).api_json()"


def doc_lines(doc):
    """The method's doc up to its first `# Section`, without trailing blank lines."""
    out = []
    for line in doc:
        if line.startswith("# "):
            break
        out.append(line)
    while out and not out[-1].strip():
        out.pop()
    return out


def render(ops, skipped, enums):
    w = []
    w.append("// @generated by scripts/gen_callback_api_ops.py from `impl CallbackInfo` in")
    w.append("// layout/src/callbacks.rs. Do not edit: change the method or the script.")
    w.append("")
    w.append("#![allow(clippy::all, clippy::pedantic, unused_variables, unused_mut)]")
    w.append("")
    w.append("use super::{arg, ArgCtx, Out, ViaApiJson, ViaDebug};")
    w.append("use crate::callbacks::CallbackInfo;")
    w.append("")
    w.append("/// One op per `CallbackInfo` method: the op name is the method name, its")
    w.append("/// fields are the method's parameters. See `callback_api/mod.rs` for how")
    w.append("/// JSON fields become arguments and return values become JSON.")
    w.append("#[derive(Debug, Clone, serde::Deserialize)]")
    w.append("#[serde(tag = \"op\", rename_all = \"snake_case\")]")
    w.append("pub enum CallbackApiOp {")
    for op in ops:
        for c in op["cfgs"]:
            w.append("    " + c)
        for line in doc_lines(op["doc"]):
            w.append(("    /// " + line).rstrip())
        fields = [f for f in op["fields"] if f]
        example = ", ".join('"%s": %s' % (f[0], f[2]) for f in fields)
        if op["doc"]:
            w.append("    ///")
        w.append("    /// JSON: `{\"op\": \"%s\"%s}`" % (op["name"], (", " + example) if example else ""))
        if not fields:
            w.append("    %s," % camel(op["name"]))
            continue
        w.append("    %s {" % camel(op["name"]))
        for fname, fty, _ in fields:
            optional = fty.startswith("Option<") or last_segment(fty).startswith("Option")
            if optional:
                w.append("        #[serde(default)]")
            w.append("        %s: serde_json::Value," % fname)
        w.append("    },")
    w.append("}")
    w.append("")
    w.append("impl CallbackApiOp {")
    w.append("    /// The method this op calls.")
    w.append("    #[must_use]")
    w.append("    pub const fn method(&self) -> &'static str {")
    w.append("        match self {")
    for op in ops:
        for c in op["cfgs"]:
            w.append("            " + c)
        pat = "Self::%s%s" % (camel(op["name"]), " { .. }" if any(op["fields"]) else "")
        w.append("            %s => \"%s\"," % (pat, op["name"]))
    w.append("        }")
    w.append("    }")
    w.append("")
    w.append("    /// The op's first node field, whose text a cursor in the answer counts in.")
    w.append("    #[must_use]")
    w.append("    pub const fn first_node(&self) -> Option<&serde_json::Value> {")
    w.append("        match self {")
    for op in ops:
        node = next((f for f in op["fields"] if f and last_segment(f[1]) in
                     ("DomNodeId", "NodeId", "NodeHierarchyItemId")), None)
        if not node:
            continue
        for c in op["cfgs"]:
            w.append("            " + c)
        w.append("            Self::%s { %s, .. } => Some(%s)," % (camel(op["name"]), node[0], node[0]))
    w.append("            _ => None,")
    w.append("        }")
    w.append("    }")
    w.append("")
    w.append("    /// Whether the op only works against the scripted stand-in keyring.")
    w.append("    #[must_use]")
    w.append("    pub const fn stand_in_only(&self) -> bool {")
    stand = [op for op in ops if STAND_IN_ONLY.match(op["name"])]
    if stand:
        w.append("        matches!(")
        w.append("            self,")
        pats = []
        for op in stand:
            pats.append("Self::%s%s" % (camel(op["name"]), " { .. }" if any(op["fields"]) else ""))
        w.append("            " + "\n                | ".join(pats))
        w.append("        )")
    else:
        w.append("        false")
    w.append("    }")
    w.append("}")
    w.append("")
    w.append("/// Calls the method `op` names on `info` and returns its answer as JSON.")
    w.append("pub(crate) fn dispatch(")
    w.append("    op: &CallbackApiOp,")
    w.append("    info: &mut CallbackInfo,")
    w.append("    dom: azul_core::dom::DomId,")
    w.append(") -> Result<serde_json::Value, String> {")
    w.append("    let name = op.method();")
    w.append("    match op {")
    for op in ops:
        for c in op["cfgs"]:
            w.append("        " + c)
        fields = [f for f in op["fields"] if f]
        if fields:
            w.append("        CallbackApiOp::%s { %s } => {" % (
                camel(op["name"]), ", ".join("%s: f_%s" % (f[0], f[0]) for f in fields)))
        else:
            w.append("        CallbackApiOp::%s => {" % camel(op["name"]))
        call_args = []
        k = 0
        for (pname, pty), f in zip(op["args"], op["fields"]):
            seg = last_segment(pty)
            if f is None:
                call_args.append("&dom" if pty.startswith("&") else "dom")
                continue
            fname = f[0]
            if pty == "&str":
                ty, use = "String", "&a%d" % k
            elif pty.startswith("impl Into<"):
                ty, use = "azul_css::AzString", "a%d" % k
            elif pty.startswith("&"):
                ty, use = None, "&a%d" % k
            else:
                ty, use = None, "a%d" % k
            annot = (": " + ty) if ty else ""
            w.append(
                "            let a%d%s = arg(f_%s, \"%s\", &ArgCtx { info: &*info, dom, op: name })?;"
                % (k, annot, fname, fname)
            )
            call_args.append(use)
            k += 1
        call = "info.%s(%s)" % (op["name"], ", ".join(call_args))
        if op["ret"] in ("()", ""):
            w.append("            %s;" % call)
            w.append("            Ok(serde_json::Value::Null)")
        else:
            w.append("            let out = %s;" % call)
            w.append("            Ok(%s)" % to_json_expr(op["ret"]))
        w.append("        }")
    w.append("    }")
    w.append("}")
    w.append("")
    w.append("// The plain enums the methods take, spelled in snake_case.")
    for seg in sorted(enums):
        path, variants, cfgs = enums[seg]
        for c in cfgs:
            w.append(c)
        w.append("super::string_enum_arg!(%s::%s {" % (path, seg))
        for v in variants:
            w.append("    %s => \"%s\"," % (v, snake(v)))
        w.append("});")
    w.append("")
    w.append("/// Every op name this build has (an op behind a cargo feature it lacks is absent).")
    w.append("pub const OP_NAMES: &[&str] = &[")
    for op in ops:
        for c in op["cfgs"]:
            w.append("    " + c)
        w.append("    \"%s\"," % op["name"])
    w.append("];")
    w.append("")
    w.append("/// The `CallbackInfo` methods with no op of their own, and why.")
    w.append("pub const NOT_AN_OP: &[(&str, &str)] = &[")
    for name, why in sorted(skipped):
        w.append("    (\"%s\", \"%s\")," % (name, why.replace('"', '\\"')))
    w.append("];")
    w.append("")
    return "\n".join(w)


def main():
    methods = parse_methods()
    ops, skipped, enums = classify(methods)
    text = render(ops, skipped, enums)
    if "--check" in sys.argv:
        current = open(OUT).read() if os.path.exists(OUT) else ""
        if current != text:
            sys.exit("gen_callback_api_ops: %s is stale; run scripts/gen_callback_api_ops.py" % OUT)
        return
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w") as f:
        f.write(text)
    print("%d ops, %d methods without an op, %d enums" % (len(ops), len(skipped), len(enums)))


if __name__ == "__main__":
    main()
