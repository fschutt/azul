//! The one line with which a mail server gets its storage. A computer of the account makes it (`azdrive cloud mail-server`), and the person
//! pastes it into AzWorkspace, which writes the files on the server.
//!
//! ```text
//! azlin-mail-copy-1:<base64url of
//!   { "storage": "azlin://203.0.113.7:12611/<key of a server>?map=<name of the root key>",
//!     "drop": { ... as in drop.json ... },
//!     "account": "<32 digits>", "member": "<32 digits>", "key": "<132 digits>" }>
//! ```
//!
//! **The line is a secret.** Whoever has it can sign in at the storage as this server. He can put files into its request until the line is
//! made anew, and he can read nothing there. So the program writes it into a file of this person alone, and AzWorkspace takes it in a field
//! that shows no letters and sends it on over standard input.

use std::fmt;

use azlin_client::first::AzlinText;
use azlin_seams::{AccountId, MemberId};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::dropfile::{read, DropFile, Dropped};

/// How every such line begins, up to its number.
const BEGINS: &str = "azlin-mail-copy-";
/// The form that this program writes and reads.
const FORM: &str = "1";
/// The most characters that are read. A line has about 4,000.
const MOST: usize = 64 * 1024;

/// What a server gets.
pub struct SetUp {
    /// The `azlin://` line of the storage.
    pub storage: String,
    /// Where the mails go, and the key that they are sealed to.
    pub drop: Dropped,
    pub account: AccountId,
    /// Under which number the team has the server.
    pub member: MemberId,
    /// The key with which the server signs in, in digits, as its file has it.
    pub key: Zeroizing<String>,
}

/// The ids, and never the key.
impl fmt::Debug for SetUp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SetUp({}, {}, ***)", self.member, self.storage)
    }
}

/// Why a text sets up no server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoSetUp {
    /// It is something else, for example an address.
    OtherText,
    /// A newer version of the program has made it.
    Newer,
    /// It begins like one, and a part is missing or changed.
    Damaged,
}

#[derive(Serialize)]
struct Written<'a> {
    storage: &'a str,
    drop: DropFile,
    account: String,
    member: String,
    key: &'a str,
}

#[derive(Deserialize)]
struct Text {
    storage: String,
    drop: DropFile,
    account: String,
    member: String,
    key: String,
}

impl SetUp {
    /// The line. `None`: there is no room for it, which does not happen with a key that this program knows.
    #[must_use]
    pub fn to_line(&self) -> Option<Zeroizing<String>> {
        let text = Written {
            storage: &self.storage,
            drop: DropFile::of(&self.drop),
            account: self.account.to_string(),
            member: self.member.to_string(),
            key: &self.key,
        };
        // Both buffers have their whole room from the beginning: one that grows leaves its older bytes in the memory.
        let mut bytes = Zeroizing::new(Vec::with_capacity(MOST));
        serde_json::to_writer(&mut *bytes, &text).ok()?;
        if bytes.len() > MOST / 2 {
            return None;
        }
        let mut line = Zeroizing::new(String::with_capacity(MOST));
        line.push_str(BEGINS);
        line.push_str(FORM);
        line.push(':');
        URL_SAFE_NO_PAD.encode_string(&*bytes, &mut line);
        Some(line)
    }

    /// Reads a line as a person pastes it. A window may have broken it into several.
    ///
    /// # Errors
    ///
    /// See [`NoSetUp`].
    pub fn read(pasted: &str) -> Result<SetUp, NoSetUp> {
        let pasted = pasted.trim();
        let rest = pasted.strip_prefix(BEGINS).ok_or(NoSetUp::OtherText)?;
        let (form, rest) = rest.split_once(':').ok_or(NoSetUp::Damaged)?;
        if form != FORM {
            return Err(NoSetUp::Newer);
        }
        if rest.len() > MOST {
            return Err(NoSetUp::Damaged);
        }
        let mut line = Zeroizing::new(String::with_capacity(rest.len()));
        line.extend(rest.chars().filter(|c| !c.is_whitespace()));
        let bytes = URL_SAFE_NO_PAD.decode(line.as_bytes());
        let bytes = Zeroizing::new(bytes.map_err(|_| NoSetUp::Damaged)?);
        let text: Text = serde_json::from_slice(&bytes).map_err(|_| NoSetUp::Damaged)?;
        let key = Zeroizing::new(text.key);
        let drop = read(&text.drop).map_err(|_| NoSetUp::Damaged)?;
        let Ok(AzlinText::Storage(storage)) = AzlinText::read(&text.storage) else {
            return Err(NoSetUp::Damaged);
        };
        let is_digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        let is_key = !key.is_empty() && key.len() % 2 == 0 && key.bytes().all(is_digit);
        if !is_key || storage.root() != drop.place.anchors.root {
            return Err(NoSetUp::Damaged);
        }
        Ok(SetUp {
            storage: storage.to_string(),
            drop,
            account: text.account.parse().map_err(|_| NoSetUp::Damaged)?,
            member: text.member.parse().map_err(|_| NoSetUp::Damaged)?,
            key,
        })
    }
}

#[cfg(test)]
#[path = "setup_test.rs"]
mod tests;
