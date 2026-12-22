//! The address books on a server (azlin-dav-core): how their contacts stand beside those of this device.
//!
//! A contact of a server's address book has no file in the data folder. It is shown from its card in the account's
//! folder, and a change goes back into that card ([`store`], [`remove`]), where every line AzContacts does not know
//! stays. The rest of the app sees contacts like any other; the places that write or delete a contact's file ask here
//! first.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

use azlin_dav::{
    account::{Account, Collection},
    client::Kind,
    contacts::{contact_of, created, edited},
    shelf::{Item, Saved},
};
use azlin_dav_ui::{Change, DavUi, Host, NotSaved, Step};
use azul::{
    callbacks::DropDownOnChoiceChangeCallbackType,
    file::FilePath,
    prelude::*,
    widgets::DropDown,
};
use azul_appkit::{
    files::FileJob,
    l10n::{label, t, t_label},
    ui as kit,
};

use crate::{
    contact::Contact,
    store,
    ui::{self, ContactsApp, Reading},
};

/// Where a contact of a server's address book comes from.
#[derive(Debug, Clone)]
pub(crate) struct Held {
    account: String,
    book: String,
    /// The card as the contact was shown from it.
    text: Arc<str>,
}

/// A contact a worker thread read, and where it comes from.
pub struct Entry {
    contact: Contact,
    held: Held,
}

/// A merge whose contact is not on disk yet: the other one is deleted after it, or stays when it does not land.
struct Merging {
    /// What the merged contact's file would be called (the name `merged_away` knows it by).
    key: String,
    other: Contact,
}

/// The server's side of the address book.
pub(crate) struct ServerBook {
    pub(crate) page: DavUi,
    /// By the contact's id here, which is its entry's.
    held: BTreeMap<String, Held>,
    /// The card the open form was filled from: a sync may show a newer one meanwhile.
    editing: Option<(String, Held)>,
    /// The address book a new contact goes into; `None`: this device's.
    target: Option<String>,
    /// Merges on their way to the disk, by their step.
    merging: BTreeMap<u64, Merging>,
    steps: u64,
}

/// The settings line with the address book of new contacts.
const TARGET_KEY: &str = "new-in";

impl ServerBook {
    /// The accounts of this user for the Azlin data folder `root`; `target` is what the settings keep.
    pub(crate) fn new(root: &std::path::Path, target: Option<&str>) -> ServerBook {
        ServerBook {
            page: DavUi::new(Kind::Contacts, user_data(), root),
            held: BTreeMap::new(),
            editing: None,
            target: target.filter(|t| !t.is_empty()).map(str::to_string),
            merging: BTreeMap::new(),
            steps: 0,
        }
    }

    fn step(&mut self, account: &str, book: &str, change: Change) -> u64 {
        self.steps += 1;
        self.page.change(Step::new(self.steps, vec![(account.to_string(), book.to_string(), change)], Vec::new()));
        self.steps
    }

    /// A form opens, or is closed: what the next one is filled from is what is shown then.
    pub(crate) fn forget_base(&mut self) {
        self.editing = None;
    }

    /// As [`ServerBook::forget_base`], when it is about the contact `uid`.
    fn forget_base_of(&mut self, uid: &str) {
        self.editing.take_if(|(edited, _)| edited == uid);
    }

    /// Whether the contact `uid` is one of a server.
    pub(crate) fn has(&self, uid: &str) -> bool {
        self.held.contains_key(uid)
    }

    /// Where the contact `uid` comes from, as the person saw it.
    fn source(&self, uid: &str) -> Option<Held> {
        let editing = self.editing.as_ref().filter(|(edited, _)| edited == uid).map(|(_, held)| held);
        editing.or_else(|| self.held.get(uid)).cloned()
    }

    fn is_writable(&self, book: &str) -> bool {
        self.page.collection(book).is_some_and(|(_, c)| c.writable && !c.gone)
    }
}

/// The folder the system gives programs for the user's data.
fn user_data() -> Option<PathBuf> {
    FilePath::get_data_dir().into_option().map(|dir| PathBuf::from(dir.inner.as_str()))
}

/// Now, as a card writes it (`20261221T220000Z`).
fn now() -> String {
    azul_storage::time::amz_date(azul_storage::time::now_unix())
}

/// Whether the contact `uid` is in an address book that takes no changes.
pub(crate) fn is_read_only(s: &ContactsApp, uid: &str) -> bool {
    s.server.held.get(uid).is_some_and(|held| !s.server.is_writable(&held.book))
}

