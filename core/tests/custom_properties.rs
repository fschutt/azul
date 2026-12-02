//! Integration tests for cascade-level CSS custom properties (`--name`) and `var(--name, fallback)`.
//!
//! Verifies live selector-context resolution, multi-sheet inheritance, conditional rules,
//! invalidation flags, and agreement between the compact cache and `CssPropertyCache::get_property`.

use azul_core::{
    diff::compute_node_changes,
    dom::{Dom, NodeData, NodeId},
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::{
    css::Css,
    dynamic_selector::DynamicSelectorContext,
    props::property::{parse_css_property, CssProperty, CssPropertyType},
};

// Helpers

fn ctx(theme: azul_css::system::DarkLightMode) -> DynamicSelectorContext {
    DynamicSelectorContext {
        mode: theme,
        ..Default::default()
    }
}

/// Parses each stylesheet independently and concatenates their rules into a single `Css`
/// so no parse-time variable substitution occurs across sheets.
fn sheets(sources: &[&str]) -> Css {
    let mut rules = Vec::new();
    for s in sources {
        rules.extend(Css::from_string((*s).into()).rules.into_library_owned_vec());
    }
    Css::new(rules)
}

/// A node whose own (inline) style is `style`, the way a widget writes it.
fn inline(style: &str) -> Dom {
    Dom::create_div().with_style(Css::parse_inline(style))
}

fn styled(mut dom: Dom, css: Css, theme: azul_css::system::DarkLightMode) -> StyledDom {
    StyledDom::create_with_context(&mut dom, css, Some(ctx(theme)))
}

/// `0xRRGGBBAA` color encoding used by the compact cache.
const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    (r << 24) | (g << 16) | (b << 8) | 0xFF
}

/// Returns the node's resolved text color from the layout/paint fast path.
fn color(sd: &StyledDom, node: usize) -> u32 {
    sd.get_css_property_cache()
        .compact_cache
        .as_ref()
        .expect("the compact cache is built at creation")
        .tier2b_text[node]
        .text_color
}

/// The node's resolved width on the layout fast path (raw encoding: compare
/// against a reference DOM, never against a hand-decoded number).
fn width(sd: &StyledDom, node: usize) -> u32 {
    sd.get_css_property_cache()
        .compact_cache
        .as_ref()
        .expect("the compact cache is built at creation")
        .tier2_dims[node]
        .width
}

/// The node's value of `ty` in `state`, through the slow path the painter
/// uses for a node in a pseudo-state.
fn slow(sd: &StyledDom, node: usize, state: StyledNodeState, ty: CssPropertyType) -> CssProperty {
    let node_id = NodeId::new(node);
    let container = sd.node_data.as_container();
    let node_data = &container[node_id];
    sd.get_css_property_cache()
        .get_property(node_data, &node_id, &state, &ty)
        .cloned()
        .unwrap_or_else(|| panic!("node {node} resolves no {ty:?}"))
}

fn parsed(ty: CssPropertyType, value: &str) -> CssProperty {
    parse_css_property(ty, value).unwrap_or_else(|e| panic!("{value:?}: {e:?}"))
}

// Dynamic context restyling

/// Verifies an inline `var()` consumer follows `@theme(dark)`/`@theme(light)` definitions
/// across stylesheets on `set_dynamic_selector_context` without a DOM rebuild.
#[test]
fn an_inline_var_follows_the_mode_across_two_stylesheets_without_a_dom_rebuild() {
    let dom = Dom::create_body().with_child(inline("color: var(--fg, #ff0000);"));
    let css = sheets(&[
        "@theme(dark) { :root { --fg: #ffffff; } }",
        "@theme(light) { :root { --fg: #000000; } }",
    ]);
    let mut sd = styled(dom, css, azul_css::system::DarkLightMode::Light);
    assert_eq!(color(&sd, 1), rgb(0, 0, 0), "light: the light definition");

    sd.set_dynamic_selector_context(ctx(azul_css::system::DarkLightMode::Dark));
    assert_eq!(
        color(&sd, 1),
        rgb(255, 255, 255),
        "dark: the dark definition"
    );

    sd.set_dynamic_selector_context(ctx(azul_css::system::DarkLightMode::Light));
    assert_eq!(color(&sd, 1), rgb(0, 0, 0), "and back, on the same DOM");
}

