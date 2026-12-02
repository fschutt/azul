//! The list of the people: the main view at rest. A search field and the order (first or last
//! name), the name and the count of what is shown, the contacts in letter sections - an avatar of
//! initials or the photo, the name, the line under it, a star for a favourite - and the A-Z index
//! beside them.
//!
//! The rows and the letters are the DIRECT children of ONE scroll box, in the order of the model
//! (`nav::rows_of`): when the reader's scroll settles the box reports the rows in view
//! (`azul_appkit::list::rows_in_view`) and the SELECTION and the PREVIEW follow the contact at the
//! top edge (`azul_appkit::follow`); a tap, a click or a key holds them until the list is scrolled
//! on. On a phone a long press on a row opens the contact's quick-action sheet (`ui_sheet`).
//!
//! Sizes are in `rem` and a row is a `min-height`: the system's text size (1.0 to 2.0) scales the
//! text and the rows grow with it.

use azul::{
    callbacks::{ButtonOnClickCallbackType, SegmentedOnChangeCallbackType, TextInputOnTextInputCallbackType},
    dom::{AccessibilityRole, DomId, DomNodeId, ScrollIntoViewOptions},
    prelude::*,
    shells::ShellEmptyState,
    widgets::{AvatarSize, OnTextInputReturn, Segmented, SegmentedState, TextInputState, TextInputValid},
};
use azul_appkit::{
    follow::Follow,
    l10n::{label, t, t_args, Arg},
    list::rows_in_view,
    pieces::{block, column, flex_row, strs, text, Clickable},
};

use crate::{
    actions::{self, Action},
    book::{SortBy, ALPHABET},
    contact::Contact,
    ids,
    nav::{self, Shown},
    ui::{self, ContactsApp, Facts, Reading},
    ui_sheet::Sheet,
};

/// What a row carries: the app and the contact's UID.
struct RowRef {
    app: RefAny,
    uid: String,
}

/// What a letter of the index carries.
struct LetterRef {
    letter: char,
}

/// The name of what the list shows (the heading's words).
fn shown_title(s: &ContactsApp) -> String {
    match &s.shown {
        Shown::All => t("azcontacts-all-contacts"),
        Shown::Favourites => t("azcontacts-favourites"),
        Shown::Recent => t("azcontacts-recently-added"),
        Shown::Group(name) => name.clone(),
    }
}

/// The selected row's fill; under flora a selected row lies on the theme's selection (every
/// widget's list).
const SELECTED_ROW: &str = "background-color: rgba(64, 128, 255, 0.18); @theme(flora) { background-color: \
                            system:selection-background; }";

/// One contact: its avatar, its name, the line under the name, a star for a favourite.
fn contact_row(s: &ContactsApp, app: &RefAny, c: &Contact) -> Dom {
    let selected = s.selected.as_deref() == Some(c.uid.as_str());
    let name = ui::shown_name(c);
    let mut texts = vec![block("font-size: 0.8125rem;", text(name.clone()))];
    let subtitle = c.subtitle();
    if !subtitle.is_empty() {
        texts.push(block("font-size: 0.6875rem; opacity: 0.7;", text(subtitle)));
    }
    let mut children = vec![
        ui::avatar(s, c, AvatarSize::Small),
        column("flex-grow: 1; padding-left: 0.5rem; min-width: 0px;", texts),
    ];
    if c.favorite {
        children.push(block("padding: 0px 0.375rem; font-size: 0.8125rem;", text("\u{2605}")));
    }
    let reference = || RefAny::new(RowRef { app: app.clone(), uid: c.uid.clone() });
    let row = flex_row(
        &format!(
            "padding: 0.25rem 0.5rem; min-height: {}; cursor: pointer; {}",
            if s.phone { "3rem" } else { "2.5rem" },
            if selected { SELECTED_ROW } else { "" }
        ),
        children,
    )
    .with_id(ids::row(&c.uid))
    .with_class(ids::CONTACT_ROW_CLASS)
    .clickable_as(&name, AccessibilityRole::ListItem, reference(), on_row);
    // a phone has no right button: a long press is the contact's quick actions
    if s.phone {
        row.with_callback(EventFilter::Hover(HoverEventFilter::LongPress), reference(), on_row_long_press)
    } else {
        row
    }
}

