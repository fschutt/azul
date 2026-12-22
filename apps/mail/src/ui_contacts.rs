//! The Contacts place: the address book AzContacts keeps (`contacts/<uid>.vcf` in the data folder),
//! searchable, with a mail to a person at one click. It is read on a Thread every time the place is
//! opened and never written here: a contact is edited in AzContacts.

use std::path::Path;

use azcontacts_core::{
    book::{self, Filter, SortBy},
    contact::Contact,
    store as files,
};
use azul::{
    callbacks::{ButtonOnClickCallbackType, TextInputOnTextInputCallbackType, WriteBackCallbackType},
    dom::AttributeType,
    prelude::*,
    shells::ShellEmptyState,
    widgets::{Button, ButtonType, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::{label, t, t_args, Arg},
    FileJob, FileOutcome,
};

use crate::{ids, mailto::Mailto, ui_compose, with_app, MailApp};

/// The module button of the place.
pub(crate) const MODULE: usize = 1;
/// The tag of the read.
const TAG_READ: u64 = 0x4d43;
/// The most people listed at once: more are found by the search.
const MAX_ROWS: usize = 200;

/// The address book as it was last read.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Book {
    pub(crate) contacts: Vec<Contact>,
    /// How many files could not be read.
    pub(crate) unread: usize,
    /// The book was read in this run.
    pub(crate) loaded: bool,
    pub(crate) query: String,
}

impl Book {
    /// The people the search finds, in the order of their first names.
    fn found(&self) -> Vec<&Contact> {
        book::view(&self.contacts, SortBy::First, &Filter::All, &self.query)
            .into_iter()
            .filter_map(|index| self.contacts.get(index))
            .collect()
    }

    /// Takes what the Thread read.
    pub(crate) fn take(&mut self, outcomes: Vec<FileOutcome>) {
        for outcome in outcomes {
            if let FileOutcome::GotAll { files, errors, .. } = outcome {
                for why in &errors {
                    eprintln!("[azmail] a contact could not be read: {why}");
                }
                let (contacts, problems) = files::load(&files);
                self.unread = errors.len() + problems.len();
                self.contacts = contacts;
            }
        }
        self.loaded = true;
    }
}

/// `Name <address>`, as an address line takes it; `None` for a contact without an address.
pub(crate) fn mail_address(contact: &Contact) -> Option<String> {
    let address = contact
        .emails
        .iter()
        .find_map(|email| crate::compose::bare_address(&email.value))?;
    let name: String = contact
        .display_name()
        .chars()
        .map(|c| if matches!(c, '"' | '\\' | '<' | '>') || c.is_control() { ' ' } else { c })
        .collect();
    let name = name.trim();
    if name.is_empty() || name == address {
        return Some(address);
    }
    // Quoted: a comma in a name ("Weber, Robin") would end the entry.
    Some(format!("\"{name}\" <{address}>"))
}

/// Reads the address book on a Thread.
pub(crate) fn read(s: &MailApp, info: &mut CallbackInfo, app: RefAny) {
    azul_appkit::ui::spawn_file_jobs(
        info,
        &s.data_root,
        vec![FileJob::GetAll {
            prefix: format!("{}/", files::APP_FOLDER),
            suffix: files::SUFFIX.to_string(),
        }],
        app,
        TAG_READ,
        on_read as WriteBackCallbackType,
    );
}

