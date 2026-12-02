//! Theme fallback chain resolution and `AZ_THEME` / `AZ_MODE` environment overrides.
//!
//! Expands a head theme by `:` prefixes, appends transitive `fallback:` entries in chain
//! order (preserving first-seen rank and cutting cycles with a warning), and appends the
//! app default last. Mode keywords (`light`, `dark`, `system`, `auto`) are reserved and
//! rejected as theme names; deprecated `AZ_THEME=light|dark` maps to `AZ_MODE`.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use crate::{
    dynamic_selector::{ThemeCondition, DEFAULT_APP_THEME},
    AzString,
};

/// Environment overrides for theme and mode (`AZ_THEME`, `AZ_MODE`), installed once per process.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThemeEnv {
    /// The theme chain's head `AZ_THEME` names (`xyz:pink`); `None` leaves
    /// the app's choice. Never a mode word: those are the deprecated alias.
    pub theme: Option<String>,
    /// Mode pinned by `AZ_MODE` (or deprecated `AZ_THEME=light|dark`), or `None` if unpinned.
    pub mode: Option<crate::system::DarkLightMode>,
    /// One line per value that is not taken as written (the deprecated
    /// alias, an unknown `AZ_MODE`), for the app to log once.
    pub warnings: Vec<String>,
}

impl ThemeEnv {
    /// Parses raw `AZ_THEME` and `AZ_MODE` values (trimmed; blank treated as unset).
    #[must_use]
    pub fn from_values(az_theme: Option<&str>, az_mode: Option<&str>) -> Self {
        let mut env = Self::default();
        let az_theme = az_theme.map(str::trim).filter(|value| !value.is_empty());
        let az_mode = az_mode.map(str::trim).filter(|value| !value.is_empty());

        // `AZ_MODE`, when it reads as a mode, decides the mode - `system`
        // included, which decides "no pin".
        let mut mode_decided = false;
        if let Some(value) = az_mode {
            let word = ModeWord::of(value);
            if word == ModeWord::NotAMode {
                env.warnings.push(format!(
                    "AZ_MODE={value} is not light, dark or system - ignored."
                ));
            } else {
                env.mode = word.pin();
                mode_decided = true;
            }
        }

        // `AZ_THEME` names a theme unless given a deprecated mode keyword.
        if let Some(value) = az_theme {
            let word = ModeWord::of(value);
            let instead = value.to_ascii_lowercase();
            if word == ModeWord::NotAMode {
                env.theme = Some(value.to_string());
            } else if mode_decided {
                env.warnings.push(format!(
                    "AZ_THEME={value} is the deprecated spelling of AZ_MODE={instead}, and \
                     AZ_MODE is set - ignored. AZ_THEME names the app theme (flat, flora, \
                     xyz:pink)."
                ));
            } else {
                env.mode = word.pin();
                env.warnings.push(format!(
                    "AZ_THEME={value} as the light / dark pin is deprecated: AZ_THEME names \
                     the app theme (flat, flora, xyz:pink), and from the next release only \
                     that. Set AZ_MODE={instead} instead."
                ));
            }
        }
        env
    }
}

/// How a value of `AZ_MODE` - or of `AZ_THEME` as the deprecated alias -
/// reads. The mode's words are exactly the names no theme may take
/// ([`is_reserved_theme_name`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum ModeWord {
    Light,
    Dark,
    /// `system` / `auto`: follow the app and the desktop, no pin.
    System,
    NotAMode,
}

impl ModeWord {
    fn of(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            "system" | "auto" => Self::System,
            _ => Self::NotAMode,
        }
    }

    /// Returns the pinned mode for this keyword, or `None` for `system`/`auto`.
    const fn pin(self) -> Option<crate::system::DarkLightMode> {
        match self {
            Self::Light => Some(crate::system::DarkLightMode::Light),
            Self::Dark => Some(crate::system::DarkLightMode::Dark),
            Self::System | Self::NotAMode => None,
        }
    }
}

