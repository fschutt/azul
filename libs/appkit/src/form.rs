//! What the windows of the heavy Azlin apps decide the same way besides what `shell` lays out for
//! them (feature `azul`): whether the window is built as a phone's or a desktop's (the form a scenario
//! or a picture asks for on a desktop included), how the sidebar starts, and what a choice does to a
//! phone's drawer. The window's layout itself - the strip of tabs, the frame, the keyboard's lift -
//! is [`crate::shell`]'s.
//!
//! - [`form_of`] / [`form_from_env`]: `phone` / `desktop` (any case) in an environment variable
//!   (`AZNOTES_FORM`, ...) is what the scenarios and the pictures of a desktop window use for the
//!   phone preset; anything else is [`FormFactor::Auto`], the window decides;
//! - [`phone_of`]: whether the window being laid out is a phone's, by the engine's one rule
//!   (`Phone` always, `Desktop` never, `Auto` on a touch platform or a simulated phone narrower than
//!   600 dp; a desktop window narrowed stays a desktop's, a tablet or a phone on its side at 600 dp
//!   and more is a desktop's: text headers beside the slim rail); the app records it in its state
//!   for its event handlers;
//! - [`starts_as_phone`] / [`initial_sidebar`] / [`after_choice`]: where the sidebar starts (a phone with the
//!   drawer shut, a desktop as it was left: `shell::initial_sidebar` of the answer) and what choosing a row
//!   does (it closes a phone's drawer and nothing else).
//!
//! Every left / right decision stays in the widget family (`sidebar_edge`, `preview_edge`,
//! `Handedness`): an app decides no side of its own.

use azul::widgets::{FormFactor, SidebarState};

/// The form a variable's value asks for: `phone`, `desktop` (any case, blanks around), else the
/// window decides.
#[must_use]
pub fn form_of(value: Option<&str>) -> FormFactor {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("phone") => FormFactor::Phone,
        Some("desktop") => FormFactor::Desktop,
        _ => FormFactor::Auto,
    }
}

/// [`form_of`] the environment variable `var`.
#[must_use]
pub fn form_from_env(var: &str) -> FormFactor {
    form_of(std::env::var(var).ok().as_deref())
}

/// Whether this build runs on a touch platform.
#[must_use]
pub const fn touch_platform() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

/// Whether the window being laid out NOW is built as a phone's: the engine's ONE rule
/// (`FormFactor::resolved`), the one the frame, the sidebar and the tab strip decide by themselves, so
/// that the app's own pieces (the ribbon's face, the sheets) always agree with them: `Phone` always,
/// `Desktop` never, `Auto` on a touch platform - or on a desktop window that simulates a phone
/// (`set_display_preset`, what the scenarios and the audit pictures use) - narrower than 600 dp. It
/// reads the window being built, so ask it in the layout callback only; an event handler asks what the
/// last layout recorded (keep the answer in the app's state).
#[must_use]
pub fn phone_of(form: FormFactor) -> bool {
    matches!(form.resolved(), FormFactor::Phone)
}

/// Whether a window of `form` starts as a phone's, before its first layout has measured it: `Phone`
/// always, `Desktop` never, `Auto` on a touch platform (`touch`). Hand it to `shell::initial_sidebar`.
#[must_use]
pub const fn starts_as_phone(form: FormFactor, touch: bool) -> bool {
    match form {
        FormFactor::Phone => true,
        FormFactor::Desktop => false,
        FormFactor::Auto => touch,
    }
}

/// The sidebar's state at the start: the shell's (`shell::initial_sidebar`: a phone with the drawer shut, a desktop with the sidebar
/// open) - and a desktop that was left with the rail (`collapsed`, the app's remembered choice) starts with the rail.
#[must_use]
pub fn initial_sidebar(form: FormFactor, touch: bool, collapsed: bool) -> SidebarState {
    let phone = starts_as_phone(form, touch);
    if collapsed && !phone {
        SidebarState::Rail
    } else {
        crate::shell::initial_sidebar(phone)
    }
}

/// The sidebar's state after a choice (a row, Help, a place): choosing closes a phone's drawer.
#[must_use]
pub const fn after_choice(state: SidebarState, phone: bool) -> SidebarState {
    match (state, phone) {
        (SidebarState::Expanded, true) => SidebarState::Rail,
        (other, _) => other,
    }
}

#[cfg(test)]
#[path = "form_test.rs"]
mod form_test;