/// The A-Z index: a letter with contacts is a link to its section, the others are dimmed.
fn jump_bar(present: &[char], phone: bool) -> Dom {
    let mut bar = Dom::create_div().with_id(ids::CONTACTS_JUMP).with_css(
        "display: flex; flex-direction: column; width: 1.125rem; flex-shrink: 0; font-size: 0.625rem; padding-top: 4px;",
    );
    for letter in ALPHABET {
        let has = present.contains(&letter);
        let cell = Dom::create_div()
            .with_id(ids::jump(letter))
            .with_css(format!(
                "text-align: center; cursor: pointer; {} {}",
                if phone { "flex-grow: 1; min-height: 0px;" } else { "" },
                if has { "font-weight: 700;" } else { "opacity: 0.35;" }
            ))
            .with_child(text(letter.to_string()));
        // Only a letter with contacts is a stop: the others jump nowhere.
        bar.add_child(if has {
            // A letter goes to its contacts, as an index's link does.
            cell.clickable_as(
                &letter.to_string(),
                AccessibilityRole::Link,
                RefAny::new(LetterRef { letter }),
                on_jump,
            )
        } else {
            cell
        });
    }
    bar
}

/// The scroll box of the rows: a letter's header, then its contacts, and at the end the line that
/// says how many the list leaves out.
fn rows_box(s: &ContactsApp, app: &RefAny, facts: &Facts) -> Dom {
    let list = &facts.list;
    let mut rows = Dom::create_div()
        .with_id(ids::CONTACTS_LIST)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; overflow-y: auto; min-height: 0px; min-width: 0px;")
        .with_callback(EventFilter::Hover(HoverEventFilter::ScrollEnd), app.clone(), on_list_scrolled);
    for (letter, members) in &list.sections {
        rows.add_child(
            block(
                "padding: 0.25rem 0.5rem; font-size: 0.6875rem; font-weight: 700; opacity: 0.8;",
                text(letter.to_string()),
            )
            .with_id(ids::section(*letter)),
        );
        for &i in members {
            rows.add_child(contact_row(s, app, &s.book[i]));
        }
    }
    if list.more > 0 {
        rows.add_child(
            block(
                "padding: 0.5rem; font-size: 0.75rem; opacity: 0.7;",
                text(t_args("azcontacts-list-more", &[("count", Arg::from(list.more))])),
            )
            .with_id(ids::CONTACTS_MORE),
        );
    }
    flex_row(
        "flex-grow: 1; min-height: 0px; align-items: stretch;",
        vec![rows, jump_bar(&nav::letters_of(&list.sections), s.phone)],
    )
}

/// The list pane: the search field and the order, what is shown and how many, the rows (or the
/// empty state that says why there are none).
pub(crate) fn list_pane(s: &ContactsApp, app: &RefAny, facts: &Facts) -> Dom {
    let list = &facts.list;
    let search = TextInput::create_search()
        .with_text(s.query.as_str())
        .with_placeholder(label("azcontacts-search"))
        .with_accessibility_name(label("azcontacts-search"))
        .with_on_text_input(app.clone(), on_search as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(ids::CONTACTS_SEARCH);
    let sort = Segmented::create(strs(&["azcontacts-first-name", "azcontacts-last-name"]))
        .with_selected_index(usize::from(s.sort == SortBy::Last))
        .with_on_change(app.clone(), on_sort as SegmentedOnChangeCallbackType)
        .dom()
        .with_id(ids::CONTACTS_SORT);
    // a phone has no room for both side by side
    let top = if s.phone {
        column("padding: 6px 8px; gap: 6px;", vec![search, sort])
    } else {
        flex_row("padding: 6px 8px;", vec![block("flex-grow: 1; margin-right: 6px;", search), sort])
    };
    let heading = block(
        "padding: 0.375rem 0.5rem 0.125rem 0.5rem; font-size: 0.75rem; font-weight: 600;",
        text(format!("{} \u{b7} {}", shown_title(s), list.view.len() + list.more)),
    )
    .with_id(ids::CONTACTS_HEADING);
    let body = if !s.loaded {
        block("padding: 16px; opacity: 0.7;", text(label("azcontacts-reading-contacts")))
    } else if s.book.is_empty() {
        ShellEmptyState::create(label("azcontacts-no-contacts"))
            .with_icon("contacts")
            .with_detail(label("azcontacts-no-contacts-detail"))
            .with_action_label(label("azcontacts-new-contact"))
            .with_on_action(actions::action_ref(app, Action::New), actions::on_action as ButtonOnClickCallbackType)
            .dom()
    } else if list.view.is_empty() {
        ShellEmptyState::create(label("azcontacts-nobody-here"))
            .with_icon("search")
            .with_detail(if s.query.trim().is_empty() {
                t("azcontacts-group-empty")
            } else {
                t_args("azcontacts-no-match", &[("query", Arg::from(s.query.trim()))])
            })
            .dom()
    } else {
        rows_box(s, app, facts)
    };
    column("flex-grow: 1; min-height: 0px; min-width: 0px;", vec![top, heading, body])
}

// ==== What the list reports ====

/// A row was tapped or clicked: the contact is the selection, and holds it and the Preview until the
/// list is scrolled on.
extern "C" fn on_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, uid)) = data.downcast_ref::<RowRef>().map(|r| (r.app.clone(), r.uid.clone())) else {
        return Update::DoNothing;
    };
    ui::with_app(&mut app, &mut info, |s, _info, _| {
        if ui::leave_reading(s) {
            s.select(Some(uid));
            s.chose_selected();
        }
    })
}