/// Default empty environment used when no overrides are installed.
static NOTHING_ASKED: ThemeEnv = ThemeEnv {
    theme: None,
    mode: None,
    warnings: Vec::new(),
};

/// Returns the process-wide environment overrides installed at startup, or an empty default.
///
/// Stored once as read-only state so style resolution never reads `std::env` directly.
#[must_use]
pub fn theme_env() -> &'static ThemeEnv {
    #[cfg(feature = "std")]
    {
        INSTALLED.get().unwrap_or(&NOTHING_ASKED)
    }
    #[cfg(not(feature = "std"))]
    {
        &NOTHING_ASKED
    }
}

// The pins of the process: installed once at the start (`install_env`), then only read.
#[cfg(feature = "std")]
static INSTALLED: std::sync::OnceLock<ThemeEnv> = std::sync::OnceLock::new();

/// Installs the process-wide [`ThemeEnv`] returned by [`theme_env`] (first call wins; no-op without `std`).
pub fn install_env(env: ThemeEnv) {
    #[cfg(feature = "std")]
    {
        drop(INSTALLED.set(env));
    }
    #[cfg(not(feature = "std"))]
    {
        drop(env);
    }
}

/// Selects the head of the theme chain (`AZ_THEME` > app choice > `DEFAULT_APP_THEME`).
#[must_use]
pub const fn resolve_theme_head<'a>(env: Option<&'a str>, app: Option<&'a str>) -> &'a str {
    match (env, app) {
        (Some(name), _) | (None, Some(name)) => name,
        (None, None) => DEFAULT_APP_THEME,
    }
}

/// A theme chain, most specific first, and what building it had to drop or
/// cut (a reserved or malformed name, a `fallback:` cycle), as log lines.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThemeChain {
    /// The live themes, most specific first; the app's default theme last.
    pub names: Vec<AzString>,
    /// One line per name dropped or cycle cut, for the caller to log.
    pub warnings: Vec<String>,
}

/// Returns `true` if `name` is a reserved mode keyword (`light`, `dark`, `system`, `auto`, case-insensitive).
#[must_use]
pub fn is_reserved_theme_name(name: &str) -> bool {
    ModeWord::of(name) != ModeWord::NotAMode
}

/// Returns `true` if `name` is non-empty and contains only ASCII alphanumerics, `-`, `_`, or `:`.
#[must_use]
pub fn is_theme_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
}

/// Builds the ordered theme fallback chain starting from `head` and ending with `app_default`.
///
/// Expands `:` prefixes, appends `fallback_of` lists transitively while preserving first-seen
/// rank, drops reserved/malformed names, and cuts cycles (recording [`ThemeChain::warnings`]).
#[must_use]
pub fn expand_chain(
    head: &str,
    fallback_of: &dyn Fn(&str) -> Vec<String>,
    app_default: &str,
) -> ThemeChain {
    let app_default = app_default.trim();
    let mut chain = ChainBuilder {
        names: Vec::new(),
        brought_in_by: Vec::new(),
        warnings: Vec::new(),
        app_default,
    };
    let head = head.trim();
    if !head.is_empty() {
        chain.add_with_prefixes(head, None);
    }
    // Walk `fallback:` lists in chain order so higher-ranked themes take precedence.
    let mut next = 0;
    while next < chain.names.len() {
        let name = chain.names[next].clone();
        for fallback in fallback_of(name.as_str()) {
            chain.add_fallback(fallback.trim(), next);
        }
        next += 1;
    }
    let ChainBuilder {
        mut names,
        warnings,
        ..
    } = chain;
    if !app_default.is_empty() {
        names.push(app_default.to_string());
    }
    ThemeChain {
        names: names.into_iter().map(AzString::from).collect(),
        warnings,
    }
}

