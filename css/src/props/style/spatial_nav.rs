//! CSS Spatial Navigation Level 1 (`css-nav-1`) per-container override properties.
//!
//! - [`StyleSpatialNavigationAction`]: overrides default focus-first arrow behavior on scroll containers.
//! - [`StyleSpatialNavigationContain`]: designates an element as a spatial navigation container.
//! - [`StyleSpatialNavigationFunction`]: chooses between default distance scoring and `grid` alignment.

use alloc::string::String;

use crate::{corety::AzString, props::formatter::PrintAsCssValue};

/// CSS `spatial-navigation-action` property controlling how arrow keys behave on a scroll container.
///
/// ```css
/// .map { spatial-navigation-action: scroll; } /* arrows always pan */
/// .menu { spatial-navigation-action: focus; } /* arrows never scroll */
/// ```
///
/// - Defaults to `Auto` (moves focus if a target exists in that direction, otherwise scrolls).
/// - Not inherited: applies only to the scroll container itself so nested focusable controls behave normally.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum StyleSpatialNavigationAction {
    /// Move focus if a candidate lies in that direction; otherwise scroll.
    #[default]
    Auto,
    /// Always move focus. If there is no candidate the container does not
    /// scroll - the search continues outward instead, so an arrow at the edge
    /// of a menu escapes it rather than nudging it.
    Focus,
    /// Always scrolls without moving focus, even when focusable children are present (suited for maps, canvases, or code editors).
    Scroll,
}

impl PrintAsCssValue for StyleSpatialNavigationAction {
    fn print_as_css_value(&self) -> String {
        String::from(match self {
            Self::Auto => "auto",
            Self::Focus => "focus",
            Self::Scroll => "scroll",
        })
    }
}

/// CSS `spatial-navigation-contain` property marking an element as a spatial navigation container.
///
/// ```css
/// .sidebar { spatial-navigation-contain: contain; }
/// ```
///
/// - Under `auto` (default), only scroll containers and the viewport act as spatial navigation boundaries.
/// - Under `contain`, arrow navigation prioritizes descendants of this element (such as a toolbar, dialog, or sidebar) and only exits when no descendant matches.
/// - Not inherited: inheriting would make every nested descendant its own trapping boundary.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum StyleSpatialNavigationContain {
    /// A container only if this element is a scroll container.
    #[default]
    Auto,
    /// A container regardless of whether it scrolls.
    Contain,
}

impl PrintAsCssValue for StyleSpatialNavigationContain {
    fn print_as_css_value(&self) -> String {
        String::from(match self {
            Self::Auto => "auto",
            Self::Contain => "contain",
        })
    }
}

/// CSS `spatial-navigation-function` property selecting how a container scores focus candidates in a direction (CSS Spatial Navigation Level 1 Section 9.3).
///
/// ```css
/// .tv-guide { spatial-navigation-contain: contain; spatial-navigation-function: grid; }
/// ```
///
/// - Evaluated on the spatial navigation container rather than the currently focused element.
/// - Not inherited: nested containers declare their own selection function independently.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum StyleSpatialNavigationFunction {
    /// Standard distance metric combining Euclidean gap between closest edges, a heavy cross-axis drift penalty, and an axis-overlap bonus for free-form layouts.
    #[default]
    Normal,
    /// Grid-aligned selection favoring candidates whose cross-axis projection overlaps the current focus (nearest along the axis first), falling back to overall nearest along the axis when no candidate is aligned.
    Grid,
}

impl PrintAsCssValue for StyleSpatialNavigationFunction {
    fn print_as_css_value(&self) -> String {
        String::from(match self {
            Self::Normal => "normal",
            Self::Grid => "grid",
        })
    }
}

/// `spatial-navigation-action` parse error.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CssSpatialNavigationActionParseError<'a> {
    InvalidValue(&'a str),
}

impl core::fmt::Display for CssSpatialNavigationActionParseError<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidValue(v) => write!(
                f,
                "Invalid spatial-navigation-action value: \"{v}\" (expected auto, focus or scroll)"
            ),
        }
    }
}

/// Owned mirror of `CssSpatialNavigationActionParseError`.
// FFI ABI requirement: use `AzString` and `#[repr(C, u8)]` on exposed payload error enums.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum CssSpatialNavigationActionParseErrorOwned {
    /// Unrecognized or invalid `css spatial navigation action` keyword or token.
    InvalidValue(AzString),
}

impl CssSpatialNavigationActionParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssSpatialNavigationActionParseErrorOwned {
        match self {
            Self::InvalidValue(v) => {
                CssSpatialNavigationActionParseErrorOwned::InvalidValue((*v).into())
            }
        }
    }
}

impl CssSpatialNavigationActionParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssSpatialNavigationActionParseError<'_> {
        match self {
            Self::InvalidValue(v) => CssSpatialNavigationActionParseError::InvalidValue(v.as_str()),
        }
    }
}

