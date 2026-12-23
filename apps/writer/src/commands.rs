//! What the commands do. Every button carries a [`CommandRef`]
//! ([`on_command`]); keys, menus and the sidebar call [`run`].
//!
//! Durable writes (saves, exports, deletes) are azlin-appkit file jobs on an
//! azul `Thread` against the data tree; their answers arrive in
//! `crate::on_files_done`.

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    dialog::{FileDialog, FileOpenResult},
    dom::Dom,
    file::FileTypeList,
    option::{OptionFileTypeList, OptionString},
    pdf::Pdf,
    str::String as AzString,
    widgets::RichEditGroup,
};
use azlin_together_ui::program::{self, Found};
use azul_appkit::{docs, flow, safe_write::Mark, ui as kit, FileJob};

use crate::{
    app::{AppState, BackstagePage, ClosedFile, Command, CommandRef, Export, Meets, Screen, Writers, ZOOM_MAX, ZOOM_MIN},
    model::{self, DocumentModel},
    jump, paginate, place, storage,
};

/// A button's click: the command it carries.
pub extern "C" fn on_command(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, cmd)) = data
        .downcast_ref::<CommandRef>()
        .map(|c| (c.app.clone(), c.cmd.clone()))
    else {
        return Update::DoNothing;
    };
    run(&mut app, cmd, &mut info)
}

/// Folds what was typed and not reported yet into the shown document. (The other open documents
/// were folded when they were left.)
pub fn sync_doc(st: &mut AppState, info: &mut CallbackInfo) {
    if let Some(doc) = st.doc_mut() {
        if doc.editor.sync(*info) {
            doc.touch();
        }
    }
}

/// Runs `jobs` on a Thread; the answer comes to `on_files_done` as `tag`.
pub fn spawn(st: &AppState, info: &mut CallbackInfo, app: &RefAny, jobs: Vec<FileJob>, tag: u64) {
    kit::spawn_file_jobs(info, &st.data_root, jobs, app.clone(), tag, crate::on_files_done);
}

/// Reads the list of documents (the backstage's Open page).
pub fn list_documents(st: &AppState, info: &mut CallbackInfo, app: &RefAny) {
    spawn(st, info, app, vec![storage::list_job()], storage::tag::LIST);
}

/// Saves the shown document (the Markdown it is now) under its key; `tag` says what follows the
/// save.
pub fn save(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, tag: u64) {
    sync_doc(st, info);
    let index = st.active;
    save_at(st, info, app, index, tag);
}

/// Saves open document `index` (the Markdown it is now) under its key. A document that is the first page of a file that is still
/// opening is not saved: it is a part of the file (`crate::opening`).
pub(crate) fn save_at(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize, tag: u64) {
    let Some(doc) = st.open.get(index).filter(|d| !d.is_read_only()) else {
        return;
    };
    let (id, markdown) = (doc.id.clone(), doc.markdown());
    write(st, info, app, id, markdown, tag);
}

/// Writes `markdown` as document `id`. One write of a document is on its way at a time: a newer text waits for it
/// (`AppState::queue_save`).
fn write(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: String, markdown: String, tag: u64) {
    let mut markdown = markdown;
    // (What waited for another write is old by now, and the mark is that of the newest text. A text that has to wait gets its mark now: its
    // document may be closed when it is written.)
    if let Some(doc) = st.open.iter_mut().find(|d| d.id == id) {
        if st.shared.of(&id).is_some() {
            markdown = doc.markdown();
            if let Some(mark) = st.shared.saving(&id, doc.doc()) {
                st.text_marks.insert(id.clone(), mark);
            }
        }
    }
    if st.queue_save(&id, &markdown, tag) {
        return;
    }
    // (The text that is written now says from which one it was made. One that is on its way already may have been sent without that.)
    if let Some(doc) = st.open.iter_mut().find(|d| d.id == id) {
        doc.is_mark_old = false;
    }
    let text = storage::file_text(&markdown, st.is_from_word(&id), st.own_mark(&id));
    let text = storage::with_text_mark(text, st.text_marks.get(&id).copied());
    st.sent.insert(id.clone(), Mark::of(text.as_bytes()));
    let job = storage::save_job(&id, text, st.known(&id));
    st.pending_saves.push((id, markdown));
    spawn(st, info, app, vec![job], tag);
}

/// The write of document `id` was answered: the newer text that waited for it goes now. A document that was deleted meanwhile is deleted
/// again, because the write brought its file back.
pub(crate) fn after_write(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: &str) {
    let next = st.take_queued(id);
    if st.deleted.iter().any(|gone| gone == id) {
        spawn(st, info, app, storage::delete_jobs(id), storage::tag::DELETE);
    } else if let Some((id, markdown, tag)) = next {
        write(st, info, app, id, markdown, tag);
    }
}