/// Verifies a stylesheet-rule `var()` consumer also updates on `set_dynamic_selector_context`.
#[test]
fn a_stylesheet_var_follows_the_mode_too() {
    let dom = Dom::create_body().with_child(Dom::create_div().with_class("label".into()));
    let css = sheets(&[
        ".label { color: var(--fg, #ff0000); }",
        "@theme(dark) { :root { --fg: #ffffff; } } @theme(light) { :root { --fg: #000000; } }",
    ]);
    let mut sd = styled(dom, css, azul_css::system::DarkLightMode::Dark);
    assert_eq!(color(&sd, 1), rgb(255, 255, 255));
    sd.set_dynamic_selector_context(ctx(azul_css::system::DarkLightMode::Light));
    assert_eq!(color(&sd, 1), rgb(0, 0, 0));
}

// Across stylesheets

#[test]
fn a_root_definition_in_one_stylesheet_reaches_a_consumer_in_another() {
    let dom = Dom::create_body().with_child(Dom::create_div().with_class("v".into()));
    let with_var = styled(
        dom.clone(),
        sheets(&[
            ":root { --boxw: 150px; }",
            ".v { width: var(--boxw, 10px); }",
        ]),
        azul_css::system::DarkLightMode::Light,
    );
    let direct = styled(
        dom,
        sheets(&[".v { width: 150px; }"]),
        azul_css::system::DarkLightMode::Light,
    );
    assert_eq!(width(&with_var, 1), width(&direct, 1));
}

/// What the parse-time substitution did (one string holding both the
/// definition and the consumer) keeps working, now through the cascade.
#[test]
fn a_definition_in_the_same_string_still_reaches_its_consumer() {
    let dom = Dom::create_body().with_child(Dom::create_div().with_class("v".into()));
    let with_var = styled(
        dom.clone(),
        Css::from_string(":root{--boxw:150px} .v{width:var(--boxw)}".into()),
        azul_css::system::DarkLightMode::Light,
    );
    let direct = styled(
        dom,
        Css::from_string(".v{width:150px}".into()),
        azul_css::system::DarkLightMode::Light,
    );
    assert_eq!(width(&with_var, 1), width(&direct, 1));
}

#[test]
fn an_inline_definition_reaches_a_descendant_consumer_in_a_stylesheet() {
    let dom = Dom::create_body().with_child(
        inline("--fg: #0000ff;").with_child(Dom::create_div().with_class("label".into())),
    );
    let sd = styled(
        dom,
        sheets(&[".label { color: var(--fg, #ff0000); }"]),
        azul_css::system::DarkLightMode::Light,
    );
    assert_eq!(color(&sd, 2), rgb(0, 0, 255));
}

// Inheritance

/// Verifies the nearest ancestor `--name` definition wins and sibling subtrees remain unaffected.
///
/// body (:root, --fg red)
/// |- .panel (--fg blue)
/// |  `- .leaf   -> blue
/// `- .other
///    `- .leaf   -> red
#[test]
fn a_panel_definition_beats_root_and_a_sibling_subtree_still_sees_root() {
    let dom = Dom::create_body()
        .with_child(
            Dom::create_div()
                .with_class("panel".into())
                .with_child(Dom::create_div().with_class("leaf".into())),
        )
        .with_child(
            Dom::create_div()
                .with_class("other".into())
                .with_child(Dom::create_div().with_class("leaf".into())),
        );
    let css = sheets(&[
        ":root { --fg: #ff0000; }",
        ".panel { --fg: #0000ff; }",
        ".leaf { color: var(--fg, #00ff00); }",
    ]);
    let sd = styled(dom, css, azul_css::system::DarkLightMode::Light);
    assert_eq!(
        color(&sd, 2),
        rgb(0, 0, 255),
        "inside the panel: the panel's"
    );
    assert_eq!(
        color(&sd, 4),
        rgb(255, 0, 0),
        "the sibling subtree: :root's"
    );
}

// Fallbacks

#[test]
fn an_undefined_variable_takes_the_declared_fallback() {
    let dom = Dom::create_body().with_child(inline("color: var(--nope, #00ff00);"));
    let sd = styled(dom, Css::empty(), azul_css::system::DarkLightMode::Light);
    assert_eq!(color(&sd, 1), rgb(0, 255, 0));
}

