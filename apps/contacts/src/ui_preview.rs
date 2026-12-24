//! The contact in azul's `Preview`: the CARD itself - the photo or the initials, the name, the line
//! under it (title and company), the phone numbers and the email addresses, each with the button
//! that calls or writes - and nothing else. What the old reading pane piled around it is behind
//! small (?) buttons in the Preview's header: the addresses, the more fields (birthday, nickname,
//! web pages, custom fields), the groups, the notes and the file. The pen at the header's end edits
//! the contact.
//!
//! On a desktop the Preview is docked at the right of the list; on a phone it is the bottom pane
//! (four detents, a tap on its grip toggles the peek and the half) and the SELECTION and the
//! Preview follow the contact at the TOP EDGE of the list while the list scrolls (`ui_list`).
//! "Delete <name>?" stands at the top of the card on a desktop (a phone asks in a sheet).
//!
//! The sizes of the text written here are in `rem`, never in px: they follow the root font size, so
//! the system's text size reaches them without a line of this file changing.

use azul::{
    callbacks::{ButtonOnClickCallbackType, PreviewOnEventCallbackType},
    prelude::*,
    shells::ShellEmptyState,
    str::String as AzString,
    widgets::{AvatarSize, Button, ButtonType, Chip, Preview, PreviewDetail, PreviewEvent, PreviewEventKind},
};
use azul_appkit::{
    l10n::{label, t, t_args, Arg},
    pieces::{block, column, flex_row, text},
    shell::titled_pane,
};

use crate::{
    actions::{self, Action},
    contact::Contact,
    ids, store,
    ui::{self, ContactsApp, Reading},
};

/// The widest or tallest a Preview is taken to be from what a drag reported, px.
pub(crate) const PREVIEW_SIZE_MAX: f32 = 4_000.0;

/// A pane size a drag reported, held to what the app keeps: a number that is no size is 0 (the
/// widget's default), a size beyond [`PREVIEW_SIZE_MAX`] is the limit.
#[must_use]
pub(crate) fn clamped_preview_size(size: f32) -> f32 {
    if size.is_finite() && size > 0.0 {
        size.min(PREVIEW_SIZE_MAX)
    } else {
        0.0
    }
}

/// Whether the window has a Preview: the list is the main view (a screen that replaces it has the
/// width to itself) and there are contacts to show.
#[must_use]
pub(crate) const fn shows(card: bool, loaded: bool, has_contacts: bool) -> bool {
    card && loaded && has_contacts
}

/// The Preview of the window now; `None` where it has none (the main view is the whole window).
pub(crate) fn preview(s: &ContactsApp, app: &RefAny) -> Option<Preview> {
    if !shows(matches!(s.reading, Reading::Card), s.loaded, !s.book.is_empty()) {
        return None;
    }
    let contact = s.selected_index().map(|i| &s.book[i]);
    let details = contact.map_or_else(Vec::new, |c| details(s, c));
    // (the pen is one more)
    let mut preview = titled_pane(Preview::create(Dom::create_div(), pane(s, app, contact)), &t("azcontacts-preview-title"), details.len() + 1, s.phone)
        .with_size(clamped_preview_size(s.preview_size))
        .with_open(s.preview_open)
        .with_form(s.form)
        .with_dom_id(ids::PREVIEW)
        .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType);
    if contact.is_some() {
        for detail in details {
            preview = preview.with_detail(detail);
        }
        preview = preview.with_header_end(edit_button(app));
    }
    Some(preview)
}

/// The pen at the end of the header: it edits the contact.
fn edit_button(app: &RefAny) -> Dom {
    icon_button("edit", &t("azcontacts-edit"), ids::CARD_EDIT, actions::action_ref(app, Action::Edit))
}

/// A button of an icon alone: the glyph without a button face (the words are its name for a screen reader).
fn icon_button(icon: &str, name: &str, id: AzString, data: RefAny) -> Dom {
    azul_appkit::edit_line::bare_icon_button(
        icon,
        AzString::from(name),
        data,
        actions::on_action as ButtonOnClickCallbackType,
        None,
        None,
        20,
        "flex-grow: 0; flex-shrink: 0; min-width: 34px; min-height: 34px;",
    )
    .with_id(id)
}

