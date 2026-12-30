//! The title and the message of a link. The storage keeps them sealed with the key that opens the link
//! ([`crate::open_key`]), so it cannot read them, and neither can somebody who has the link and not its password.

use azlin_beneath::shared::is_invisible;
use azlin_keys::Entropy;
use azlin_wire::values::{SealedMessage, SealedTitle};
use azul_crypto::kdf::Context;

use crate::{
    names::ends_a_line,
    sealed::{self, NotSealed, MORE},
};

const TITLE: Context = Context("azlin-linkkit key of the title v1");
const MESSAGE: Context = Context("azlin-linkkit key of the message v1");
/// The longest title, in bytes.
pub const TITLE_MOST: usize = SealedTitle::MOST as usize - MORE;
/// The longest message, in bytes.
pub const MESSAGE_MOST: usize = SealedMessage::MOST as usize - MORE;

/// Why a text was not sealed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoText {
    /// It is longer than [`TITLE_MOST`] or [`MESSAGE_MOST`].
    #[error("the text is too long")]
    TooLong,
    /// The computer gave no random bytes.
    #[error("the text could not be sealed")]
    Crypto,
}

/// Seals the title with the key that opens the link.
///
/// # Errors
///
/// See [`NoText`].
pub fn seal_title(
    link: &[u8; 32],
    title: &str,
    entropy: &mut dyn Entropy,
) -> Result<SealedTitle, NoText> {
    SealedTitle::new(seal(&TITLE, link, title, TITLE_MOST, entropy)?).ok_or(NoText::TooLong)
}

/// Seals the message with the key that opens the link.
///
/// # Errors
///
/// See [`NoText`].
pub fn seal_message(
    link: &[u8; 32],
    message: &str,
    entropy: &mut dyn Entropy,
) -> Result<SealedMessage, NoText> {
    SealedMessage::new(seal(&MESSAGE, link, message, MESSAGE_MOST, entropy)?).ok_or(NoText::TooLong)
}

/// The title, as one line to show. `None` when this key does not open it, or when there is no sign to see in it.
#[must_use]
pub fn open_title(link: &[u8; 32], sealed: &SealedTitle) -> Option<String> {
    let text = open(&TITLE, link, sealed.as_bytes())?;
    let line: String = text
        .chars()
        .filter(|c| !is_invisible(*c))
        .map(|c| if ends_a_line(c) { ' ' } else { c })
        .collect();
    Some(line.trim().to_string()).filter(|line| !line.is_empty())
}

/// The message to show, which may have several lines. `None` as in [`open_title`].
#[must_use]
pub fn open_message(link: &[u8; 32], sealed: &SealedMessage) -> Option<String> {
    let text = open(&MESSAGE, link, sealed.as_bytes())?;
    let text = text
        .replace("\r\n", "\n")
        .replace(['\u{2028}', '\u{2029}'], "\n");
    let shown: String = text
        .chars()
        .filter(|c| !is_invisible(*c))
        .map(|c| if ends_a_line(c) && c != '\n' { ' ' } else { c })
        .collect();
    Some(shown.trim().to_string()).filter(|shown| !shown.is_empty())
}

fn seal(
    context: &Context,
    link: &[u8; 32],
    text: &str,
    most: usize,
    entropy: &mut dyn Entropy,
) -> Result<Vec<u8>, NoText> {
    if text.len() > most {
        return Err(NoText::TooLong);
    }
    sealed::seal(context, link, &[], text.as_bytes(), entropy).map_err(|NotSealed| NoText::Crypto)
}

fn open(context: &Context, link: &[u8; 32], sealed: &[u8]) -> Option<String> {
    let plain = sealed::open(context, link, &[], sealed)?;
    String::from_utf8(plain.to_vec()).ok()
}

#[cfg(test)]
#[path = "text_test.rs"]
mod text_test;
