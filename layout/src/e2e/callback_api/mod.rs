//! One e2e op per `CallbackInfo` method.
//!
//! The ops themselves are generated (`ops.rs`, by `scripts/gen_callback_api_ops.py`):
//! the op name is the method name and its JSON fields are the method's parameter
//! names. This file holds the part that is not mechanical: how a JSON field
//! becomes a Rust argument ([`FromApiArg`]) and how a return value becomes JSON
//! ([`ToApiJson`]).
//!
//! A node is addressed the way the other node ops address one: a CSS selector
//! that matches exactly one node, or a node index, in the DOM the request's
//! `dom_id` names. A cursor is a byte offset into a run of the node's text.
//! A return value with no JSON form of its own comes back as its Rust `Debug`
//! text, which a scenario checks with `assert_response`'s `contains`.

mod ops;

use azul_core::{
    dom::{DomId, DomNodeId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    id::NodeId,
    selection::{CursorAffinity, GraphemeClusterId, Selection, SelectionRange, TextCursor},
    styled_dom::NodeHierarchyItemId,
};
use azul_css::AzString;
use serde_json::{json, Value};

use super::float_words::{f32_json, f64_json, float_from_json, FLOAT_EXPECTED};

pub use ops::{CallbackApiOp, NOT_AN_OP, OP_NAMES as CALLBACK_API_OPS};

use crate::callbacks::CallbackInfo;

/// What a JSON field is read against: the callback the op runs in, the DOM its
/// nodes live in, and the op's name for the error text.
pub(crate) struct ArgCtx<'a> {
    pub info: &'a CallbackInfo,
    pub dom: DomId,
    pub op: &'a str,
}

/// A Rust argument read from one JSON field of an op.
pub(crate) trait FromApiArg: Sized {
    /// `v` is the field's value (`Null` when the op left it out).
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String>;
}

/// Reads the field `field` of the op as the argument type the method takes.
pub(crate) fn arg<T: FromApiArg>(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<T, String> {
    T::from_api_arg(v, field, cx)
}

fn wrong(cx: &ArgCtx<'_>, field: &str, want: &str, got: &Value) -> String {
    format!("{}: '{field}' must be {want}, got {got}", cx.op)
}

/// A field that must be an object, and one of its members.
fn member<'v>(v: &'v Value, key: &str) -> &'v Value {
    v.get(key).unwrap_or(&Value::Null)
}

macro_rules! serde_arg {
    ($($t:ty => $want:literal),* $(,)?) => {$(
        impl FromApiArg for $t {
            fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
                serde_json::from_value(v.clone()).map_err(|_| wrong(cx, field, $want, v))
            }
        }
    )*};
}

serde_arg!(
    bool => "true or false",
    u8 => "an integer 0-255",
    u16 => "an integer 0-65535",
    u32 => "a non-negative integer",
    u64 => "a non-negative integer",
    usize => "a non-negative integer",
    i16 => "an integer",
    i32 => "an integer",
    i64 => "an integer",
);

/// A float argument: a JSON number, or "NaN", "inf", "-inf" (and the other
/// float words), since JSON cannot write those as numbers.
fn float_arg(v: &Value, field: &str, op: &str) -> Result<f64, String> {
    float_from_json(v).ok_or_else(|| format!("{op}: '{field}' must be {FLOAT_EXPECTED}, got {v}"))
}

impl FromApiArg for f32 {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        float_arg(v, field, cx.op).map(|f| f as Self)
    }
}

impl FromApiArg for f64 {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        float_arg(v, field, cx.op)
    }
}

/// A string argument, refused past the per-step text cap
/// ([`super::limits::MAX_STEP_STRING_BYTES`]).
impl FromApiArg for String {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let s = v.as_str().ok_or_else(|| wrong(cx, field, "a string", v))?;
        super::limits::check_string_len(cx.op, field, s.len())?;
        Ok(s.to_string())
    }
}

impl FromApiArg for AzString {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        String::from_api_arg(v, field, cx).map(Self::from)
    }
}

impl<T: FromApiArg> FromApiArg for Option<T> {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        if v.is_null() {
            Ok(None)
        } else {
            T::from_api_arg(v, field, cx).map(Some)
        }
    }
}

impl FromApiArg for Vec<u8> {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        if let Value::String(s) = v {
            super::limits::check_string_len(cx.op, field, s.len())?;
            Ok(s.as_bytes().to_vec())
        } else {
            if let Value::Array(items) = v {
                super::limits::check_array_len(cx.op, field, items.len())?;
            }
            serde_json::from_value(v.clone())
                .map_err(|_| wrong(cx, field, "a string or an array of bytes", v))
        }
    }
}