/// Keeps the Word file open document `id` was made from beside it, and the document as it was then: the changes of every later session are
/// made in that file (`crate::exporting`).
pub(crate) fn keep_origin(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: &str) {
    let Some(origin) = st.doc_by_id(id).and_then(|d| d.docx_origin.as_ref()) else {
        return;
    };
    let jobs = storage::keep_jobs(id, &origin.bytes, origin.doc.as_ref().map(|was| was.to_markdown().as_str().to_string()));
    st.keeping += jobs.len();
    spawn(st, info, app, jobs, storage::tag::KEEP);
}

/// The file of document `id`, which others write in, is another one than the app knows: what was changed in it goes into the document, and the
/// document is written again. `false`: it is open to nobody.
pub(crate) fn changed_with_others(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: &str, theirs: &[u8]) -> bool {
    let text = String::from_utf8_lossy(theirs);
    let read = storage::from_file_text(&text);
    let file = azul::widgets::RichTextDoc::create_from_markdown(&*read.markdown);
    let Some(index) = st.index_of(id) else { return false };
    let Some(doc) = st.open.get_mut(index) else { return false };
    match st.shared.take_file(id, &mut doc.editor, *info, &file, read.together) {
        Found::Alone => return false,
        Found::Known(_) => {}
        Found::New(_) => doc.touch(),
    }
    // What the file has now.
    doc.saved = file.to_markdown().as_str().to_string();
    let is_old = doc.is_dirty();
    // drop: the mark of the file as it was before
    let _ = st.text_marks.remove(id);
    if let Some(mark) = read.together {
        st.text_marks.insert(id.to_string(), mark);
    }
    st.on_disk.insert(id.to_string(), Mark::of(theirs));
    // drop: the one that waited is older than the text that is written now
    let _ = st.take_queued(id);
    if is_old {
        save_at(st, info, app, index, storage::tag::SAVE);
    }
    true
}

/// The file of document `id`, which nobody writes together on this device, is another one than the app knows: `markdown` was not written, and the
/// document can go on with the file ([`AppState::meets`]), or was closed and had no text of its own. `false`: both were changed.
pub(crate) fn go_on_with_file(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: &str, markdown: &str, theirs: &[u8]) -> bool {
    let text = String::from_utf8_lossy(theirs);
    let read = storage::from_file_text(&text);
    let file = azul::widgets::RichTextDoc::create_from_markdown(&*read.markdown);
    let file_text = file.to_markdown().as_str().to_string();
    sync_doc(st, info);
    let meets = st.meets(id, &file_text);
    let is_shown = st.index_of(id) == Some(st.active);
    let mut writers = Writers::One;
    let mut newest = None;
    if let Some(doc) = st.open.iter_mut().find(|d| d.id == id) {
        match meets {
            Meets::Parts => return false,
            Meets::SameText => {}
            Meets::Follows => {
                if is_shown {
                    // drop: the window is built again whatever the editor asks for
                    let _ = doc.editor.replace_doc(*info, file);
                } else {
                    let before = std::mem::replace(&mut doc.editor.doc, file);
                    doc.editor.history.record(&before, RichEditGroup::None);
                    doc.editor.revision += 1;
                }
                doc.touch();
                // (A device that had not seen the newest text may have written over it: an undo has it.)
                let title = doc.title();
                st.notice = azul_appkit::l10n::t_args("azwriter-doc-follows", &[("title", azul_appkit::l10n::Arg::from(title.as_str()))]);
            }
        }
        doc.saved = file_text;
        doc.save_failed = false;
        if doc.is_dirty() {
            newest = Some(doc.markdown());
        }
    } else {
        if st.had_nothing_new(id, markdown) {
            st.forget_closed(id);
            return true;
        }
        // It was closed: the text that was on its way is written again.
        if meets != Meets::SameText {
            return false;
        }
        writers = st.closed_files.get(id).map_or(Writers::One, |known| known.by);
        newest = Some(st.queued_text(id).unwrap_or(markdown).to_string());
    }
    match writers {
        Writers::One => {
            // drop: the mark of the file as it was before
            let _ = st.text_marks.remove(id);
            if let Some(mark) = read.together {
                st.text_marks.insert(id.to_string(), mark);
            }
        }
        // (The text on its way has its own mark.)
        Writers::Several => {}
    }
    st.on_disk.insert(id.to_string(), Mark::of(theirs));
    // drop: the one that waited is older than the text that is written now
    let _ = st.take_queued(id);
    if let Some(newest) = newest {
        write(st, info, app, id.to_string(), newest, storage::tag::SAVE);
    }
    true
}

/// The file of document `id` is another one than the app knows: `markdown` was not written. The text of this device goes on as a document of
/// its own, and the person is told.
pub(crate) fn changed_elsewhere(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: &str, markdown: &str) {
    let new_id = model::new_document_id();
    let Some(title) = st.part_from_file(id, markdown, &new_id) else {
        return;
    };
    st.on_disk.remove(id);
    keep_origin(st, info, app, &new_id);
    if let Some(index) = st.index_of(&new_id) {
        save_at(st, info, app, index, storage::tag::SAVE);
    }
    st.notice = azul_appkit::l10n::t_args("azwriter-doc-changed-elsewhere", &[("title", azul_appkit::l10n::Arg::from(title.as_str()))]);
    println!("AZWRITER_CHANGED_ELSEWHERE {id} {new_id}");
}