extern "C" fn on_read(mut app: RefAny, mut reply: RefAny, _info: CallbackInfo) -> Update {
    let Some(reply) = azul_appkit::ui::take_reply(&mut reply) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, _| {
        s.contacts.take(reply.outcomes);
        // The pictures and the scenarios of --sample show people, as AzContacts' own --sample does.
        if s.contacts.contacts.is_empty() && is_sample(s) {
            s.contacts.contacts = azcontacts_core::sample::sample_book();
        }
        println!("AZMAIL_CONTACTS_READ {}", s.contacts.contacts.len());
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

fn is_sample(s: &MailApp) -> bool {
    let mut kit = s.kit.clone();
    let sample = kit.downcast_ref::<azul_appkit::ui::Kit>().is_some_and(|kit| kit.args.sample);
    sample
}

/// The place: the search field over the people.
pub(crate) fn place(s: &MailApp, app: &RefAny) -> Dom {
    let book = &s.contacts;
    if book.loaded && book.contacts.is_empty() && book.unread == 0 {
        return ShellEmptyState::create(label("azmail-contacts-none"))
            .with_icon("contacts")
            .dom()
            .with_id(ids::CONTACTS);
    }
    let found = book.found();
    let mut list = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto;");
    if book.unread > 0 {
        list.add_child(line(&t_args("azmail-contacts-not-read", &[("count", Arg::from(book.unread))])));
    }
    if book.loaded && found.is_empty() {
        list.add_child(line(&t("azmail-contacts-none-found")));
    }
    for (index, contact) in found.iter().take(MAX_ROWS).enumerate() {
        list.add_child(person(index, contact, app));
    }
    if found.len() > MAX_ROWS {
        list.add_child(line(&t_args("azmail-contacts-more", &[("count", Arg::from(found.len() - MAX_ROWS))])));
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
        .with_child(
            Dom::create_div().with_css("padding: 8px 12px; flex-shrink: 0;").with_child(
                TextInput::create()
                    .with_text(book.query.as_str())
                    .with_placeholder(label("azmail-contacts-search"))
                    .with_on_text_input(app.clone(), on_search as TextInputOnTextInputCallbackType)
                    .dom()
                    .with_id(ids::CONTACTS_SEARCH),
            ),
        )
        .with_child(list)
        .with_id(ids::CONTACTS)
}

fn line(text: &str) -> Dom {
    Dom::create_div()
        .with_css("padding: 8px 12px; color: system:secondary-text;")
        .with_child(Dom::create_span_with_text(text))
}

/// What a button of a row is for.
struct PersonRef {
    app: RefAny,
    uid: String,
    write: bool,
}

/// A person: the initials, the name over the address, and the two buttons.
fn person(index: usize, contact: &Contact, app: &RefAny) -> Dom {
    let target = |write: bool| {
        RefAny::new(PersonRef {
            app: app.clone(),
            uid: contact.uid.clone(),
            write,
        })
    };
    let button = |name: &str, icon: &str, write: bool| {
        Button::with_type("", ButtonType::Secondary)
            .with_icon(icon)
            .with_on_click(target(write), on_person as ButtonOnClickCallbackType)
            .dom()
            .with_accessibility_name(label(name))
            .with_attribute(AttributeType::Title(label(name)))
            .with_css("flex-shrink: 0; align-self: center; margin-left: 6px;")
    };
    let address = mail_address(contact);
    let shown = address
        .as_deref()
        .and_then(crate::compose::bare_address)
        .unwrap_or_default();
    let mut row = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; align-items: center; min-height: 48px; flex-shrink: 0; \
             padding: 4px 12px; border-bottom: 1px solid system:separator;",
        )
        .with_child(
            Dom::create_div()
                .with_css(
                    "display: flex; align-items: center; justify-content: center; width: 32px; height: 32px; \
                     flex-shrink: 0; margin-right: 10px; border-radius: 16px; background: rgba(127, 127, 127, 0.2);",
                )
                .with_child(Dom::create_span_with_text(book::initials(contact)).with_css("font-size: 0.75rem;")),
        )
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
                .with_child(
                    Dom::create_span_with_text(contact.display_name())
                        .with_css("font-weight: 700; overflow-wrap: anywhere;"),
                )
                .with_child(
                    Dom::create_span_with_text(shown)
                        .with_css("font-size: 0.75rem; color: system:secondary-text; overflow-wrap: anywhere;"),
                ),
        );
    if address.is_some() {
        row.add_child(button("azmail-contacts-write", "mail", true));
    }
    row.add_child(button("azmail-contacts-open", "open_in_new", false));
    row.with_id(ids::contact_row(index))
}

extern "C" fn on_search(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let query = state.get_text().as_str().to_string();
    let update = with_app(&mut data, |s, _| {
        if s.contacts.query == query {
            return Update::DoNothing;
        }
        s.contacts.query = query;
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing);
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_person(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, uid, write)) = data
        .downcast_ref::<PersonRef>()
        .map(|r| (r.app.clone(), r.uid.clone(), r.write))
    else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        let Some(contact) = s.contacts.contacts.iter().find(|c| c.uid == uid).cloned() else {
            return Update::DoNothing;
        };
        if write {
            let link = Mailto {
                to: mail_address(&contact).into_iter().collect(),
                ..Mailto::default()
            };
            ui_compose::open_mailto(s, &mut info, app, &link);
        } else if let Err(why) = open_file(&s.data_root, &uid) {
            s.notice = t_args("azmail-contacts-not-opened", &[("why", Arg::from(why))]);
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The contact's file in the app the system opens vCards with: AzContacts registers for them.
fn open_file(data_root: &Path, uid: &str) -> Result<(), String> {
    let path = azul_appkit::data::local_path(data_root, &files::contact_key(uid));
    azul_appkit::files::open_external(&path.to_string_lossy())
}

#[cfg(test)]
#[path = "ui_contacts_test.rs"]
mod ui_contacts_test;
