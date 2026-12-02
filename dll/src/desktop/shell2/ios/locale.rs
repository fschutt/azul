//! Reads iOS `NSLocale.preferredLanguages` (BCP 47 tags) on window creation and app activation
//! so the window adopts the device language when supported by the app.

use std::sync::Arc;

use azul_css::system::SystemLanguage;
use objc::{class, msg_send, runtime::Object, sel, sel_impl};

use super::IOSWindow;
use crate::desktop::shell2::common::event::PlatformWindow;

/// How many entries of the list are read: a phone lists a handful of languages, and a list that is
/// longer than this is a broken answer.
const MAX_LANGUAGES: usize = 64;

/// The entries of `[NSLocale preferredLanguages]` in the person's order; empty where the call, the
/// list or an entry answers nil.
fn preferred_languages() -> Vec<String> {
    let mut out = Vec::new();
    // SAFETY: `preferredLanguages` is a class method of Foundation that answers an `NSArray` of
    // `NSString` (or nil); every object is checked for nil before a message goes to it, and the
    // strings are copied before the autorelease pool of the caller ends.
    unsafe {
        let list: *mut Object = msg_send![class!(NSLocale), preferredLanguages];
        if list.is_null() {
            return out;
        }
        let count: usize = msg_send![list, count];
        for index in 0..count.min(MAX_LANGUAGES) {
            let entry: *mut Object = msg_send![list, objectAtIndex: index];
            let tag = super::ns_string_to_rust(entry);
            if !tag.is_empty() {
                out.push(tag);
            }
        }
    }
    out
}

/// Returns the first preferred device language matching `known`, or `None` if none match.
pub(super) fn language_of_phone(known: &[SystemLanguage]) -> Option<SystemLanguage> {
    preferred_languages()
        .iter()
        .find_map(|tag| SystemLanguage::from_platform_tag(tag, known))
}

/// Updates the window's `system_style` language to match the device locale if different; caller handles regeneration/redraw.
pub(super) fn adopt_language(window: &mut IOSWindow) {
    let known: Vec<SystemLanguage> = window
        .common
        .layout_window
        .as_ref()
        .map(|lw| lw.known_languages.as_ref().to_vec())
        .unwrap_or_default();
    let Some(language) = language_of_phone(&known) else {
        return;
    };
    if window.common.system_style.language == language {
        return;
    }
    let mut style = (*window.common.system_style).clone();
    style.language = language;
    // Contract shape (snapshot -> mutate -> pass): the adoption is the mutation, the caller's
    // regeneration the pass.
    window.snapshot_window_state_baseline("ios.adopt_language");
    let _changed = window.adopt_system_style(Arc::new(style));
}
