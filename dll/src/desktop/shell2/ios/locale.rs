//! Reads iOS `NSLocale.preferredLanguages` (BCP 47 tags) on window creation, when the app becomes active and
//! in the display tick's read of the settings, so the window adopts the device language when supported by the app.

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
    crate::env::first_language(&preferred_languages(), known)
}

/// The phone's first language before any window, scene or app delegate exists: what `AppConfig::create` puts in the style, so the words
/// an app says in `start()` (the title of its first document) are in it. `NSLocale.preferredLanguages` needs none of them. The array is
/// autoreleased and `start()` runs before UIKit has opened a pool, so one is opened here.
pub(crate) fn language_at_start() -> Option<SystemLanguage> {
    objc::rc::autoreleasepool(|| language_of_phone(&[]))
}

/// Returns the language the phone reports now, resolved against the app's known languages (their right-to-left-ness),
/// or `None` if the phone names none: the style then keeps the language it has.
pub(super) fn reported_language(window: &IOSWindow) -> Option<SystemLanguage> {
    let known = window.common.languages_known();
    language_of_phone(&known)
}

/// Adopts the phone's language when it is not the one the platform reported the last time: the style that carries it
/// goes through the engine (`PlatformWindow::adopt_system_style` translates the laid-out text again in place, or builds
/// `layout()` again when it read the locale) and the pass that tells `SystemStyleChanged` follows; the caller asks for
/// the regeneration and the frame.
pub(super) fn adopt_language(window: &mut IOSWindow) {
    let Some(language) = reported_language(window) else {
        return;
    };
    // Contract shape (snapshot -> mutate -> pass) is the engine's: only when the report moved.
    let _ = window.adopt_reported_language_and_tell(language);
}
