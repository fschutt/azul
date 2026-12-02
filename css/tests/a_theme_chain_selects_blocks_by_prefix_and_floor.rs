//! Verifies `@theme(<name>)` block selection against an ordered theme chain (most specific first).
//!
//! - Prefix matching operates by `:` segment (e.g. `xyz` matches `xyz:pink`, not `xyzzy`).
//! - Built-in floor themes (`flat`, `flora`, `native`) are mutually exclusive: only the first
//!   floor present in the chain activates so missing rules do not fall through to another floor.
//! - Unknown themes in a chain like `[abc, flat]` fall back to the `flat` floor.

use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions, DynamicSelector, DynamicSelectorContext, ThemeCondition,
    },
    props::{basic::color::ColorU, property::CssProperty, style::StyleTextColor},
    AzString, StringVec,
};

fn named(name: &str) -> DynamicSelector {
    DynamicSelector::Theme(ThemeCondition::Custom(AzString::from(name.to_string())))
}

fn chain(names: &[&str]) -> DynamicSelectorContext {
    DynamicSelectorContext {
        theme_chain: StringVec::from_vec(
            names
                .iter()
                .map(|n| AzString::from((*n).to_string()))
                .collect(),
        ),
        ..DynamicSelectorContext::default()
    }
}

fn live(name: &str, names: &[&str]) -> bool {
    named(name).matches(&chain(names))
}

#[test]
fn a_theme_block_is_live_under_its_spin_offs() {
    assert!(live("xyz", &["xyz:pink"]), "xyz:pink is a spin-off of xyz");
    assert!(live("xyz", &["xyz:pink:night"]), "any depth of spin-off");
    assert!(live("xyz:pink", &["xyz:pink:night"]));
    assert!(live("xyz:pink", &["xyz:pink"]));
    assert!(live("xyz", &["abc", "xyz:pink"]), "anywhere in the chain");
}

#[test]
fn a_theme_name_matches_by_segment_not_by_letters() {
    assert!(!live("xyz", &["xyzzy"]), "xyz is not a prefix SEGMENT of xyzzy");
    assert!(!live("xyz", &["xyzzy:pink"]));
    assert!(!live("xyz:pink", &["xyz:pinkish"]));
    assert!(!live("xyz:pink", &["xyz"]), "a spin-off is not live under its base");
    assert!(!live("pink", &["xyz:pink"]), "a later segment is not a prefix");
    assert!(!live("xy", &["xyz"]));
}

#[test]
fn only_the_first_compiled_in_theme_of_a_chain_is_live() {
    assert!(live("flora", &["flora", "flat"]));
    assert!(
        !live("flat", &["flora", "flat"]),
        "flat is a complete look of its own: under flora it must not fill flora's gaps"
    );
    assert!(live("flat", &["flat", "flora"]));
    assert!(!live("flora", &["flat", "flora"]));
    assert!(!live("native", &["flora", "native", "flat"]));
    // A spin-off of a compiled-in theme names it as its structural base.
    assert!(live("flora", &["flora:abc", "flat"]));
    assert!(!live("flat", &["flora:abc", "flat"]));
}

#[test]
fn user_themes_layer_on_top_of_the_compiled_in_floor() {
    for name in ["abc", "flat"] {
        assert!(live(name, &["abc", "flat"]), "{name} under [abc, flat]");
    }
    assert!(!live("flora", &["abc", "flat"]));
    for name in ["xyz:pink", "xyz", "flora"] {
        assert!(live(name, &["xyz:pink", "xyz", "flora", "flat"]), "{name}");
    }
    assert!(!live("flat", &["xyz:pink", "xyz", "flora", "flat"]));
}

/// Verifies that an unknown theme in the chain falls back to the `flat` floor's const statics.
#[test]
fn an_unknown_theme_shows_the_flat_floor() {
    const FLAT_INK: ColorU = ColorU::rgb(0x01, 0x02, 0x03);
    const FLORA_INK: ColorU = ColorU::rgb(0x10, 0x20, 0x30);
    const fn ink(c: ColorU) -> CssProperty {
        CssProperty::const_text_color(StyleTextColor { inner: c })
    }
    static WIDGET_INK: &[CssPropertyWithConditions] = &[
        CssPropertyWithConditions::with_single_condition(
            ink(FLAT_INK),
            azul_css::theme_conditions!("flat"),
        ),
        CssPropertyWithConditions::with_single_condition(
            ink(FLORA_INK),
            azul_css::theme_conditions!("flora"),
        ),
    ];
    let ctx = chain(&["abc", "flat"]);
    let live: Vec<ColorU> = WIDGET_INK
        .iter()
        .filter(|p| p.matches(&ctx))
        .filter_map(|p| match &p.property {
            CssProperty::TextColor(v) => v.get_property().map(|c| c.inner),
            _ => None,
        })
        .collect();
    assert_eq!(live, vec![FLAT_INK]);
}

/// The context's own answer agrees with the matcher.
#[test]
fn has_app_theme_is_the_matchers_answer() {
    let ctx = chain(&["xyz:pink", "flora", "flat"]);
    for (name, want) in [
        ("xyz:pink", true),
        ("xyz", true),
        ("flora", true),
        ("flat", false),
        ("xyzzy", false),
    ] {
        assert_eq!(ctx.has_app_theme(name), want, "{name}");
        assert_eq!(named(name).matches(&ctx), want, "{name}");
    }
}