/// Implements [`FromApiArg`] for a plain enum, spelled as a `snake_case` string.
/// The generated ops.rs invokes it for every plain enum a method takes.
macro_rules! string_enum_arg {
    ($path:path { $($variant:ident => $name:literal,)* }) => {
        impl $crate::e2e::callback_api::FromApiArg for $path {
            fn from_api_arg(
                v: &serde_json::Value,
                field: &str,
                cx: &$crate::e2e::callback_api::ArgCtx<'_>,
            ) -> Result<Self, String> {
                use $path as E;
                match v.as_str() {
                    $(Some($name) => Ok(E::$variant),)*
                    _ => Err(format!(
                        "{}: '{field}' must be one of {}, got {v}",
                        cx.op,
                        [$($name),*].join(", ")
                    )),
                }
            }
        }
    };
}
pub(crate) use string_enum_arg;

// ---- nodes ------------------------------------------------------------------

/// The node a field names: a selector matching exactly one node, or a node index.
fn node_of(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<NodeId, String> {
    let count = cx
        .info
        .get_layout_window()
        .layout_results
        .get(&cx.dom)
        .map_or(0, |lr| lr.styled_dom.node_data.as_ref().len());
    match v {
        Value::String(selector) => {
            let nodes = super::full::strict_matches(cx.info, cx.dom, cx.op, field, selector)?;
            match nodes.as_slice() {
                [one] => Ok(*one),
                [] => Err(format!("{}: '{field}' selector '{selector}' matches no node", cx.op)),
                many => Err(format!(
                    "{}: '{field}' selector '{selector}' matches {} nodes, it must name exactly one",
                    cx.op,
                    many.len()
                )),
            }
        }
        Value::Number(n) => {
            let index = n
                .as_u64()
                .ok_or_else(|| wrong(cx, field, "a selector or a node index", v))?
                as usize;
            if index >= count {
                return Err(format!(
                    "{}: '{field}' is node {index}, but DOM {} has {count} nodes",
                    cx.op, cx.dom.inner
                ));
            }
            Ok(NodeId::new(index))
        }
        Value::Null => Err(format!("{}: '{field}' is missing (a selector or a node index)", cx.op)),
        _ => Err(wrong(cx, field, "a selector or a node index", v)),
    }
}

impl FromApiArg for NodeId {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        node_of(v, field, cx)
    }
}

impl FromApiArg for NodeHierarchyItemId {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        node_of(v, field, cx).map(|n| Self::from_crate_internal(Some(n)))
    }
}

impl FromApiArg for DomNodeId {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let node = node_of(v, field, cx)?;
        Ok(Self {
            dom: cx.dom,
            node: NodeHierarchyItemId::from_crate_internal(Some(node)),
        })
    }
}

fn node_list(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Vec<DomNodeId>, String> {
    let items = v
        .as_array()
        .ok_or_else(|| wrong(cx, field, "an array of selectors or node indices", v))?;
    items.iter().map(|item| DomNodeId::from_api_arg(item, field, cx)).collect()
}

// ---- geometry ---------------------------------------------------------------

fn number(v: &Value, key: &str, field: &str, cx: &ArgCtx<'_>) -> Result<f32, String> {
    float_arg(member(v, key), &format!("{field}.{key}"), cx.op).map(|n| n as f32)
}

impl FromApiArg for LogicalPosition {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        Ok(Self::new(number(v, "x", field, cx)?, number(v, "y", field, cx)?))
    }
}

impl FromApiArg for LogicalSize {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        Ok(Self::new(number(v, "width", field, cx)?, number(v, "height", field, cx)?))
    }
}

impl FromApiArg for LogicalRect {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        Ok(Self::new(
            LogicalPosition::from_api_arg(v, field, cx)?,
            LogicalSize::from_api_arg(v, field, cx)?,
        ))
    }
}

impl FromApiArg for azul_core::geom::OptionLogicalRect {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        Option::<LogicalRect>::from_api_arg(v, field, cx).map(Into::into)
    }
}

impl FromApiArg for azul_css::props::basic::LayoutRect {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        use azul_css::props::basic::{LayoutPoint, LayoutSize};
        let r = LogicalRect::from_api_arg(v, field, cx)?;
        Ok(Self {
            origin: LayoutPoint::new(r.origin.x as isize, r.origin.y as isize),
            size: LayoutSize::new(r.size.width as isize, r.size.height as isize),
        })
    }
}

// ---- text cursors and selections --------------------------------------------

fn affinity_of(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<CursorAffinity, String> {
    match member(v, "affinity").as_str() {
        None | Some("leading") => Ok(CursorAffinity::Leading),
        Some("trailing") => Ok(CursorAffinity::Trailing),
        Some(_) => Err(format!(
            "{}: '{field}.affinity' must be \"leading\" or \"trailing\", got {}",
            cx.op,
            member(v, "affinity")
        )),
    }
}

impl FromApiArg for TextCursor {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let (byte, run, affinity) = match v {
            Value::Number(_) => (v.as_u64(), Some(0), CursorAffinity::Leading),
            Value::Object(_) => (
                member(v, "byte").as_u64(),
                member(v, "run").as_u64().or(Some(0)),
                affinity_of(v, field, cx)?,
            ),
            _ => (None, None, CursorAffinity::Leading),
        };
        let (Some(byte), Some(run)) = (byte, run) else {
            return Err(wrong(cx, field, "a byte offset or {byte, run?, affinity?}", v));
        };
        Ok(Self {
            cluster_id: GraphemeClusterId {
                source_run: run as u32,
                start_byte_in_run: byte as u32,
            },
            affinity,
        })
    }
}

