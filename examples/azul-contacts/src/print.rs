//! Print: a PDF of the selected contact's card or of the list, through azul's paged pipeline
//! (`Pdf::from_dom_in_callback`, A4 at 96 dpi: the model is AzNotes' export). There is no print API in
//! the engine, and `FileDialog::save_bytes` answers false on a phone, so the PDF is written into
//! `exports/` of the data root with the same file job the vCard export uses, and the status line
//! says where (`AZCONTACTS_PRINTED <key> <bytes>` on stdout).
//!
//! The paper is white and its sizes are px: a print does not follow the screen's text size.

use azul::{callbacks::{CallbackInfo, RefAny, Update}, prelude::*};
use azul_appkit::{
    files::FileJob,
    l10n::{t, t_args, Arg},
    pieces::{block, column, flex_row, text},
};

use crate::{
    book,
    contact::Contact,
    nav,
    ui::{self, ContactsApp},
};

/// A4 at 96 dpi, as AzNotes' export has it.
const PAGE_WIDTH: f32 = 794.0;
const PAGE_HEIGHT: f32 = 1123.0;

/// The most contacts one printed list holds (a PDF of ten thousand rows is no list anyone prints);
/// the page says how many it leaves out.
pub(crate) const MAX_PRINTED: usize = 2_000;

/// The ink of the paper.
const INK: &str = "#262521";

/// One line of the card: its label over or beside its value.
fn line(label_text: &str, value: &str) -> Dom {
    flex_row(
        "align-items: flex-start; gap: 12px; padding: 3px 0px;",
        vec![
            block("width: 110px; flex-shrink: 0; font-size: 12px; color: #6b6657;", text(ui::label_word(label_text))),
            block("flex-grow: 1; font-size: 14px;", text(value)),
        ],
    )
}

/// The card of `c` on a page: the name, the line under it, then every field the contact has.
fn card(c: &Contact) -> Dom {
    let mut rows = vec![block("font-size: 26px; font-weight: 700; padding-bottom: 2px;", text(ui::shown_name(c)))];
    let subtitle = c.subtitle();
    if !subtitle.is_empty() {
        rows.push(block("font-size: 15px; color: #6b6657; padding-bottom: 14px;", text(subtitle)));
    }
    for p in &c.phones {
        rows.push(line(&p.label, &p.value));
    }
    for e in &c.emails {
        rows.push(line(&e.label, &e.value));
    }
    for a in &c.addresses {
        rows.push(line(&a.label, &a.lines().join(", ")));
    }
    for u in &c.urls {
        rows.push(line(&u.label, &u.value));
    }
    if let Some(b) = &c.birthday {
        rows.push(line("birthday", &ui::birthday_text(b)));
    }
    if !c.nickname.trim().is_empty() {
        rows.push(line("nickname", &c.nickname));
    }
    if !c.groups.is_empty() {
        rows.push(line("groups", &c.groups.join(", ")));
    }
    for f in &c.custom {
        rows.push(line(&f.label, &f.value));
    }
    if !c.notes.trim().is_empty() {
        rows.push(line("notes", &c.notes.replace('\n', " ")));
    }
    column("", rows)
}

/// The list on pages: a title with how many, then a row per contact - name, first number, first
/// address - in the order the list shows them.
fn list(s: &ContactsApp, title: &str) -> Dom {
    let all = s.view();
    let (shown, more) = (&all[..all.len().min(MAX_PRINTED)], all.len().saturating_sub(MAX_PRINTED));
    let mut rows = vec![block(
        "font-size: 22px; font-weight: 700; padding-bottom: 12px;",
        text(format!("{title} \u{b7} {}", all.len())),
    )];
    for &i in shown {
        let c = &s.book[i];
        rows.push(flex_row(
            "gap: 12px; padding: 3px 0px; font-size: 13px; border-bottom: 1px solid #d9d6cc;",
            vec![
                block("width: 220px; flex-shrink: 0; font-weight: 600;", text(ui::shown_name(c))),
                block("width: 150px; flex-shrink: 0;", text(c.phones.first().map(|p| p.value.as_str()).unwrap_or_default())),
                block("flex-grow: 1; min-width: 0px;", text(c.emails.first().map(|e| e.value.as_str()).unwrap_or_default())),
            ],
        ));
    }
    if more > 0 {
        rows.push(block(
            "font-size: 12px; color: #6b6657; padding-top: 8px;",
            text(t_args("azcontacts-list-more", &[("count", Arg::from(more))])),
        ));
    }
    column("", rows)
}

/// The paper: white, the ink dark, one page's margins.
fn paper(content: Dom) -> Dom {
    Dom::create_body()
        .with_css(format!("margin: 0px; padding: 72px; background: white; color: {INK}; font-family: sans-serif;"))
        .with_child(content)
}

/// What is printed and what the file is called: the selected contact's card (`list` false), or the
/// list; `None` with nothing to print.
fn document(s: &ContactsApp, list_wanted: bool) -> Option<(String, Dom)> {
    if list_wanted {
        if s.view().is_empty() {
            return None;
        }
        let title = match &s.shown {
            nav::Shown::All => t("azcontacts-all-contacts"),
            nav::Shown::Favourites => t("azcontacts-favourites"),
            nav::Shown::Recent => t("azcontacts-recently-added"),
            nav::Shown::Group(name) => name.clone(),
        };
        return Some((format!("contacts-{}.pdf", ui::now_secs()), paper(list(s, &title))));
    }
    let c = &s.book[s.selected_index()?];
    let name = format!("{}.pdf", nav::file_stem(&book::fold(&c.display_name())));
    Some((name, paper(card(c))))
}

/// Prints: the card or the list as a PDF into `exports/`. The state is let go before the render.
pub(crate) fn run(data: &mut RefAny, info: &mut CallbackInfo, list_wanted: bool) -> Update {
    let made = {
        let Some(guard) = data.downcast_ref::<ContactsApp>() else {
            return Update::DoNothing;
        };
        document(&guard, list_wanted)
    };
    let Some((name, dom)) = made else {
        return ui::with_app(data, info, |s, _info, _| s.notice = t("azcontacts-nothing-to-print"));
    };
    let bytes = azul::pdf::Pdf::create()
        .from_dom_in_callback(*info, dom, PAGE_WIDTH, PAGE_HEIGHT)
        .as_ref()
        .to_vec();
    if bytes.is_empty() {
        eprintln!("[azcontacts] the PDF of {name} produced no bytes");
        return ui::with_app(data, info, |s, _info, _| s.notice = t("azcontacts-print-failed"));
    }
    ui::with_app(data, info, |s, info, app| {
        let key = format!("exports/{name}");
        println!("AZCONTACTS_PRINTED {key} {}", bytes.len());
        s.notice = t_args(
            "azcontacts-exported",
            &[("path", Arg::from(azul_appkit::data::local_path(&s.data_root, &key).display().to_string()))],
        );
        ui::write_files(s, info, app, vec![FileJob::Put { key, bytes }], ui::TAG_WRITE);
    })
}

#[cfg(test)]
#[path = "print_test.rs"]
mod print_test;