#[test]
fn a_fallback_may_itself_read_a_variable() {
    let dom = Dom::create_body().with_child(inline("color: var(--nope, var(--accent, #ff0000));"));
    let sd = styled(
        dom,
        sheets(&[":root { --accent: #0000ff; }"]),
        azul_css::system::DarkLightMode::Light,
    );
    assert_eq!(
        color(&sd, 1),
        rgb(0, 0, 255),
        "the fallback's variable is defined"
    );

    let dom = Dom::create_body().with_child(inline("color: var(--nope, var(--gone, #ff0000));"));
    let sd = styled(dom, Css::empty(), azul_css::system::DarkLightMode::Light);
    assert_eq!(
        color(&sd, 1),
        rgb(255, 0, 0),
        "neither is: the innermost literal"
    );
}

/// A definition may read another variable; the reference resolves where the
/// definition is (CSS computed-value semantics), not where it is read.
#[test]
fn a_definition_may_read_another_variable() {
    let dom = Dom::create_body().with_child(inline("color: var(--fg, #ff0000);"));
    let sd = styled(
        dom,
        sheets(&[":root { --base: #0000ff; --fg: var(--base); }"]),
        azul_css::system::DarkLightMode::Light,
    );
    assert_eq!(color(&sd, 1), rgb(0, 0, 255));
}

#[test]
fn a_cycle_resolves_to_the_fallback_and_never_loops() {
    let dom = Dom::create_body().with_child(inline("color: var(--a, #00ff00);"));
    let sd = styled(
        dom,
        sheets(&[":root { --a: var(--b); --b: var(--a); }"]),
        azul_css::system::DarkLightMode::Light,
    );
    assert_eq!(color(&sd, 1), rgb(0, 255, 0));
}

/// No fallback at all: the property's initial value (and a warning once),
/// exactly what `color: initial` gives the same node.
#[test]
fn a_cycle_without_a_fallback_resolves_to_the_initial_value() {
    let with_var = styled(
        Dom::create_body().with_child(inline("color: var(--a);")),
        sheets(&[":root { --a: var(--b); --b: var(--a); }"]),
        azul_css::system::DarkLightMode::Light,
    );
    let initial = styled(
        Dom::create_body().with_child(inline("color: initial;")),
        Css::empty(),
        azul_css::system::DarkLightMode::Light,
    );
    assert_eq!(color(&with_var, 1), color(&initial, 1));
}

// Pseudo-state and context conditions

/// Verifies that pseudo-state `--name` definitions (such as `.btn:hover`) resolve for
/// resting consumers while hovered.
#[test]
fn a_hover_definition_recolours_a_resting_consumer_while_hovered() {
    let dom = Dom::create_body().with_child(Dom::create_div().with_class("b".into()));
    let css = sheets(&[
        ".b { color: var(--fg, #ff0000); }",
        ".b:hover { --fg: #00ff00; }",
    ]);
    let sd = styled(dom, css, azul_css::system::DarkLightMode::Light);
    let tc = CssPropertyType::TextColor;
    assert_eq!(color(&sd, 1), rgb(255, 0, 0), "resting: the fallback");
    let hovered = StyledNodeState {
        hover: true,
        ..StyledNodeState::default()
    };
    assert_eq!(slow(&sd, 1, hovered, tc), parsed(tc, "#00ff00"), "hovered");
    assert_eq!(
        slow(&sd, 1, StyledNodeState::default(), tc),
        parsed(tc, "#ff0000"),
        "the slow path agrees with the compact cache at rest"
    );
}