impl FromApiArg for SelectionRange {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        Ok(Self {
            start: TextCursor::from_api_arg(member(v, "start"), field, cx)?,
            end: TextCursor::from_api_arg(member(v, "end"), field, cx)?,
        })
    }
}

impl FromApiArg for Selection {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        if v.get("start").is_some() {
            SelectionRange::from_api_arg(v, field, cx).map(Selection::Range)
        } else {
            TextCursor::from_api_arg(v, field, cx).map(Selection::Cursor)
        }
    }
}

impl FromApiArg for azul_core::selection::SelectionVec {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let items = v.as_array().ok_or_else(|| wrong(cx, field, "an array of selections", v))?;
        let parsed: Result<Vec<Selection>, String> =
            items.iter().map(|s| Selection::from_api_arg(s, field, cx)).collect();
        parsed.map(Into::into)
    }
}

impl FromApiArg for azul_core::selection::DocumentSelectionSpanVec {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let items = v.as_array().ok_or_else(|| wrong(cx, field, "an array of {node, start_byte, end_byte}", v))?;
        let one = |item: &Value| {
            Ok(azul_core::selection::DocumentSelectionSpan {
                node: DomNodeId::from_api_arg(member(item, "node"), field, cx)?,
                start_byte: u32::from_api_arg(member(item, "start_byte"), field, cx)?,
                end_byte: u32::from_api_arg(member(item, "end_byte"), field, cx)?,
            })
        };
        items.iter().map(one).collect::<Result<Vec<_>, String>>().map(Into::into)
    }
}

impl FromApiArg for azul_core::selection::SelectionId {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        u64::from_api_arg(v, field, cx).map(|inner| Self { inner })
    }
}

impl FromApiArg for azul_core::selection::SelectionOwner {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        if let Some(low) = v.as_u64() {
            return Ok(Self { high: 0, low });
        }
        match (member(v, "high").as_u64(), member(v, "low").as_u64()) {
            (Some(high), Some(low)) => Ok(Self { high, low }),
            _ => Err(wrong(cx, field, "an integer or {high, low}", v)),
        }
    }
}

// ---- ids --------------------------------------------------------------------

impl FromApiArg for azul_core::task::TimerId {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        usize::from_api_arg(v, field, cx).map(|id| Self { id })
    }
}

impl FromApiArg for azul_core::gamepad::GamepadId {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        u32::from_api_arg(v, field, cx).map(|id| Self { id })
    }
}

// ---- CSS ----------------------------------------------------------------------

impl FromApiArg for azul_css::props::basic::color::ColorU {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let s = String::from_api_arg(v, field, cx)?;
        azul_css::props::basic::color::parse_css_color(&s)
            .map_err(|e| format!("{}: '{field}' is not a CSS color ({e:?})", cx.op))
    }
}

/// `"width: 10px; color: red"` as the properties it sets.
fn declarations(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Vec<azul_css::props::property::CssProperty>, String> {
    let text = String::from_api_arg(v, field, cx)?;
    let mut out = Vec::new();
    for decl in text.split(';').map(str::trim).filter(|d| !d.is_empty()) {
        let (name, value) = decl.split_once(':').ok_or_else(|| {
            format!("{}: '{field}' declaration '{decl}' has no ':'", cx.op)
        })?;
        out.extend(
            super::full::parse_css_declaration(name.trim(), value.trim())
                .map_err(|e| format!("{}: '{field}': {e}", cx.op))?,
        );
    }
    Ok(out)
}

impl FromApiArg for azul_css::props::property::CssProperty {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let mut props = declarations(v, field, cx)?;
        if props.len() != 1 {
            return Err(format!(
                "{}: '{field}' must set exactly one property (a shorthand sets {})",
                cx.op,
                props.len()
            ));
        }
        Ok(props.remove(0))
    }
}

impl FromApiArg for azul_css::props::property::CssPropertyVec {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        declarations(v, field, cx).map(Into::into)
    }
}

impl FromApiArg for azul_css::props::property::CssPropertyType {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let name = String::from_api_arg(v, field, cx)?;
        let keys = azul_css::props::property::get_css_key_map();
        Self::from_str(&name, &keys)
            .ok_or_else(|| format!("{}: '{field}' '{name}' is not a CSS property", cx.op))
    }
}

impl FromApiArg for azul_css::css::Css {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let text = String::from_api_arg(v, field, cx)?;
        Ok(azul_css::parser2::new_from_str(&text).0)
    }
}