/// A chain under construction: each entry with the entry that brought it in
/// (by the prefix rule or by a `fallback:`), which is what tells a cycle from
/// a diamond.
struct ChainBuilder<'a> {
    names: Vec<String>,
    brought_in_by: Vec<Option<usize>>,
    warnings: Vec<String>,
    app_default: &'a str,
}

impl ChainBuilder<'_> {
    fn position(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|live| live == name)
    }

    /// Does the entry `from` build on the entry `at`: is `at` the entry
    /// itself or one of the entries that brought it in?
    fn builds_on(&self, from: usize, at: usize) -> bool {
        let mut cursor = Some(from);
        while let Some(entry) = cursor {
            if entry == at {
                return true;
            }
            cursor = self.brought_in_by.get(entry).copied().flatten();
        }
        false
    }

    /// Can `name` be in a chain? If not, says why in the warnings.
    fn accepts(&mut self, name: &str) -> bool {
        let problem = if is_reserved_theme_name(name) {
            format!(
                "theme chain: `{name}` is a mode (light / dark / system), not a theme - \
                 dropped. The mode is set with AZ_MODE."
            )
        } else if !is_theme_name(name) || name.split(':').any(str::is_empty) {
            format!(
                "theme chain: `{name}` is not a theme name (ASCII letters, digits, `-`, `_`, \
                 and `:` between non-empty parts) - dropped."
            )
        } else {
            return true;
        };
        self.warnings.push(problem);
        false
    }

    /// Add `name` and its `:` prefixes, longest first, brought in by `from`.
    /// A name already in the chain keeps its higher place; the app default
    /// is left for the end.
    fn add_with_prefixes(&mut self, name: &str, from: Option<usize>) {
        if !self.accepts(name) {
            return;
        }
        let mut parent = from;
        let prefixes = name.rmatch_indices(':').map(|(at, _)| &name[..at]);
        for entry in core::iter::once(name).chain(prefixes) {
            // A prefix of a valid name can only fail as a mode word (`dark:pink`).
            if entry != name && !self.accepts(entry) {
                continue;
            }
            if entry == self.app_default {
                continue;
            }
            if let Some(at) = self.position(entry) {
                parent = Some(at);
                continue;
            }
            self.names.push(entry.to_string());
            self.brought_in_by.push(parent);
            parent = Some(self.names.len() - 1);
        }
    }

    /// The entry `from`'s header names `name` in its `fallback:` list.
    fn add_fallback(&mut self, name: &str, from: usize) {
        if name.is_empty() || name == self.app_default {
            return;
        }
        if let Some(at) = self.position(name) {
            // Already live, higher up: a diamond keeps that rank silently; a
            // theme falling back to one it builds on is a cycle.
            if self.builds_on(from, at) {
                let line = format!(
                    "theme chain: `{}` falls back to `{name}`, which it already builds on - \
                     a cycle, cut there.",
                    self.names[from]
                );
                self.warnings.push(line);
            }
            return;
        }
        self.add_with_prefixes(name, Some(from));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(chain: &ThemeChain) -> Vec<&str> {
        chain.names.iter().map(AzString::as_str).collect()
    }

    fn no_headers(_: &str) -> Vec<String> {
        Vec::new()
    }

    /// `fallback_of` for a set of rice file headers: `(theme, its fallback: list)`.
    fn headers(
        table: &'static [(&'static str, &'static [&'static str])],
    ) -> impl Fn(&str) -> Vec<String> {
        move |name: &str| {
            table
                .iter()
                .find(|(theme, _)| *theme == name)
                .map(|(_, list)| list.iter().map(|s| (*s).to_string()).collect())
                .unwrap_or_default()
        }
    }

    #[test]
    fn a_spin_off_expands_to_its_prefixes_and_ends_in_the_app_default() {
        let chain = expand_chain("xyz:pink", &no_headers, "flat");
        assert_eq!(names(&chain), ["xyz:pink", "xyz", "flat"]);
        assert!(chain.warnings.is_empty(), "{:?}", chain.warnings);

        let deep = expand_chain("a:b:c", &no_headers, "flat");
        assert_eq!(names(&deep), ["a:b:c", "a:b", "a", "flat"]);
    }

    #[test]
    fn a_theme_without_a_prefix_or_a_header_is_itself_over_the_default() {
        let chain = expand_chain("abc", &no_headers, "flat");
        assert_eq!(names(&chain), ["abc", "flat"]);
        assert!(chain.warnings.is_empty(), "{:?}", chain.warnings);
    }

    #[test]
    fn the_app_default_alone_is_a_chain_of_one() {
        for head in ["flat", "", "   "] {
            let chain = expand_chain(head, &no_headers, "flat");
            assert_eq!(names(&chain), ["flat"], "head {head:?}");
            assert!(
                chain.warnings.is_empty(),
                "head {head:?}: {:?}",
                chain.warnings
            );
        }
    }

    #[test]
    fn fallbacks_are_appended_transitively_after_the_prefix_chain() {
        let fallback_of = headers(&[("abc", &["native"]), ("native", &["flora"])]);
        let chain = expand_chain("abc", &fallback_of, "flat");
        assert_eq!(names(&chain), ["abc", "native", "flora", "flat"]);
        assert!(chain.warnings.is_empty(), "{:?}", chain.warnings);

        // A base reached by the prefix rule brings its own header along.
        let fallback_of = headers(&[("xyz", &["nord"])]);
        let chain = expand_chain("xyz:pink", &fallback_of, "flat");
        assert_eq!(names(&chain), ["xyz:pink", "xyz", "nord", "flat"]);

        // A fallback is a theme like any other: a spin-off one brings its base.
        let fallback_of = headers(&[("abc", &["nord:frost"])]);
        let chain = expand_chain("abc", &fallback_of, "flat");
        assert_eq!(names(&chain), ["abc", "nord:frost", "nord", "flat"]);
    }

    /// Verifies that an earlier theme's `fallback:` order wins when headers disagree.
    #[test]
    fn the_heads_header_wins_where_the_chain_disagrees() {
        let fallback_of = headers(&[("xyz:pink", &["native"]), ("xyz", &["flora"])]);
        let chain = expand_chain("xyz:pink", &fallback_of, "flat");
        assert_eq!(
            names(&chain),
            ["xyz:pink", "xyz", "native", "flora", "flat"]
        );
        assert!(
            chain.warnings.is_empty(),
            "a disagreement is not an error: {:?}",
            chain.warnings
        );
    }

    #[test]
    fn a_theme_named_twice_keeps_its_first_its_higher_rank() {
        // A diamond, not a cycle: `c` is reached from `a` and from `b`.
        let fallback_of = headers(&[("a", &["b", "c"]), ("b", &["c", "d"])]);
        let chain = expand_chain("a", &fallback_of, "flat");
        assert_eq!(names(&chain), ["a", "b", "c", "d", "flat"]);
        assert!(chain.warnings.is_empty(), "{:?}", chain.warnings);
    }

    #[test]
    fn a_fallback_cycle_is_cut_with_one_warning() {
        let fallback_of = headers(&[("a", &["b"]), ("b", &["a"])]);
        let chain = expand_chain("a", &fallback_of, "flat");
        assert_eq!(names(&chain), ["a", "b", "flat"]);
        assert_eq!(chain.warnings.len(), 1, "{:?}", chain.warnings);
        assert!(chain.warnings[0].contains("cycle"), "{:?}", chain.warnings);

        let fallback_of = headers(&[("a", &["a"])]);
        let chain = expand_chain("a", &fallback_of, "flat");
        assert_eq!(names(&chain), ["a", "flat"]);
        assert_eq!(
            chain.warnings.len(),
            1,
            "a theme falling back to itself: {:?}",
            chain.warnings
        );

        // Prefix expansion already placed `xyz` after `xyz:pink`; `xyz` falling back to `xyz:pink` is a cycle.
        let fallback_of = headers(&[("xyz", &["xyz:pink"])]);
        let chain = expand_chain("xyz:pink", &fallback_of, "flat");
        assert_eq!(names(&chain), ["xyz:pink", "xyz", "flat"]);
        assert_eq!(chain.warnings.len(), 1, "{:?}", chain.warnings);
    }

    #[test]
    fn the_app_default_is_always_last_even_when_a_header_names_it() {
        let fallback_of = headers(&[("abc", &["flat", "native"])]);
        let chain = expand_chain("abc", &fallback_of, "flat");
        assert_eq!(names(&chain), ["abc", "native", "flat"]);

        let chain = expand_chain("flat:pink", &no_headers, "flat");
        assert_eq!(names(&chain), ["flat:pink", "flat"]);
        assert!(chain.warnings.is_empty(), "{:?}", chain.warnings);
    }

    /// Verifies that reserved mode keywords cannot be used as theme names.
    #[test]
    fn the_mode_words_are_reserved_and_dropped_with_an_error() {
        for word in ["light", "dark", "system", "auto", "Dark", "SYSTEM"] {
            let chain = expand_chain(word, &no_headers, "flat");
            assert_eq!(names(&chain), ["flat"], "head {word}");
            assert_eq!(chain.warnings.len(), 1, "head {word}: {:?}", chain.warnings);
            assert!(
                chain.warnings[0].contains(word) && chain.warnings[0].contains("AZ_MODE"),
                "the error names the word and points at the mode's variable: {:?}",
                chain.warnings
            );
        }

        let fallback_of = headers(&[("abc", &["dark", "native"])]);
        let chain = expand_chain("abc", &fallback_of, "flat");
        assert_eq!(names(&chain), ["abc", "native", "flat"]);
        assert_eq!(chain.warnings.len(), 1, "{:?}", chain.warnings);

        // A spin-off OF a mode word is a legal name; its prefix is not.
        let chain = expand_chain("dark:pink", &no_headers, "flat");
        assert_eq!(names(&chain), ["dark:pink", "flat"]);
        assert_eq!(chain.warnings.len(), 1, "{:?}", chain.warnings);
    }

    #[test]
    fn a_malformed_name_is_dropped_with_an_error() {
        for head in ["my theme", "xyz::pink", ":pink", "pink:"] {
            let chain = expand_chain(head, &no_headers, "flat");
            assert_eq!(names(&chain), ["flat"], "head {head:?}");
            assert_eq!(
                chain.warnings.len(),
                1,
                "head {head:?}: {:?}",
                chain.warnings
            );
        }

        let fallback_of = headers(&[("abc", &["bad name!"])]);
        let chain = expand_chain("abc", &fallback_of, "flat");
        assert_eq!(names(&chain), ["abc", "flat"]);
        assert_eq!(chain.warnings.len(), 1, "{:?}", chain.warnings);
    }

    // AZ_THEME / AZ_MODE tests use `ThemeEnv::from_values` instead of `std::env::set_var`
    // to avoid racing parallel test threads.

    #[test]
    fn az_mode_pins_the_mode() {
        for (value, mode) in [
            ("dark", crate::system::DarkLightMode::Dark),
            ("light", crate::system::DarkLightMode::Light),
            (" Dark ", crate::system::DarkLightMode::Dark),
            ("LIGHT", crate::system::DarkLightMode::Light),
        ] {
            let env = ThemeEnv::from_values(None, Some(value));
            assert_eq!(env.mode, Some(mode), "AZ_MODE={value:?}");
            assert_eq!(env.theme, None, "AZ_MODE={value:?} names no theme");
            assert!(
                env.warnings.is_empty(),
                "AZ_MODE={value:?}: {:?}",
                env.warnings
            );
        }
    }

    #[test]
    fn az_mode_system_pins_nothing() {
        for value in ["system", "System", "auto"] {
            let env = ThemeEnv::from_values(None, Some(value));
            assert_eq!(env.mode, None, "AZ_MODE={value}");
            assert!(
                env.warnings.is_empty(),
                "AZ_MODE={value}: {:?}",
                env.warnings
            );
        }
    }

    #[test]
    fn an_unknown_az_mode_pins_nothing_and_says_so() {
        let env = ThemeEnv::from_values(None, Some("blue"));
        assert_eq!(env.mode, None);
        assert_eq!(env.warnings.len(), 1, "{:?}", env.warnings);
        assert!(
            env.warnings[0].contains("AZ_MODE=blue"),
            "{:?}",
            env.warnings
        );
    }

    /// The one-release alias: `AZ_THEME=light|dark` was the mode pin.
    #[test]
    fn az_theme_dark_still_pins_the_mode_and_points_at_az_mode() {
        for (value, mode, instead) in [
            ("dark", crate::system::DarkLightMode::Dark, "AZ_MODE=dark"),
            ("Light", crate::system::DarkLightMode::Light, "AZ_MODE=light"),
        ] {
            let env = ThemeEnv::from_values(Some(value), None);
            assert_eq!(env.mode, Some(mode), "AZ_THEME={value}");
            assert_eq!(env.theme, None, "AZ_THEME={value} is a mode, never a theme");
            assert_eq!(
                env.warnings.len(),
                1,
                "AZ_THEME={value}: {:?}",
                env.warnings
            );
            assert!(
                env.warnings[0].contains("deprecated") && env.warnings[0].contains(instead),
                "AZ_THEME={value}: {:?}",
                env.warnings
            );
        }
        // `system` / `auto` were never pins; as `AZ_THEME` they are still mode words.
        let env = ThemeEnv::from_values(Some("system"), None);
        assert_eq!((env.mode, env.theme), (None, None));
        assert_eq!(env.warnings.len(), 1, "{:?}", env.warnings);
    }

    #[test]
    fn az_mode_outranks_the_deprecated_az_theme_alias() {
        let env = ThemeEnv::from_values(Some("dark"), Some("light"));
        assert_eq!(env.mode, Some(crate::system::DarkLightMode::Light));
        assert_eq!(env.theme, None);
        assert_eq!(
            env.warnings.len(),
            1,
            "the alias is still reported: {:?}",
            env.warnings
        );

        let env = ThemeEnv::from_values(Some("dark"), Some("system"));
        assert_eq!(env.mode, None, "AZ_MODE=system is a decision too: no pin");
    }

    #[test]
    fn az_theme_names_the_head_of_the_theme_chain() {
        let env = ThemeEnv::from_values(Some("xyz:pink"), None);
        assert_eq!(env.theme.as_deref(), Some("xyz:pink"));
        assert_eq!(env.mode, None, "a theme is not a mode");
        assert!(env.warnings.is_empty(), "{:?}", env.warnings);

        let both = ThemeEnv::from_values(Some(" flora "), Some("dark"));
        assert_eq!(both.theme.as_deref(), Some("flora"));
        assert_eq!(both.mode, Some(crate::system::DarkLightMode::Dark));
        assert!(both.warnings.is_empty(), "{:?}", both.warnings);
    }

    #[test]
    fn unset_or_blank_variables_ask_for_nothing() {
        assert_eq!(ThemeEnv::from_values(None, None), ThemeEnv::default());
        assert_eq!(
            ThemeEnv::from_values(Some(""), Some("  ")),
            ThemeEnv::default()
        );
    }

    #[test]
    fn the_environment_outranks_the_app_which_outranks_the_default() {
        assert_eq!(
            resolve_theme_head(Some("xyz:pink"), Some("flora")),
            "xyz:pink"
        );
        assert_eq!(resolve_theme_head(None, Some("flora")), "flora");
        assert_eq!(resolve_theme_head(None, None), DEFAULT_APP_THEME);
    }
}