/// The documents with changes are written by themselves when they are due (`crate::app::autosave_due`), once per tick of the
/// pagination timer.
pub(crate) fn autosave(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    // (At once: a device that does not take part may go on in such a file at any moment.)
    for index in st.unmarked_files() {
        save_at(st, info, app, index, storage::tag::SAVE);
    }
    st.autosave_ticks = st.autosave_ticks.saturating_add(1);
    let failed = st.open.iter().any(|d| d.save_failed);
    if crate::app::autosave_due(st.autosave_ticks, st.quiet_ticks, failed) {
        st.autosave_ticks = 0;
        save_all(st, info, app, storage::tag::SAVE);
    }
}

/// Writes every open document that has changes; `tag` says what
/// follows each write (the window closes after the last when it is `SAVE_AND_CLOSE`).
pub fn save_all(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, tag: u64) {
    sync_doc(st, info);
    let dirty: Vec<usize> = (0..st.open.len())
        .filter(|&i| st.is_to_be_written(&st.open[i]) || st.open[i].is_mark_old)
        .collect();
    for index in dirty {
        save_at(st, info, app, index, tag);
    }
}

/// An undo brought the text of the file back while the one that was taken back is on its way there: it is written without a question.
pub(crate) fn write_undone(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let undone: Vec<usize> = (0..st.open.len()).filter(|&i| !st.open[i].is_dirty() && st.is_to_be_written(&st.open[i])).collect();
    for index in undone {
        save_at(st, info, app, index, storage::tag::SAVE);
    }
}

/// The app left the foreground (or is about to end): every document with changes is written. A
/// phone ends a background process without another word, so this is the last chance to keep an
/// edit (`lib.rs`: `on_lifecycle`).
pub fn save_on_pause(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    save_all(st, info, app, storage::tag::SAVE);
}

/// Opens or closes the Share sheet. What others will get is what the file has now: another device may have written it since it was read, and
/// the write finds that ([`go_on_with_file`]).
fn toggle_share(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) -> Update {
    let sheet = program::toggle_sheet(st);
    look_at_file(st, info, app);
    sheet
}

/// While the Share sheet is open, the shown document is written, so that a file that another device wrote is found.
fn look_at_file(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if st.shared.share.open && st.doc().is_some_and(|doc| !doc.saved.is_empty()) {
        save(st, info, app, storage::tag::SAVE);
    }
}

/// The Share sheet of open document `index`, which is shown for it.
fn share_document(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize) -> Update {
    let shown = switch_to(st, info, app, index);
    let sheet = toggle_share(st, info, app);
    if sheet == Update::DoNothing { shown } else { sheet }
}

/// The shown document saved first when it has changes (switching documents
/// never loses an edit).
fn save_if_dirty(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    sync_doc(st, info);
    let index = st.active;
    if st.doc().is_some_and(|doc| st.is_to_be_written(doc)) {
        save_at(st, info, app, index, storage::tag::SAVE);
    }
}

/// An untouched new document: never saved, nothing typed. Opening another document replaces it
/// rather than leaving an empty tab behind.
#[must_use]
pub fn is_pristine(doc: &DocumentModel) -> bool {
    doc.saved.is_empty() && doc.editor.doc.is_blank()
}

/// No other document can be open: the notice says so.
pub(crate) fn say_too_many(st: &mut AppState) {
    st.notice = azul_appkit::l10n::t_args("kit-doc-too-many", &[("count", azul_appkit::l10n::Arg::from(docs::MAX_OPEN_DOCS))]);
}

/// `doc` becomes a new open document right after the shown one and takes the screen. A document
/// with this id that is open already is replaced by it (it was read again from its file). `false`
/// when [`docs::MAX_OPEN_DOCS`] are open: nothing opens, the notice says so.
pub fn show_document(st: &mut AppState, doc: DocumentModel) -> bool {
    // the untouched blank document of a new window makes room for the document that replaces it
    if let Some(at) = st.open.iter().position(|d| d.id == doc.id) {
        st.open[at] = doc;
        // the same document, and perhaps another text
        st.looked = crate::spelling::Looked::default();
        st.active = at;
        st.drop_drafts();
        st.screen = Screen::Editor;
        return true;
    }
    if st.open.len() == 1 && st.doc().is_some_and(is_pristine) {
        st.open.clear();
        st.active = 0;
    }
    if !st.can_open_more() {
        say_too_many(st);
        return false;
    }
    // (One that was deleted is there again: its next write is not taken back.)
    st.deleted.retain(|gone| *gone != doc.id);
    println!("AZWRITER_OPENED {}", doc.id);
    let at = docs::insert_at(st.open.len(), st.active);
    st.open.insert(at, doc);
    st.active = at;
    st.drop_drafts();
    st.sheet_doc = None;
    st.screen = Screen::Editor;
    true
}

