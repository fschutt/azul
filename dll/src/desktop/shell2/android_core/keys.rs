//! Extracts typed Unicode characters from Android `KeyEvent`s (`getUnicodeChar()` + `getMetaState()`).
//!
//! Soft keyboards go through `InputConnection`, whereas hardware keyboards and `adb shell input text`
//! deliver unconsumed `KeyEvent`s to `dispatchKeyEvent` (`AKeyEvent` lacks character mapping).

/// `KeyEvent.META_ALT_ON`.
const META_ALT_ON: i32 = 0x0000_0002;
/// `KeyEvent.META_CTRL_ON`.
const META_CTRL_ON: i32 = 0x0000_1000;
/// `KeyEvent.META_META_ON`.
const META_META_ON: i32 = 0x0001_0000;
/// `KeyCharacterMap.COMBINING_ACCENT`: the character is a dead key's accent, not text (yet).
const COMBINING_ACCENT: i32 = i32::MIN;

/// Returns the character typed on key-down from `KeyEvent.getUnicodeChar()` and `getMetaState()`.
///
/// Returns `None` on key-up, when Ctrl/Alt/Meta is held, for control characters (handled by
/// dedicated key paths), for `0`, or for combining dead-key accents.
#[must_use]
pub fn typed_text(down: bool, unicode: i32, meta_state: i32) -> Option<String> {
    if !down || unicode == 0 || unicode & COMBINING_ACCENT != 0 {
        return None;
    }
    if meta_state & (META_ALT_ON | META_CTRL_ON | META_META_ON) != 0 {
        return None;
    }
    let c = u32::try_from(unicode).ok().and_then(char::from_u32)?;
    (!c.is_control()).then(|| c.to_string())
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
