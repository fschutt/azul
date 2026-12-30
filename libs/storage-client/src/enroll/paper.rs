//! What stands on the paper with which a person comes back when no device is left.
//!
//! Four lines, the same in the square and as text beside it:
//!
//! ```text
//! azlin-paper:1
//! azlin://203.0.113.7:12611/<key>?map=<root>&account=<number>
//! 0c9e…                                                          the number of the person
//! 7K3M-0QXZ-…                                                    the code
//! ```
//!
//! The code alone would not be enough: the keys of the way back are made from the account and the person too, and without the
//! address the new laptop would not know whom to ask. So nobody has to remember anything.

use azlin_cluster_map::address::{AccountAddress, AzlinText, NotRead};
use azlin_keys::strong::recovery::{StrongCode, WayOwner};
use azlin_seams::{AccountId, MemberId};
use zeroize::Zeroizing;

use super::own_keys::NoKeys;

/// The first line without its number, and the number of this form.
const WORD: &str = "azlin-paper:";
const FORM: &str = "1";

/// A paper that was read.
#[derive(Debug)]
pub struct Paper {
    /// One server of the storage, the name of its root key, and the account.
    pub address: AccountAddress,
    pub member: MemberId,
    /// Whoever has it comes in as this person. The program forgets it as soon as it has made the keys
    /// ([`WayBack::by_code`](super::WayBack::by_code)).
    pub code: StrongCode,
}

/// Why a text is no paper.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoPaper {
    /// It does not begin like one. Example: somebody scanned the square of a voucher.
    #[error("this is not the paper of an account")]
    OtherText,
    /// A newer version of the program printed it.
    #[error("this paper needs a newer version of the program")]
    Newer,
    /// A line is missing, or there is one too many.
    #[error("the text of the paper is not whole")]
    NotWhole,
    #[error("the address on the paper: {0}")]
    Address(#[from] NotRead),
    /// The address names a storage and no account in it.
    #[error("the address on the paper names no account")]
    NoAccount,
    #[error("the number of the person on the paper is not right")]
    Member,
    /// Example: one of its letters was typed wrong.
    #[error("the code on the paper: {0}")]
    Code(NoKeys),
}

/// The text of a paper, in a buffer that is wiped when it drops. Whoever prints it wipes its own copies too.
#[must_use]
pub fn paper_text(
    address: &AccountAddress,
    member: &MemberId,
    code: &StrongCode,
) -> Zeroizing<String> {
    let open = format!("{WORD}{FORM}\n{address}\n{member}\n");
    let code = code.to_text();
    // The room is set aside first: a buffer that grows leaves a copy behind that nobody wipes.
    let room = open.len().saturating_add(code.len());
    let mut text = Zeroizing::new(String::with_capacity(room));
    text.push_str(&open);
    text.push_str(&code);
    text
}

impl Paper {
    /// Reads a text that was scanned or typed. Empty lines and space around a line do not count.
    ///
    /// # Errors
    ///
    /// See [`NoPaper`].
    pub fn read(text: &str) -> Result<Paper, NoPaper> {
        let (address, member, code) = whose(WORD, text)?;
        Ok(Paper {
            address,
            member,
            code: StrongCode::parse(code).map_err(|why| NoPaper::Code(why.into()))?,
        })
    }

    /// Whose way back it is.
    #[must_use]
    pub const fn owner(&self) -> WayOwner {
        WayOwner {
            account: AccountId::from_bytes(*self.address.account.bytes()),
            member: self.member,
        }
    }
}

/// Reads a text of four lines that begins with `word`: whose way back it is, and the line with the secret. A paper and the card of a contact
/// look alike.
pub(super) fn whose<'t>(
    word: &str,
    text: &'t str,
) -> Result<(AccountAddress, MemberId, &'t str), NoPaper> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let form = lines.next().and_then(|line| line.strip_prefix(word));
    if form.ok_or(NoPaper::OtherText)? != FORM {
        return Err(NoPaper::Newer);
    }
    let mut line = || lines.next().ok_or(NoPaper::NotWhole);
    let (address, member, secret) = (line()?, line()?, line()?);
    if lines.next().is_some() {
        return Err(NoPaper::NotWhole);
    }
    let address = match AzlinText::read(address)? {
        AzlinText::Account(address) => address,
        AzlinText::Storage(_)
        | AzlinText::Person(_)
        | AzlinText::Invited(_)
        | AzlinText::App(_) => return Err(NoPaper::NoAccount),
    };
    let member = member.parse().map_err(|_| NoPaper::Member)?;
    Ok((address, member, secret))
}
