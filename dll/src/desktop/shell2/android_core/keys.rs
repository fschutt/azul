//! What a key of a hardware keyboard types on Android.
//!
//! Soft keyboards go through `InputConnection`, whereas hardware keyboards and `adb shell input text`
//! deliver unconsumed `KeyEvent`s to `dispatchKeyEvent` (`AKeyEvent` lacks character mapping). Java reads the
//! characters off the event (`NativeTextBridge.keyText`); what they mean is decided here.

/// `KeyEvent.META_ALT_ON`: the left Alt, the right one, or both.
const META_ALT_ON: i32 = 0x0000_0002;
/// `KeyEvent.META_ALT_LEFT_ON`.
const META_ALT_LEFT_ON: i32 = 0x0000_0010;
/// `KeyEvent.META_ALT_RIGHT_ON`: AltGr, on a keyboard whose layout has a third character on its keys.
const META_ALT_RIGHT_ON: i32 = 0x0000_0020;
/// `KeyEvent.META_CTRL_ON`.
const META_CTRL_ON: i32 = 0x0000_1000;
/// `KeyEvent.META_META_ON`.
const META_META_ON: i32 = 0x0001_0000;
/// `KeyCharacterMap.COMBINING_ACCENT`: the character is a dead key's accent, not text (yet).
const COMBINING_ACCENT: i32 = i32::MIN;

/// A key as the Java side reads it off the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Key {
    /// The key went down (or repeats).
    pub down: bool,
    /// `KeyEvent.getUnicodeChar()`: the character with all modifiers that are held; 0 for none.
    pub character: i32,
    /// `KeyEvent.getUnicodeChar(metaState without Alt)`.
    pub without_alt: i32,
    /// `KeyEvent.getMetaState()`.
    pub modifiers: i32,
    /// The accent of the dead key pressed before; 0 for none.
    pub accent: i32,
    /// `KeyCharacterMap.getDeadChar(accent, character)`: both in one character; 0 when there is none.
    pub composed: i32,
}

/// The text the key types; `None` for a release, a shortcut, a key without a character, a control character (they have
/// paths of their own) and a dead key, whose accent waits for the next key.
///
/// - The right Alt is AltGr where the layout has a character for it (`@ { [ \ ] } ~ €` of a German keyboard), and a
///   modifier of a shortcut, as the left one, where it has none.
/// - After a dead key: the letter with its accent (`ñ`, `é`, `ô`), or both one after the other when no such letter
///   exists. The dead key twice, or a space after it, is the accent itself ([`spelled_alone`]).
#[must_use]
pub fn typed_text(key: Key) -> Option<String> {
    if !key.down || key.modifiers & (META_CTRL_ON | META_META_ON) != 0 {
        return None;
    }
    if key.modifiers & META_ALT_ON != 0 {
        let alt_gr = key.modifiers & META_ALT_RIGHT_ON != 0 && key.modifiers & META_ALT_LEFT_ON == 0;
        if !alt_gr || key.character == key.without_alt {
            return None;
        }
    }
    if key.character & COMBINING_ACCENT != 0 {
        let accent = key.character & !COMBINING_ACCENT;
        return (accent == key.accent).then(|| printable(accent)).flatten().map(|c| spelled_alone(c).into());
    }
    let character = printable(key.character)?;
    let Some(accent) = printable(key.accent) else {
        return Some(character.into());
    };
    if character == ' ' {
        return Some(spelled_alone(accent).into());
    }
    Some(printable(key.composed).map_or_else(|| [spelled_alone(accent), character].iter().collect(), String::from))
}

/// An accent on its own is the character of the ASCII table where there is one: Android's key maps say `^` as U+02C6, a grave accent
/// as U+02CB and `~` as U+02DC, and a power in a formula or the quotes of a piece of code need the others.
const fn spelled_alone(accent: char) -> char {
    match accent {
        '\u{2c6}' => '^',
        '\u{2cb}' => '`',
        '\u{2dc}' => '~',
        other => other,
    }
}

/// The code point as a character that is text.
fn printable(code: i32) -> Option<char> {
    let c = u32::try_from(code).ok().filter(|code| *code != 0).and_then(char::from_u32)?;
    (!c.is_control()).then_some(c)
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
