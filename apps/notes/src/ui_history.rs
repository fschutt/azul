//! The history of a page: azul's `Preview` as the drawer of the frame, at the right of a desktop window (320 px at first) and at the
//! bottom of a phone. Its header holds the title "History" and the kit's bare cross; its content is the versions of the open page,
//! newest first, one 40 px row each (48 dp on a phone) with the date at the left and the words at the right, and at its foot the
//! button that restores the chosen version. The tab strip, the band and the sidebar stay. The version a row chose is shown in the
//! editor's place as read-only text, with what changed from it to now under it. The app owns whether the drawer is open
//! (`AppState::history`) and where the person left its size (`AppState::history_size`).

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, PreviewOnEventCallbackType, RefAny, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{Button, ButtonType, Preview, PreviewEvent, PreviewEventKind},
};
use azul_appkit::{
    drawer,
    edit_line::plain_toggle,
    l10n::{label, t_args, Arg},
};

use crate::{
    editor, ids, jobs,
    look::{self, Look},
    model::{self, Note},
    store::{Job, Version},
    with_state, AppState, HistoryView, Overlay,
};

/// The history of the open page and the page: `None` while no history is open, or when the history is of a page that is no longer open.
fn shown(s: &AppState) -> Option<(&HistoryView, &Note)> {
    let view = s.history.as_ref()?;
    let note = s.open_note().filter(|n| n.id == view.id)?;
    Some((view, note))
}

/// Opens the drawer on the open page's versions (the newest first): the page as it is now is kept as a version first.
pub(crate) fn show_history(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) {
    let Some(id) = s.open.clone() else {
        return;
    };
    if s.open_note().is_some_and(|n| n.dirty) {
        jobs::save_note(info, app, s, &id, true);
    }
    s.history = Some(HistoryView {
        id: id.clone(),
        loading: true,
        ..HistoryView::default()
    });
    s.overlay = Overlay::None;
    println!("AZNOTES_SCREEN history");
    jobs::spawn(info, app, s, Job::History { id });
}

/// Closes the drawer; the page shows as it is.
pub(crate) fn close(s: &mut AppState) {
    s.history = None;
    println!("AZNOTES_SCREEN notes");
}

/// The style of a row of the drawer: `px` tall as every row of a drawer is, the date at the left and the words at the right end, the chosen
/// version lit.
#[must_use]
pub(crate) fn row_css(phone: bool, selected: bool) -> String {
    let px = drawer::row_px(phone);
    let ground = if selected { "background: system:selection-background-inactive;" } else { "" };
    format!(
        "display: flex; flex-direction: row; align-items: center; justify-content: space-between; box-sizing: border-box; width: 100%; \
         height: {px}px; min-height: {px}px; flex-shrink: 0; padding: 0px 16px; margin: 0px; border: none; border-radius: 0px; \
         background: transparent; color: system:text; border-bottom: 1px solid system:separator; {ground} \
         :hover {{ background: rgba(127, 127, 127, 0.14); }}"
    )
}

/// What a row says at its right end: the words of the version; nothing for a version whose words were not counted.
#[must_use]
pub(crate) fn words_text(words: Option<usize>) -> String {
    words.map_or_else(String::new, |count| t_args("aznotes-words", &[("count", Arg::from(count))]))
}

/// A line of text with its own style.
fn text_line(text: &str, css: &str) -> Dom {
    Dom::create_p_with_text(label(text)).with_css(format!("margin: 0px; {css}"))
}

/// The payload of a version row.
struct VersionRef {
    app: RefAny,
    index: usize,
}

/// One version: its date at the left, its words at the right in the secondary ink.
fn version_row(app: &RefAny, index: usize, version: &Version, chosen: bool, offset: i64, phone: bool) -> Dom {
    let date = model::long_date(version.time, offset);
    let said = Dom::create_p_with_text(date.clone()).with_css(
        "margin: 0px; min-width: 0px; flex-shrink: 1; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; \
         font-size: 14px; color: system:text;",
    );
    let words = Dom::create_p_with_text(words_text(version.words)).with_css(
        "margin: 0px 0px 0px 12px; flex-shrink: 0; font-size: 13px; color: system:secondary-text; \
         font-variant-numeric: lining-nums tabular-nums;",
    );
    plain_toggle(
        &row_css(phone, chosen),
        AzString::from(date.as_str()),
        Some(chosen),
        RefAny::new(VersionRef { app: app.clone(), index }),
        on_version as ButtonOnClickCallbackType,
        vec![said, words],
    )
    .with_id(format!("{}{index}", ids::VERSION_PREFIX))
}

