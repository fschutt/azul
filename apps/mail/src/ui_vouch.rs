//! What stands beside a sender: the domain that signed the mail ([`crate::vouch`]), or that the address is not the one
//! the person knows.
//!
//! The mark is about the domain, never about the person: the domain stands beside it in full, and a sender with the name
//! of a contact but another address gets none, nor does a domain that only looks like a known one. The mark of a person whose key was verified is another one, above the
//! message ([`crate::ui_crypt`]).

use azul::{dom::AttributeType, prelude::*, str::String as AzString};
use azul_appkit::l10n::{label, t_args, Arg};
use azul_pim::mail_address::{email_domain, parse_mailbox, split_address_line};

use crate::{ids, ui_contacts::Book, vouch::Vouch};

/// What is said about a sender.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Mark {
    /// Nothing.
    None,
    /// This domain sent the mail.
    Sent(String),
    /// This domain says that the mail is false.
    Denied(String),
    /// The name is that of a contact and the address is not, or the domain only looks like one the person knows.
    OtherAddress,
}

/// The mark for the sender `from` of a mail with the result `vouch`. The result counts only for the domain that is
/// shown; before the contacts were read nothing is said for a sender, only against one.
pub(crate) fn mark_of(contacts: &Book, vouch: Option<&Vouch>, from: &str) -> Mark {
    let Some(first) = split_address_line(from).into_iter().next() else {
        return Mark::None;
    };
    let sender = parse_mailbox(&first);
    let domain = email_domain(&sender.address).unwrap_or_default();
    match vouch {
        Some(Vouch::Denied(by)) if *by == domain => Mark::Denied(domain),
        _ if contacts.is_other_address(&sender.name, &sender.address) => Mark::OtherAddress,
        Some(Vouch::Sent(by)) if *by == domain && contacts.loaded => {
            if contacts.is_imitation(&domain) {
                Mark::OtherAddress
            } else {
                Mark::Sent(domain)
            }
        }
        _ => Mark::None,
    }
}

/// What stands beside the sender's name above a message.
pub(crate) fn beside(mark: &Mark) -> Option<Dom> {
    let (icon, text, said) = match mark {
        Mark::Sent(domain) => {
            let said = AzString::from(t_args("azmail-vouch-sent", &[("domain", Arg::from(domain.as_str()))]));
            ("check_circle", AzString::from(domain.as_str()), said)
        }
        Mark::OtherAddress => ("help_outline", label("azmail-vouch-other-address"), label("azmail-vouch-other-address")),
        Mark::None | Mark::Denied(_) => return None,
    };
    Some(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; gap: 4px; flex-shrink: 1; min-width: 0px;")
            .with_child(Dom::create_icon(AzString::from(icon)).with_css("font-size: 14px; flex-shrink: 0;"))
            .with_child(Dom::create_span_with_text(text).with_css("min-width: 0px; overflow-wrap: anywhere;"))
            .with_accessibility_name(said.clone())
            .with_attribute(AttributeType::Title(said))
            .with_id(ids::SENDER_MARK),
    )
}

#[cfg(test)]
#[path = "ui_vouch_test.rs"]
mod ui_vouch_test;