impl FromApiArg for azul_css::css::CssPath {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let text = String::from_api_arg(v, field, cx)?;
        azul_css::parser2::parse_css_path(&text)
            .map_err(|e| format!("{}: '{field}' is not a CSS selector ({e:?})", cx.op))
    }
}

// ---- strings and maps -----------------------------------------------------------

impl FromApiArg for azul_css::corety::StringVec {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let items: Vec<String> = serde_json::from_value(v.clone())
            .map_err(|_| wrong(cx, field, "an array of strings", v))?;
        Ok(items.into_iter().map(AzString::from).collect::<Vec<_>>().into())
    }
}

/// An object of string values, in the order written.
fn string_map(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Vec<(String, Value)>, String> {
    match v {
        Value::Null => Ok(Vec::new()),
        Value::Object(map) => Ok(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
        _ => Err(wrong(cx, field, "an object", v)),
    }
}

impl FromApiArg for azul_core::window::StringPairVec {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let mut pairs = Vec::new();
        for (key, value) in string_map(v, field, cx)? {
            let value = value.as_str().map_or_else(|| value.to_string(), str::to_string);
            pairs.push(azul_core::window::AzStringPair::create(key.into(), value.into()));
        }
        Ok(pairs.into())
    }
}

impl FromApiArg for azul_core::dom::FluentArgKVVec {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        use azul_core::dom::{FluentArg, FluentArgKV};
        let mut args = Vec::new();
        for (key, value) in string_map(v, field, cx)? {
            let value = match &value {
                Value::String(s) => FluentArg::String(s.clone().into()),
                Value::Number(n) if n.is_i64() => FluentArg::I32(n.as_i64().unwrap_or(0) as i32),
                Value::Number(n) => FluentArg::F32(n.as_f64().unwrap_or(0.0) as f32),
                other => return Err(wrong(cx, field, "an object of strings and numbers", other)),
            };
            args.push(FluentArgKV { key: key.into(), value });
        }
        Ok(args.into())
    }
}

impl FromApiArg for azul_core::a11y::AccessibilityStateVec {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let items = v.as_array().ok_or_else(|| wrong(cx, field, "an array of states", v))?;
        let states: Result<Vec<azul_core::a11y::AccessibilityState>, String> =
            items.iter().map(|s| arg(s, field, cx)).collect();
        states.map(Into::into)
    }
}

// ---- focus ------------------------------------------------------------------------

impl FromApiArg for azul_core::callbacks::FocusTarget {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        use azul_core::callbacks::FocusDirection;
        Ok(match v.as_str() {
            Some("next") => Self::Next,
            Some("previous") => Self::Previous,
            Some("first") => Self::First,
            Some("last") => Self::Last,
            Some("none") => Self::NoFocus,
            Some("up") => Self::Directional(FocusDirection::Up),
            Some("down") => Self::Directional(FocusDirection::Down),
            Some("left") => Self::Directional(FocusDirection::Left),
            Some("right") => Self::Directional(FocusDirection::Right),
            _ => Self::Id(DomNodeId::from_api_arg(v, field, cx)?),
        })
    }
}

impl FromApiArg for azul_core::callbacks::SpatialNavigationSearchOptions {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        use azul_core::dom::{OptionDomNodeId, OptionDomNodeIdVec};
        let candidates = match member(v, "candidates") {
            Value::Null => OptionDomNodeIdVec::None,
            list => OptionDomNodeIdVec::Some(node_list(list, field, cx)?.into()),
        };
        let container = match member(v, "container") {
            Value::Null => OptionDomNodeId::None,
            node => OptionDomNodeId::Some(DomNodeId::from_api_arg(node, field, cx)?),
        };
        Ok(Self { candidates, container })
    }
}

impl FromApiArg for azul_core::dom::TabIndex {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        match (v.as_str(), v.as_u64()) {
            (Some("auto"), _) => Ok(Self::Auto),
            (Some("none"), _) => Ok(Self::NoKeyboardFocus),
            (_, Some(n)) => Ok(Self::OverrideInParent(n as u32)),
            _ => Err(wrong(cx, field, "\"auto\", \"none\" or an integer", v)),
        }
    }
}

// ---- resources, menus, clipboard ---------------------------------------------------

impl FromApiArg for azul_core::resources::ImageRef {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        // The sides stay u64: a value past u32::MAX is refused by the image
        // caps, not wrapped into a small image.
        let side = |key: &str| member(v, key).as_u64();
        let (Some(width), Some(height), Some(color)) =
            (side("width"), side("height"), member(v, "color").as_str())
        else {
            return Err(wrong(cx, field, "{width, height, color}", v));
        };
        let what = format!("{}: '{field}'", cx.op);
        super::limits::check_image_size(&what, "width x height", width, height)?;
        super::full::synthesize_solid_image(&what, width, height, color)
            .map_err(|e| format!("{what}: {e}"))
    }
}