/// The drawer while the history of the open page is open.
#[must_use]
pub(crate) fn pane(s: &AppState, app: &RefAny) -> Option<Preview> {
    let (view, _) = shown(s)?;
    let offset = AppState::utc_offset();
    let close = drawer::close_button("aznotes-close-history", app.clone(), on_close as ButtonOnClickCallbackType, s.phone)
        .with_id(ids::HISTORY_CLOSE);

    let mut list = Dom::create_div()
        .with_id(ids::HISTORY_VERSIONS)
        .with_css("display: flex; flex-direction: column; flex-shrink: 0;");
    if view.loading {
        list.add_child(text_line("aznotes-loading-versions", "font-size: 13px; padding: 12px 16px; color: system:secondary-text;"));
    } else if view.versions.is_empty() {
        list.add_child(text_line("aznotes-no-versions-yet-aznotes", "font-size: 13px; padding: 12px 16px; color: system:secondary-text;"));
    }
    for (index, version) in view.versions.iter().enumerate() {
        list.add_child(version_row(app, index, version, view.selected == Some(index), offset, s.phone));
    }

    // the foot: the one button of the drawer, waiting until a version is shown
    let mut restore = Button::create(label("aznotes-restore-version"))
        .with_icon("restore")
        .with_button_type(ButtonType::Primary)
        .with_on_click(app.clone(), on_restore as ButtonOnClickCallbackType);
    if view.text.is_none() {
        restore = restore.with_disabled(label("aznotes-choose-version"));
    }
    let foot = Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-start; flex-shrink: 0; padding: 12px 16px;")
        .with_child(restore.dom().with_id(ids::HISTORY_RESTORE));

    let mut content = Dom::create_div().with_css("display: flex; flex-direction: column;").with_child(list);
    if !view.versions.is_empty() {
        content.add_child(foot);
    }
    Some(
        Preview::create(Dom::create_div(), content)
            .with_title(label("aznotes-history"))
            .with_header_end(close)
            .with_dom_id(ids::HISTORY)
            .with_size(s.history_size)
            .with_open(true)
            .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType),
    )
}

/// The chosen version in the editor's place, as read-only text with what changed from it to now under it; `None` while no version is
/// chosen (the page shows).
#[must_use]
pub(crate) fn body(s: &AppState, look: &Look) -> Option<Dom> {
    let (view, note) = shown(s)?;
    view.selected.as_ref()?;
    let side = if s.phone { 16 } else { 24 };
    let mut detail = Dom::create_div().with_id(ids::HISTORY_DETAIL).with_css(format!(
        "display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; min-height: 0px; overflow-y: auto; \
         padding: 12px {side}px; background: {}; color: {};",
        look.paper, look.text
    ));
    if !view.error.is_empty() {
        detail.add_child(text_line(&view.error, &format!("color: {}; font-size: 13px;", look.error)));
    }
    let Some(text) = &view.text else {
        detail.add_child(text_line("aznotes-loading-version", &format!("font-size: 13px; color: {};", look.muted)));
        return Some(detail);
    };
    let (meta, doc) = crate::markdown::parse_note(text, 0);
    let title = if meta.title.trim().is_empty() { label(model::UNTITLED_KEY).as_str().to_string() } else { meta.title.clone() };
    detail.add_child(
        editor::print_dom(s, note, &doc, &title, s.settings.text_size.px_for(look.flora), look.flora).with_id(ids::HISTORY_VERSION),
    );
    // what changed from the version to now
    let then = doc.to_markdown();
    let now = note.doc.to_markdown();
    if let Some(diff) = model::line_diff(then.as_str(), now.as_str()) {
        let mut changes = Dom::create_div().with_id(ids::HISTORY_CHANGES).with_css(format!(
            "display: flex; flex-direction: column; margin-top: 18px; padding-top: 8px; border-top: 1px solid {}; \
             font-family: monospace; font-size: 12px;",
            look.line
        ));
        // The heading over the (monospace) diff, in the theme's hand.
        changes.add_child(text_line(
            "aznotes-changes-from-version-now",
            &format!("font-family: {}; font-weight: bold; margin-bottom: 6px;", look::paper_font(look.flora)),
        ));
        if diff.iter().all(|(change, _)| *change == model::Change::Kept) {
            changes.add_child(text_line("aznotes-no-changes", ""));
        }
        for (change, line) in diff {
            let (mark, color) = match change {
                model::Change::Kept => continue,
                model::Change::Removed => ("- ", look.error),
                model::Change::Added => ("+ ", look.accent),
            };
            changes.add_child(
                Dom::create_p_with_text(format!("{mark}{line}")).with_css(format!("margin: 0px; white-space: pre-wrap; color: {color};")),
            );
        }
        detail.add_child(changes);
    }
    Some(detail)
}

