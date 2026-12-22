use azul_css::impl_option;

pub mod flat;
pub mod flora;
/// Flora's `system:` palette: the `system:` colour keywords under the app
/// theme flora (and its spins).
pub mod flora_palette;
/// Flora's spins (`flora:green`, `flora:red`, ...): the accent ramp swapped
/// in a built DOM, the rest of flora as it is.
pub mod spin;
pub mod system_palette;
/// Declaration builders the theme modules and widgets share (fills, inks,
/// borders, focus rings, shadows - each light value paired with its dark
/// twin - and the one-property layout declarations of the widget bases).
/// The one style-builder module: `style_kit`'s twins moved here.
pub(crate) mod decl;
/// The control sizes of a desktop window: three steps, shared by every control of both themes.
pub(crate) mod control_size;

// ==== W3b: the theme marker (its style builders moved to `decl`) ====
pub mod style_kit;
/// Widgets that follow the app theme: built in the look of the theme the
/// DOM is built for (`follow_app_theme`, `live_theme`).
pub(crate) mod theme_blocks;
#[cfg(test)]
pub(crate) mod theme_checks;
/// Increased contrast over the widgets of both themes: every text 7:1, every visible border 4.5:1.
#[cfg(test)]
mod contrast_tests;

/// The visual theme for a widget.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum UiTheme {
    /// A flat, minimal theme (default for many legacy widgets, similar to Office 2013).
    #[default]
    Flat = 0,
    /// The Flora theme, a skeuomorphic rich theme with borders, depth, and shadows.
    Flora = 1,
}

impl UiTheme {
    /// The look of a widget that has no theme option yet - the ribbon, the
    /// status bar, the quick-access bar, the backstage, the node graph: one
    /// look, the flat one. The widgets such a widget builds for itself (its
    /// Buttons, the status bar's zoom Slider, a node's fields) are pinned to
    /// it, so the whole widget renders the same under every app theme. A
    /// widget that gains a theme option passes its own pin down in these
    /// places instead (`None`: they follow the app theme with it).
    pub(crate) const SINGLE_LOOK: Self = Self::Flat;

    /// Every widget theme, in `@theme` block order.
    pub(crate) const ALL: [Self; 2] = [Self::Flat, Self::Flora];

    /// The app-theme name this widget theme answers to (`@theme(<name>)`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Flora => "flora",
        }
    }

    /// The widget theme an app theme name selects; `None` for a name no
    /// widget theme knows.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "flat" => Some(Self::Flat),
            "flora" => Some(Self::Flora),
            _ => None,
        }
    }

    /// The theme the DOM being built is for - the STRUCTURAL theme of the
    /// window's app theme chain (`azul_css::dynamic_selector::structural_app_theme`:
    /// its first compiled-in theme, so `flora` for `flora:abc`, the one whose
    /// blocks are live) - and `Flat` for a chain no widget theme is in. What
    /// a widget that follows the app theme builds its STRUCTURE for.
    #[must_use]
    pub fn current() -> Self {
        let chain = azul_css::dynamic_selector::app_theme_chain(
            azul_core::app_theme::current_theme().as_str(),
        );
        azul_css::dynamic_selector::structural_app_theme(chain.as_slice())
            .and_then(Self::from_name)
            .unwrap_or_default()
    }
}

impl_option!(
    UiTheme,
    OptionUiTheme,
    copy = false,
    [Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash]
);

#[cfg(test)]
mod name_tests {
    use super::UiTheme;

    #[test]
    fn the_default_widget_theme_is_the_default_app_theme() {
        assert_eq!(
            UiTheme::default().name(),
            azul_css::dynamic_selector::DEFAULT_APP_THEME
        );
    }

    #[test]
    fn a_theme_name_round_trips_and_an_unknown_one_is_none() {
        for t in [UiTheme::Flat, UiTheme::Flora] {
            assert_eq!(UiTheme::from_name(t.name()), Some(t));
        }
        assert_eq!(UiTheme::from_name("monokai"), None);
    }

    /// Every widget theme is a complete look, so the theme chain must treat
    /// it as an exclusive floor.
    #[test]
    fn every_widget_theme_is_a_compiled_in_app_theme() {
        for t in [UiTheme::Flat, UiTheme::Flora] {
            assert!(
                azul_css::dynamic_selector::is_compiled_in_app_theme(t.name()),
                "{t:?} is missing from COMPILED_IN_APP_THEMES"
            );
        }
    }
}