/// A button with words.
fn word_button(app: &RefAny, words: &str, id: AzString, action: Action, kind: ButtonType) -> Dom {
    Button::create(label(words))
        .with_button_type(kind)
        .with_on_click(actions::action_ref(app, action), actions::on_action as ButtonOnClickCallbackType)
        .dom()
        .with_id(id)
}

/// The pane: the card, or the empty state when no contact is selected.
fn pane(s: &ContactsApp, app: &RefAny, contact: Option<&Contact>) -> Dom {
    let Some(c) = contact else {
        return ShellEmptyState::create(label("azcontacts-none-selected"))
            .with_icon("person")
            .with_detail(label("azcontacts-none-selected-detail"))
            .with_action_label(label("azcontacts-new-contact"))
            .with_on_action(actions::action_ref(app, Action::New), actions::on_action as ButtonOnClickCallbackType)
            .dom();
    };
    let mut rows = Vec::new();
    // on a desktop the question stands here; a phone asks in a sheet
    if s.confirm_delete && !s.phone {
        rows.push(question(app, c));
    }
    rows.push(identity(s, c));
    let mut fields = Vec::new();
    for (i, phone) in c.phones.iter().enumerate() {
        fields.push(reach_row(
            &phone.label,
            &phone.value,
            "call",
            &t_args("azcontacts-call-number", &[("number", Arg::from(phone.value.as_str()))]),
            ids::card_call(i),
            crate::nav::tel_uri(&phone.value).map(|_| actions::action_ref(app, Action::Call(i))),
        ));
    }
    for (i, email) in c.emails.iter().enumerate() {
        fields.push(reach_row(
            &email.label,
            &email.value,
            "mail",
            &t_args("azcontacts-mail-address", &[("address", Arg::from(email.value.as_str()))]),
            ids::card_mail(i),
            crate::nav::mailto_uri(&email.value).map(|_| actions::action_ref(app, Action::Mail(i))),
        ));
    }
    rows.push(column("padding-top: 0.5rem;", fields).with_id(ids::CARD_FIELDS));
    column("padding: 0.75rem 1rem 1rem 1rem; min-width: 0px;", rows).with_id(ids::CONTACT_CARD)
}

/// "Delete <name>? Its file goes too." with its two answers.
fn question(app: &RefAny, c: &Contact) -> Dom {
    column(
        "padding: 0.5rem 0px; gap: 0.5rem;",
        vec![
            block("font-size: 0.8125rem;", text(t_args("azcontacts-delete-ask", &[("name", Arg::from(ui::shown_name(c)))]))),
            flex_row(
                "gap: 0.5rem; flex-wrap: wrap;",
                vec![
                    word_button(app, "azcontacts-delete", ids::CARD_DELETE_CONFIRM, Action::ConfirmDelete, ButtonType::Danger),
                    word_button(app, "azcontacts-keep", ids::CARD_DELETE_CANCEL, Action::KeepContact, ButtonType::Default),
                ],
            ),
        ],
    )
    .with_id(ids::CARD_CONFIRM)
}

/// The photo or the initials, the name, the line under it.
fn identity(s: &ContactsApp, c: &Contact) -> Dom {
    let size = if s.phone { AvatarSize::Medium } else { AvatarSize::Large };
    let mut name = vec![block("font-size: 1.375rem; font-weight: 600; overflow-wrap: anywhere;", text(ui::shown_name(c))).with_id(ids::CARD_NAME)];
    let subtitle = c.subtitle();
    if !subtitle.is_empty() {
        name.push(block("font-size: 0.8125rem; opacity: 0.75;", text(subtitle)));
    }
    flex_row(
        "padding: 0.25rem 0px;",
        vec![ui::avatar(s, c, size).with_css("align-self: center;"), column("padding-left: 0.75rem; min-width: 0px; flex-grow: 1; user-select: text;", name)],
    )
}

/// A phone number or an address of the card: its label, its value and the button that calls or
/// writes (none where the value is no number or address a link can use).
fn reach_row(label_text: &str, value: &str, icon: &str, name: &str, id: AzString, action: Option<RefAny>) -> Dom {
    let mut children = vec![
        block(
            "min-width: 4.5rem; flex-shrink: 0; font-size: 0.75rem; opacity: 0.7;",
            text(ui::label_word(label_text)),
        ),
        block("flex-grow: 1; min-width: 0px; font-size: 0.8125rem; overflow-wrap: anywhere; user-select: text;", text(value)),
    ];
    if let Some(data) = action {
        children.push(icon_button(icon, name, id, data));
    }
    flex_row("gap: 0.5rem; padding: 0.1875rem 0px;", children)
}