/// A long press on a row (a phone): the contact is the selection, and its quick-action sheet opens.
extern "C" fn on_row_long_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, uid)) = data.downcast_ref::<RowRef>().map(|r| (r.app.clone(), r.uid.clone())) else {
        return Update::DoNothing;
    };
    // the press is the whole gesture: no click follows it
    info.stop_propagation();
    ui::with_app(&mut app, &mut info, |s, _info, _| {
        if ui::leave_reading(s) {
            s.select(Some(uid.clone()));
            s.chose_selected();
            s.sheet = Some(Sheet::Contact(uid.clone()));
            println!("AZCONTACTS_SHEET open {uid}");
        }
    })
}

/// The reader's scroll settled: the list says which rows are in view, and the SELECTION and the
/// PREVIEW go to the contact at the top edge - unless a tap, a click or a key holds them there
/// (`azul_appkit::follow`). The contact is shown, nothing else changes.
extern "C" fn on_list_scrolled(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((first, end)) = rows_in_view(&info) else {
        return Update::DoNothing;
    };
    ui::with_app_if(&mut data, &mut info, |s, _info, _| {
        if !matches!(s.reading, Reading::Card) {
            return false;
        }
        let rows = s.list().rows;
        let shown = s.selected_index();
        match s.scroll.scrolled(&rows, first, end, shown) {
            Follow::Move { key, .. } => {
                let uid = s.book[key].uid.clone();
                s.select(Some(uid));
                true
            }
            Follow::Keep => false,
        }
    })
}

/// The A-Z index: the letter's section (or the next one with contacts) scrolls to the top.
extern "C" fn on_jump(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(letter) = data.downcast_ref::<LetterRef>().map(|l| l.letter) else {
        return Update::DoNothing;
    };
    if jump(&mut info, letter) {
        println!("AZCONTACTS_JUMP {letter}");
    }
    Update::DoNothing
}

/// The root DOM of the window: the list lives there.
const ROOT: DomId = DomId { inner: 0 };

/// Scrolls the section of `letter`, or of the next letter that has one, to the top of the list;
/// `false` when no section is there.
pub(crate) fn jump(info: &mut CallbackInfo, letter: char) -> bool {
    let start = ALPHABET.iter().position(|l| *l == letter).unwrap_or(0);
    for candidate in ALPHABET[start..].iter().chain(ALPHABET[..start].iter().rev()) {
        let node = info.get_node_id_by_id_attribute(ROOT, ids::section(*candidate));
        if node.into_raw() != 0 {
            info.scroll_node_into_view(DomNodeId { dom: ROOT, node }, ScrollIntoViewOptions::start());
            return true;
        }
    }
    false
}

/// Scrolls the row of contact `uid` into view (a key moved the selection past the list's edge).
pub(crate) fn show_row(info: &mut CallbackInfo, uid: &str) {
    let node = info.get_node_id_by_id_attribute(ROOT, ids::row(uid));
    if node.into_raw() != 0 {
        info.scroll_node_into_view(DomNodeId { dom: ROOT, node }, ScrollIntoViewOptions::nearest());
    }
}

/// The search field's text changed: the list is the contacts that match it.
extern "C" fn on_search(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let query = state.get_text().as_str().to_string();
    let update = ui::with_app(&mut data, &mut info, |s, _info, _| {
        s.query = query;
        s.scroll.reset();
        let view = s.view();
        println!("AZCONTACTS_VIEW {}", view.len());
        if !s.selected_index().is_some_and(|i| view.contains(&i)) && matches!(s.reading, Reading::Card) {
            let first = view.first().map(|&i| s.book[i].uid.clone());
            s.select(first);
        }
    });
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

/// The order was chosen: first or last name (the list's segmented control and the settings page's).
pub(crate) extern "C" fn on_sort(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let by = if state.selected_index == 1 { SortBy::Last } else { SortBy::First };
    actions::run(&mut data, &mut info, Action::Sort(by))
}
