//! Test helpers for asserting what a themed widget looks like: resolve a
//! node's inline style the way the cascade does (last match wins) under a
//! given theme and pseudo-state, and walk a widget's tree for the invariants
//! every theme owes - dark twins after their light half, focus rings in both
//! modes, the same accessibility tree whichever theme drew it.

use alloc::{format, string::String, vec::Vec};

use azul_core::dom::{Dom, IdOrClass};
use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions, DynamicSelector, DynamicSelectorContext, DynamicSelectorVec,
        PseudoStateType, ThemeCondition,
    },
    props::{
        basic::{
            animation::AnimationTiming, color::ColorU, AngleValue, Direction, FloatValue,
            PercentageValue,
        },
        property::{CssProperty, CssPropertyType},
        style::{
            ExtendMode, LinearGradient, NormalizedLinearColorStop, NormalizedLinearColorStopVec,
            StyleBackgroundClip, StyleBackgroundContent,
        },
    },
};

use super::UiTheme;

/// Every node of `dom`, depth first, with its path (`root/0/2`).
pub(crate) fn nodes(dom: &Dom) -> Vec<(String, &Dom)> {
    fn walk<'a>(node: &'a Dom, path: String, out: &mut Vec<(String, &'a Dom)>) {
        out.push((path.clone(), node));
        for (i, child) in node.children.as_ref().iter().enumerate() {
            walk(child, format!("{path}/{i}"), out);
        }
    }
    let mut out = Vec::new();
    walk(dom, String::from("root"), &mut out);
    out
}

/// Whether `node` carries the class `name`.
pub(crate) fn has_class(node: &Dom, name: &str) -> bool {
    node.root
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == name))
}

/// The first node (depth first) carrying the class `name`.
pub(crate) fn find<'a>(dom: &'a Dom, name: &str) -> Option<&'a Dom> {
    nodes(dom)
        .into_iter()
        .map(|(_, n)| n)
        .find(|n| has_class(n, name))
}

/// Every node carrying the class `name`.
pub(crate) fn find_all<'a>(dom: &'a Dom, name: &str) -> Vec<&'a Dom> {
    nodes(dom)
        .into_iter()
        .map(|(_, n)| n)
        .filter(|n| has_class(n, name))
        .collect()
}

/// The app theme every probe evaluates under: the one the test builds for,
/// entered explicitly (`theme_blocks::checks::under(theme, ..)`, a
/// `ThemeScope` - what a window does around its DOM build), and the default
/// app theme, flat, outside one. The widget built in the same scope is built
/// for the same theme ([`UiTheme::current`]), so a probe reads the look the
/// build shows.
///
/// ONE rule for every probe - [`resolve`] and everything on it, the
/// `widgets::theme_probe` readers and `theme_blocks::checks` - so a probe on
/// a widget that follows the app theme answers exactly what it answers on
/// the widget pinned to that theme.
#[must_use]
pub(crate) fn probe_theme() -> UiTheme {
    UiTheme::current()
}

/// `conditions` as the app theme `theme` sees them: `None` when they sit in
/// another app theme's block (`@theme(<name>)`, decided by the cascade's own
/// matcher), else the conditions left once the app-theme ones are dropped -
/// what the same declaration carries on a widget pinned to `theme`.
#[must_use]
pub(crate) fn live_conditions(
    conditions: &DynamicSelectorVec,
    theme: UiTheme,
) -> Option<DynamicSelectorVec> {
    let ctx = DynamicSelectorContext::default().with_app_theme(theme.name());
    let mut kept = Vec::new();
    for c in conditions.as_ref() {
        if matches!(c, DynamicSelector::Theme(ThemeCondition::Custom(_))) {
            if !c.matches(&ctx) {
                return None;
            }
        } else {
            kept.push(c.clone());
        }
    }
    Some(DynamicSelectorVec::from_vec(kept))
}

/// Whether a declaration's conditions all hold for a node in the `dark` (or
/// light) theme and in `state` (or at rest), under the app theme the probes
/// evaluate under ([`probe_theme`]) - a widget that follows the app theme
/// carries every theme's `@theme(<name>)` block, and only the live one
/// applies.
fn applies(conds: &DynamicSelectorVec, dark: bool, state: Option<PseudoStateType>) -> bool {
    let Some(live) = live_conditions(conds, probe_theme()) else {
        return false;
    };
    live.as_ref().iter().all(|c| match c {
        DynamicSelector::Mode(azul_css::dynamic_selector::ModeCondition::Dark) => dark,
        DynamicSelector::Mode(azul_css::dynamic_selector::ModeCondition::Light) => !dark,
        // Keyboard focus raises `:focus` and `:focus-visible` together: a
        // probe of the focused state sees the rings declared for either.
        DynamicSelector::PseudoState(s) => {
            Some(*s) == state
                || (*s == PseudoStateType::FocusVisible && state == Some(PseudoStateType::Focus))
        }
        _ => false,
    })
}

