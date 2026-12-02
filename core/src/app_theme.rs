//! Application theme name selection (`flat`, `flora`, etc.) for `@theme(<name>)` CSS blocks.
//!
//! - Process-global choice ([`set_app_theme`] / [`app_theme`]) with precedence
//!   `AZ_THEME` > app choice > default ([`resolve_app_theme`]).
//! - Thread-local build scope ([`ThemeScope`] / [`current_theme`]) for widget `dom()` builders.
//! - Without `std`, falls back to `AZ_THEME` or the default and [`ThemeScope`] is a no-op.

use azul_css::{dynamic_selector::DEFAULT_APP_THEME, AzString};

#[cfg(feature = "std")]
mod state {
    use alloc::string::String;

    use azul_css::AzString;

    // Process-wide so new windows and contextless DOM cascades observe the active theme without an `App` handle.

    /// The app's choice; `None` until `App::create` publishes one.
    pub(super) static APP_THEME: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

    /// The typeface the app sets its theme in; empty for the theme's own.
    pub(super) static APP_THEME_FONT: std::sync::RwLock<String> =
        std::sync::RwLock::new(String::new());

    std::thread_local! {
        /// Theme scoped to the current thread while [`super::ThemeScope`] is active
        /// (widget `dom()` builders run synchronously without a `LayoutCallbackInfo`).
        pub(super) static BUILD_THEME: core::cell::RefCell<Option<AzString>> =
            const { core::cell::RefCell::new(None) };
    }
}

/// Sets the process-wide application theme (`AppConfig::theme` / `CallbackInfo::set_theme`).
///
/// `AZ_THEME` takes precedence over `name` ([`app_theme`]). Emits diagnostics for invalid
/// theme names, `fallback:` cycles, deprecated `AZ_THEME=light|dark`, or unknown `AZ_MODE`.
pub fn set_app_theme(name: &str) {
    report_theme_choice(name);
    #[cfg(feature = "std")]
    {
        use alloc::string::ToString;
        let mut slot = state::APP_THEME
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = Some(name.to_string());
    }
    #[cfg(not(feature = "std"))]
    let _ = name;
}

/// The theme the app runs in: `AZ_THEME` if the environment names one, else
/// the last [`set_app_theme`], else [`DEFAULT_APP_THEME`]
/// ([`resolve_app_theme`] of the app's choice).
#[must_use]
pub fn app_theme() -> AzString {
    #[cfg(feature = "std")]
    {
        let slot = state::APP_THEME
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(name) = slot.as_deref() {
            return resolve_app_theme(Some(name));
        }
    }
    resolve_app_theme(None)
}

/// Resolves the active theme head with precedence `AZ_THEME` > `choice` > [`DEFAULT_APP_THEME`].
#[must_use]
pub fn resolve_app_theme(choice: Option<&str>) -> AzString {
    let env = azul_css::theme_chain::theme_env().theme.as_deref();
    AzString::from(azul_css::theme_chain::resolve_theme_head(env, choice))
}

/// Emits diagnostics for environment theme/mode warnings (once per process) and invalid
/// theme names or `fallback:` cycles in the resolved chain.
fn report_theme_choice(name: &str) {
    #[cfg(feature = "std")]
    {
        // Once per process because the lines are those of the environment (`AZ_THEME`, `AZ_MODE`),
        // which is the process's.
        static ENV_REPORTED: std::sync::Once = std::sync::Once::new();
        ENV_REPORTED.call_once(|| {
            for warning in &azul_css::theme_chain::theme_env().warnings {
                crate::diagnostics::emit(alloc::format!("[azul][warn] {warning}"));
            }
        });
    }
    let head = resolve_app_theme(Some(name));
    let chain = azul_css::dynamic_selector::expand_app_theme_chain(head.as_str());
    for warning in chain.warnings {
        crate::diagnostics::emit(alloc::format!("[azul][warn] {warning}"));
    }
}

/// Sets the process-wide CSS `font-family` override list for themed widgets
/// (`AppConfig::theme_font`). Pass an empty string to restore the theme default.
pub fn set_app_theme_font(families: &str) {
    #[cfg(feature = "std")]
    {
        use alloc::string::ToString;
        let mut slot = state::APP_THEME_FONT
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = families.trim().to_string();
    }
    #[cfg(not(feature = "std"))]
    let _ = families;
}

/// The typeface the app sets its theme in ([`set_app_theme_font`]), `None`
/// where it named none.
#[must_use]
pub fn app_theme_font() -> Option<AzString> {
    #[cfg(feature = "std")]
    {
        let slot = state::APP_THEME_FONT
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !slot.is_empty() {
            return Some(AzString::from(slot.as_str()));
        }
    }
    None
}

/// Returns the active theme for the current thread: the innermost [`ThemeScope`], or
/// [`app_theme`] when outside a scope.
#[must_use]
pub fn current_theme() -> AzString {
    #[cfg(feature = "std")]
    {
        if let Some(name) = state::BUILD_THEME
            .try_with(|scoped| scoped.borrow().clone())
            .ok()
            .flatten()
        {
            return name;
        }
    }
    app_theme()
}

/// While alive, the DOM built on this thread is built for `name`
/// ([`current_theme`]). Dropping it restores the scope around it, so scopes
/// nest. Bound to the thread that entered it.
#[must_use = "the scope ends when the guard is dropped"]
pub struct ThemeScope {
    #[cfg(feature = "std")]
    previous: Option<AzString>,
    /// `!Send`: the scope belongs to the thread whose build it frames.
    _thread_bound: core::marker::PhantomData<*const ()>,
}

impl ThemeScope {
    /// Build for `name` until the returned guard is dropped.
    pub fn enter(name: AzString) -> Self {
        #[cfg(feature = "std")]
        let previous = state::BUILD_THEME
            .try_with(|scoped| scoped.replace(Some(name)))
            .ok()
            .flatten();
        #[cfg(not(feature = "std"))]
        let _ = name;
        Self {
            #[cfg(feature = "std")]
            previous,
            _thread_bound: core::marker::PhantomData,
        }
    }
}

impl Drop for ThemeScope {
    fn drop(&mut self) {
        #[cfg(feature = "std")]
        {
            let previous = self.previous.take();
            let _ = state::BUILD_THEME.try_with(|scoped| *scoped.borrow_mut() = previous);
        }
    }
}

impl core::fmt::Debug for ThemeScope {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ThemeScope").finish_non_exhaustive()
    }
}