/// Queues the change of the card `held` to what `c` says; `None` when the card cannot be changed.
fn change(s: &mut ContactsApp, held: Held, c: &Contact) -> Option<u64> {
    match edited(&c.uid, &held.text, c, &now()) {
        Ok(text) => {
            let change = Change::Save { id: c.uid.clone(), seen: held.text.to_string(), text: text.clone() };
            let step = s.server.step(&held.account, &held.book, change);
            s.server.held.insert(c.uid.clone(), Held { text: Arc::from(text.as_str()), ..held });
            Some(step)
        }
        Err(e) => {
            eprintln!("[azcontacts] the card of {} cannot be changed: {e}", c.uid);
            s.notice = t("azcontacts-server-unreadable");
            None
        }
    }
}

/// Writes the contact two were merged into when it is a server's: `true`. `other` is deleted when that is on disk; when
/// it does not get there, both are shown again.
pub(crate) fn store_merged(s: &mut ContactsApp, merged: &Contact, other: Contact) -> bool {
    let Some(held) = s.server.source(&merged.uid) else { return false };
    let (before, key) = (contact_of(&merged.uid, &held.text), store::contact_key(&merged.uid));
    match change(s, held, merged) {
        Some(step) => {
            s.server.merging.insert(step, Merging { key, other });
        }
        None => {
            if let (Some(at), Some(before)) = (s.book.iter().position(|c| c.uid == merged.uid), before) {
                s.book[at] = before;
            }
            not_merged(s, Merging { key, other });
        }
    }
    true
}

/// The merged contact is not on disk: nothing is deleted, and the other contact is there again.
fn not_merged(s: &mut ContactsApp, merge: Merging) {
    let away = store::contact_key(&merge.other.uid);
    s.merged_away.retain(|(kept, gone)| *kept != merge.key || *gone != away);
    if !s.book.iter().any(|c| c.uid == merge.other.uid) {
        s.book.push(merge.other);
    }
}

/// Writes the contact when it is, or goes to, a server's address book: `true`. `false`: it is a contact of this device,
/// the caller writes its file. A new contact gets the id of its entry; one that cannot be changed is `c` as it was.
pub(crate) fn store(s: &mut ContactsApp, c: &mut Contact) -> bool {
    let is_new = !s.book.iter().any(|x| x.uid == c.uid);
    let done = match s.server.source(&c.uid) {
        Some(held) => {
            if change(s, held, c).is_none() {
                if let Some(before) = s.book.iter().find(|x| x.uid == c.uid) {
                    *c = before.clone();
                }
            }
            true
        }
        None => {
            let target = s.server.target.clone().filter(|book| is_new && s.server.is_writable(book));
            target.is_some_and(|book| {
                let Some((url, id)) = s.server.page.new_entry(&book) else { return false };
                let Some((account, vcard_4)) = s.server.page.collection(&book).map(|(a, b)| (a.id.clone(), b.vcard_4)) else { return false };
                let text = created(c, vcard_4);
                s.server.step(&account, &book, Change::Add { url, text: text.clone() });
                c.uid = id;
                s.server.held.insert(c.uid.clone(), Held { account, book, text: Arc::from(text.as_str()) });
                true
            })
        }
    };
    if done {
        s.server.forget_base_of(&c.uid);
    }
    done
}

/// Starts what [`store`] and [`remove`] queued.
pub(crate) fn go(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny) {
    azlin_dav_ui::pump::<ContactsApp>(app, &mut s.server.page, info);
}

/// Deletes the contact `uid` when it is a server's; `false` when it is a contact of this device.
pub(crate) fn remove(s: &mut ContactsApp, uid: &str) -> bool {
    let Some(held) = s.server.source(uid) else { return false };
    s.server.held.remove(uid);
    s.server.forget_base_of(uid);
    let change = Change::Delete { id: uid.to_string(), seen: held.text.to_string() };
    s.server.step(&held.account, &held.book, change);
    true
}

impl Host for ContactsApp {
    type Entry = Entry;

    fn dav(&mut self) -> &mut DavUi {
        &mut self.server.page
    }

    fn read(account: &Account, collection: &Collection, id: &str, item: &Item) -> Vec<Entry> {
        let Some(text) = item.text() else { return Vec::new() };
        let Some(contact) = contact_of(id, text) else { return Vec::new() };
        let held = Held { account: account.id.clone(), book: collection.id.clone(), text: Arc::from(text) };
        vec![Entry { contact, held }]
    }

