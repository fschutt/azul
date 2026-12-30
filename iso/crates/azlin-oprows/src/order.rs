//! The text of an order about an account, and who may sign it.
//!
//! ```text
//! azlin-account-order-v1
//! account=<the number of the account: 32 hex digits>
//! number=<the orders about this account count up from 1>
//! day=<the day on which it was signed, in days since 1970>
//! order=<lock | unlock | ban <day> | unban | close | reopen | links_off | links_on | block_link <link> | unblock_link <link>
//!        | archive | unarchive | erase_again <day>>
//! voucher=<the name of the map key that signs: 96 hex digits>
//! sig=<its signatures over everything above, base64>
//! ```
//!
//! Every line ends in a line feed, and each order has one text only: a text that does not come out again as it went in is refused.
//!
//! The number keeps an old order from coming back. Example: Anna's account was banned with order 4, and order 5 took the ban away. Somebody
//! sends order 4 again. Its signature still holds, and the registry has seen number 5, so it changes no row.

use std::fmt;
use std::num::NonZeroU64;

use azlin_links::PublicLinkId;
use azlin_proto::placement::names::MapKeyId;
use azlin_proto::placement::sign::{MapKey, MapTrust, Order, RestoreSigRefusal};
use azlin_proto::units::ByteSize;
use azlin_proto::{b64, b64_decode};
use azlin_regbase::{AccountId, DayStart, LeaderTime};

/// The first line of the text, and the domain of its signature.
pub const FORMAT: &str = "azlin-account-order-v1";
/// The most bytes of a text. Two signatures of suite 3 have about 6,400 characters.
pub const MAX_TEXT: ByteSize = ByteSize::kib(16);

const KEYS: [&str; 6] = ["account", "number", "day", "order", "voucher", "sig"];
const SECONDS_OF_A_DAY: u64 = 86_400;

/// What the operator does to an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// Its people read and do not write.
    Lock,
    /// Takes the lock away.
    Unlock,
    /// Its links stop at once. Its people read until that day, and then it is locked.
    Ban {
        /// The first day on which it is locked.
        until: DayStart,
    },
    /// Takes the ban away.
    Unban,
    /// From now on no device, no app and no link reads or writes any of it. Whoever comes back with his paper or with two contacts can still
    /// bring a new device. No file is deleted.
    ///
    /// Example: Emil's only laptop is stolen, and he does not have his paper at hand. A lock would let the thief read on.
    Close,
    /// Takes that away.
    Reopen,
    /// Its public links are off.
    LinksOff,
    /// They are on again.
    LinksOn,
    /// One link that somebody has reported opens no more. The others stay open.
    BlockLink {
        /// The link, by the id in its address.
        link: PublicLinkId,
    },
    /// It opens again.
    UnblockLink {
        /// The link.
        link: PublicLinkId,
    },
    /// A locked account is archived: its files may go to a disk that is not in the cluster.
    Archive,
    /// They are in the cluster again.
    Unarchive,
    /// The account was erased, and a copy from before that day has brought it back. It goes once more. This counts only for an account with a
    /// line of that day in the journal of deletions, so it erases nobody else. A banned account keeps its files as evidence, and refuses the order.
    /// Its number is used up then: once the ban is over, the operator signs a new one.
    EraseAgain {
        /// The day in the journal.
        day: DayStart,
    },
}

/// The orders that are one word.
const WORDS: [(&str, Does); 9] = [
    ("lock", Does::Lock),
    ("unlock", Does::Unlock),
    ("unban", Does::Unban),
    ("close", Does::Close),
    ("reopen", Does::Reopen),
    ("links_off", Does::LinksOff),
    ("links_on", Does::LinksOn),
    ("archive", Does::Archive),
    ("unarchive", Does::Unarchive),
];

impl Does {
    fn parse(text: &str) -> Option<Does> {
        match text.split_once(' ') {
            Some(("ban", day)) => Some(Does::Ban {
                until: day_of(day)?,
            }),
            Some(("erase_again", day)) => Some(Does::EraseAgain { day: day_of(day)? }),
            Some(("block_link", link)) => Some(Does::BlockLink {
                link: link.parse().ok()?,
            }),
            Some(("unblock_link", link)) => Some(Does::UnblockLink {
                link: link.parse().ok()?,
            }),
            Some(_) => None,
            None => WORDS
                .into_iter()
                .find(|(word, _)| *word == text)
                .map(|(_, does)| does),
        }
    }
}

impl fmt::Display for Does {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Does::Lock => f.write_str("lock"),
            Does::Unlock => f.write_str("unlock"),
            Does::Ban { until } => write!(f, "ban {}", days_of(*until)),
            Does::Unban => f.write_str("unban"),
            Does::Close => f.write_str("close"),
            Does::Reopen => f.write_str("reopen"),
            Does::LinksOff => f.write_str("links_off"),
            Does::LinksOn => f.write_str("links_on"),
            Does::BlockLink { link } => write!(f, "block_link {link}"),
            Does::UnblockLink { link } => write!(f, "unblock_link {link}"),
            Does::Archive => f.write_str("archive"),
            Does::Unarchive => f.write_str("unarchive"),
            Does::EraseAgain { day } => write!(f, "erase_again {}", days_of(*day)),
        }
    }
}

/// What an order says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Said {
    /// The account that it is about.
    pub account: AccountId,
    /// The number of the order among those about this account. One with a lower number than the newest changes no row.
    ///
    /// Whoever signs takes the second in which he signs, or one more than the highest number in the table if that is higher. So a table that was
    /// set back to the copy of yesterday gives out no number a second time. The registry refuses a number that lies more than a day ahead.
    pub number: NonZeroU64,
    /// The day on which it was signed.
    pub day: DayStart,
    /// What happens to the account.
    pub does: Does,
}