/// A field behind a (?): its label over or beside its value.
fn detail_row(label_text: &str, value: Dom) -> Dom {
    flex_row(
        "align-items: flex-start; gap: 0.5rem; padding: 0.125rem 0px;",
        vec![
            block("min-width: 4.5rem; flex-shrink: 0; font-size: 0.75rem; opacity: 0.7;", text(ui::label_word(label_text))),
            block("flex-grow: 1; min-width: 0px; font-size: 0.8125rem; user-select: text;", value),
        ],
    )
}

/// What a (?) shows: its rows one under the other, at most as wide as a popover wants.
fn popover(rows: Vec<Dom>) -> Dom {
    column("gap: 0.125rem; max-width: 20rem;", rows)
}

/// The (?) buttons: what is about the contact and would be an info dump by default. A contact that
/// has none of a kind has no button for it; the file is always there.
fn details(s: &ContactsApp, c: &Contact) -> Vec<PreviewDetail> {
    let mut out = Vec::new();
    if !c.addresses.is_empty() {
        let rows = c.addresses.iter().map(|a| detail_row(&a.label, ui::lines(a.lines()))).collect();
        out.push(PreviewDetail::create(label("azcontacts-address"), popover(rows)).with_icon("place"));
    }
    let mut more = Vec::new();
    if let Some(b) = &c.birthday {
        more.push(detail_row("birthday", text(ui::birthday_text(b))));
    }
    if !c.nickname.trim().is_empty() {
        more.push(detail_row("nickname", text(c.nickname.as_str())));
    }
    for u in &c.urls {
        more.push(detail_row(&u.label, text(u.value.as_str())));
    }
    for f in &c.custom {
        more.push(detail_row(&f.label, text(f.value.as_str())));
    }
    if !c.photo.trim().is_empty() {
        let photo = if c.photo.starts_with("data:") { t("azcontacts-picture-in-card") } else { c.photo.clone() };
        more.push(detail_row("photo", text(photo)));
    }
    if !more.is_empty() {
        out.push(PreviewDetail::create(label("azcontacts-more-fields"), popover(more)).with_icon("info"));
    }
    if !c.groups.is_empty() {
        let chips: Vec<Dom> = c.groups.iter().map(|g| Chip::create(g.as_str()).dom()).collect();
        let row = Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 4px; max-width: 20rem;")
            .with_children(DomVec::from_vec(chips));
        out.push(PreviewDetail::create(label("azcontacts-groups"), row).with_icon("label"));
    }
    if !c.notes.trim().is_empty() {
        let notes = c.notes.lines().map(str::to_string).collect();
        out.push(
            PreviewDetail::create(label("azcontacts-notes"), popover(vec![ui::lines(notes).with_css("user-select: text;")])).with_icon("notes"),
        );
    }
    let file = t_args("azcontacts-file", &[("file", Arg::from(store::contact_key(&c.uid)))]);
    let version = format!("vCard {}", s.export_version.label());
    out.push(
        PreviewDetail::create(
            label("azcontacts-file-detail"),
            popover(vec![block("font-size: 0.75rem; overflow-wrap: anywhere; user-select: text;", text(file)), block("font-size: 0.75rem; opacity: 0.7;", text(version))]),
        )
        .with_icon("description"),
    );
    out
}

/// The pane's size as a drag reports it: kept for the next build. The foot row "Collapse" closes the pane as the View tab's
/// Preview button does (the pane is open, so the toggle closes it).
extern "C" fn on_preview(mut data: RefAny, mut info: CallbackInfo, event: PreviewEvent) -> Update {
    if event.kind == PreviewEventKind::Collapsed {
        return actions::run(&mut data, &mut info, Action::TogglePreview);
    }
    // while the pane is dragged the widget moves it; a rebuild is for where it settled
    ui::with_app_if(&mut data, &mut info, |s, _info, _| {
        s.preview_size = clamped_preview_size(event.size);
        event.kind == PreviewEventKind::Settled
    })
}

#[cfg(test)]
#[path = "ui_preview_test.rs"]
mod ui_preview_test;