/// Shows open document `index`; the one it takes the screen from is saved when it has changes.
fn switch_to(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize) -> Update {
    if index >= st.open.len() {
        return Update::DoNothing;
    }
    st.sheet_doc = None;
    st.screen = Screen::Editor;
    if index == st.active {
        return Update::RefreshDom;
    }
    save_if_dirty(st, info, app);
    st.active = index;
    st.drop_drafts();
    look_at_file(st, info, app);
    Update::RefreshDom
}

/// The document as printed: on white paper, the A4 margins, the text laid
/// out exactly as the paginator measures it.
#[must_use]
pub fn print_dom(doc: &DocumentModel) -> Dom {
    Dom::create_body()
        .with_css(format!(
            "margin: 0px; padding: {}px; background: #ffffff; color: #1a1a1a;",
            paginate::MARGIN
        ))
        .with_child(paginate::measure_dom(doc.doc()))
}

/// The PDF of the shown document (`None` without one, or when the renderer
/// made nothing).
fn pdf_bytes(doc: &DocumentModel, info: &CallbackInfo) -> Option<Vec<u8>> {
    let bytes = Pdf::create()
        .from_dom_in_callback(*info, print_dom(doc), paginate::A4_W, paginate::A4_H)
        .as_ref()
        .to_vec();
    (!bytes.is_empty()).then_some(bytes)
}

/// The import dialog's filter: Markdown and Word files.
fn import_filter() -> OptionFileTypeList {
    OptionFileTypeList::Some(FileTypeList {
        document_types: ["*.md", "*.docx", "*.docm", "*.dotx", "*.dotm", "*.doc", "*.dot", "*.odt", "*.ott"].iter().map(|t| AzString::from(*t)).collect::<Vec<_>>().into(),
        document_descriptor: azul_appkit::l10n::label("azwriter-import-filter"),
    })
}

/// The extensions of the Word files the app opens: documents, macro-enabled files, templates, the old binary form, and OpenDocument text.
const WORD_EXTENSIONS: [&str; 8] = ["docx", "docm", "dotx", "dotm", "doc", "dot", "odt", "ott"];

/// Whether `bytes` are an Office file and not text: a zip package, or a compound file (the old formats and files with a password).
fn looks_like_office(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK") || bytes.starts_with(&azoffice::package::OLE_MAGIC)
}

/// Whether a file is a Word file: its name says so (by its extension), or its bytes are an Office file and not text.
#[must_use]
pub fn is_word(name: &str, bytes: &[u8]) -> bool {
    let lower = name.to_ascii_lowercase();
    WORD_EXTENSIONS.iter().any(|ext| lower.ends_with(&format!(".{ext}"))) || looks_like_office(bytes)
}

/// A Markdown or Word file's bytes as a document (a Word file by its name or by its bytes, else
/// UTF-8 Markdown). It reads the Word file on the calling thread: the window opens a Word file with `crate::opening`, in two jobs.
///
/// # Errors
/// The sentence the person reads (a Word file that is damaged, too big, protected, or no Word file).
pub fn import_bytes(name: &str, bytes: &[u8]) -> Result<crate::docx::Imported, String> {
    if is_word(name, bytes) {
        crate::docx::from_docx_bytes(bytes)
    } else {
        // a document that was copied out of the data folder says that it was made from a Word file: that one is not here
        let text = text_of(bytes);
        Ok(crate::docx::Imported {
            doc: azul::widgets::RichTextDoc::create_from_markdown(storage::from_file_text(&text).markdown.to_string()),
            pictures: Vec::new(),
            original: None,
            lost: None,
        })
    }
}

/// The text of a Markdown file. The mark some Windows editors put in front of UTF-8 is no text (it kept the first heading from being one),
/// a file in UTF-16 is read by its own mark, and a file that is no UTF-8 is read as Windows-1252, the old German and Western files, so its
/// umlauts are letters.
#[must_use]
pub fn text_of(bytes: &[u8]) -> String {
    let wide = |rest: &[u8], big: bool| {
        let units: Vec<u16> =
            rest.chunks_exact(2).map(|pair| if big { u16::from_be_bytes([pair[0], pair[1]]) } else { u16::from_le_bytes([pair[0], pair[1]]) }).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => return wide(rest, false),
        [0xFE, 0xFF, rest @ ..] => return wide(rest, true),
        _ => {}
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    std::str::from_utf8(bytes).map_or_else(|_| bytes.iter().map(|b| windows_1252(*b)).collect(), str::to_string)
}

/// The letter of a byte in Windows-1252: Latin-1 but for 0x80 to 0x9F, where the euro sign, the dashes and the quotation marks are.
const fn windows_1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{fffd}', '\u{201a}', '\u{0192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02c6}', '\u{2030}', '\u{0160}',
        '\u{2039}', '\u{0152}', '\u{fffd}', '\u{017d}', '\u{fffd}', '\u{fffd}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}',
        '\u{2013}', '\u{2014}', '\u{02dc}', '\u{2122}', '\u{0161}', '\u{203a}', '\u{0153}', '\u{fffd}', '\u{017e}', '\u{0178}',
    ];
    if byte >= 0x80 && byte <= 0x9F {
        HIGH[(byte - 0x80) as usize]
    } else {
        byte as char
    }
}