/// Why a text is no order about an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    #[error("the text is longer than 16 KiB")]
    TooLong,
    /// Another first line: another kind of text, or a later form of this one.
    #[error("the first line is not {FORMAT}")]
    WrongFormat,
    /// A line that is missing, stands twice or in another place, or has another name.
    #[error("the lines are not account, number, day, order, voucher and sig, each once and in this order")]
    Lines,
    #[error("account= is not the number of an account (32 hex digits in lower case)")]
    Account,
    #[error("number= is no number from 1 on")]
    Number,
    #[error("day= is no day, counted from 1970")]
    Day,
    #[error("order= is none of the orders about an account")]
    Order,
    #[error("voucher= is not the name of a map key (96 hex digits in lower case)")]
    Voucher,
    #[error("sig= is not base64")]
    Signature,
}

/// The map key did not sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the map key did not sign")]
pub struct NotIssued;

/// An order with its signature. What it orders comes out of [`AccountOrder::check`] alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountOrder {
    said: Said,
    /// The map key that signed.
    voucher: MapKeyId,
    /// Both signatures of suite 3 over the text up to `sig=`.
    sig: Vec<u8>,
}

impl AccountOrder {
    /// The order, signed by `by`.
    ///
    /// # Errors
    /// The key did not sign.
    ///
    /// Caller: the commands `azctl account lock | ban | close | archive | ..` and `azctl link block | unblock`.
    pub fn issue(said: Said, by: &MapKey) -> Result<AccountOrder, NotIssued> {
        let voucher = by.public().map_key_id();
        let text = signed_text(&said, &voucher);
        let sig = by.sign_order(Order::Account, text.as_bytes());
        Ok(AccountOrder {
            said,
            voucher,
            sig: sig.map_err(|_| NotIssued)?,
        })
    }

    /// What the operator orders, when a map key signed it that the root key vouches for, that may sign orders, and that is good at `now`.
    ///
    /// # Errors
    /// Why it does not count.
    ///
    /// Caller: every voter while it applies the order; [`to_send`](crate::to_send) before that, on the server of the leader.
    pub fn check(&self, trust: &MapTrust, now: i64) -> Result<Said, RestoreSigRefusal> {
        let text = signed_text(&self.said, &self.voucher);
        trust.check_order(
            Order::Account,
            &self.voucher,
            text.as_bytes(),
            &self.sig,
            now,
        )?;
        Ok(self.said)
    }

    /// What it claims to say, before anybody has checked it: to sort orders, and to show them.
    #[must_use]
    pub const fn claims(&self) -> &Said {
        &self.said
    }

    /// The whole text.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = signed_text(&self.said, &self.voucher);
        text.push_str("sig=");
        text.push_str(&b64(&self.sig));
        text.push('\n');
        text
    }

    /// Reads a text. Nobody has checked its signature yet: [`AccountOrder::check`].
    ///
    /// # Errors
    /// Why it is no such order.
    pub fn parse(text: &str) -> Result<AccountOrder, TextError> {
        if ByteSize::of_len(text.len()) > MAX_TEXT {
            return Err(TextError::TooLong);
        }
        let mut lines = text.split('\n');
        if lines.next() != Some(FORMAT) {
            return Err(TextError::WrongFormat);
        }
        let mut value = |name: &str| {
            let line = lines.next().and_then(|line| line.strip_prefix(name));
            line.and_then(|rest| rest.strip_prefix('='))
                .ok_or(TextError::Lines)
        };
        let [account, number, day, order, voucher, sig] = KEYS;
        let (account, number, day) = (value(account)?, value(number)?, value(day)?);
        let (order, voucher, sig) = (value(order)?, value(voucher)?, value(sig)?);
        let read = AccountOrder {
            said: Said {
                account: account.parse().map_err(|_| TextError::Account)?,
                number: number.parse().map_err(|_| TextError::Number)?,
                day: day_of(day).ok_or(TextError::Day)?,
                does: Does::parse(order).ok_or(TextError::Order)?,
            },
            voucher: MapKeyId::parse(voucher).map_err(|_| TextError::Voucher)?,
            sig: b64_decode(sig).ok_or(TextError::Signature)?,
        };
        // each order has one text: `number=+5`, capitals in the number of the account and a line behind the last one are none
        if read.to_text() == text {
            Ok(read)
        } else {
            Err(TextError::Lines)
        }
    }
}

/// The text up to `sig=`.
fn signed_text(said: &Said, voucher: &MapKeyId) -> String {
    let Said {
        account,
        number,
        day,
        does,
    } = said;
    let day = days_of(*day);
    format!(
        "{FORMAT}\naccount={account}\nnumber={number}\nday={day}\norder={does}\nvoucher={voucher}\n"
    )
}

/// The days from 1970 to this one.
fn days_of(day: DayStart) -> u64 {
    day.start().as_secs() / SECONDS_OF_A_DAY
}

/// The day with this number. None: any other text, or a day that no clock reaches.
fn day_of(text: &str) -> Option<DayStart> {
    let days: u64 = text.parse().ok()?;
    let start = LeaderTime::from_secs(days.checked_mul(SECONDS_OF_A_DAY)?);
    DayStart::from_start(start)
}

#[cfg(test)]
#[path = "order_test.rs"]
mod tests;
