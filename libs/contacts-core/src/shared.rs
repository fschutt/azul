//! The address book in a folder other devices write into: two versions of a contact as one
//! ([`azul_pim::records`]).
//!
//! What a contact has several of (phones, addresses, groups) is merged one by one. The name's parts are
//! one field, each other line is one. Where both sides changed one field, the version that is saved keeps
//! the contact and the other one becomes a contact next to it, which "Duplicates" finds and merges.

use azul_pim::{
    merge::{field, set},
    records::{self, Record},
    shared_files::{derived_id, is_copy_name, Merged},
};

use crate::{
    contact::{parse_vcf, Contact},
    store::{contact_key, file_of, uid_of_key, APP_FOLDER, SUFFIX},
};

/// Whether `key` is a file the address book reads: a contact or a sync tool's copy of one.
#[must_use]
pub fn reads(key: &str) -> bool {
    key.strip_prefix(APP_FOLDER)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|name| !name.contains('/') && name.ends_with(SUFFIX))
}

/// The first card of a file that is there to its end (a half-written card is none).
fn card(bytes: &[u8]) -> Option<Contact> {
    let text = String::from_utf8_lossy(bytes);
    if !text.trim_end().to_ascii_uppercase().ends_with("END:VCARD") {
        return None;
    }
    parse_vcf(&text).0.into_iter().next()
}

/// The name's parts, which go together.
fn name(c: &Contact) -> [String; 6] {
    [&c.prefix, &c.given, &c.additional, &c.family, &c.suffix, &c.formatted].map(Clone::clone)
}

impl Record for Contact {
    fn key(&self) -> String {
        contact_key(&self.uid)
    }

    fn bytes(&self) -> Vec<u8> {
        file_of(self).1
    }

    /// The file's name is the contact's identity, whatever UID its card carries ([`crate::store`]).
    fn read(key: &str, bytes: &[u8]) -> Option<Contact> {
        let uid = uid_of_key(key)?;
        // `<uid>-LAPTOP.vcf` names a contact too, but its card says whose copy it is.
        if Contact::read_copy(key, bytes).is_some() {
            return None;
        }
        let mut c = card(bytes)?;
        c.uid = uid;
        Some(c)
    }

    fn read_copy(key: &str, bytes: &[u8]) -> Option<Contact> {
        let file = key.strip_prefix(APP_FOLDER)?.strip_prefix('/')?;
        // `anna-2.vcf` may be a contact of its own: only an id this app made is long enough to say that the
        // file is named after it. No contact's file is named as the other ones are.
        let only_a_copy = uid_of_key(key).is_none() || file.contains(".sync-conflict-");
        card(bytes).filter(|c| {
            crate::store::is_safe_uid(&c.uid)
                && is_copy_name(file, &c.uid, SUFFIX)
                && (only_a_copy || azul_storage::ids::is_uuid(&c.uid))
        })
    }

    fn merge(base: Option<&Contact>, a: &Contact, b: &Contact) -> (Contact, bool) {
        let mut conflict = false;
        let mut one = a.clone();
        let (parts, lost) = field(base.map(name).as_ref(), &name(a), &name(b), &Default::default());
        conflict |= lost.is_some();
        [one.prefix, one.given, one.additional, one.family, one.suffix, one.formatted] = parts;
        macro_rules! merged {
            ($($field:ident),*) => {$(
                let (value, lost) = field(base.map(|x| &x.$field), &a.$field, &b.$field, &Default::default());
                one.$field = value;
                conflict |= lost.is_some();
            )*};
        }
        merged!(nickname, org, department, title, birthday, notes, photo);
        macro_rules! sets {
            ($($field:ident),*) => {$(
                one.$field = set(base.map(|x| x.$field.as_slice()), &a.$field, &b.$field);
            )*};
        }
        sets!(phones, emails, addresses, urls, groups, custom, extra);
        one.favorite = field(base.map(|x| &x.favorite), &a.favorite, &b.favorite, &false).0;
        (one, conflict)
    }

    fn as_other(&self) -> Contact {
        Contact {
            uid: derived_id(&[b"other version", self.uid.as_bytes(), &self.bytes()]),
            ..self.clone()
        }
    }
}

/// The merge of a contact's file ([`azul_pim::shared_files::save`]).
#[must_use]
pub fn merge_file(key: &str, base: Option<&[u8]>, mine: &[u8], theirs: &[u8]) -> Merged {
    records::merge_file::<Contact>(key, base, mine, theirs)
}

#[cfg(test)]
#[path = "shared_test.rs"]
mod shared_test;