/// The value of `ty` on `node` in the `dark` (or light) theme and in `state`
/// (`None`: at rest), resolved last-match-wins over the inline declarations.
pub(crate) fn resolve(
    node: &Dom,
    ty: CssPropertyType,
    dark: bool,
    state: Option<PseudoStateType>,
) -> Option<CssProperty> {
    node.root
        .style
        .iter_inline_properties()
        .filter(|(p, c)| p.get_type() == ty && applies(c, dark, state))
        .map(|(p, _)| p.clone())
        .last()
}

/// The first layer's colour of a `background`, or `None` for a gradient or
/// a system colour.
pub(crate) fn bg_color(p: &CssProperty) -> Option<ColorU> {
    match p {
        CssProperty::BackgroundContent(v) => match v.get_property()?.as_ref().first()? {
            StyleBackgroundContent::Color(c) => Some(*c),
            _ => None,
        },
        _ => None,
    }
}

/// The layers of a `background`.
pub(crate) fn bg_layers(p: &CssProperty) -> Vec<StyleBackgroundContent> {
    match p {
        CssProperty::BackgroundContent(v) => v
            .get_property()
            .map(|b| b.as_ref().to_vec())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The resting background of `node` in the light or dark theme.
pub(crate) fn background(node: &Dom, dark: bool) -> Option<CssProperty> {
    resolve(node, CssPropertyType::BackgroundContent, dark, None)
}

/// The resting text colour of `node` in the light or dark theme.
pub(crate) fn text_color(node: &Dom, dark: bool) -> Option<ColorU> {
    match resolve(node, CssPropertyType::TextColor, dark, None)? {
        CssProperty::TextColor(v) => v.get_property().map(|c| c.inner),
        _ => None,
    }
}

/// The top border colour of `node` in the light or dark theme and `state`.
pub(crate) fn border_top_color(
    node: &Dom,
    dark: bool,
    state: Option<PseudoStateType>,
) -> Option<ColorU> {
    match resolve(node, CssPropertyType::BorderTopColor, dark, state)? {
        CssProperty::BorderTopColor(v) => v.get_property().map(|c| c.inner),
        _ => None,
    }
}

/// Whether `node` shows a focus ring in the light or dark theme: either all
/// four border edges have a width and focusing changes each edge's colour to
/// an opaque one ([`has_border_ring`]), or focusing lays an opaque inset /
/// outset shadow ring over the box ([`has_shadow_ring`] - the ring a joined
/// button bar uses, whose inner items share their side borders).
pub(crate) fn has_focus_ring(node: &Dom, dark: bool) -> bool {
    has_border_ring(node, dark) || has_shadow_ring(node, dark)
}

/// The border form of [`has_focus_ring`].
pub(crate) fn has_border_ring(node: &Dom, dark: bool) -> bool {
    use CssPropertyType as T;
    let edges = [
        (T::BorderTopWidth, T::BorderTopColor),
        (T::BorderRightWidth, T::BorderRightColor),
        (T::BorderBottomWidth, T::BorderBottomColor),
        (T::BorderLeftWidth, T::BorderLeftColor),
    ];
    edges.iter().all(|(w, c)| {
        let has_width = resolve(node, *w, dark, Some(PseudoStateType::Focus)).is_some();
        let rest = resolve(node, *c, dark, None);
        let focus = resolve(node, *c, dark, Some(PseudoStateType::Focus));
        let opaque = focus.as_ref().and_then(border_color).is_some_and(|c| c.a > 0);
        has_width && opaque && focus != rest
    })
}

/// The colour of a border-colour declaration.
pub(crate) fn border_color(p: &CssProperty) -> Option<ColorU> {
    match p {
        CssProperty::BorderTopColor(v) => v.get_property().map(|c| c.inner),
        CssProperty::BorderRightColor(v) => v.get_property().map(|c| c.inner),
        CssProperty::BorderBottomColor(v) => v.get_property().map(|c| c.inner),
        CssProperty::BorderLeftColor(v) => v.get_property().map(|c| c.inner),
        _ => None,
    }
}

/// The shadow form of [`has_focus_ring`]: a box-shadow declared for `:focus`
/// in that mode, opaque, with a spread or blur, that the resting box does
/// not have.
pub(crate) fn has_shadow_ring(node: &Dom, dark: bool) -> bool {
    use CssPropertyType as T;
    [T::BoxShadowTop, T::BoxShadowRight, T::BoxShadowBottom, T::BoxShadowLeft]
        .iter()
        .any(|ty| {
            let focus = resolve(node, *ty, dark, Some(PseudoStateType::Focus));
            let rest = resolve(node, *ty, dark, None);
            let ringed = focus.as_ref().and_then(shadow_color_and_reach).is_some_and(
                |(c, reach)| c.a > 0 && reach,
            );
            ringed && focus != rest
        })
}

/// The colour of a box-shadow declaration, and whether it reaches past a
/// hairline (a spread or a blur).
pub(crate) fn shadow_color_and_reach(p: &CssProperty) -> Option<(ColorU, bool)> {
    let v = match p {
        CssProperty::BoxShadowTop(v)
        | CssProperty::BoxShadowRight(v)
        | CssProperty::BoxShadowBottom(v)
        | CssProperty::BoxShadowLeft(v) => v,
        _ => return None,
    };
    let s = v.get_property()?.as_ref();
    let reach = s.spread_radius.inner.number.get() > 0.0 || s.blur_radius.inner.number.get() > 0.0;
    Some((s.color, reach))
}

/// The focus-ring colour of `node` in the light or dark theme: the top
/// border's colour under `:focus`, or the focus shadow's. A double ring
/// (flora's: the accent band two pixels off the border, over a gap in the
/// leaf's colour) is two focus shadows; its colour is the band's, the one
/// that reaches furthest (the first such, on a tie).
pub(crate) fn focus_ring_color(node: &Dom, dark: bool) -> Option<ColorU> {
    use CssPropertyType as T;
    let focus = Some(PseudoStateType::Focus);
    if has_border_ring(node, dark) {
        return resolve(node, T::BorderTopColor, dark, focus).as_ref().and_then(border_color);
    }
    [T::BoxShadowTop, T::BoxShadowRight, T::BoxShadowBottom, T::BoxShadowLeft]
        .iter()
        .filter_map(|ty| {
            let f = resolve(node, *ty, dark, focus)?;
            if Some(&f) == resolve(node, *ty, dark, None).as_ref() {
                return None;
            }
            let (color, _) = shadow_color_and_reach(&f)?;
            Some((shadow_extent(&f), color))
        })
        .fold(None, |best: Option<(f32, ColorU)>, (extent, color)| match best {
            Some(b) if b.0 >= extent => Some(b),
            _ => Some((extent, color)),
        })
        .map(|(_, color)| color)
}

/// How far a box-shadow declaration reaches past the box: its spread plus
/// its blur (0 for anything else).
fn shadow_extent(p: &CssProperty) -> f32 {
    match p {
        CssProperty::BoxShadowTop(v)
        | CssProperty::BoxShadowRight(v)
        | CssProperty::BoxShadowBottom(v)
        | CssProperty::BoxShadowLeft(v) => v.get_property().map_or(0.0, |s| {
            let s = s.as_ref();
            s.spread_radius.inner.number.get() + s.blur_radius.inner.number.get()
        }),
        _ => 0.0,
    }
}

/// Every node of `dom` a user can Tab to. A roving group's other items
/// (`NoKeyboardFocus`) are reached by arrow keys, so a widget's own tests
/// check those by class; a `NoKeyboardFocus` window root is never ringed.
pub(crate) fn focusable(dom: &Dom) -> Vec<(String, &Dom)> {
    use azul_core::dom::TabIndex;
    nodes(dom)
        .into_iter()
        .filter(|(_, n)| {
            matches!(
                n.root.get_tab_index(),
                Some(TabIndex::Auto | TabIndex::OverrideInParent(_))
            )
        })
        .collect()
}

/// The accessibility tree as a flat list: every node that declares an
/// accessibility info or a tab index, in tree order. Two themes of one
/// widget must produce the same list.
pub(crate) fn a11y_outline(dom: &Dom) -> Vec<String> {
    nodes(dom)
        .into_iter()
        .filter_map(|(_, n)| {
            let a11y = n.root.get_accessibility_info();
            let tab = n.root.get_tab_index();
            if a11y.is_none() && tab.is_none() {
                None
            } else {
                Some(format!("{a11y:?} / {tab:?}"))
            }
        })
        .collect()
}

/// The theme-pair invariant (`widgets::theme_pairs`) over one tree: every
/// dark twin has a light declaration of the same property BEFORE it, with the
/// same other conditions (`beside_the_mode`). Returns one message per
/// violation.
pub(crate) fn half_pairs(dom: &Dom) -> Vec<String> {
    let mut out = Vec::new();
    for (path, node) in nodes(dom) {
        let props: Vec<CssPropertyWithConditions> = node
            .root
            .style
            .iter_inline_properties()
            .map(|(p, c)| CssPropertyWithConditions {
                property: p.clone(),
                apply_if: c.clone(),
            })
            .collect();
        for (i, twin) in props.iter().enumerate() {
            if !twin.is_dark_twin() {
                continue;
            }
            let ty = twin.property.get_type();
            let when = twin.beside_the_mode();
            let at = props.iter().position(|p| {
                p.property.get_type() == ty && !p.is_dark_twin() && p.beside_the_mode() == when
            });
            match at {
                None => out.push(format!("{path}: dark {ty:?} {when:?} has no light half")),
                Some(j) if j > i => {
                    out.push(format!("{path}: dark {ty:?} {when:?} comes before its light half"))
                }
                Some(_) => {}
            }
        }
    }
    out
}

/// An interactive state (`:hover`, `:active`, `:focus`) the node declares
/// for a property but that a later RESTING declaration of the same property
/// beats in that state - typically a resting dark twin pushed after the state
/// rules (it matches in every state, so it wins). One message per property,
/// mode and state where that happens.
pub(crate) fn shadowed_states(dom: &Dom) -> Vec<String> {
    use PseudoStateType::{Active, Focus, Hover};
    fn has_state(c: &DynamicSelectorVec, state: PseudoStateType) -> bool {
        c.as_ref()
            .iter()
            .any(|s| matches!(s, DynamicSelector::PseudoState(x) if *x == state))
    }
    let mut out = Vec::new();
    for (path, node) in nodes(dom) {
        let props: Vec<(CssProperty, DynamicSelectorVec)> = node
            .root
            .style
            .iter_inline_properties()
            .map(|(p, c)| (p.clone(), c.clone()))
            .collect();
        let mut types: Vec<CssPropertyType> = props.iter().map(|(p, _)| p.get_type()).collect();
        types.sort_unstable();
        types.dedup();
        for ty in types {
            for dark in [false, true] {
                for state in [Hover, Active, Focus] {
                    // Walk the declarations that apply in this state and mode
                    // in order: the last one wins.
                    let mut declared = false;
                    let mut winner_is_state = false;
                    for (p, c) in &props {
                        if p.get_type() != ty || !applies(c, dark, Some(state)) {
                            continue;
                        }
                        let is_state = has_state(c, state);
                        declared |= is_state;
                        winner_is_state = is_state;
                    }
                    if declared && !winner_is_state {
                        out.push(format!(
                            "{path}: {ty:?} {state:?} (dark: {dark}) is shadowed by a later \
                             resting declaration"
                        ));
                    }
                }
            }
        }
    }
    out
}

/// Asserts the invariants every themed tree owes, with `what` in the
/// message: no half pairs, no shadowed states, and every focusable node
/// ringed in both modes.
pub(crate) fn assert_theme_invariants(what: &str, dom: &Dom) {
    let halves = half_pairs(dom);
    assert!(halves.is_empty(), "{what}: half pairs:\n  {}", halves.join("\n  "));
    let shadowed = shadowed_states(dom);
    assert!(shadowed.is_empty(), "{what}: shadowed states:\n  {}", shadowed.join("\n  "));
    for (path, node) in focusable(dom) {
        assert!(has_focus_ring(node, false), "{what}: {path} has no light focus ring");
        assert!(has_focus_ring(node, true), "{what}: {path} has no dark focus ring");
    }
}

// ==== a widget paints only its theme's colours ====

/// Every colour one declaration paints: a fill (every stop of a gradient), an
/// ink, a border, a shadow. A `system:` colour is the desktop's and counts
/// for no theme.
pub(crate) fn colours_of(p: &CssProperty) -> Vec<ColorU> {
    use azul_css::props::basic::color::ColorOrSystem;
    let stop = |c: &ColorOrSystem| match c {
        ColorOrSystem::Color(c) => Some(*c),
        ColorOrSystem::System(_) => None,
    };
    match p {
        CssProperty::BackgroundContent(v) => v
            .get_property()
            .map(|layers| {
                layers
                    .as_ref()
                    .iter()
                    .flat_map(|layer| match layer {
                        StyleBackgroundContent::Color(c) => alloc::vec![*c],
                        StyleBackgroundContent::LinearGradient(g) => {
                            g.stops.as_ref().iter().filter_map(|s| stop(&s.color)).collect()
                        }
                        StyleBackgroundContent::RadialGradient(g) => {
                            g.stops.as_ref().iter().filter_map(|s| stop(&s.color)).collect()
                        }
                        StyleBackgroundContent::ConicGradient(g) => {
                            g.stops.as_ref().iter().filter_map(|s| stop(&s.color)).collect()
                        }
                        _ => Vec::new(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        CssProperty::TextColor(v) => v.get_property().map(|c| c.inner).into_iter().collect(),
        p => border_color(p)
            .or_else(|| shadow_color_and_reach(p).map(|(c, _)| c))
            .into_iter()
            .collect(),
    }
}

/// Every colour a theme module declares for the widgets: its palette by day
/// and by night, and the faces and states it names on top of it - what
/// [`foreign_colours`] measures a widget's paint against.
pub(crate) fn theme_colours(theme: UiTheme) -> Vec<ColorU> {
    match theme {
        UiTheme::Flat => {
            use super::flat::*;
            alloc::vec![
                LIGHT_PG, LIGHT_SUR, LIGHT_DESK, LIGHT_STRIP, LIGHT_TRACK, LIGHT_BD, LIGHT_BD2,
                LIGHT_BD3, LIGHT_BD4, LIGHT_BD5, LIGHT_SEP, LIGHT_SEP2, LIGHT_INK, LIGHT_INK2,
                LIGHT_INTRO, LIGHT_SOFT1, LIGHT_SOFT2, LIGHT_SOFT3, LIGHT_ICON, LIGHT_RT,
                LIGHT_RB, LIGHT_HT, LIGHT_HB, LIGHT_PT, LIGHT_PB, LIGHT_FLD, LIGHT_FLD2,
                LIGHT_DISBG, LIGHT_DISTX, LIGHT_QT, LIGHT_QT2, LIGHT_ACC, LIGHT_DEEP,
                LIGHT_SOFT, LIGHT_GLOW, LIGHT_ON_ACC, DARK_PG, DARK_SUR, DARK_DESK, DARK_STRIP,
                DARK_TRACK, DARK_BD, DARK_BD2, DARK_BD3, DARK_BD4, DARK_BD5, DARK_SEP,
                DARK_SEP2, DARK_INK, DARK_INK2, DARK_INTRO, DARK_SOFT1, DARK_SOFT2, DARK_SOFT3,
                DARK_ICON, DARK_RT, DARK_RB, DARK_HT, DARK_HB, DARK_PT, DARK_PB, DARK_FLD,
                DARK_FLD2, DARK_DISBG, DARK_DISTX, DARK_QT, DARK_QT2, DARK_ACC, DARK_DEEP,
                DARK_SOFT, DARK_GLOW, DARK_ON_ACC,
                // Office 2010's faces.
                LIGHT_HOVER_BORDER, DARK_HOVER_BORDER, LIGHT_PRESSED_BORDER,
                DARK_PRESSED_BORDER, LIGHT_SELECTION_TOP, LIGHT_SELECTION_BOTTOM,
                LIGHT_SELECTION_BORDER, DARK_SELECTION_TOP, DARK_SELECTION_BOTTOM,
                DARK_SELECTION_BORDER,
                // The row and field states.
                LIGHT_ROW_HOVER, DARK_ROW_HOVER, LIGHT_OPTION_HOVER, FIELD_RING,
                // The list's own header and row states.
                LIGHT_LIST_HEADER_HOVER_LINE, LIGHT_LIST_HEADER_HOVER_TOP,
                LIGHT_LIST_HEADER_HOVER_MID, LIGHT_LIST_HEADER_HOVER_BOTTOM,
                LIGHT_LIST_HEADER_PRESSED, LIGHT_LIST_HEADER_PRESSED_BORDER,
                LIGHT_LIST_HEADER_PRESSED_SHADOW, LIGHT_LIST_ROW_HOVER_BORDER,
            ]
        }
        UiTheme::Flora => {
            use super::flora::*;
            alloc::vec![
                LIGHT_PG, LIGHT_SUR, LIGHT_DESK, LIGHT_STRIP, LIGHT_TRACK, LIGHT_BD, LIGHT_BD2,
                LIGHT_BD3, LIGHT_BD4, LIGHT_BD5, LIGHT_SEP, LIGHT_SEP2, LIGHT_INK, LIGHT_INK2,
                LIGHT_INTRO, LIGHT_SOFT1, LIGHT_SOFT2, LIGHT_SOFT3, LIGHT_ICON, LIGHT_RT,
                LIGHT_RB, LIGHT_HT, LIGHT_HB, LIGHT_PT, LIGHT_PB, LIGHT_FLD, LIGHT_FLD2,
                LIGHT_DISBG, LIGHT_DISTX, LIGHT_QT, LIGHT_QT2, LIGHT_ACC, LIGHT_DEEP,
                LIGHT_SOFT, LIGHT_GLOW, LIGHT_ON_ACC, DARK_PG, DARK_SUR, DARK_DESK, DARK_STRIP,
                DARK_TRACK, DARK_BD, DARK_BD2, DARK_BD3, DARK_BD4, DARK_BD5, DARK_SEP,
                DARK_SEP2, DARK_INK, DARK_INK2, DARK_INTRO, DARK_SOFT1, DARK_SOFT2, DARK_SOFT3,
                DARK_ICON, DARK_RT, DARK_RB, DARK_HT, DARK_HB, DARK_PT, DARK_PB, DARK_FLD,
                DARK_FLD2, DARK_DISBG, DARK_DISTX, DARK_QT, DARK_QT2, DARK_ACC, DARK_DEEP,
                DARK_SOFT, DARK_GLOW, DARK_ON_ACC,
                // The metal: the rule, the rolled bead, the turn colour.
                TAB_METAL, METAL_LIT, METAL_ROLL, METAL_GLINT, METAL_DIM, METAL_SHADE,
            ]
        }
    }
}

/// Every colour `dom` paints (its nodes' inline declarations live under the
/// app theme the probes evaluate under, [`probe_theme`]) that is not one of
/// `theme`'s ([`theme_colours`]), one line each: `<path> <property>:
/// <colour>`. A colour matches by its RGB - a wash is a palette colour at an
/// alpha, and a spin keeps the alpha - and a transparent one is nothing at
/// all (a ring slot).
pub(crate) fn foreign_colours(dom: &Dom, theme: UiTheme) -> Vec<String> {
    let palette = theme_colours(theme);
    let is_theirs = |c: ColorU| {
        c.a == 0 || palette.iter().any(|p| p.r == c.r && p.g == c.g && p.b == c.b)
    };
    let mut out = Vec::new();
    for (path, node) in nodes(dom) {
        for (p, conds) in node.root.style.iter_inline_properties() {
            let Some(live) = live_conditions(conds, probe_theme()) else {
                continue;
            };
            // With "differentiate without color" turned on in the system, a selected row gets a bar. It is black or
            // white in every theme, so it is allowed here.
            if super::decl::selected_mark().iter().any(|mark| mark.property == *p && mark.apply_if == live) {
                continue;
            }
            for c in colours_of(p) {
                if !is_theirs(c) {
                    out.push(format!("{path} {:?}: {c:?}", p.get_type()));
                }
            }
        }
    }
    out
}

// ==== R5: a widget's structure is its BASE, never a theme's ====

/// The properties that lay a widget out. They are the same in every theme,
/// so they belong to the widget's BASE (unconditioned, live under flat,
/// flora and any future theme), never inside a `@theme(<name>)` block (user
/// ruling 2026-09-29: the rules that apply to all themes go outside the
/// `@theme` blocks). What a theme owns is paint and metrics: colours,
/// backgrounds, borders, radii, shadows, fonts, padding, gaps and sizes.
pub(crate) static STRUCTURE_PROPERTIES: &[CssPropertyType] = &[
    CssPropertyType::Display,
    CssPropertyType::Position,
    CssPropertyType::Float,
    CssPropertyType::BoxSizing,
    CssPropertyType::FlexDirection,
    CssPropertyType::FlexWrap,
    CssPropertyType::FlexGrow,
    CssPropertyType::FlexShrink,
    CssPropertyType::JustifyContent,
    CssPropertyType::AlignItems,
    CssPropertyType::AlignContent,
    CssPropertyType::AlignSelf,
    CssPropertyType::OverflowX,
    CssPropertyType::OverflowY,
    CssPropertyType::Cursor,
    CssPropertyType::UserSelect,
    CssPropertyType::WhiteSpace,
    CssPropertyType::TextOverflow,
];

/// A structure declaration a widget's themes REALLY draw differently, which
/// may stay inside its theme's block: the class of the node (or the
/// selector of the component-sheet rule), the property, and why.
pub(crate) type ThemedStructure = (&'static str, CssPropertyType, &'static str);

/// Every structure declaration of `dom` (its nodes' inline styles and
/// component sheets) that sits inside an app theme's `@theme(<name>)` block
/// and is not `allowed`, one line each: `<path> .<class> <property>
/// @theme(<name>)`, or `<path> sheet <selector> ...` for a sheet's rule.
pub(crate) fn themed_structure(dom: &Dom, allowed: &[ThemedStructure]) -> Vec<String> {
    let mut out = Vec::new();
    for (path, node) in nodes(dom) {
        let classes: Vec<String> = node
            .root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .filter_map(|c| match c {
                IdOrClass::Class(s) => Some(String::from(s.as_str())),
                IdOrClass::Id(_) => None,
            })
            .collect();
        let sheets = core::iter::once((true, &node.root.style))
            .chain(node.css.as_slice().iter().map(|css| (false, css)));
        for (inline, css) in sheets {
            for rule in css.rules.as_slice() {
                let Some(theme) = rule.conditions.as_slice().iter().find_map(|c| match c {
                    DynamicSelector::Theme(ThemeCondition::Custom(name)) => Some(name.as_str()),
                    _ => None,
                }) else {
                    continue;
                };
                let selector = format!("{}", rule.path);
                for d in rule.declarations.as_slice() {
                    let Some(ty) = d.get_type() else { continue };
                    if !STRUCTURE_PROPERTIES.contains(&ty) {
                        continue;
                    }
                    let is_allowed = allowed.iter().any(|(who, t, _why)| {
                        *t == ty
                            && if inline {
                                classes.iter().any(|c| c.as_str() == *who)
                            } else {
                                selector.contains(*who)
                            }
                    });
                    if is_allowed {
                        continue;
                    }
                    let whom = if inline {
                        format!(".{}", classes.first().map_or("<no class>", String::as_str))
                    } else {
                        format!("sheet {selector}")
                    };
                    out.push(format!("{path} {whom} {ty:?} @theme({theme})"));
                }
            }
        }
    }
    out
}

/// The structure declarations of one node, as `(property, value, conditions)`
/// lines (its inline style, then its component sheets), the `allowed` ones
/// left out.
fn structure_of(node: &Dom, allowed: &[ThemedStructure]) -> Vec<String> {
    let ids_and_classes = node.root.get_ids_and_classes();
    let classes: Vec<&str> = ids_and_classes
        .as_ref()
        .iter()
        .filter_map(|c| match c {
            IdOrClass::Class(s) => Some(s.as_str()),
            IdOrClass::Id(_) => None,
        })
        .collect();
    let mut out = Vec::new();
    let sheets = core::iter::once((true, &node.root.style))
        .chain(node.css.as_slice().iter().map(|css| (false, css)));
    for (inline, css) in sheets {
        for rule in css.rules.as_slice() {
            let selector = format!("{}", rule.path);
            for d in rule.declarations.as_slice() {
                let Some(ty) = d.get_type() else { continue };
                if !STRUCTURE_PROPERTIES.contains(&ty) {
                    continue;
                }
                let is_allowed = allowed.iter().any(|(who, t, _why)| {
                    *t == ty
                        && if inline {
                            classes.iter().any(|c| c == who)
                        } else {
                            selector.contains(*who)
                        }
                });
                if !is_allowed {
                    let whom = if inline { String::from("inline") } else { selector.clone() };
                    out.push(format!("{whom} {d:?} {:?}", rule.conditions.as_slice()));
                }
            }
        }
    }
    out
}

/// Where the structure of `a` and `b` - one widget built in two themes -
/// differs, one line each: nodes pair by position, and where a child count
/// differs the rest of that subtree is the theme's own (a part only one
/// theme draws, as flora's spinner spokes).
fn structure_differences(a: &Dom, b: &Dom, allowed: &[ThemedStructure]) -> Vec<String> {
    fn walk(a: &Dom, b: &Dom, path: String, allowed: &[ThemedStructure], out: &mut Vec<String>) {
        let (sa, sb) = (structure_of(a, allowed), structure_of(b, allowed));
        if sa != sb {
            out.push(format!("{path}: {sa:?}\n    vs {sb:?}"));
        }
        let (ca, cb) = (a.children.as_ref(), b.children.as_ref());
        if ca.len() == cb.len() {
            for (i, (x, y)) in ca.iter().zip(cb).enumerate() {
                walk(x, y, format!("{path}/{i}"), allowed, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(a, b, String::from("root"), allowed, &mut out);
    out
}

std::thread_local! {
    /// The DOMs [`assert_structure_is_shared`] was handed and has not yet
    /// compared with their other theme's build, by call site and what.
    static STRUCTURE_SEEN: core::cell::RefCell<Vec<(String, Dom)>> =
        const { core::cell::RefCell::new(Vec::new()) };
}

/// Asserts that `dom` - a widget built in one app theme - declares its
/// structure in its base: no [`STRUCTURE_PROPERTIES`] inside a `@theme`
/// block, and the same structure as the same widget built in the other
/// theme, except the `allowed` declarations.
///
/// A test hands the widget built in each theme in turn, from one call site
/// (`for t in BOTH { .. assert_structure_is_shared(&format!(".. {t}"), ..) }`):
/// the first build waits under its call site and `what` (the theme names
/// taken out), the second is compared with it.
#[track_caller]
pub(crate) fn assert_structure_is_shared(what: &str, dom: &Dom, allowed: &[ThemedStructure]) {
    let themed = themed_structure(dom, allowed);
    assert!(
        themed.is_empty(),
        "{what}: structure inside a theme block (make it the widget's base, or allow it with \
         the reason the themes differ):\n  {}",
        themed.join("\n  ")
    );
    let at = core::panic::Location::caller();
    let mut key = format!("{}:{}:{}", at.file(), at.line(), what);
    for theme in UiTheme::ALL {
        key = key.replace(theme.name(), "");
    }
    let other = STRUCTURE_SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        if let Some(i) = seen.iter().position(|(k, _)| *k == key) {
            Some(seen.swap_remove(i).1)
        } else {
            seen.push((key, dom.clone()));
            None
        }
    });
    if let Some(other) = other {
        let differs = structure_differences(&other, dom, allowed);
        assert!(
            differs.is_empty(),
            "{what}: the themes lay the widget out differently (make it the widget's base, or \
             allow it with the reason the themes differ):\n  {}",
            differs.join("\n  ")
        );
    }
}

// ==== flora.css's metal and motion, as the stylesheet writes them ====
//
// What the flora tab rows are held to: the website's own values, transcribed
// here once and apart from the theme module that cuts the tabs from them, so
// a test compares the widget with the stylesheet rather than with itself.

/// A colour stop as flora.css writes one - `rgba(r, g, b, a) <percent>%` -
/// its alpha rounded the way the CSS parser rounds it.
fn css_stop(percent: isize, (r, g, b): (u8, u8, u8), alpha: f32) -> NormalizedLinearColorStop {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=255
    let a = (alpha * 255.0).round() as u8;
    NormalizedLinearColorStop::new(PercentageValue::const_new(percent), ColorU::new(r, g, b, a))
}

/// `linear-gradient(<degrees>deg, <stops>)`.
fn css_linear(degrees: isize, stops: Vec<NormalizedLinearColorStop>) -> StyleBackgroundContent {
    StyleBackgroundContent::LinearGradient(LinearGradient {
        direction: Direction::Angle(AngleValue::const_deg(degrees)),
        extend_mode: ExtendMode::Clamp,
        stops: NormalizedLinearColorStopVec::from_vec(stops),
    })
}

/// `--fl-metal-turn`: the value the ribbon has where the rule turns up the tab.
static FLORA_CSS_METAL_TURN: (u8, u8, u8) = (198, 178, 121);

/// `--fl-rule-metal-bg`, the rule that closes a tab strip: brass at half
/// alpha at both ends, the bright glint at a third and at two thirds, a
/// darker roll between them.
pub(crate) fn flora_css_rule_metal() -> StyleBackgroundContent {
    let (shade, glint, dim) = ((122, 112, 82), (239, 235, 211), (162, 146, 95));
    css_linear(
        90,
        alloc::vec![
            css_stop(0, shade, 0.5),
            css_stop(16, FLORA_CSS_METAL_TURN, 0.95),
            css_stop(32, glint, 1.0),
            css_stop(50, dim, 0.9),
            css_stop(68, glint, 1.0),
            css_stop(84, FLORA_CSS_METAL_TURN, 0.95),
            css_stop(100, shade, 0.5),
        ],
    )
}

/// `--fl-rolled-tab`, the bead the selected tab's metal is cut from: lit at
/// its head, arriving at `--fl-metal-turn` at the cove's tangent -
/// `calc(100% - var(--fl-cove-o))`, `--fl-cove-o` being 12px + 2px - and
/// holding it to the foot.
pub(crate) fn flora_css_rolled_tab() -> StyleBackgroundContent {
    let mut at_the_tangent = css_stop(100, FLORA_CSS_METAL_TURN, 1.0);
    at_the_tangent.offset_px = FloatValue::const_new(-14);
    css_linear(
        180,
        alloc::vec![
            css_stop(0, (0xFF, 0xFD, 0xF3), 1.0),
            css_stop(22, (0xE4, 0xDC, 0xB8), 1.0),
            at_the_tangent,
            css_stop(100, FLORA_CSS_METAL_TURN, 1.0),
        ],
    )
}

/// `.fl-tab-runout-l` (`left`) or `-r`: the rule easing into the turn
/// colour beside a foot - `--fl-metal-turn-0` at its far end.
pub(crate) fn flora_css_runout(left: bool) -> StyleBackgroundContent {
    css_linear(
        if left { 90 } else { 270 },
        alloc::vec![
            css_stop(0, FLORA_CSS_METAL_TURN, 0.0),
            css_stop(100, FLORA_CSS_METAL_TURN, 1.0),
        ],
    )
}

/// The `background-clip` boxes of `node` in that mode and state, in the
/// layers' paint order; empty when it declares none.
pub(crate) fn background_clips(
    node: &Dom,
    dark: bool,
    state: Option<PseudoStateType>,
) -> Vec<StyleBackgroundClip> {
    match resolve(node, CssPropertyType::BackgroundClip, dark, state) {
        Some(CssProperty::BackgroundClip(v)) => v
            .get_property()
            .map(|clips| clips.as_ref().to_vec())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The fades `node` declares in `state` - azul spells a transition as an
/// `animation` naming the property - as (property, milliseconds, timing).
pub(crate) fn fades(
    node: &Dom,
    state: Option<PseudoStateType>,
) -> Vec<(String, u32, AnimationTiming)> {
    match resolve(node, CssPropertyType::Animation, false, state) {
        Some(CssProperty::Animation(v)) => v
            .get_property()
            .map(|list| {
                list.as_ref()
                    .iter()
                    .map(|a| (String::from(a.name.as_str()), a.duration.millis(), a.timing))
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod structure_tests {
    use azul_core::dom::Dom;
    use azul_css::{
        dynamic_selector::CssPropertyWithConditions,
        props::{
            layout::{LayoutDisplay, LayoutFlexDirection},
            property::{CssProperty, CssPropertyType},
        },
    };

    use super::{assert_structure_is_shared, structure_differences, UiTheme};

    fn look(direction: LayoutFlexDirection) -> Dom {
        Dom::create_div()
            .with_class("probe".into())
            .with_css_props(
                vec![
                    CssPropertyWithConditions::simple(CssProperty::const_display(
                        LayoutDisplay::Flex,
                    )),
                    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
                        direction,
                    )),
                ]
                .into(),
            )
    }

    #[test]
    fn a_structure_both_themes_declare_alike_is_shared() {
        let (a, b) = (look(LayoutFlexDirection::Row), look(LayoutFlexDirection::Row));
        assert!(structure_differences(&a, &b, &[]).is_empty());
    }

    #[test]
    fn a_structure_the_themes_declare_apart_is_reported_unless_allowed() {
        let (a, b) = (look(LayoutFlexDirection::Row), look(LayoutFlexDirection::Column));
        let differs = structure_differences(&a, &b, &[]);
        assert_eq!(differs.len(), 1, "{differs:?}");
        let allowed = [("probe", CssPropertyType::FlexDirection, "the probe differs")];
        assert!(structure_differences(&a, &b, &allowed).is_empty());
    }

    /// One call site handed both themes' builds compares them.
    #[test]
    #[should_panic(expected = "lay the widget out differently")]
    fn the_assert_compares_the_two_themes_builds_of_one_call_site() {
        for t in [UiTheme::Flat, UiTheme::Flora] {
            let dom = look(if t == UiTheme::Flat {
                LayoutFlexDirection::Row
            } else {
                LayoutFlexDirection::Column
            });
            assert_structure_is_shared(&format!("probe built for {}", t.name()), &dom, &[]);
        }
    }
}