/// `spatial-navigation-contain` parse error.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CssSpatialNavigationContainParseError<'a> {
    InvalidValue(&'a str),
}

impl core::fmt::Display for CssSpatialNavigationContainParseError<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidValue(v) => write!(
                f,
                "Invalid spatial-navigation-contain value: \"{v}\" (expected auto or contain)"
            ),
        }
    }
}

/// Owned mirror of `CssSpatialNavigationContainParseError`.
// FFI ABI requirement: use `AzString` and `#[repr(C, u8)]` on exposed payload error enums.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum CssSpatialNavigationContainParseErrorOwned {
    /// Unrecognized or invalid `css spatial navigation contain` keyword or token.
    InvalidValue(AzString),
}

impl CssSpatialNavigationContainParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssSpatialNavigationContainParseErrorOwned {
        match self {
            Self::InvalidValue(v) => {
                CssSpatialNavigationContainParseErrorOwned::InvalidValue((*v).into())
            }
        }
    }
}

impl CssSpatialNavigationContainParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssSpatialNavigationContainParseError<'_> {
        match self {
            Self::InvalidValue(v) => {
                CssSpatialNavigationContainParseError::InvalidValue(v.as_str())
            }
        }
    }
}

/// `spatial-navigation-function` parse error.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CssSpatialNavigationFunctionParseError<'a> {
    InvalidValue(&'a str),
}

impl core::fmt::Display for CssSpatialNavigationFunctionParseError<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidValue(v) => write!(
                f,
                "Invalid spatial-navigation-function value: \"{v}\" (expected normal or grid)"
            ),
        }
    }
}

/// Owned mirror of `CssSpatialNavigationFunctionParseError`.
// `AzString` and `#[repr(C, u8)]` for the same FFI reasons as the two owned
// errors above.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum CssSpatialNavigationFunctionParseErrorOwned {
    /// Unrecognized or invalid `css spatial navigation function` keyword or token.
    InvalidValue(AzString),
}

impl CssSpatialNavigationFunctionParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssSpatialNavigationFunctionParseErrorOwned {
        match self {
            Self::InvalidValue(v) => {
                CssSpatialNavigationFunctionParseErrorOwned::InvalidValue((*v).into())
            }
        }
    }
}

impl CssSpatialNavigationFunctionParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssSpatialNavigationFunctionParseError<'_> {
        match self {
            Self::InvalidValue(v) => {
                CssSpatialNavigationFunctionParseError::InvalidValue(v.as_str())
            }
        }
    }
}

#[cfg(feature = "parser")]
/// # Errors
///
/// Returns an error if `input` is not `auto`, `focus` or `scroll`.
pub fn parse_style_spatial_navigation_action(
    input: &str,
) -> Result<StyleSpatialNavigationAction, CssSpatialNavigationActionParseError<'_>> {
    match input.trim() {
        "auto" => Ok(StyleSpatialNavigationAction::Auto),
        "focus" => Ok(StyleSpatialNavigationAction::Focus),
        "scroll" => Ok(StyleSpatialNavigationAction::Scroll),
        _ => Err(CssSpatialNavigationActionParseError::InvalidValue(input)),
    }
}

#[cfg(feature = "parser")]
/// # Errors
///
/// Returns an error if `input` is not `auto` or `contain`.
pub fn parse_style_spatial_navigation_contain(
    input: &str,
) -> Result<StyleSpatialNavigationContain, CssSpatialNavigationContainParseError<'_>> {
    match input.trim() {
        "auto" => Ok(StyleSpatialNavigationContain::Auto),
        "contain" => Ok(StyleSpatialNavigationContain::Contain),
        _ => Err(CssSpatialNavigationContainParseError::InvalidValue(input)),
    }
}

#[cfg(feature = "parser")]
/// # Errors
///
/// Returns an error if `input` is not `normal` or `grid`.
pub fn parse_style_spatial_navigation_function(
    input: &str,
) -> Result<StyleSpatialNavigationFunction, CssSpatialNavigationFunctionParseError<'_>> {
    match input.trim() {
        "normal" => Ok(StyleSpatialNavigationFunction::Normal),
        "grid" => Ok(StyleSpatialNavigationFunction::Grid),
        _ => Err(CssSpatialNavigationFunctionParseError::InvalidValue(input)),
    }
}

#[cfg(all(test, feature = "parser"))]
mod tests {
    use super::*;

    #[test]
    fn the_action_keywords_parse_and_round_trip() {
        for (text, value) in [
            ("auto", StyleSpatialNavigationAction::Auto),
            ("focus", StyleSpatialNavigationAction::Focus),
            ("scroll", StyleSpatialNavigationAction::Scroll),
        ] {
            assert_eq!(parse_style_spatial_navigation_action(text), Ok(value));
            assert_eq!(value.print_as_css_value(), text);
        }
        // Surrounding whitespace survives the tokenizer in some paths.
        assert_eq!(
            parse_style_spatial_navigation_action("  scroll "),
            Ok(StyleSpatialNavigationAction::Scroll)
        );
    }

