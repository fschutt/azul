//! The title and the message of a link. The storage keeps them sealed with the key that opens the link
//! ([`crate::open_key`]), so it cannot read them, and neither can somebody who has the link and not its password.

use azlin_beneath::shared::is_invisible;
use azlin_keys::Entropy;
use azlin_wire::values::{SealedMessage, SealedTitle};
use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg, TAG_BYTES},
    kdf::{kdf, Context},
};
use zeroize::Zeroizing;

use crate::names::ends_a_line;

const TITLE: Context = Context("azlin-linkkit key of the title v1");
const MESSAGE: Context = Context("azlin-linkkit key of the message v1");
const CIPHER: AeadAlg = AeadAlg::XChaCha20Poly1305;
const NONCE: usize = CIPHER.nonce_len();
/// The longest title, in bytes.
pub const TITLE_MOST: usize = SealedTitle::MOST as usize - NONCE - TAG_BYTES;
/// The longest message, in bytes.
pub const MESSAGE_MOST: usize = SealedMessage::MOST as usize - NONCE - TAG_BYTES;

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

fn key_of(context: &Context, link: &[u8; 32]) -> Option<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0u8; 32]);
    kdf(context, &[link], key.as_mut_slice()).ok()?;
    Some(key)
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
    let key = key_of(context, link).ok_or(NoText::Crypto)?;
    let mut sealed = vec![0u8; NONCE];
    entropy.fill(&mut sealed).map_err(|_| NoText::Crypto)?;
    let body = aead_seal_with_nonce(CIPHER, key.as_slice(), &sealed, &[], text.as_bytes())
        .map_err(|_| NoText::Crypto)?;
    sealed.extend_from_slice(&body);
    Ok(sealed)
}

fn open(context: &Context, link: &[u8; 32], sealed: &[u8]) -> Option<String> {
    let key = key_of(context, link)?;
    let (nonce, body) = sealed.split_at_checked(NONCE)?;
    let plain = aead_open_with_nonce(CIPHER, key.as_slice(), nonce, &[], body).ok()?;
    String::from_utf8(plain.to_vec()).ok()
}

#[cfg(test)]
#[path = "text_test.rs"]
mod text_test;