/// Verifies a `background` `var()` with a `system:` fallback propagates to both its
/// `BackgroundContent` and `BackgroundColor` longhands.
#[test]
fn a_background_var_with_a_system_fallback_follows_the_mode() {
    let dom = Dom::create_body().with_child(inline(
        "background: var(--azul-button-face, system:button-face);",
    ));
    let css = sheets(&[
        "@theme(dark) { :root { --azul-button-face: #272822; } }",
        "@theme(light) { :root { --azul-button-face: #fafafa; } }",
    ]);
    let mut sd = styled(dom, css, azul_css::system::DarkLightMode::Dark);
    for bg in [CssPropertyType::BackgroundContent, CssPropertyType::BackgroundColor] {
        assert_eq!(
            slow(&sd, 1, StyledNodeState::default(), bg),
            parsed(bg, "#272822")
        );
    }
    sd.set_dynamic_selector_context(ctx(azul_css::system::DarkLightMode::Light));
    for bg in [CssPropertyType::BackgroundContent, CssPropertyType::BackgroundColor] {
        assert_eq!(
            slow(&sd, 1, StyledNodeState::default(), bg),
            parsed(bg, "#fafafa")
        );
    }

    // Undefined: the `system:` fallback, still a reference for the getters.
    let sd = styled(
        Dom::create_body().with_child(inline(
            "background: var(--azul-button-face, system:button-face);",
        )),
        Css::empty(),
        azul_css::system::DarkLightMode::Dark,
    );
    // The fallback is a color: the color longhand takes it, and the layers have
    // no image.
    let bg = CssPropertyType::BackgroundColor;
    assert_eq!(
        slow(&sd, 1, StyledNodeState::default(), bg),
        parsed(bg, "system:button-face")
    );
    let layers = CssPropertyType::BackgroundContent;
    assert_eq!(
        slow(&sd, 1, StyledNodeState::default(), layers),
        CssProperty::background_content(
            vec![azul_css::props::style::StyleBackgroundContent::Color(
                azul_css::props::basic::color::ColorU::TRANSPARENT,
            )]
            .into()
        ),
        "one layer without an image"
    );
}

/// Verifies inline conditional definitions re-resolve on context changes even when
/// the author stylesheet is empty.
#[test]
fn an_inline_conditional_definition_follows_the_mode_with_an_empty_stylesheet() {
    let dom = inline("--fg: #000000; @theme(dark) { --fg: #ffffff; }")
        .with_child(inline("color: var(--fg, #ff0000);"));
    let mut sd = styled(
        Dom::create_body().with_child(dom),
        Css::empty(),
        azul_css::system::DarkLightMode::Light,
    );
    assert_eq!(color(&sd, 2), rgb(0, 0, 0));
    sd.set_dynamic_selector_context(ctx(azul_css::system::DarkLightMode::Dark));
    assert_eq!(color(&sd, 2), rgb(255, 255, 255));
}

/// Verifies a universal (`*`) rule reading a variable resolves per node rather than
/// sharing a single value.
#[test]
fn a_var_consumer_in_a_star_rule_resolves_per_node() {
    let dom = Dom::create_body()
        .with_child(
            Dom::create_div()
                .with_class("panel".into())
                .with_child(Dom::create_div()),
        )
        .with_child(Dom::create_div());
    let css = sheets(&[
        "* { color: var(--fg, #ff0000); }",
        ".panel { --fg: #0000ff; }",
    ]);
    let sd = styled(dom, css, azul_css::system::DarkLightMode::Light);
    assert_eq!(color(&sd, 2), rgb(0, 0, 255), "inside the panel");
    assert_eq!(color(&sd, 3), rgb(255, 0, 0), "outside it");
}

// Invalidation

/// Verifies that changing a custom-property definition marks the node dirty for layout/repaint
/// even when no other property changed.
#[test]
fn a_changed_definition_marks_its_node_dirty() {
    let old = NodeData::create_div().with_css("--fg: #ff0000");
    let new = NodeData::create_div().with_css("--fg: #0000ff");
    let changes = compute_node_changes(&old, &new, None, None);
    assert!(
        changes.needs_layout() && !changes.is_visually_unchanged(),
        "a definition change can move any reader below it: {:#b}",
        changes.bits
    );

    let same = NodeData::create_div().with_css("--fg: #ff0000");
    assert!(compute_node_changes(&old, &same, None, None).is_empty());
}

/// Verifies that changing a `var()` consumer's fallback marks the node dirty for paint.
#[test]
fn a_changed_consumer_marks_its_node_dirty() {
    let old = NodeData::create_div().with_css("color: var(--fg, #ff0000)");
    let new = NodeData::create_div().with_css("color: var(--fg, #0000ff)");
    let changes = compute_node_changes(&old, &new, None, None);
    assert!(changes.needs_paint(), "{:#b}", changes.bits);
}