impl FromApiArg for azul_core::menu::Menu {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        use azul_core::menu::{MenuItem, StringMenuItem};
        let labels: Vec<String> = serde_json::from_value(v.clone())
            .map_err(|_| wrong(cx, field, "an array of item labels", v))?;
        let items: Vec<MenuItem> = labels
            .into_iter()
            .map(|label| MenuItem::String(StringMenuItem::create(label.into())))
            .collect();
        Ok(Self::create(items.into()))
    }
}

impl FromApiArg for crate::managers::selection::ClipboardContent {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        if let Some(text) = v.as_str() {
            return Ok(Self {
                plain_text: text.into(),
                ..Self::default()
            });
        }
        if !v.is_object() {
            return Err(wrong(cx, field, "a string or {plain_text, html?, link?, files?}", v));
        }
        let text = |key: &str| member(v, key).as_str().map(|s| AzString::from(s.to_string()));
        Ok(Self {
            plain_text: text("plain_text").unwrap_or_default(),
            html: text("html").into(),
            link: text("link").into(),
            files: match member(v, "files") {
                Value::Null => azul_css::corety::StringVec::from_const_slice(&[]),
                files => arg(files, field, cx)?,
            },
            ..Self::default()
        })
    }
}

impl FromApiArg for crate::managers::text_input::PendingTextEdit {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        Ok(Self {
            node: DomNodeId::from_api_arg(member(v, "node"), field, cx)?,
            inserted_text: AzString::from_api_arg(member(v, "inserted_text"), field, cx)?,
            old_text: member(v, "old_text").as_str().unwrap_or_default().to_string().into(),
        })
    }
}

// ---- platform services ---------------------------------------------------------------

impl FromApiArg for azul_core::keyring::KeyringNamespace {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        AzString::from_api_arg(v, field, cx).map(Self::create)
    }
}

/// `"<reason>"` or `{reason, cancel_label?}`.
fn prompt_text(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<(AzString, AzString), String> {
    if let Some(reason) = v.as_str() {
        return Ok((reason.to_string().into(), AzString::from_const_str("")));
    }
    let reason = member(v, "reason")
        .as_str()
        .ok_or_else(|| wrong(cx, field, "a reason string or {reason, cancel_label?}", v))?;
    let cancel = member(v, "cancel_label").as_str().unwrap_or_default();
    Ok((reason.to_string().into(), cancel.to_string().into()))
}

impl FromApiArg for azul_core::keyring::KeyringPrompt {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let (reason, cancel_label) = prompt_text(v, field, cx)?;
        Ok(Self::create(reason).with_cancel_label(cancel_label))
    }
}

impl FromApiArg for azul_core::biometric::BiometricPrompt {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let (reason, cancel_label) = prompt_text(v, field, cx)?;
        Ok(Self {
            reason,
            cancel_label,
            allow_device_credential: member(v, "allow_device_credential").as_bool().unwrap_or(false),
        })
    }
}

impl FromApiArg for azul_core::haptics::HapticTarget {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        match (v, member(v, "gamepad").as_u64()) {
            (Value::Null, _) => Ok(Self::System),
            (Value::String(s), _) if s == "system" => Ok(Self::System),
            (Value::String(s), _) if s == "pen" => Ok(Self::Pen),
            (Value::Object(_), Some(pad)) => Ok(Self::Gamepad(pad as u32)),
            _ => Err(wrong(cx, field, "\"system\", \"pen\" or {gamepad}", v)),
        }
    }
}

impl FromApiArg for azul_core::haptics::HapticRequest {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let mut request = Self::new(arg(member(v, "pattern"), field, cx)?, arg(member(v, "target"), field, cx)?);
        if let Some(intensity) = float_from_json(member(v, "intensity")) {
            request.intensity = intensity as f32;
        }
        if let Some(ms) = member(v, "duration_ms").as_u64() {
            request.duration_ms = ms as u32;
        }
        Ok(request)
    }
}

impl FromApiArg for azul_core::notification::Notification {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let text = |key: &str| member(v, key).as_str().unwrap_or_default().to_string();
        let id = member(v, "id")
            .as_str()
            .ok_or_else(|| wrong(cx, field, "{id, title, body?, payload?}", v))?;
        let mut note = Self::create(id.to_string().into(), text("title").into());
        note.body = text("body").into();
        note.payload = text("payload").into();
        Ok(note)
    }
}

impl FromApiArg for azul_core::background::ServiceConfig {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        let text = |key: &str| AzString::from(member(v, key).as_str().unwrap_or_default().to_string());
        match member(v, "kind").as_str() {
            Some("periodic") => {
                let minutes = member(v, "every_minutes").as_u64().unwrap_or_default();
                Ok(Self::periodic(u32::try_from(minutes).unwrap_or(u32::MAX)))
            }
            Some("keepalive") => Ok(Self::keepalive(text("title"), text("text"), text("stop"))),
            _ => Err(wrong(cx, field, "{kind: \"periodic\"|\"keepalive\", every_minutes?, title?, text?, stop?, ended?}", v)),
        }
        .map(|config| config.with_ended(text("ended")))
    }
}

