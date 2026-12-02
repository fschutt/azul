//! A widget's layout defaults sit BELOW what an app says about the widget.
//!
//! A widget declares its look in the inline style of its root: the size of a switch, the 200 px of a
//! slider, `flex-grow: 0` of a fixed-size control, the least height of a field. A node's inline style
//! beats every rule matched to it, `Dom::with_css`'s included (the cascade offers the node's own
//! declaration first and a rule takes over only from a HIGHER priority), so
//! `Slider::create(..).dom().with_css("width: 100%")` stayed 200 px wide whatever the app said, and so
//! did every widget that declares its size, its growth or its place on the cross axis.
//!
//! [`defaults_below_the_apps_css`] is the answer for the layout part of the style (the engine's own
//! pattern for a default an app must be able to change: `text_input::field_font_default` gives the
//! field its font size below every style the app gives it). The size and flex declarations of the
//! root's own style become presentational hints: the cascade ranks them above the engine's and the
//! system's defaults and BELOW the app's stylesheets (`rule_priority::AUTHOR`) and its `with_css`
//! (`rule_priority::INLINE`). A paint declaration (a colour, a border, a shadow) and every state
//! (`:hover`, `:active`) or condition (`@theme`, `@media`) stays inline: the widget keeps its look,
//! the app changes where and how big it is.

use azul_core::dom::Dom;
use azul_css::{
    css::{rule_priority, CssDeclaration},
    props::property::CssProperty,
};

/// Whether `declaration` is a layout default an app may want to change: a size, how the box grows or
/// shrinks, where it sits on the cross axis.
const fn is_layout_default(declaration: &CssDeclaration) -> bool {
    matches!(
        declaration,
        CssDeclaration::Static(
            CssProperty::Width(_)
                | CssProperty::Height(_)
                | CssProperty::MinWidth(_)
                | CssProperty::MinHeight(_)
                | CssProperty::MaxWidth(_)
                | CssProperty::MaxHeight(_)
                | CssProperty::FlexGrow(_)
                | CssProperty::FlexShrink(_)
                | CssProperty::FlexBasis(_)
                | CssProperty::AlignSelf(_)
        )
    )
}

/// `dom` with the layout defaults of its root (the unconditional size and flex declarations of its
/// own style) moved below the app's css: an app's `.dom().with_css(..)` and its stylesheets win
/// over them. Everything else in the style, and the style of every other node, stays as it is.
#[must_use]
pub(crate) fn defaults_below_the_apps_css(mut dom: Dom) -> Dom {
    let mut rules = core::mem::take(&mut dom.root.style.rules).into_library_owned_vec();
    for rule in &mut rules {
        if rule.priority == rule_priority::INLINE
            && rule.conditions.as_ref().is_empty()
            && !rule.declarations.as_ref().is_empty()
            && rule.declarations.as_ref().iter().all(is_layout_default)
        {
            rule.priority = rule_priority::PRESENTATIONAL;
        }
    }
    dom.root.style.rules = rules.into();
    dom
}

#[cfg(test)]
#[path = "ua_layout_test.rs"]
mod ua_layout_test;