/// What the read of a file to import answered (`name`: the file's name,
/// Word by its `.docx`): the document, or the sentence the user reads.
pub fn imported(name: &str, result: Result<Option<Vec<u8>>, String>) -> Result<crate::docx::Imported, String> {
    match result {
        Ok(Some(bytes)) => {
            import_bytes(name, &bytes).map_err(|e| {
                azul_appkit::l10n::t_args(
                    "azwriter-import-failed",
                    &[("name", azul_appkit::l10n::Arg::from(name)), ("why", azul_appkit::l10n::Arg::from(e))],
                )
            })
        }
        Ok(None) => Err(azul_appkit::l10n::t_args(
            "azwriter-import-gone",
            &[("name", azul_appkit::l10n::Arg::from(name))],
        )),
        Err(e) => Err(azul_appkit::l10n::t_args(
            "azwriter-import-unread",
            &[("name", azul_appkit::l10n::Arg::from(name)), ("why", azul_appkit::l10n::Arg::from(e))],
        )),
    }
}

/// The read of a file to import answered (`crate::on_files_done`, tag
/// `IMPORT`): the file becomes a new document of the data tree, saved at
/// once (the shown one saved first when it has changes). A Word file opens in two jobs, its first page at once and the whole file
/// behind it (`crate::opening`); a Markdown file is read here.
pub fn finish_import(
    st: &mut AppState,
    info: &mut CallbackInfo,
    app: &RefAny,
    name: &str,
    result: Result<Option<Vec<u8>>, String>,
) {
    let result = match result {
        Ok(Some(bytes)) if is_word(name, &bytes) => {
            save_if_dirty(st, info, app);
            crate::opening::begin(st, info, app, name, bytes);
            return;
        }
        other => other,
    };
    match imported(name, result) {
        Ok(imported) => {
            save_if_dirty(st, info, app);
            let mut model = DocumentModel::from_doc(model::new_document_id(), imported.doc, String::new());
            model.docx_origin = imported.original.map(|bytes| model::DocxOrigin { bytes: std::sync::Arc::new(bytes), doc: Some(model.doc().clone()) });
            let id = model.id.clone();
            if show_document(st, model) {
                keep_origin(st, info, app, &id);
                save(st, info, app, storage::tag::SAVE);
                st.notice = azul_appkit::l10n::t_args("azwriter-imported", &[("name", azul_appkit::l10n::Arg::from(name))]);
                // "Imported X." and, when the file has more than the editor keeps, what it is
                if let Some(lost) = imported.lost {
                    st.notice = format!("{}. {lost}", st.notice);
                }
                println!("AZWRITER_IMPORTED {name}");
            }
        }
        Err(e) => st.notice = e,
    }
}

/// The import dialog answered: the file becomes a new document of the data
/// tree (saved at once).
extern "C" fn on_import_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing;
    };
    let path = std::path::PathBuf::from(path.as_string().as_str());
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    open_external(&mut guard, &mut info, &handle, &path);
    Update::RefreshDom
}