    fn show(&mut self, entries: Vec<Entry>) {
        // what the open form was filled from
        let open = match &self.reading {
            Reading::Edit(form) => form.original.as_ref().map(|c| c.uid.clone()),
            _ => None,
        };
        let kept = self.server.editing.take().filter(|(uid, _)| open.as_ref() == Some(uid));
        self.server.editing = kept.or_else(|| open.and_then(|uid| self.server.held.get(&uid).cloned().map(|held| (uid, held))));
        let old: BTreeSet<String> = std::mem::take(&mut self.server.held).into_keys().collect();
        let selected = self.selected.clone();
        // the merge screen names contacts by their place in the book
        let pair = ui::merge_place(self);
        self.book.retain(|c| !old.contains(&c.uid));
        for entry in entries {
            // one that a merge took in goes when the merged one is written: it is not shown again until then
            let is_merged = self.merged_away.iter().any(|(_, gone)| *gone == store::contact_key(&entry.contact.uid));
            self.server.held.insert(entry.contact.uid.clone(), entry.held);
            if !is_merged {
                self.book.push(entry.contact);
            }
        }
        if let Some(place) = pair {
            ui::merge_goes_on(self, place);
        }
        if selected.is_some() && self.selected_index().is_none() {
            let first = self.view().first().map(|&i| self.book[i].uid.clone());
            self.select(first);
        }
        println!("AZCONTACTS_SERVER_LOADED {}", self.server.held.len());
    }

    fn close(&mut self, info: &mut CallbackInfo, _app: &RefAny) {
        ui::request_close(self, info);
    }

    fn landed(&mut self, info: &mut CallbackInfo, app: &RefAny, tag: u64, saved: Result<Saved, NotSaved>) {
        if let Some(key) = settle(self, tag, saved) {
            ui::write_files(self, info, app, vec![FileJob::Delete { key }], ui::TAG_WRITE);
        }
    }
}

/// What became of the step `tag`; the file of this device that goes now, when the step was a merge.
fn settle(s: &mut ContactsApp, tag: u64, saved: Result<Saved, NotSaved>) -> Option<String> {
    match saved {
        Ok(saved) => {
            println!("AZCONTACTS_SERVER_SAVED {tag}");
            if matches!(saved, Saved::Beside(_)) {
                s.notice = t("azcontacts-server-both-kept");
            }
            // the merged contact is on disk: the one it took in goes now
            s.server.merging.remove(&tag).and_then(|merge| ui::take_merged_away(s, &merge.key))
        }
        Err(why) => {
            eprintln!("[azcontacts] a change of a server's address book is not on disk: {}", why.why());
            s.notice = t_label(why.why());
            if matches!(why, NotSaved::No(_)) {
                if let Some(merge) = s.server.merging.remove(&tag) {
                    not_merged(s, merge);
                }
            }
            None
        }
    }
}

// ---- where a new contact goes ----

/// The choice of the address book in the form of a new contact; nothing when there is only this device's.
pub(crate) fn target_row(s: &ContactsApp, app: &RefAny) -> Option<Dom> {
    let books = books(s);
    if books.is_empty() {
        return None;
    }
    let mut names = vec![label("azcontacts-this-device")];
    names.extend(books.iter().map(|(_, name)| azul::str::String::from(name.as_str())));
    let chosen = s.server.target.as_ref().and_then(|t| books.iter().position(|(id, _)| id == t)).map_or(0, |i| i + 1);
    let drop = DropDown::create(azul::vec::StringVec::from_vec(names))
        .with_selected(chosen)
        .with_accessibility_name(label("azcontacts-address-book"))
        .with_on_choice_change(app.clone(), on_target as DropDownOnChoiceChangeCallbackType)
        .dom()
        .with_id("new-contact-book");
    Some(kit::row("azcontacts-address-book", drop))
}

/// The address books that take new contacts: id and name, with the account's when there are several.
fn books(s: &ContactsApp) -> Vec<(String, String)> {
    let several = s.server.page.model.accounts.len() > 1;
    s.server
        .page
        .collections()
        .filter(|(_, c)| c.writable && !c.gone)
        .map(|(a, c)| (c.id.clone(), if several { format!("{} \u{b7} {}", c.name, a.name) } else { c.name.clone() }))
        .collect()
}

extern "C" fn on_target(mut data: RefAny, mut info: CallbackInfo, choice: usize) -> Update {
    ui::with_app(&mut data, &mut info, |s, info, _| {
        let target = choice.checked_sub(1).and_then(|i| books(s).into_iter().nth(i)).map(|(id, _)| id);
        kit::set_value(&s.kit, info, TARGET_KEY, target.as_deref().unwrap_or_default());
        s.server.target = target;
    })
}

/// The setting [`TARGET_KEY`] of `settings`.
pub(crate) fn target_of(settings: &azul_appkit::settings::AppSettings) -> Option<&str> {
    settings.get(TARGET_KEY)
}

#[cfg(test)]
#[path = "server_book_test.rs"]
mod server_book_test;