/// The cross of the drawer's header.
extern "C" fn on_close(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, _, _| {
        close(s);
        Update::RefreshDom
    })
}

/// The drawer was dragged or let go: its size is kept; its foot row "Collapse" closes it as its cross does.
extern "C" fn on_preview(mut data: RefAny, mut info: CallbackInfo, event: PreviewEvent) -> Update {
    with_state(&mut data, &mut info, |s, _, _| {
        if event.kind == PreviewEventKind::Collapsed {
            close(s);
            return Update::RefreshDom;
        }
        s.history_size = event.size;
        Update::DoNothing
    })
}

/// A version was chosen: its text is read (the editor's place shows it when it is there).
extern "C" fn on_version(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut handle, index)) = data.downcast_ref::<VersionRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    with_state(&mut handle, &mut info, |s, info, app| {
        let Some(view) = s.history.as_mut() else {
            return Update::DoNothing;
        };
        let Some(key) = view.versions.get(index).map(|v| v.key.clone()) else {
            return Update::DoNothing;
        };
        view.selected = Some(index);
        view.text = None;
        view.error.clear();
        let id = view.id.clone();
        jobs::spawn(info, app, s, Job::Version { id, key });
        Update::RefreshDom
    })
}

/// Restores the chosen version: the note as it is now is kept as a version first, then the version's title, tags and text become the
/// note's (saved, with the editor's content replaced); the drawer closes.
extern "C" fn on_restore(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, info, app| {
        let Some(text) = s.history.as_ref().and_then(|h| h.text.clone()) else {
            return Update::DoNothing;
        };
        let Some(id) = s.open.clone() else {
            return Update::DoNothing;
        };
        let now = azul_storage::time::now_unix();
        // what was typed since the drawer opened is part of the page that is kept
        let _ = editor::sync(s, info);
        if let Some(current) = s.library.get(&id).filter(|n| !n.saved.is_empty()) {
            let job = Job::PutText {
                key: model::history_key(&id, now),
                text: current.to_file(),
            };
            jobs::spawn(info, app, s, job);
            // That is this second's version: the save of the restored text must not take its key.
            s.last_version.insert(id.clone(), now);
        }
        let (meta, doc) = crate::markdown::parse_note(&text, now);
        if let Some(host) = editor::host_node(info, editor::root_dom()) {
            info.reset_editor_content(host, false);
        }
        s.editor = editor::state_for(&doc);
        azul_appkit::spelling::opened(&s.spelling, info, 0, &s.editor);
        if let Some(note) = s.library.get_mut(&id) {
            note.meta.title = meta.title;
            note.meta.tags = meta.tags;
            note.meta.pinned = meta.pinned;
            note.doc = doc;
            note.touch(now + 1);
            note.refresh();
        }
        close(s);
        println!("AZNOTES_RESTORED {id}");
        jobs::save_note(info, app, s, &id, false);
        Update::RefreshDom
    })
}

#[cfg(test)]
#[path = "ui_history_test.rs"]
mod ui_history_test;