/// The name of the file at `path` without its folder, for a sentence the person reads: the whole path when it has no name (`/`, `..`).
#[must_use]
pub(crate) fn file_name_of(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// The biggest file AzWriter reads to open it: a Word file is a zip, which unpacks to several times its size.
pub const OPEN_CAP_BYTES: u64 = 32 << 20;

/// The ONE function of AzWriter for a file that comes in from outside the data tree (the import dialog's pick; the file the system hands
/// to the app, when that API is on master): a file above the cap is refused with a sentence, else it is read on a Thread through a drive at
/// its folder (no manifest there); the answer comes to `on_files_done` as IMPORT, then the file lives in the tree like any document.
pub fn open_external(st: &mut AppState, info: &mut CallbackInfo, handle: &RefAny, path: &std::path::Path) {
    if let Some(sentence) = azul_appkit::share::open_refusal_at(path, OPEN_CAP_BYTES) {
        st.notice = sentence;
        return;
    }
    // The notice names the file, not the folder it lies in: the name is what the person picked.
    let shown = azul_appkit::l10n::Arg::from(file_name_of(path));
    st.notice = if kit::spawn_outside_read(info, path, handle.clone(), storage::tag::IMPORT, crate::on_files_done) {
        azul_appkit::l10n::t_args("azwriter-importing", &[("name", shown)])
    } else {
        azul_appkit::l10n::t_args("azwriter-not-importable", &[("name", shown)])
    };
}

/// The ONE function of AzWriter for a file that goes out: what the person is told once the export is written into the data tree's exports
/// folder (`key`, `writer/exports/<title>.<ext>`); the platform's share sheet takes the place of the sentence in `azul_appkit::share::share_out`.
#[must_use]
pub fn share_out(st: &AppState, info: &mut CallbackInfo, key: &str) -> String {
    let path = azul_appkit::data::local_path(&st.data_root, key).display().to_string();
    azul_appkit::share::share_out(info, &path, key)
}

/// How many words, characters and pages the shown document has, as the sentence the user reads.
#[must_use]
pub fn word_count_notice(doc: &DocumentModel) -> String {
    let characters: usize = doc
        .doc()
        .blocks
        .as_slice()
        .iter()
        .map(|b| b.get_text().as_str().chars().count())
        .sum();
    let pages = doc.pages.starts_for(doc.doc().block_count()).len();
    azul_appkit::l10n::t_args(
        "azwriter-word-count",
        &[
            ("words", azul_appkit::l10n::Arg::from(doc.word_count())),
            ("characters", azul_appkit::l10n::Arg::from(characters)),
            ("pages", azul_appkit::l10n::Arg::from(pages)),
        ],
    )
}

/// Runs `cmd` on the app.
pub fn run(app: &mut RefAny, cmd: Command, info: &mut CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    run_on(&mut guard, &handle, cmd, info)
}

/// [`run`] on the state itself, for a caller that holds it already (the command bar runs its commands this way). `handle` is the app's
/// own reference.
pub fn run_on(st: &mut AppState, handle: &RefAny, cmd: Command, info: &mut CallbackInfo) -> Update {
    // the first page of a file that is still opening is read-only (`crate::opening`)
    if st.doc().is_some_and(DocumentModel::is_read_only) && crate::opening::needs_whole_document(&cmd) {
        st.notice = azul_appkit::l10n::t("azwriter-read-only-opening");
        return Update::RefreshDom;
    }
    match cmd {
        Command::Rich(rich) => rich_commands(st, info, handle, vec![rich]),
        Command::Quick(quick) => {
            let Some(doc) = st.doc() else {
                return Update::DoNothing;
            };
            let commands = flow::quick_commands(quick, &doc.editor);
            rich_commands(st, info, handle, commands)
        }
        Command::RibbonTab(index) => {
            st.ribbon_tab = index;
            // FILE is the File and settings pages; any other pill is the document again
            if index == 0 {
                sync_doc(st, info);
                if st.screen != Screen::Backstage {
                    st.screen = Screen::Backstage;
                    st.backstage = BackstagePage::Info;
                }
            } else {
                st.screen = Screen::Editor;
                kit::close_settings(&st.kit);
            }
            Update::RefreshDom
        }
        Command::OpenBackstage(page) => {
            sync_doc(st, info);
            kit::close_settings(&st.kit);
            st.screen = Screen::Backstage;
            st.backstage = page;
            if page == BackstagePage::Open {
                list_documents(st, info, handle);
            }
            if page == BackstagePage::Close {
                return close_document(st, info, handle);
            }
            Update::RefreshDom
        }
        Command::CloseBackstage => {
            st.screen = Screen::Editor;
            kit::close_settings(&st.kit);
            Update::RefreshDom
        }
        Command::NewDocument => {
            // a blank document nobody typed in is the new document already
            if st.doc().is_some_and(is_pristine) {
                st.screen = Screen::Editor;
                return Update::RefreshDom;
            }
            save_if_dirty(st, info, handle);
            show_document(st, DocumentModel::untitled(model::new_document_id()));
            Update::RefreshDom
        }
        Command::SetTitle(text) => set_title(st, info, handle, &text),
        Command::Jump(text) => jump_to(st, info, &text),
        Command::Switch(index) => switch_to(st, info, handle, index),
        Command::Close(index) => close_at(st, info, handle, index),
        Command::Collab(index) => share_document(st, info, &handle, index),
        Command::ToggleCollab => toggle_share(st, info, handle),
        Command::OpenDocument(index) => {
            let Some(id) = st.docs.get(index).map(|d| d.id.clone()) else {
                return Update::DoNothing;
            };
            // open already: it takes the screen
            if let Some(at) = st.index_of(&id) {
                return switch_to(st, info, handle, at);
            }
            if !st.can_open_more() {
                say_too_many(st);
                return Update::RefreshDom;
            }
            save_if_dirty(st, info, handle);
            // closed a moment ago and still on its way to its file: the file has the older text
            if let Some(model) = st.reopened(&id) {
                show_document(st, model);
                return Update::RefreshDom;
            }
            spawn(st, info, handle, storage::open_jobs(&id), storage::tag::OPEN);
            Update::RefreshDom
        }
        Command::Import => {
            let _request = FileDialog::open_file(
                azul_appkit::l10n::label("azwriter-import-dialog"),
                OptionString::None,
                import_filter(),
                handle.clone(),
                on_import_picked,
            );
            Update::DoNothing
        }
        Command::Save => {
            save(st, info, handle, storage::tag::SAVE);
            st.screen = Screen::Editor;
            Update::RefreshDom
        }
        Command::ExportPdf => export(st, info, handle, Export::Pdf),
        Command::ExportMarkdown => export(st, info, handle, Export::Markdown),
        Command::ExportWord => export(st, info, handle, Export::Word),
        Command::SaveCopyWord => crate::exporting::save_copy_word(st, info, handle),
        Command::ExportOf(index, kind) => {
            if matches!(switch_to(st, info, handle, index), Update::DoNothing) {
                return Update::DoNothing;
            }
            export(st, info, handle, kind)
        }
        Command::DeleteDocument => {
            st.asking_delete = st.doc().is_some();
            Update::RefreshDom
        }
        Command::DeleteConfirmed => {
            st.asking_delete = false;
            if st.doc().is_none() {
                return Update::DoNothing;
            }
            let removed = st.open.remove(st.active);
            st.active = docs::active_after_close(st.open.len() + 1, st.active, st.active).unwrap_or(0);
            st.drop_drafts();
            st.queued_saves.retain(|(id, ..)| *id != removed.id);
            if st.is_saving_doc(&removed.id) {
                st.deleted.push(removed.id.clone());
            }
            st.on_disk.remove(&removed.id);
            program::forget(st, &removed.id);
            let mut jobs = storage::delete_jobs(&removed.id);
            jobs.push(storage::list_job());
            spawn(st, info, handle, jobs, storage::tag::DELETE);
            st.screen = Screen::Backstage;
            st.backstage = BackstagePage::Open;
            Update::RefreshDom
        }
        Command::CloseDocument => close_document(st, info, handle),
        Command::WordCount => {
            sync_doc(st, info);
            // the pane of the counts and the spelling: at the right of a desktop, at the bottom of a phone
            st.words_open = st.doc().is_some();
            st.styles_open = false;
            st.typography_open = false;
            Update::RefreshDom
        }
        Command::Spelling => {
            azul_appkit::spelling::open_menu(&st.spelling, info);
            Update::DoNothing
        }
        Command::StylesPane => {
            // one drawer at a time: the styles take the place of the counts
            st.styles_open = st.doc().is_some();
            st.words_open = false;
            st.typography_open = false;
            Update::RefreshDom
        }
        Command::TypographyPane => {
            st.typography_open = st.doc().is_some();
            st.words_open = false;
            st.styles_open = false;
            Update::RefreshDom
        }
        Command::Zoom(step) => {
            st.zoom_percent = if step == 0 {
                100.0
            } else {
                (st.zoom_percent + step as f32).clamp(ZOOM_MIN, ZOOM_MAX)
            };
            Update::RefreshDom
        }
        Command::View(view) => {
            // The other view is scrolled to the block that is at the top of the text now, so a switch keeps the place.
            let top = if st.view == view {
                None
            } else {
                st.doc().map(|doc| place::top_block(info, doc.doc().block_count()).unwrap_or(doc.editor.caret_block))
            };
            st.view = view;
            // The choice is kept per device, but only a window that holds a sheet makes one: on a phone the page layout cannot be
            // shown, and a tap on it is no choice to remember.
            let width = info.get_current_window_state().size.dimensions.width;
            if crate::pages::holds_a_sheet(width, st.zoom_percent / 100.0) {
                kit::set_value(&st.kit, info, crate::pages::VIEW_KEY, crate::pages::view_name(view));
            }
            if let Some(block) = top {
                place::reveal_later(st, info, handle, block);
            }
            paginate::ensure_when_due(st, info, handle);
            Update::RefreshDom
        }
        Command::About => {
            st.about_open = true;
            Update::RefreshDom
        }
        Command::Settings => {
            // the settings are a page of FILE, inside the frame
            sync_doc(st, info);
            kit::open_settings(&st.kit, None);
            st.screen = Screen::Backstage;
            Update::RefreshDom
        }
        Command::FormatMenu => {
            st.format_menu = st.doc().is_some();
            Update::RefreshDom
        }
    }
}

/// Runs editor commands on the shown document: a button of the ribbon or the rail took the focus,
/// it goes back into the text; the buttons that show the caret's state follow either way.
fn rich_commands(
    st: &mut AppState,
    info: &mut CallbackInfo,
    handle: &RefAny,
    commands: Vec<azul::widgets::RichTextCommand>,
) -> Update {
    if st.may_only_read() && commands.iter().any(|cmd| !matches!(cmd, azul::widgets::RichTextCommand::Copy)) {
        return Update::DoNothing;
    }
    let Some(doc) = st.doc_mut() else {
        return Update::DoNothing;
    };
    let changed = flow::run(&mut doc.editor, info, commands);
    if changed {
        doc.touch();
        st.quiet_ticks = 0;
        crate::spelling::follow(st, info);
    }
    paginate::ensure_when_due(st, info, handle);
    Update::RefreshDom
}

/// Renames the shown document: the text of its first heading is `text` from now on (one undo step). An empty text and the title the
/// document has leave the title as it is. A device's own version loses the mark behind its title.
fn set_title(st: &mut AppState, info: &mut CallbackInfo, handle: &RefAny, text: &str) -> Update {
    st.title_draft = None;
    if st.may_only_read() {
        // (The line shows the title again.)
        return Update::RefreshDom;
    }
    sync_doc(st, info);
    let Some(doc) = st.doc_mut() else {
        return Update::DoNothing;
    };
    let mut text = text.trim().to_string();
    if let Some(typed) = doc.own_mark().map(|mark| azul_appkit::own_version::typed(&text, mark)) {
        if typed == text && text == doc.title() {
            // the mark alone was taken away: the file still has it
            doc.own = None;
            doc.saved = String::from("\n");
        }
        // the line shows the mark, and it is no part of the title
        text = typed;
    }
    if let Some(next) = model::retitled(doc.doc(), &text) {
        let _ = doc.editor.replace_doc(*info, next);
        doc.touch();
        st.quiet_ticks = 0;
    }
    paginate::ensure_when_due(st, info, handle);
    Update::RefreshDom
}

/// Scrolls to the page, heading or line that `text` names; a text that names no place says so in the notice line.
fn jump_to(st: &mut AppState, info: &mut CallbackInfo, text: &str) -> Update {
    st.jump_draft = None;
    let Some(doc) = st.doc() else {
        return Update::DoNothing;
    };
    let starts = doc.pages.starts_for(doc.doc().block_count());
    let block = jump::parse(text).and_then(|wanted| jump::target(doc.doc(), &starts, &wanted));
    match block {
        Some(block) => place::scroll_to_block(info, block),
        None => st.notice = azul_appkit::l10n::t_args("azwriter-jump-nowhere", &[("text", azul_appkit::l10n::Arg::from(text.trim()))]),
    }
    Update::RefreshDom
}

/// Writes the shown document as PDF, Markdown or Word into the data
/// tree's exports (`writer/exports/<title>.<ext>`), on a Thread.
fn export(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, kind: Export) -> Update {
    sync_doc(st, info);
    let Some(doc) = st.doc() else {
        return Update::DoNothing;
    };
    let (key, bytes) = match kind {
        Export::Pdf => {
            let Some(bytes) = pdf_bytes(doc, info) else {
                st.notice = azul_appkit::l10n::t("azwriter-pdf-failed");
                return Update::RefreshDom;
            };
            (storage::export_key(&doc.title(), "pdf"), bytes)
        }
        Export::Markdown => (storage::export_key(&doc.title(), "md"), doc.markdown().into_bytes()),
        // the Word file is written on a thread, as a job of the board (`crate::exporting`)
        Export::Word => return crate::exporting::export_word(st, info, app),
    };
    spawn(st, info, app, vec![FileJob::PutNew { key, bytes }], storage::tag::EXPORT);
    Update::RefreshDom
}

/// Closes open document `index` (written first when it has changes); the one that takes the
/// screen is the neighbour that slid into its place. Closing the last document leaves the empty
/// state.
fn close_at(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize) -> Update {
    if index >= st.open.len() {
        return Update::DoNothing;
    }
    // the first page of a file that is still opening: closing it cancels the opening
    if st.open[index].is_read_only() {
        let id = st.open[index].id.clone();
        if crate::opening::cancel_document(st, &id) {
            return Update::RefreshDom;
        }
    }
    if index == st.active {
        sync_doc(st, info);
    }
    if st.is_to_be_written(&st.open[index]) || st.open[index].is_mark_old {
        save_at(st, info, app, index, storage::tag::SAVE);
    }
    // the Word file waits with the text until it has landed
    let id = st.open[index].id.clone();
    if st.is_saving_doc(&id) {
        let by = if st.shared.of(&id).is_some() { Writers::Several } else { Writers::One };
        st.closed_files.insert(id.clone(), ClosedFile { text: st.open[index].saved.clone(), by });
        if st.open[index].is_from_word() {
            let origin = st.open[index].docx_origin.clone();
            st.closed_origins.insert(id.clone(), origin);
        }
        if let Some(own) = st.open[index].own_mark().map(str::to_string) {
            st.closed_marks.insert(id, own);
        }
    }
    let before = st.open.len();
    st.open.remove(index);
    st.active = docs::active_after_close(before, st.active, index).unwrap_or(0);
    st.drop_drafts();
    st.sheet_doc = None;
    st.screen = Screen::Editor;
    look_at_file(st, info, app);
    Update::RefreshDom
}

/// Closes the shown document (saved first when it has changes).
fn close_document(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) -> Update {
    let index = st.active;
    close_at(st, info, app, index)
}

#[cfg(test)]
#[path = "commands_test.rs"]
mod commands_test;