impl FromApiArg for azul_core::share::ShareRequest {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        use azul_core::share::ShareItem;
        const SHAPE: &str = "{items: [{kind: \"file\"|\"text\"|\"url\", value, mime?, name?}, ...], \
                             title?, anchor?, open_with?}";
        let Some(items) = member(v, "items").as_array() else {
            return Err(wrong(cx, field, SHAPE, v));
        };
        let text = |item: &Value, key: &str| {
            AzString::from(member(item, key).as_str().unwrap_or_default().to_string())
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let value = text(item, "value");
            let shared = match member(item, "kind").as_str() {
                Some("file") => ShareItem::file(value),
                Some("text") => ShareItem::text(value),
                Some("url") => ShareItem::url(value),
                _ => return Err(wrong(cx, field, SHAPE, v)),
            };
            out.push(shared.with_mime(text(item, "mime")).with_name(text(item, "name")));
        }
        let anchor = member(v, "anchor");
        Ok(Self {
            items: out.into(),
            title: text(v, "title"),
            anchor: if anchor.is_null() {
                azul_core::geom::OptionLogicalRect::None
            } else {
                azul_core::geom::OptionLogicalRect::from_api_arg(anchor, field, cx)?
            },
            open_with: member(v, "open_with").as_bool().unwrap_or(false),
        })
    }
}

impl FromApiArg for azul_core::media_session::NowPlayingInfo {
    fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
        use azul_core::media_session::MediaPlaybackState;
        if !v.is_object() {
            return Err(wrong(cx, field, "{state?, title?, artist?, album?, ...}", v));
        }
        let text = |key: &str| AzString::from(member(v, key).as_str().unwrap_or_default().to_string());
        let ms = |key: &str| member(v, key).as_u64().unwrap_or(0);
        Ok(Self {
            state: match member(v, "state").as_str() {
                Some("playing") => MediaPlaybackState::Playing,
                Some("paused") => MediaPlaybackState::Paused,
                None | Some("stopped") => MediaPlaybackState::Stopped,
                Some(_) => {
                    return Err(format!(
                        "{}: '{field}.state' must be \"stopped\", \"playing\" or \"paused\"",
                        cx.op
                    ))
                }
            },
            title: text("title"),
            artist: text("artist"),
            album: text("album"),
            artwork_url: text("artwork_url"),
            duration_ms: ms("duration_ms"),
            position_ms: ms("position_ms"),
            ..Self::default()
        })
    }
}

#[cfg(feature = "icu")]
mod icu_args {
    use super::{member, wrong, ArgCtx, FromApiArg, Value};
    use crate::icu::{IcuDate, IcuDateTime, IcuTime};

    impl FromApiArg for IcuDate {
        fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
            match (member(v, "year").as_i64(), member(v, "month").as_u64(), member(v, "day").as_u64()) {
                (Some(year), Some(month), Some(day)) => Ok(Self {
                    year: year as i32,
                    month: month as u8,
                    day: day as u8,
                }),
                _ => Err(wrong(cx, field, "{year, month, day}", v)),
            }
        }
    }

    impl FromApiArg for IcuTime {
        fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
            let part = |key: &str| member(v, key).as_u64().map(|n| n as u8);
            match (part("hour"), part("minute")) {
                (Some(hour), Some(minute)) => Ok(Self {
                    hour,
                    minute,
                    second: part("second").unwrap_or(0),
                }),
                _ => Err(wrong(cx, field, "{hour, minute, second?}", v)),
            }
        }
    }

    impl FromApiArg for IcuDateTime {
        fn from_api_arg(v: &Value, field: &str, cx: &ArgCtx<'_>) -> Result<Self, String> {
            Ok(Self {
                date: IcuDate::from_api_arg(member(v, "date"), field, cx)?,
                time: IcuTime::from_api_arg(member(v, "time"), field, cx)?,
            })
        }
    }
}

// ---- return values -----------------------------------------------------------------

/// A return value as JSON. Types without an impl come back as their `Debug`
/// text ([`ViaDebug`]).
pub(crate) trait ToApiJson {
    fn to_api_json(&self) -> Value;
}

/// Picks [`ToApiJson`] when the type has it and `Debug` text otherwise: the
/// generated code calls `(&Out(&value)).api_json()`, and method lookup finds
/// the `Out` impl before the `&Out` one.
pub(crate) struct Out<'a, T: ?Sized>(pub &'a T);

pub(crate) trait ViaApiJson {
    fn api_json(&self) -> Value;
}

impl<T: ToApiJson + ?Sized> ViaApiJson for Out<'_, T> {
    fn api_json(&self) -> Value {
        self.0.to_api_json()
    }
}

pub(crate) trait ViaDebug {
    fn api_json(&self) -> Value;
}

impl<T: core::fmt::Debug + ?Sized> ViaDebug for &Out<'_, T> {
    fn api_json(&self) -> Value {
        Value::String(format!("{:?}", self.0))
    }
}

