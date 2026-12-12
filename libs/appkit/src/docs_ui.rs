//! The open documents of a document app as azul's sidebar rows (feature `azul`): the rows of
//! [`crate::docs`] with their marks (only news carries one), the "New or open" row, the section
//! that holds them, the status slot's pie for the shown document, and the decoding of what the
//! sidebar reports about them. AzWriter, AzSheets and AzShow call these and nothing else about
//! their documents list, so the three behave the same.

use azul::{
    dom::Dom,
    str::String as AzString,
    widgets::{PieTone, SidebarCollab, SidebarEvent, SidebarEventKind, SidebarRow, SidebarSection, SidebarStatus},
};

use crate::{
    docs::{self, DocRow, DocSync, Tone},
    l10n::{label, t},
};

/// azul's pie tone for a [`Tone`].
#[must_use]
pub const fn pie_tone(tone: Tone) -> PieTone {
    match tone {
        Tone::Accent => PieTone::Accent,
        Tone::Busy => PieTone::Busy,
        Tone::Good => PieTone::Good,
        Tone::Warning => PieTone::Warning,
        Tone::Danger => PieTone::Danger,
    }
}

/// The sidebar's rows of the open documents, in the order given: the document's icon (`icon`, a
/// Material name: `description`, `table_chart`, `slideshow`) and its name (`untitled` for a blank
/// one); the shown one is selected. Every row is a button of the collapsed rail.
///
/// A row carries a mark only when there is news: the sync pie when the document is not saved (a wedge
/// while it waits or is being written, red when the write failed: [`DocSync::is_news`]) and the people
/// glyph when it is shared. A saved document that is not shared shows nothing, so the list is names.
/// The state is in the row's name whatever the marks are (`"Packing list, Unsaved changes"`), which
/// is what the rail says under the pointer and a long press says.
#[must_use]
pub fn doc_rows(rows: &[DocRow], icon: &str, untitled: &str) -> Vec<SidebarRow> {
    rows.iter()
        .take(docs::MAX_OPEN_DOCS)
        .enumerate()
        .map(|(index, row)| {
            let name = row.shown_name(untitled);
            let mut built = SidebarRow::create(name.clone())
                .with_icon(icon)
                .with_tag(docs::doc_tag(index))
                .with_selected(row.selected)
                .with_tooltip(format!("{name}, {}", t(row.sync.key())));
            if row.sync.is_news() {
                built = built.with_pie(row.sync.fraction(), pie_tone(row.sync.tone()));
            }
            if row.collab {
                built = built.with_collab(SidebarCollab::On);
            }
            built
        })
        .collect()
}

/// The "New or open" row that ends the list of open documents.
#[must_use]
pub fn new_row() -> SidebarRow {
    SidebarRow::create(label("kit-doc-new"))
        .with_icon("add")
        .with_tag(docs::NEW_TAG)
}

/// The section "Open documents": the rows of `rows`, then the "New or open" row.
#[must_use]
pub fn documents_section(rows: &[DocRow], icon: &str, untitled: &str) -> SidebarSection {
    let mut rows = doc_rows(rows, icon, untitled);
    rows.push(new_row());
    SidebarSection::create(label("kit-doc-section")).with_rows(rows)
}

/// The status slot's pie for the shown document: how far its save is, named for what it is
/// ("Sync": the accessible name and the expanded row's label), the state as the short text beside
/// it ("Saved"), and the sentence that says what the state means as the popover's detail. (The
/// name and the text are different words: a screen reader says "Sync, Saved", not "Saved, Saved".)
#[must_use]
pub fn sync_status(sync: DocSync) -> SidebarStatus {
    SidebarStatus::create(label("kit-doc-sync"), sync.fraction(), pie_tone(sync.tone()))
        .with_text(t(sync.key()))
        .with_detail(t(sync.detail_key()))
}

/// The size of the floppy disk of [`save_icon`], in dp.
pub const SAVE_ICON_PX: u32 = 22;

/// The size of the dot at the corner of the floppy disk, in dp.
pub const SAVE_DOT_PX: u32 = 9;

/// The save state of a document as ONE icon: a floppy disk (the Material "save" icon) with a dot at its corner, green when saved, yellow
/// while saving or waiting to be saved, red when the write failed ([`DocSync::dot`]). It takes the place of the word "Saved" in a status
/// line, so no language and no file path stand there. A screen reader hears the state ("Saved", "Not saved") and the hover says what it
/// means; the words are the kit's (`kit-doc-*`), the same as the sidebar's.
#[must_use]
pub fn save_icon(sync: DocSync) -> Dom {
    let dot = Dom::create_div().with_css(format!(
        "position: absolute; right: 0px; bottom: 0px; width: {SAVE_DOT_PX}px; height: {SAVE_DOT_PX}px; border-radius: {}px; \
         background: {}; border: 1px solid system:window-background;",
        SAVE_DOT_PX / 2 + 1,
        sync.dot().ink()
    ));
    Dom::create_div()
        .with_css(format!(
            "position: relative; display: flex; flex-direction: row; align-items: center; justify-content: center; flex-grow: 0; \
             flex-shrink: 0; width: {}px; height: {}px;",
            SAVE_ICON_PX + 2,
            SAVE_ICON_PX + 2
        ))
        .with_child(Dom::create_icon(AzString::from("save")).with_css(format!("font-size: {SAVE_ICON_PX}px; color: system:icon;")))
        .with_child(dot)
        .with_accessibility_name(save_icon_name(sync))
}

/// The name of the save icon for a screen reader and the hover: the short word and what it means ("Saved: The document is saved on this
/// device.").
#[must_use]
pub fn save_icon_name(sync: DocSync) -> AzString {
    AzString::from(format!("{}: {}", t(sync.key()), t(sync.detail_key())))
}

/// The sentence a notice says when a document's sync pie is pressed: what the state means, and where collaboration stands (UI only,
/// until the sync kit exists).
#[must_use]
pub fn status_notice(title: &str, sync: DocSync, collab: bool) -> String {
    let mut said = format!("{title}: {}", t(sync.detail_key()));
    if collab {
        said.push(' ');
        said.push_str(&t(docs::COLLAB_NOTE_KEY));
    }
    said
}

/// What the sidebar reported about the open documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocEvent {
    /// The open document at this index was chosen: it takes the screen.
    Switch(usize),
    /// "New or open" was chosen.
    New,
    /// The collaboration icon of this document was pressed; `on` is the state asked for.
    Collab { index: usize, on: bool },
    /// The sync pie of this document was pressed: the app says what it means.
    Status(usize),
    /// This document's row was pressed and held (a phone's long press: its quick actions).
    Menu(usize),
}

/// What a report of the sidebar means for the open documents; `None` for everything else (the
/// toggle, a row of the app's own, a quick-access button: the app handles those).
#[must_use]
pub fn doc_event(event: &SidebarEvent) -> Option<DocEvent> {
    let index = docs::doc_of_tag(event.tag);
    match event.kind {
        SidebarEventKind::RowClicked if event.tag == docs::NEW_TAG => Some(DocEvent::New),
        SidebarEventKind::RowClicked => index.map(DocEvent::Switch),
        SidebarEventKind::RowCollabToggled => index.map(|index| DocEvent::Collab { index, on: event.expand }),
        SidebarEventKind::RowStatusClicked => index.map(DocEvent::Status),
        SidebarEventKind::RowLongPressed => index.map(DocEvent::Menu),
        _ => None,
    }
}

#[cfg(test)]
#[path = "docs_ui_test.rs"]
mod tests;
