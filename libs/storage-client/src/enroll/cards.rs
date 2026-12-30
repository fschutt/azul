//! The cards for the people whom somebody trusts, and what two of them do together.
//!
//! Example: Anna gives a card to her brother, one to a friend and one to a neighbour. Her laptop burns, and the paper lies
//! beside it. Her brother and the friend give her their cards, she scans both on a new laptop, and two weeks later it is
//! in. One card alone opens nothing, and says nothing about the secret.
//!
//! Whoever has a card needs no account and no program. On it are four lines, the same in the square and as text beside it:
//!
//! ```text
//! azlin-contact:1
//! azlin://203.0.113.7:12611/<key>?map=<root>&account=<number>
//! 0c9e…                                                          the number of the person
//! azlin-card:1:2:2:3:…                                           the share
//! ```

use azlin_cluster_map::address::AccountAddress;
use azlin_keys::strong::{
    recovery::{combine, split, ContactShare, ContactsSecret, WayForm, WayOwner},
    StrongError,
};
use azlin_seams::{AccountId, Entropy, MemberId, Stamp};
use zeroize::Zeroizing;

use super::{
    own_keys::NoKeys,
    paper::{whose, NoPaper},
    way_back::WayBack,
};

/// The first line of a card without its number.
const WORD: &str = "azlin-contact:";

/// How many cards there are, and how many of them bring the person back.
const CARDS: u8 = 3;
const ENOUGH: u8 = 2;

/// The cards of one person, read and put together.
#[derive(Debug)]
pub struct Cards {
    /// One server of the storage, the name of its root key, and the account.
    pub address: AccountAddress,
    pub member: MemberId,
    /// Whoever has it comes in as this person. The program forgets it as soon as it has made the keys
    /// ([`WayBack::by_contacts`]).
    pub secret: ContactsSecret,
}

/// Why some texts bring nobody back.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoCards {
    /// One of them is no card.
    #[error("a card: {0}")]
    Card(#[from] NoPaper),
    /// Two cards are of two people, or one is of another account of hers.
    #[error("the cards do not belong together")]
    OtherPerson,
    /// There is only one, one is there twice, a letter is wrong, or one is of an earlier set.
    #[error("the cards: {0}")]
    Shares(StrongError),
}

impl Cards {
    /// How many cards are made at once.
    pub const MADE: usize = CARDS as usize;

    /// Reads the cards in this text, one after the other. Empty lines do not count.
    ///
    /// # Errors
    ///
    /// See [`NoCards`].
    pub fn read(text: &str) -> Result<Cards, NoCards> {
        let mut cards = one_by_one(text).into_iter();
        let first = cards.next().ok_or(NoPaper::OtherText)?;
        let (address, member, share) = card(first)?;
        let mut shares = vec![share];
        for text in cards {
            let (other, person, share) = card(text)?;
            // The two addresses can name two servers of the storage.
            if other.account != address.account || person != member {
                return Err(NoCards::OtherPerson);
            }
            shares.push(share);
        }
        let secret = combine(&shares).map_err(NoCards::Shares)?;
        Ok(Cards {
            address,
            member,
            secret,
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

/// The parts of the text that begin with the first line of a card. What stands before the first one is a part too, so it is
/// refused and not left out.
fn one_by_one(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut from = 0;
    for (at, _) in text.match_indices(WORD) {
        if !text[from..at].trim().is_empty() {
            parts.push(&text[from..at]);
        }
        from = at;
    }
    if !text[from..].trim().is_empty() {
        parts.push(&text[from..]);
    }
    parts
}

fn card(text: &str) -> Result<(AccountAddress, MemberId, ContactShare), NoPaper> {
    let (address, member, share) = whose(WORD, text)?;
    let share = ContactShare::from_card(share).map_err(|why| NoPaper::Code(why.into()))?;
    Ok((address, member, share))
}

/// New cards for a person, and the way back that two of them are.
#[derive(Debug)]
pub struct NewCards {
    way: WayBack,
    texts: Vec<Zeroizing<String>>,
}

impl NewCards {
    /// Draws the secret and cuts it into three. It takes a second and half a gigabyte, as for a paper.
    ///
    /// # Errors
    ///
    /// No random numbers, or too little memory.
    pub fn draw(
        address: &AccountAddress,
        member: MemberId,
        form: WayForm,
        now: Stamp,
        ent: &mut dyn Entropy,
    ) -> Result<NewCards, NoKeys> {
        let secret = ContactsSecret::generate(ent)?;
        let owner = WayOwner {
            account: AccountId::from_bytes(*address.account.bytes()),
            member,
        };
        let way = WayBack::by_contacts(&owner, &secret, form, now)?;
        let shares = split(&secret, ENOUGH, CARDS, ent)?;
        let texts = shares
            .iter()
            .map(|share| card_text(address, &member, share));
        Ok(NewCards {
            way,
            texts: texts.collect(),
        })
    }

    /// The way back. It counts when the log has it ([`NewWays`](super::NewWays)).
    #[must_use]
    pub const fn way(&self) -> &WayBack {
        &self.way
    }

    /// The way back alone. The texts are printed by then.
    #[must_use]
    pub fn into_way(self) -> WayBack {
        self.way
    }

    /// One text for each card, in buffers that are wiped when they drop.
    #[must_use]
    pub fn texts(&self) -> &[Zeroizing<String>] {
        &self.texts
    }
}

fn card_text(
    address: &AccountAddress,
    member: &MemberId,
    share: &ContactShare,
) -> Zeroizing<String> {
    let open = format!("{WORD}1\n{address}\n{member}\n");
    let share = share.to_card();
    // The room is set aside first: a buffer that grows leaves a copy behind that nobody wipes.
    let room = open.len().saturating_add(share.len());
    let mut text = Zeroizing::new(String::with_capacity(room));
    text.push_str(&open);
    text.push_str(&share);
    text
}

#[cfg(test)]
#[path = "cards_test.rs"]
mod tests;