macro_rules! serde_out {
    ($($t:ty),*) => {$(
        impl ToApiJson for $t {
            fn to_api_json(&self) -> Value {
                json!(self)
            }
        }
    )*};
}

serde_out!(bool, u8, u16, u32, u64, usize, i16, i32, i64, String, str);

// A NaN or infinity comes back as "NaN", "inf" or "-inf", not as null.
impl ToApiJson for f32 {
    fn to_api_json(&self) -> Value {
        f32_json(*self)
    }
}

impl ToApiJson for f64 {
    fn to_api_json(&self) -> Value {
        f64_json(*self)
    }
}

impl ToApiJson for AzString {
    fn to_api_json(&self) -> Value {
        Value::String(self.as_str().to_string())
    }
}

impl<T: ToApiJson + ?Sized> ToApiJson for &T {
    fn to_api_json(&self) -> Value {
        (**self).to_api_json()
    }
}

impl<T: ToApiJson> ToApiJson for Option<T> {
    fn to_api_json(&self) -> Value {
        self.as_ref().map_or(Value::Null, ToApiJson::to_api_json)
    }
}

impl<T: ToApiJson> ToApiJson for [T] {
    fn to_api_json(&self) -> Value {
        Value::Array(self.iter().map(ToApiJson::to_api_json).collect())
    }
}

/// Bytes: a string when they are UTF-8 (drag data, clipboard flavours),
/// otherwise their length (an image), never thousands of numbers.
fn bytes_json(bytes: &[u8]) -> Value {
    match core::str::from_utf8(bytes) {
        Ok(text) => Value::String(text.to_string()),
        Err(_) => json!({ "bytes": bytes.len() }),
    }
}

impl ToApiJson for Vec<u8> {
    fn to_api_json(&self) -> Value {
        bytes_json(self)
    }
}

impl ToApiJson for azul_css::corety::U8Vec {
    fn to_api_json(&self) -> Value {
        bytes_json(self.as_ref())
    }
}

impl ToApiJson for crate::managers::selection::ClipboardContent {
    fn to_api_json(&self) -> Value {
        json!({
            "plain_text": self.plain_text.as_str(),
            "html": self.html.clone().into_option().map(|h| h.as_str().to_string()),
            "link": self.link.clone().into_option().map(|l| l.as_str().to_string()),
            "files": self.files.to_api_json(),
            "image": self.image.clone().into_option().map(|i| i.as_ref().len()),
            "concealed": self.concealed,
        })
    }
}

impl<T: ToApiJson, E: ToApiJson> ToApiJson for Result<T, E> {
    fn to_api_json(&self) -> Value {
        match self {
            Ok(v) => json!({ "ok": v.to_api_json() }),
            Err(e) => json!({ "err": e.to_api_json() }),
        }
    }
}

impl ToApiJson for NodeId {
    fn to_api_json(&self) -> Value {
        json!({ "node": self.index() })
    }
}

impl ToApiJson for NodeHierarchyItemId {
    fn to_api_json(&self) -> Value {
        self.into_crate_internal()
            .map_or(Value::Null, |n| n.to_api_json())
    }
}

impl ToApiJson for DomId {
    fn to_api_json(&self) -> Value {
        json!(self.inner)
    }
}

impl ToApiJson for DomNodeId {
    fn to_api_json(&self) -> Value {
        match self.node.into_crate_internal() {
            Some(n) => json!({ "dom": self.dom.inner, "node": n.index() }),
            None => Value::Null,
        }
    }
}

impl ToApiJson for crate::callbacks::DeleteResult {
    fn to_api_json(&self) -> Value {
        json!({
            "range": self.range_to_delete.to_api_json(),
            "deleted_text": self.deleted_text.as_str(),
        })
    }
}

impl ToApiJson for crate::callbacks::SelectAllResult {
    fn to_api_json(&self) -> Value {
        json!({
            "range": self.selection_range.to_api_json(),
            "full_text": self.full_text.as_str(),
        })
    }
}

// The same object the gamepad ops answer with, so a reader's answer and an op's can be compared.
impl ToApiJson for azul_core::gamepad::GamepadState {
    fn to_api_json(&self) -> Value {
        super::gamepad_ops::state_json(self)
    }
}

impl ToApiJson for LogicalPosition {
    fn to_api_json(&self) -> Value {
        json!({ "x": f32_json(self.x), "y": f32_json(self.y) })
    }
}

impl ToApiJson for LogicalSize {
    fn to_api_json(&self) -> Value {
        json!({ "width": f32_json(self.width), "height": f32_json(self.height) })
    }
}

impl ToApiJson for LogicalRect {
    fn to_api_json(&self) -> Value {
        json!({
            "x": f32_json(self.origin.x),
            "y": f32_json(self.origin.y),
            "width": f32_json(self.size.width),
            "height": f32_json(self.size.height),
        })
    }
}

