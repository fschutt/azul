//! A card as AzContacts' contact, and back. The contact goes by the id of its entry here (it names no file
//! of the app and is no UID of the server); the card keeps its own UID.

use azcontacts_core::{contact::Contact, vcard::Version};

use crate::{
    card::{self, is_group, is_version_4},
    doc::{Doc, DocError},
};

fn version_of(text: &str) -> Version {
    if is_version_4(text) {
        Version::V4
    } else {
        Version::V3
    }
}

/// The contact the entry `id` with the card `text` is; `None` for a group of people and for a text that is
/// no card.
#[must_use]
pub fn contact_of(id: &str, text: &str) -> Option<Contact> {
    let doc = Doc::parse(text).ok()?;
    if is_group(doc.root("VCARD")?) {
        return None;
    }
    let (cards, _) = azcontacts_core::vcard::parse(text);
    let mut contact = Contact::from_card(cards.first()?);
    contact.uid = id.to_string();
    Some(contact)
}

/// The card `text` with the contact changed to `after`; `now` is the time in UTC (`20261221T220000Z`).
///
/// # Errors
///
/// `text` is no card.
pub fn edited(id: &str, text: &str, after: &Contact, now: &str) -> Result<String, DocError> {
    let before = contact_of(id, text).ok_or(DocError::Missing)?;
    let version = version_of(text);
    card::apply(text, &before.to_vcf(version), &after.to_vcf(version), now)
}

/// The card of a new contact, for an address book that takes vCard 4.0 or only 3.0.
#[must_use]
pub fn created(contact: &Contact, vcard_4: bool) -> String {
    let mut contact = contact.clone();
    if !azcontacts_core::store::is_safe_uid(&contact.uid) {
        contact.uid = azcontacts_core::store::new_uid();
    }
    contact.to_vcf(if vcard_4 { Version::V4 } else { Version::V3 })
}

#[cfg(test)]
#[path = "contacts_test.rs"]
mod contacts_test;