    #[test]
    fn the_contain_keywords_parse_and_round_trip() {
        for (text, value) in [
            ("auto", StyleSpatialNavigationContain::Auto),
            ("contain", StyleSpatialNavigationContain::Contain),
        ] {
            assert_eq!(parse_style_spatial_navigation_contain(text), Ok(value));
            assert_eq!(value.print_as_css_value(), text);
        }
    }

    #[test]
    fn the_function_keywords_parse_and_round_trip() {
        for (text, value) in [
            ("normal", StyleSpatialNavigationFunction::Normal),
            ("grid", StyleSpatialNavigationFunction::Grid),
        ] {
            assert_eq!(parse_style_spatial_navigation_function(text), Ok(value));
            assert_eq!(value.print_as_css_value(), text);
        }
        assert_eq!(
            parse_style_spatial_navigation_function(" grid "),
            Ok(StyleSpatialNavigationFunction::Grid)
        );
        assert_eq!(
            StyleSpatialNavigationFunction::default(),
            StyleSpatialNavigationFunction::Normal,
            "the initial value is `normal`",
        );
    }

    /// Rejects `none` rather than treating an invalid keyword as the initial default.
    #[test]
    fn a_wrong_keyword_is_an_error_and_not_the_default() {
        assert!(parse_style_spatial_navigation_action("none").is_err());
        assert!(parse_style_spatial_navigation_action("contain").is_err());
        assert!(parse_style_spatial_navigation_contain("none").is_err());
        assert!(parse_style_spatial_navigation_contain("focus").is_err());
        assert!(parse_style_spatial_navigation_function("auto").is_err());
        assert!(parse_style_spatial_navigation_function("flex").is_err());
    }

    /// Verifies end-to-end parsing by CSS property name across the name table,
    /// `CssPropertyType`, and dispatch.
    #[test]
    fn both_properties_parse_from_their_css_name() {
        use crate::props::property::{
            get_css_key_map, parse_css_property, CssProperty, CssPropertyType,
        };

        let map = get_css_key_map();
        let ty = CssPropertyType::from_str("spatial-navigation-action", &map)
            .expect("`spatial-navigation-action` must be a known property name");
        assert_eq!(ty, CssPropertyType::SpatialNavigationAction);
        assert_eq!(
            parse_css_property(ty, "scroll"),
            Ok(CssProperty::SpatialNavigationAction(
                crate::css::CssPropertyValue::Exact(StyleSpatialNavigationAction::Scroll)
            ))
        );

        let ty = CssPropertyType::from_str("spatial-navigation-contain", &map)
            .expect("`spatial-navigation-contain` must be a known property name");
        assert_eq!(ty, CssPropertyType::SpatialNavigationContain);
        assert_eq!(
            parse_css_property(ty, "contain"),
            Ok(CssProperty::SpatialNavigationContain(
                crate::css::CssPropertyValue::Exact(StyleSpatialNavigationContain::Contain)
            ))
        );

        // Neither moves a box nor paints a pixel, so neither may charge a
        // layout pass. The default for an unlisted property is `true`, which
        // is why this is worth pinning.
        assert!(!CssPropertyType::SpatialNavigationAction.can_trigger_relayout());
        assert!(!CssPropertyType::SpatialNavigationContain.can_trigger_relayout());
    }

    /// Verifies `spatial-navigation-function` (`css-nav-1`) parsing, formatting,
    /// and that it does not trigger relayout.
    #[test]
    fn the_function_property_parses_from_its_css_name_and_prints_back() {
        use crate::props::property::{get_css_key_map, parse_css_property, CssPropertyType};

        let map = get_css_key_map();
        let ty = CssPropertyType::from_str("spatial-navigation-function", &map)
            .expect("`spatial-navigation-function` must be a known property name");
        for keyword in ["normal", "grid"] {
            let parsed = parse_css_property(ty, keyword)
                .unwrap_or_else(|e| panic!("`{keyword}` must parse, got {e:?}"));
            assert_eq!(parsed.get_type(), ty);
            assert_eq!(parsed.value(), keyword, "`{keyword}` must print back as itself");
        }
        // `auto` belongs to sibling spatial-navigation properties, not `spatial-navigation-function`.
        assert!(parse_css_property(ty, "auto").is_err());
        assert!(!ty.can_trigger_relayout());
    }

    /// Both default to `auto`, which is what makes adding them a no-op for
    /// every stylesheet that does not mention them.
    #[test]
    fn both_properties_default_to_auto() {
        assert_eq!(
            StyleSpatialNavigationAction::default(),
            StyleSpatialNavigationAction::Auto
        );
        assert_eq!(
            StyleSpatialNavigationContain::default(),
            StyleSpatialNavigationContain::Auto
        );
    }
}