impl ToApiJson for TextCursor {
    fn to_api_json(&self) -> Value {
        json!({
            "run": self.cluster_id.source_run,
            "byte": self.cluster_id.start_byte_in_run,
            "affinity": match self.affinity {
                CursorAffinity::Leading => "leading",
                CursorAffinity::Trailing => "trailing",
            },
        })
    }
}

impl ToApiJson for SelectionRange {
    fn to_api_json(&self) -> Value {
        json!({ "start": self.start.to_api_json(), "end": self.end.to_api_json() })
    }
}

impl ToApiJson for Selection {
    fn to_api_json(&self) -> Value {
        match self {
            Self::Cursor(c) => c.to_api_json(),
            Self::Range(r) => r.to_api_json(),
        }
    }
}

impl ToApiJson for azul_core::selection::SelectionId {
    fn to_api_json(&self) -> Value {
        json!(self.inner)
    }
}

impl ToApiJson for azul_core::task::TimerId {
    fn to_api_json(&self) -> Value {
        json!(self.id)
    }
}

/// The azul `OptionX` types: `null` or the value.
macro_rules! option_out {
    ($($t:ty),* $(,)?) => {$(
        impl ToApiJson for $t {
            fn to_api_json(&self) -> Value {
                self.clone().into_option().to_api_json()
            }
        }
    )*};
}

option_out!(
    azul_css::corety::OptionString,
    azul_core::dom::OptionDomNodeId,
    azul_core::geom::OptionLogicalPosition,
);

/// The azul `XVec` types: a JSON array.
macro_rules! vec_out {
    ($($t:ty),* $(,)?) => {$(
        impl ToApiJson for $t {
            fn to_api_json(&self) -> Value {
                self.as_ref().to_api_json()
            }
        }
    )*};
}

vec_out!(
    azul_css::corety::StringVec,
    azul_core::dom::DomNodeIdVec,
    azul_core::dom::DomIdVec,
    azul_core::selection::SelectionRangeVec,
    azul_core::styled_dom::NodeHierarchyItemIdVec,
    azul_core::task::TimerIdVec,
);

/// Runs one op in the step's callback: the method's answer as
/// `{"method": "<name>", "result": <value>}`.
pub(crate) fn run(op: &CallbackApiOp, info: &mut CallbackInfo, dom: DomId) -> Result<Value, String> {
    if op.stand_in_only() && !info.get_layout_window().app_services.biometric.user.keyring_driven() {
        return Err(format!(
            "{}: this run's keyring is the system's, not the scripted stand-in (a debug build, or \
             the cargo feature test-hooks in a headless run); the user's own keychain stays untouched",
            op.method()
        ));
    }
    let mut result = ops::dispatch(op, info, dom)?;
    // The text a cursor in the answer counts in: the op's own node's.
    let text = op.first_node().and_then(|node| {
        let cx = ArgCtx { info: &*info, dom, op: op.method() };
        let node = DomNodeId::from_api_arg(node, "node", &cx).ok()?;
        info.get_node_text_content(node)
    });
    annotate(&mut result, info, dom, text.as_deref());
    Ok(json!({ "method": op.method(), "result": result }))
}

/// Makes an answer checkable without counting nodes or bytes: every node
/// (`{"node": n}`) gains the `selector` that names it, and every cursor
/// (`{run, byte, affinity}`) its `offset`, the byte position it stands at in
/// the node's text (a trailing cursor stands after its character).
fn annotate(value: &mut Value, info: &CallbackInfo, dom: DomId, text: Option<&str>) {
    match value {
        Value::Array(items) => {
            for item in items {
                annotate(item, info, dom, text);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                annotate(item, info, dom, text);
            }
            if let Some(node) = map.get("node").and_then(Value::as_u64) {
                let node_dom = map
                    .get("dom")
                    .and_then(Value::as_u64)
                    .map_or(dom, |inner| DomId { inner: inner as usize });
                let selector =
                    super::full::build_selector_for_node(info, node_dom, NodeId::new(node as usize));
                map.insert("selector".into(), selector.map_or(Value::Null, Value::String));
            }
            let cursor = (
                map.get("run").and_then(Value::as_u64),
                map.get("byte").and_then(Value::as_u64),
                map.get("affinity").and_then(Value::as_str),
            );
            if let (Some(0), Some(byte), Some(affinity), Some(text)) =
                (cursor.0, cursor.1, cursor.2, text)
            {
                if let Some(offset) = cursor_offset(text, byte as usize, affinity == "trailing") {
                    map.insert("offset".into(), json!(offset));
                }
            }
        }
        _ => {}
    }
}

/// Where a cursor on the grapheme cluster starting at `byte` stands: before
/// it (leading) or after it (trailing).
fn cursor_offset(text: &str, byte: usize, trailing: bool) -> Option<usize> {
    use unicode_segmentation::UnicodeSegmentation;
    if !trailing {
        return text.is_char_boundary(byte).then_some(byte);
    }
    text.grapheme_indices(true)
        .find(|(at, _)| *at == byte)
        .map(|(at, cluster)| at + cluster.len())
}

#[cfg(test)]
mod tests;
