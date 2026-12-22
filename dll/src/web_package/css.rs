//! The style of a node in the words of the web: what the cascade of the window resolved for it, one value for each property, for the node at
//! rest and for the states a browser knows without a script (`:hover`, `:focus`, ...).

use std::collections::BTreeMap;

use azul_core::{
    dom::NodeData,
    id::NodeId,
    prop_cache::CssPropertyCache,
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::{
    css::CssPropertyValue,
    dynamic_selector::{DynamicSelector, PseudoStateType, ResolveSystemColors},
    props::{
        basic::font::{FontRef, StyleFontFamily},
        property::{CssProperty, CssPropertyType},
    },
    system::SystemFontType,
};

/// The declarations of one rule, by the name of the property.
pub type Style = BTreeMap<&'static str, String>;

/// The style of one element: at rest, and what changes in a state.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeStyle {
    pub rest: Style,
    /// The pseudo class and the declarations that differ in it, in the order they are written.
    pub states: Vec<(&'static str, Style)>,
}

/// The names of fonts that the page brings along: the bytes of a font without a name go into a file, and the name of its `@font-face` comes back.
pub trait Fonts {
    /// A font that the app or an icon pack holds in memory. `None` when its file is not at hand.
    fn embedded(&mut self, font: &FontRef) -> Option<String>;
    /// A family by its name; a font of the app is packed when it is used.
    fn named(&mut self, family: &str);
    /// Something of the app that is not in the page: it is counted, and the build says so.
    fn left_out(&mut self, what: &'static str);
}

/// Properties that a browser does not have, that need a script, or that Azul has done already (list markers and generated content are nodes
/// of their own in the tree that is written).
static LEFT_OUT: [&str; 31] = [
    "alignment-baseline",
    "animation",
    "baseline-source",
    "caret-animation-duration",
    "clip",
    "content",
    "counter-increment",
    "counter-reset",
    "counter-set",
    "flow-from",
    "flow-into",
    "font",
    "initial-letter-align",
    "initial-letter-wrap",
    "line-fit-edge",
    "list-style-position",
    "list-style-type",
    "overflow-block",
    "overflow-clip-margin",
    "overflow-inline",
    "quotes",
    "region-fragment",
    "shape-inside",
    "spatial-navigation-action",
    "spatial-navigation-contain",
    "spatial-navigation-function",
    "string-set",
    "text-box-edge",
    "text-box-trim",
    "wrap-flow",
    "wrap-through",
];

/// The properties that set several others, and how the names of those begin.
static TOGETHER: [(&str, &[&str]); 3] = [("background", &["background-"]), ("gap", &["column-gap", "row-gap"]), ("grid-gap", &["column-gap", "row-gap"])];

/// The properties whose names a browser knows.
fn is_written(property: CssPropertyType) -> bool {
    let name = property.to_str();
    !name.starts_with("-azul-") && LEFT_OUT.binary_search(&name).is_err()
}

/// The four sides of a shadow, which Azul keeps apart and CSS has once.
static SHADOWS: [CssPropertyType; 4] = [
    CssPropertyType::BoxShadowLeft,
    CssPropertyType::BoxShadowRight,
    CssPropertyType::BoxShadowTop,
    CssPropertyType::BoxShadowBottom,
];

/// The generic family of the web for a font of the system.
fn generic(font: SystemFontType) -> &'static str {
    match font {
        SystemFontType::Monospace | SystemFontType::MonospaceBold | SystemFontType::MonospaceItalic => "ui-monospace, monospace",
        SystemFontType::Serif | SystemFontType::SerifBold => "ui-serif, serif",
        _ => "system-ui, sans-serif",
    }
}

/// A family name as CSS takes it: a generic word as it is, any other name in quotes.
#[must_use]
pub fn family_name(name: &str) -> String {
    static GENERIC: [&str; 12] = ["cursive", "emoji", "fangsong", "fantasy", "inherit", "math", "monospace", "sans-serif", "serif", "system-ui", "ui-monospace", "ui-sans-serif"];
    let name = name.trim().trim_matches(['"', '\'']);
    if GENERIC.contains(&name) {
        name.to_string()
    } else {
        let plain: String = name.chars().filter(|c| !matches!(c, '"' | '\\' | '<') && !c.is_control()).collect();
        format!("\"{plain}\"")
    }
}

fn families(list: &[StyleFontFamily], fonts: &mut dyn Fonts) -> String {
    let mut names: Vec<String> = Vec::new();
    for family in list {
        let name = match family {
            StyleFontFamily::System(name) => {
                fonts.named(name.as_str());
                family_name(name.as_str())
            }
            StyleFontFamily::SystemType(font) => generic(*font).to_string(),
            StyleFontFamily::Ref(font) => match fonts.embedded(font) {
                Some(name) => family_name(&name),
                None => continue,
            },
            // A file of the packing computer is no address of the page.
            StyleFontFamily::File(_) => continue,
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    if names.is_empty() {
        "sans-serif".to_string()
    } else {
        names.join(", ")
    }
}

/// A shadow with its colour written out: Azul leaves black away, and a browser would take the colour of the text for it.
fn shadow(value: &str) -> String {
    if value.contains(['#', '(']) || value == "none" {
        value.to_string()
    } else {
        format!("{value} #000000")
    }
}

/// The value of one property, or `None` when a page cannot hold it.
fn value_of(property: &CssProperty, fonts: &mut dyn Fonts) -> Option<String> {
    if let CssProperty::FontFamily(CssPropertyValue::Exact(list)) = property {
        return Some(families(list.as_ref(), fonts));
    }
    let value = property.value();
    // A picture by its name in the app or by a path of this computer.
    if value.contains("url(") || value.contains("image(") {
        fonts.left_out("a background picture");
        return None;
    }
    // A length that only a desktop has.
    let foreign = value.contains("system:");
    let broken = value.is_empty() || value.contains(['{', '}', ';', '<']) || value.contains("NaN");
    (!foreign && !broken).then_some(value)
}

fn declarations(cache: &CssPropertyCache, node: &NodeData, id: NodeId, state: &StyledNodeState, fonts: &mut dyn Fonts) -> Style {
    let context = cache.dynamic_context.as_deref();
    let mut style = Style::new();
    let read = |ty: &CssPropertyType, fonts: &mut dyn Fonts| -> Option<String> {
        let property = cache.get_property(node, &id, state, ty)?.clone().resolve_system_colors(context);
        value_of(&property, fonts)
    };
    for ty in CssPropertyType::ALL.iter().filter(|ty| is_written(**ty)) {
        if let Some(value) = read(ty, fonts) {
            style.insert(ty.to_str(), value);
        }
    }
    if let Some(value) = SHADOWS.iter().find_map(|ty| read(ty, fonts)) {
        style.insert("box-shadow", shadow(&value));
    }
    style
}

/// The states a browser applies by itself, each with the flags that Azul would set.
fn states(rest: &StyledNodeState) -> [(&'static str, StyledNodeState); 5] {
    let with = |set: fn(&mut StyledNodeState)| {
        let mut state = rest.clone();
        set(&mut state);
        state
    };
    [
        ("focus-within", with(|state| state.focus_within = true)),
        ("hover", with(|state| state.hover = true)),
        (
            "focus",
            with(|state| {
                state.focused = true;
                state.focus_within = true;
            }),
        ),
        (
            "focus-visible",
            with(|state| {
                state.focused = true;
                state.focus_within = true;
                state.focus_visible = true;
            }),
        ),
        (
            "active",
            with(|state| {
                state.hover = true;
                state.active = true;
            }),
        ),
    ]
}

/// Whether any rule of the node depends on a state.
fn has_states(cache: &CssPropertyCache, node: &NodeData, index: usize) -> bool {
    let stated = |state: PseudoStateType| state != PseudoStateType::Normal;
    cache.css_props.get_slice(index).iter().any(|p| stated(p.state))
        || cache.cascaded_props.get_slice(index).iter().any(|p| stated(p.state))
        || cache.inline_properties(node, index).any(|(_, conditions)| conditions.as_ref().iter().any(|c| matches!(c, DynamicSelector::PseudoState(state) if stated(*state))))
}

/// The declarations that turn `from` into `to`. A property that `to` does not have goes back to what the element has without a rule.
#[must_use]
pub fn difference(from: &Style, to: &Style) -> Style {
    let mut changed: Style = to.iter().filter(|(name, value)| from.get(*name) != Some(value)).map(|(name, value)| (*name, value.clone())).collect();
    for name in from.keys().filter(|name| !to.contains_key(*name)) {
        changed.insert(name, "unset".to_string());
    }
    // A property that stands for several sets them all: what it would set back is written again.
    for (short, parts) in TOGETHER {
        if changed.contains_key(short) {
            changed.extend(to.iter().filter(|(name, _)| parts.iter().any(|part| name.starts_with(part))).map(|(name, value)| (*name, value.clone())));
        }
    }
    changed
}

/// The style of a node. `parent` is the complete style of the element around it: a value that it hands down is not written again. Gives the
/// style to write and the complete one, for the children.
#[must_use]
pub fn style_of(dom: &StyledDom, id: NodeId, parent: Option<&Style>, fonts: &mut dyn Fonts) -> (NodeStyle, Style) {
    let index = id.index();
    let cache: &CssPropertyCache = &dom.css_property_cache.ptr;
    let Some(node) = dom.node_data.as_ref().get(index) else { return Default::default() };
    // The state it was built in (checked, disabled) without what a pointer or a keyboard does.
    let mut rest = dom.styled_nodes.as_ref().get(index).map(|node| node.styled_node_state.clone()).unwrap_or_default();
    rest.hover = false;
    rest.active = false;
    rest.focused = false;
    rest.focus_within = false;
    rest.focus_visible = false;
    rest.seat_focused = false;
    rest.backdrop = false;
    let mut whole = declarations(cache, node, id, &rest, fonts);
    // Every element starts without a style in the page (`base.css`), so its display is always written.
    whole.entry("display").or_insert_with(|| "block".to_string());
    let mut states_of_it = Vec::new();
    if has_states(cache, node, index) {
        for (name, state) in states(&rest) {
            let changed = difference(&whole, &declarations(cache, node, id, &state, fonts));
            // The display that was added above is no change of the app.
            let changed: Style = changed.into_iter().filter(|(name, value)| !(*name == "display" && value == "unset")).collect();
            if !changed.is_empty() {
                states_of_it.push((name, changed));
            }
        }
    }
    let mut written = whole.clone();
    if let Some(parent) = parent {
        for ty in CssPropertyType::ALL.iter().filter(|ty| ty.is_inheritable()) {
            let name = ty.to_str();
            if written.get(name).is_some_and(|value| parent.get(name) == Some(value)) {
                written.remove(name);
            }
        }
    }
    (NodeStyle { rest: written, states: states_of_it }, whole)
}

/// `color:red;width:3px`: a property that stands for several comes before them.
#[must_use]
pub fn text_of(style: &Style) -> String {
    let short = |name: &str| TOGETHER.iter().any(|(short, _)| *short == name);
    let (first, then): (Vec<_>, Vec<_>) = style.iter().partition(|(name, _)| short(name));
    first.into_iter().chain(then).map(|(name, value)| format!("{name}:{value}")).collect::<Vec<_>>().join(";")
}
