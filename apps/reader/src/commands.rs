//! What the commands do, and the answers of the worker threads.
//!
//! Every file is read and written on a `Thread` ([`crate::jobs`], azlin-appkit's file jobs for
//! `state.json`); every chapter is laid out on one ([`crate::paginate`]). A callback only
//! changes the state and asks.
//!
//! On stdout, for scripts (`scripts/azreader_e2e.py`): `AZREADER_LISTED <n>`,
//! `AZREADER_IMPORTED <id>`, `AZREADER_OPENED <id> <chapters>`, `AZREADER_PAGES <chapter>
//! <pages>`, `AZREADER_PAGE <chapter> <page>`, `AZREADER_BOOKMARKS <n>`, `AZREADER_SAVED`.

use std::path::PathBuf;

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    dialog::{FileDialog, FileOpenResult, ShareRequest, ShareStatus},
    dom::{Dom, NodeId},
    file::FileTypeList,
    option::{OptionFileTypeList, OptionString},
    pdf::Pdf,
    str::String as AzString,
};
use azul_appkit::{
    docs,
    l10n::{t, t_args, Arg},
    settings::AppSettings,
    share,
    ui as kit, FileJob,
};
use azul_storage::file_name::FileName;

use crate::{
    app::{AppState, Command, CommandRef, OpenBook, Pane, Screen, Target},
    exports,
    jobs::{self, Done, Job},
    library::{self, Bookmark},
    pagecache::{self, DrawRequest, PageCache, PageRun},
    paginate::{self, ChapterReady, ChapterRequest},
    position::{self, Turn},
    settings::{ReadingSettings, FONT_MAX, FONT_MIN, LINE_MAX, LINE_MIN, MARGIN_MAX, MARGIN_MIN},
};

/// The write-back tag of a `state.json` save.
const TAG_STATE: u64 = 1;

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

/// The wheel or the trackpad over the pages: a page turn per notch of travel, in the direction
/// a scroll box would move ([`crate::position::WheelPager`]).
pub extern "C" fn on_wheel(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let hit = info.get_hit_node();
    let node = NodeId::create(hit.node.into_raw().saturating_sub(1));
    let Some(delta) = info.get_scroll_delta(hit.dom, node).into_option() else {
        return Update::DoNothing;
    };
    // The raw delta is the device's (+y = the wheel turned up); a scroll box moves by it times
    // the engine's sign, which follows the natural-scrolling preference.
    let sign = if info.get_natural_scroll() { 1.0 } else { -1.0 };
    let raw = if delta.y.abs() >= delta.x.abs() {
        delta.y
    } else {
        delta.x
    };
    let turn = {
        let Some(mut st) = data.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        if st.screen != Screen::Reader {
            return Update::DoNothing;
        }
        let now_ms = u64::try_from(st.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        st.wheel.feed(raw * sign, now_ms)
    };
    info.prevent_default();
    match turn {
        Some(true) => run(&mut data, Command::NextPage, &mut info),
        Some(false) => run(&mut data, Command::PrevPage, &mut info),
        None => Update::DoNothing,
    }
}

/// Runs `cmd` on the app.
pub fn run(app: &mut RefAny, cmd: Command, info: &mut CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    match cmd {
        Command::ShowLibrary => {
            st.screen = Screen::Library;
            scan_library(st, info, &handle);
        }
        Command::ShowReader => {
            if st.open.is_some() {
                st.screen = Screen::Reader;
            }
        }
        Command::Shelf(shelf) => st.shelf = shelf,
        Command::Sort(sort) => st.sort = sort,
        Command::Select(id) => st.selected = Some(id),
        Command::OpenBook(id) => open_book(st, info, &handle, &id),
        Command::RemoveBook(id) => st.removing = Some(id),
        Command::RemoveConfirmed => {
            let Some(id) = st.removing.take() else {
                return Update::DoNothing;
            };
            st.removed.push(id.clone());
            if st.open.as_ref().is_some_and(|o| o.info.id == id) {
                close_book(st, info);
            }
            st.entries.retain(|e| e.info.id != id);
            jobs::spawn(
                info,
                &handle,
                &st.data_root,
                Job::Delete { id },
                on_job_done,
            );
        }
        Command::AddBooks => {
            let _request = FileDialog::open_file(
                t("azreader-add-a-book"),
                OptionString::None,
                book_filter(),
                handle.clone(),
                on_book_picked,
            );
            return Update::DoNothing;
        }
        Command::NextPage => return turn_page(st, info, &handle, true),
        Command::PrevPage => return turn_page(st, info, &handle, false),
        Command::BookStart => go_to(st, info, &handle, 0, Target::Fraction(0.0)),
        Command::GoToEntry(index) => {
            let entry = st
                .open
                .as_ref()
                .and_then(|o| o.book.toc.get(index).cloned());
            if let Some((chapter, entry)) = entry.and_then(|e| Some((e.chapter?, e))) {
                let target = if entry.fragment.is_empty() {
                    Target::Fraction(0.0)
                } else {
                    Target::Anchor(entry.fragment.clone())
                };
                go_to(st, info, &handle, chapter, target);
            }
        }
        Command::GoToBookmark(index) => {
            let mark = st
                .open
                .as_ref()
                .and_then(|o| o.state.bookmarks.get(index).cloned());
            if let Some(mark) = mark {
                go_to(
                    st,
                    info,
                    &handle,
                    mark.position.chapter,
                    Target::Fraction(mark.position.fraction),
                );
            }
        }
        Command::ToggleBookmark => toggle_bookmark(st, info, &handle),
        Command::RemoveBookmark(index) => {
            let removed = match st.open.as_mut() {
                Some(open) => {
                    let id = open.state.bookmarks.get(index).map(|b| b.id.clone());
                    let removed = id.is_some_and(|id| open.state.remove_bookmark(&id));
                    println!("AZREADER_BOOKMARKS {}", open.state.bookmarks.len());
                    removed
                }
                None => false,
            };
            if removed {
                save_state(st, info, &handle);
            }
        }
        Command::Pane(pane) => {
            st.pane = if st.pane == pane { Pane::None } else { pane };
            st.pane_chosen = true;
            // The reading area changes: measured again after the next frame.
            st.area = None;
        }
        Command::ToggleChrome => st.chrome = !st.chrome,
        Command::GoToPage(page) => {
            let Some(count) = st.chapter.as_ref().map(|c| c.pages.page_count()) else {
                return Update::DoNothing;
            };
            let per_view = st.geometry().per_view;
            st.page = position::view_start(page.min(count.saturating_sub(1)), per_view);
            st.turned = None;
            moved(st, info, &handle);
            ensure_pages_drawn(st, info, &handle);
        }
        Command::Seek(progress) => {
            let Some(at) = st
                .open
                .as_ref()
                .map(|o| position::position_at_progress(&o.weights, progress))
            else {
                return Update::DoNothing;
            };
            // A drag asks for a place once, not for every pixel of it.
            let asked = u32::try_from(crate::chrome::slider_value(progress) as i64).unwrap_or(0);
            if st.last_seek == Some(asked) {
                return Update::DoNothing;
            }
            st.last_seek = Some(asked);
            go_to(st, info, &handle, at.chapter, Target::Fraction(at.fraction));
        }
        Command::Download => {
            let Some(open) = st.open.as_ref() else {
                return Update::DoNothing;
            };
            let job = Job::ReadFile {
                id: open.info.id.clone(),
                format: open.info.format,
                name: open.info.original_name.clone(),
            };
            jobs::spawn(info, &handle, &st.data_root, job, on_job_done);
        }
        Command::Print => print_chapter(st, info, &handle),
        Command::CycleLayout => {
            st.settings.layout = crate::chrome::next_layout(st.settings.layout);
            settings_changed(st, info, &handle);
        }
        Command::FontSize(step) => {
            st.settings.font_px = step_in(st.settings.font_px, step, FONT_MIN, FONT_MAX);
            settings_changed(st, info, &handle);
        }
        Command::LineSpacing(step) => {
            st.settings.line_tenths = step_in(st.settings.line_tenths, step, LINE_MIN, LINE_MAX);
            settings_changed(st, info, &handle);
        }
        Command::Margins(step) => {
            st.settings.margin_px = step_in(st.settings.margin_px, step, MARGIN_MIN, MARGIN_MAX);
            settings_changed(st, info, &handle);
        }
        Command::Paper(paper) => {
            st.settings.paper = paper;
            settings_changed(st, info, &handle);
        }
        Command::Font(font) => {
            st.settings.font = font;
            settings_changed(st, info, &handle);
        }
        Command::Layout(layout) => {
            st.settings.layout = layout;
            settings_changed(st, info, &handle);
        }
        Command::Justify(on) => {
            st.settings.justify = on;
            settings_changed(st, info, &handle);
        }
        Command::Settings => kit::open_settings(&st.kit, Some("Reading")),
        Command::About => kit::open_settings(&st.kit, Some("About")),
    }
    Update::RefreshDom
}

/// `value` moved by `step`, kept in `min..=max`.
fn step_in(value: u32, step: i32, min: u32, max: u32) -> u32 {
    let moved = i64::from(value) + i64::from(step);
    u32::try_from(moved.clamp(i64::from(min), i64::from(max))).unwrap_or(min)
}

/// The sheet a chapter is printed on: A4 at 96 dpi, and its margin on every side.
const PRINT_W: f32 = 794.0;
const PRINT_H: f32 = 1123.0;
const PRINT_MARGIN: f32 = 56.0;

/// The chapter on screen as the PDF to print: black on white paper, the reader's type and
/// spacing, the engine's slicer cutting the pages. The save dialog asks where it goes.
fn print_chapter(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let (Some(open), Some(chapter)) = (st.open.as_ref(), st.chapter.as_ref()) else {
        return;
    };
    let title = format!("{} - {}", open.info.title, open.book.chapter_title(chapter.chapter));
    let name = FileName::of_title(&title, "book", "pdf");
    let page = Dom::create_body()
        .with_css(format!(
            "margin: 0px; padding: {PRINT_MARGIN}px; background: #ffffff; color: #1a1a1a;"
        ))
        .with_child(paginate::column_dom(
            &chapter.content.xml,
            &st.settings,
            PRINT_W - 2.0 * PRINT_MARGIN,
            false,
        ));
    let bytes = Pdf::create()
        .from_dom_in_callback(*info, page, PRINT_W, PRINT_H)
        .as_ref()
        .to_vec();
    st.notice = if bytes.is_empty() {
        t("azreader-pdf-failed")
    } else {
        export_file(st, app, info, name.as_str(), "application/pdf", bytes)
    };
}

/// Hands `bytes` over as the file `name`: a phone (it can show a share sheet, and has no save dialog) writes the copy into the app's own folder and
/// shares it from there; every other window asks where to save it ([`exports::by_share_sheet`]). The notice says what happened (nothing, when the
/// share sheet is up or the person is asked).
fn export_file(st: &AppState, app: &RefAny, info: &mut CallbackInfo, name: &str, mime: &str, bytes: Vec<u8>) -> String {
    if exports::by_share_sheet(st.phone, info.can_share()) {
        return match exports::write(&st.data_root, name, &bytes) {
            Ok(path) => {
                let path = path.display().to_string();
                match info.share(ShareRequest::file(AzString::from(path.as_str())).with_title(AzString::from(name))) {
                    // the sheet is the answer: nothing more to say
                    ShareStatus::Shown => String::new(),
                    // the kit's sentence: where the file is and why it could not be shared
                    other => share::share_notice(&path, Some(&other)),
                }
            }
            Err(e) => t_args("azreader-copy-failed", &[("why", Arg::from(e.to_string()))]),
        };
    }
    share::save_as(app, name, mime, bytes, |app, _info, answer| {
        if let Some(mut st) = app.downcast_mut::<AppState>() {
            st.notice = answer.sentence().unwrap_or_default();
        }
        Update::RefreshDom
    });
    String::new()
}

/// The books the file dialog offers.
fn book_filter() -> OptionFileTypeList {
    OptionFileTypeList::Some(FileTypeList {
        document_types: vec![
            AzString::from("*.epub"),
            AzString::from("*.txt"),
            AzString::from("*.html"),
            AzString::from("*.htm"),
        ]
        .into(),
        document_descriptor: AzString::from(t("azreader-book-files")),
    })
}

extern "C" fn on_book_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing;
    };
    let path = PathBuf::from(path.as_string().as_str());
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    import_files(st, &mut info, &handle, vec![path]);
    Update::RefreshDom
}

/// Reads the library (its books, their states and covers).
pub fn scan_library(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    jobs::spawn(info, app, &st.data_root, Job::Scan, on_job_done);
}

/// Adds `paths` to the library (each its own job). A file over the kit's cap ([`docs::MAX_OPEN_BYTES`]) is left out, and the notice says so (the kit's
/// sentence, which names both sizes): the reader reads the whole file into memory.
pub fn import_files(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, paths: Vec<PathBuf>) {
    for path in paths {
        if let Some(sentence) = share::open_refusal_at(&path, docs::MAX_OPEN_BYTES) {
            st.notice = sentence;
            continue;
        }
        st.notice = t_args(
            "azreader-adding",
            &[("file", Arg::from(path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())))],
        );
        jobs::spawn(info, app, &st.data_root, Job::Import { path }, on_job_done);
    }
}

/// Opens book `id` of the library.
pub fn open_book(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: &str) {
    if st.open.as_ref().is_some_and(|o| o.info.id == id) {
        st.screen = Screen::Reader;
        return;
    }
    let Some(entry) = st.entries.iter().find(|e| e.info.id == id) else {
        return;
    };
    let job = Job::Open {
        id: id.to_string(),
        format: entry.info.format,
        title: entry.info.title.clone(),
    };
    st.opening = Some(id.to_string());
    st.notice = t_args(
        "azreader-opening",
        &[("title", Arg::from(&entry.info.title))],
    );
    jobs::spawn(info, app, &st.data_root, job, on_job_done);
}

/// Closes the open book (its state is saved on every move already).
fn close_book(st: &mut AppState, info: &mut CallbackInfo) {
    unregister_images(st, info, &[]);
    st.open = None;
    st.chapter = None;
    st.pending = None;
    st.screen = Screen::Library;
}

/// The page of `chapter` a target lands on.
fn page_for(chapter: &ChapterReady, target: &Target) -> usize {
    match target {
        Target::Fraction(f) => chapter.pages.page_of_fraction(*f),
        Target::Anchor(id) => chapter
            .content
            .anchor_fraction(id)
            .map_or(0, |f| chapter.pages.page_of_fraction(f)),
        Target::LastPage => chapter.pages.page_count() - 1,
    }
}

/// Goes to `target` in `chapter`: at once when the chapter is laid out for the current
/// settings, else after its layout.
pub fn go_to(
    st: &mut AppState,
    info: &mut CallbackInfo,
    app: &RefAny,
    chapter: usize,
    target: Target,
) {
    let Some(chapters) = st.open.as_ref().map(|o| o.book.spine.len()) else {
        return;
    };
    // A jump: the view it lands on appears in place.
    st.turned = None;
    let chapter = chapter.min(chapters.saturating_sub(1));
    let key = st.layout_key();
    let per_view = st.geometry().per_view;
    let book_id = st
        .open
        .as_ref()
        .map(|o| o.info.id.clone())
        .unwrap_or_default();
    let laid_out = st
        .chapter
        .as_ref()
        .filter(|c| c.book_id == book_id && c.chapter == chapter && c.layout_key == key)
        .map(|c| page_for(c, &target));
    match laid_out {
        Some(page) => {
            st.page = position::view_start(page, per_view);
            moved(st, info, app);
        }
        None => request_chapter(st, info, app, chapter, target),
    }
}

/// Lays chapter `chapter` of the open book out (on a Thread) to open at `target`.
fn request_chapter(
    st: &mut AppState,
    info: &mut CallbackInfo,
    app: &RefAny,
    chapter: usize,
    target: Target,
) {
    let Some(fonts) = st.fonts.clone() else {
        // Before the first frame: laid out when the fonts are known (`ensure_layout`).
        st.pending = Some((chapter, 0, target));
        return;
    };
    let geometry = st.geometry();
    let Some((book_id, container, item)) = st.open.as_ref().and_then(|o| {
        Some((
            o.info.id.clone(),
            o.container.clone(),
            o.book.spine.get(chapter)?.clone(),
        ))
    }) else {
        return;
    };
    st.generation += 1;
    let request = ChapterRequest {
        book_id,
        chapter,
        generation: st.generation,
        container,
        html: item.is_html(),
        path: item.path,
        settings: st.effective_settings(),
        text_width: geometry.text_width,
        text_height: geometry.text_height,
        flora: st.flora,
        fonts,
    };
    st.pending = Some((chapter, st.generation, target));
    paginate::spawn_chapter(info, app, request, on_chapter_ready);
}

/// Called after every frame's measuring and every settings change: lays the chapter on
/// screen out again when the settings or the page size changed, or lays out the one a
/// command asked for before the fonts were known.
pub fn ensure_layout(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if st.open.is_none() || st.fonts.is_none() {
        return;
    }
    if let Some((chapter, generation, target)) = st.pending.clone() {
        if generation == 0 {
            request_chapter(st, info, app, chapter, target);
        }
        return;
    }
    let key = st.layout_key();
    let stale = match st.chapter.as_ref() {
        Some(c) => (c.layout_key != key).then(|| (c.chapter, c.pages.fraction_of_page(st.page))),
        None => st
            .open
            .as_ref()
            .map(|o| (o.state.position.chapter, o.state.position.fraction)),
    };
    if let Some((chapter, fraction)) = stale {
        request_chapter(st, info, app, chapter, Target::Fraction(fraction));
    }
}

/// A page turn.
fn turn_page(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, forward: bool) -> Update {
    let Some(chapters) = st.open.as_ref().map(|o| o.book.spine.len()) else {
        return Update::DoNothing;
    };
    let Some((chapter, page_count)) = st
        .chapter
        .as_ref()
        .map(|c| (c.chapter, c.pages.page_count()))
    else {
        return Update::DoNothing;
    };
    let per_view = st.geometry().per_view;
    match position::turn(st.page, per_view, page_count, chapter, chapters, forward) {
        Turn::Page(page) => {
            st.page = page;
            st.turned = Some(forward);
            moved(st, info, app);
            ensure_pages_drawn(st, info, app);
        }
        Turn::NextChapter => go_to(st, info, app, chapter + 1, Target::Fraction(0.0)),
        Turn::PreviousChapterEnd => {
            go_to(st, info, app, chapter.saturating_sub(1), Target::LastPage)
        }
        Turn::AtEnd => {
            let newly = st.open.as_mut().is_some_and(|open| {
                let newly = !open.state.finished;
                open.state.finished = true;
                newly
            });
            if newly {
                save_state(st, info, app);
            }
            return Update::DoNothing;
        }
        Turn::AtStart => return Update::DoNothing,
    }
    Update::RefreshDom
}

/// The reader moved: the position, the progress and the time into the book's state, saved.
fn moved(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let (Some(position), progress) = (st.position(), st.progress()) else {
        return;
    };
    if let Some(chapter) = st.chapter.as_ref() {
        println!("AZREADER_PAGE {} {}", chapter.chapter, st.page);
    }
    st.last_seek = None;
    // The line at the foot of the page (a copy saved, a book left out) has been read when the reader goes on.
    st.notice.clear();
    if let Some(open) = st.open.as_mut() {
        open.state.position = position;
        open.state.progress = progress;
        open.state.last_read = library::now_secs();
    }
    save_state(st, info, app);
}

/// Writes the open book's `state.json` (on a Thread) and its library entry.
pub fn save_state(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(open) = st.open.as_ref() else {
        return;
    };
    let id = open.info.id.clone();
    let state = open.state.clone();
    if let Some(entry) = st.entries.iter_mut().find(|e| e.info.id == id) {
        entry.state = state.clone();
    }
    if let Some(bytes) = st.state_to_write(&id, jobs::state_json(&state).into_bytes()) {
        write_state(st, info, app, &id, bytes);
    }
}

/// Writes the `state.json` of book `id` on a Thread; [`on_state_saved`] hears of it.
fn write_state(st: &AppState, info: &mut CallbackInfo, app: &RefAny, id: &str, bytes: Vec<u8>) {
    let job = FileJob::Put { key: library::state_key(id), bytes };
    kit::spawn_file_jobs(
        info,
        &st.data_root,
        vec![job],
        app.clone(),
        TAG_STATE,
        on_state_saved,
    );
}

extern "C" fn on_state_saved(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut st) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    for outcome in &reply.outcomes {
        let azul_appkit::FileOutcome::Put { key, .. } = outcome else {
            continue;
        };
        let Some(id) = library::id_of_key(key) else {
            continue;
        };
        if let Some(bytes) = st.state_written(id) {
            write_state(&st, &mut info, &handle, id, bytes);
        }
    }
    match reply
        .outcomes
        .iter()
        .find_map(azul_appkit::FileOutcome::error)
    {
        Some(e) => {
            st.notice = t_args("azreader-position-not-saved", &[("why", Arg::from(e))]);
            Update::RefreshDom
        }
        None => {
            println!("AZREADER_SAVED");
            Update::DoNothing
        }
    }
}

/// The bookmark button: a bookmark at the page on screen, or - when there is one - none.
fn toggle_bookmark(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(position) = st.position() else {
        return;
    };
    let label = st
        .chapter
        .as_ref()
        .map(|c| c.content.excerpt(position.fraction, 80))
        .unwrap_or_default();
    {
        let Some(open) = st.open.as_mut() else {
            return;
        };
        let mark = Bookmark {
            id: azul_storage::ids::new_uuid(),
            position,
            label,
            chapter_title: open.book.chapter_title(position.chapter),
            created: library::now_secs(),
        };
        open.state.toggle_bookmark(mark);
        println!("AZREADER_BOOKMARKS {}", open.state.bookmarks.len());
    }
    save_state(st, info, app);
}

/// A reading setting changed: kept in the settings file, the pages laid out again.
fn settings_changed(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    {
        let mut kit_ref = st.kit.clone();
        let kit = kit_ref.downcast_mut::<kit::Kit>();
        if let Some(mut k) = kit {
            st.settings.write_to(&mut k.settings);
        }
    }
    kit::save_settings(&st.kit, info);
    ensure_layout(st, info, app);
}

/// Cancel on the settings page put the settings back: the reading settings follow, the pages
/// are laid out again.
pub fn reload_settings(app: &mut RefAny, info: &mut CallbackInfo, settings: &AppSettings) {
    let handle = app.clone();
    let read = ReadingSettings::from_settings(settings);
    if let Some(mut guard) = app.downcast_mut::<AppState>() {
        let st = &mut *guard;
        if st.settings != read {
            st.settings = read;
            ensure_layout(st, info, &handle);
        }
    };
}

/// Removes the open chapter's pictures from the image cache, but those in `keep`.
fn unregister_images(st: &mut AppState, info: &mut CallbackInfo, keep: &[String]) {
    let old = std::mem::take(&mut st.registered_images);
    for src in old {
        if keep.contains(&src) {
            st.registered_images.push(src);
        } else {
            info.remove_image_from_cache(src.as_str());
        }
    }
}

/// Draws the pages around the view ahead, on a Thread, one run at a time: the view and the next
/// spread first, then the spread before ([`pagecache::next_run`]); the runs far from the view
/// are let go. The pictures are for the layout on screen ([`AppState::pictures_key`]).
pub fn ensure_pages_drawn(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if st.screen != Screen::Reader {
        return;
    }
    let Some(key) = st.pictures_key() else {
        return;
    };
    if st.pictures.key != key {
        st.pictures = PageCache {
            key: key.clone(),
            ..PageCache::default()
        };
    }
    let Some(page_count) = st.chapter.as_ref().map(|c| c.pages.page_count()) else {
        return;
    };
    let geometry = st.geometry();
    let page = st.page;
    st.pictures
        .runs
        .retain(|run| pagecache::keeps((run.first, run.count), page, geometry.per_view, page_count));
    if st.pictures.drawing.is_some() || st.pictures.failed {
        return;
    }
    let Some(fonts) = st.fonts.clone() else {
        return;
    };
    let covered = st.pictures.covered();
    let Some((first, count)) = pagecache::next_run(page, geometry.per_view, page_count, &covered)
    else {
        return;
    };
    // The chapter's tree is cloned only for a run that is drawn (this runs at every tick).
    let Some(xml) = st.chapter.as_ref().map(|c| c.content.xml.clone()) else {
        return;
    };
    let colors = st.settings.paper.colors(st.dark, st.flora);
    let request = DrawRequest {
        key,
        first,
        count,
        chapter: xml,
        settings: st.effective_settings(),
        text_width: geometry.text_width,
        text_height: geometry.text_height,
        flora: st.flora,
        paper: pagecache::hex_color(colors.background),
        ink: colors.text.to_string(),
        dpi: st.dpi,
        fonts,
        images: info.get_image_cache_clone(),
    };
    st.pictures.drawing = Some((first, count));
    pagecache::spawn_draw(info, app, request, on_pages_drawn);
}

/// A run of pages is drawn: kept when it is for the layout on screen, and the next run is asked
/// for; the view is built again when it shows one of its pages.
pub extern "C" fn on_pages_drawn(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(drawn) = pagecache::take_drawn(&mut msg) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    // A run for another layout: the cache it was asked for is gone.
    if st.pictures.key != drawn.key {
        return Update::DoNothing;
    }
    st.pictures.drawing = None;
    let Some(image) = drawn.image else {
        st.pictures.failed = true;
        return Update::DoNothing;
    };
    let per_view = st.geometry().per_view;
    let shown = (drawn.first..drawn.first + drawn.count).any(|p| p >= st.page && p < st.page + per_view);
    st.pictures.runs.push(PageRun {
        first: drawn.first,
        count: drawn.count,
        image,
    });
    ensure_pages_drawn(st, &mut info, &handle);
    if shown {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// A chapter is laid out: on screen when it is the one asked for last.
pub extern "C" fn on_chapter_ready(
    mut app: RefAny,
    mut msg: RefAny,
    mut info: CallbackInfo,
) -> Update {
    let Some(mut ready) = paginate::take_ready(&mut msg) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let Some((_, generation, target)) = st.pending.clone() else {
        return Update::DoNothing;
    };
    let same_book = st.open.as_ref().is_some_and(|o| o.info.id == ready.book_id);
    if generation != ready.generation || !same_book {
        return Update::DoNothing;
    }
    st.pending = None;
    // The pictures: the new chapter's in, the old chapter's out.
    let images = std::mem::take(&mut ready.images);
    let names: Vec<String> = images.iter().map(|(src, _)| src.clone()).collect();
    unregister_images(st, &mut info, &names);
    for (src, image) in images {
        if !st.registered_images.contains(&src) {
            info.add_image_to_cache(src.as_str(), image);
            st.registered_images.push(src);
        }
    }
    println!(
        "AZREADER_PAGES {} {}",
        ready.chapter,
        ready.pages.page_count()
    );
    // what the pagination made of the chapter, beside the layout key (the page size, the type, the theme) it made it for
    println!("AZREADER_SPANS {} {} {}", ready.chapter, ready.layout_key, ready.pages.spans_text());
    let page = page_for(&ready, &target);
    let per_view = st.geometry().per_view;
    st.page = position::view_start(page, per_view);
    st.chapter = Some(ready);
    moved(st, &mut info, &handle);
    // The settings or the area may have changed while it was laid out.
    ensure_layout(st, &mut info, &handle);
    Update::RefreshDom
}

/// The reason a worker gives, for a sentence: a key of the app's words (`EpubError::key`), or the system's own words.
fn why(reason: &str) -> String {
    if azul_appkit::l10n::is_key(reason) {
        t(reason)
    } else {
        reason.to_string()
    }
}

/// The answers of the library jobs.
pub extern "C" fn on_job_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(done) = jobs::take_done(&mut msg) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    match done {
        Done::Library {
            entries,
            covers,
            errors,
        } => {
            st.take_entries(entries);
            for (id, cover) in covers {
                st.covers.insert(id, cover);
            }
            st.listed = true;
            if let Some(e) = errors.first() {
                st.notice = t_args("azreader-books-unreadable", &[("why", Arg::from(e))]);
            }
            println!("AZREADER_LISTED {}", st.entries.len());
            if st.sample && !st.sample_done && st.entries.is_empty() {
                st.sample_done = true;
                let job = Job::ImportBytes {
                    name: crate::sample::FILE_NAME.to_string(),
                    bytes: crate::sample::sample_epub(),
                };
                jobs::spawn(&mut info, &handle, &st.data_root, job, on_job_done);
            }
        }
        Done::Imported { result, cover } => match result {
            Ok(entry) => {
                let id = entry.info.id.clone();
                println!("AZREADER_IMPORTED {id}");
                st.notice = t_args("azreader-added", &[("title", Arg::from(&entry.info.title))]);
                if let Some(cover) = cover {
                    st.covers.insert(id.clone(), cover);
                }
                st.entries.retain(|e| e.info.id != id);
                st.entries.push(entry);
                st.added.push(id.clone());
                // a file that was in the library already may be the book that is open: the place on screen is the newest
                let place = st.open.as_ref().filter(|open| open.info.id == id).map(|open| open.state.clone());
                if let (Some(state), Some(entry)) = (place, st.entries.last_mut()) {
                    entry.state = state;
                }
                st.selected = Some(id.clone());
                if st.open.is_none() && (st.sample_done || !st.import_on_start.is_empty()) {
                    st.import_on_start.clear();
                    open_book(st, &mut info, &handle, &id);
                }
            }
            Err(e) => st.notice = t_args("azreader-not-added", &[("why", Arg::from(why(&e)))]),
        },
        Done::Opened { id, result } => {
            if st.opening.as_deref() != Some(id.as_str()) {
                return Update::DoNothing;
            }
            st.opening = None;
            match result {
                Ok((container, book)) => {
                    let Some(entry) = st.entries.iter().find(|e| e.info.id == id).cloned() else {
                        return Update::DoNothing;
                    };
                    unregister_images(st, &mut info, &[]);
                    let weights = book.chapter_weights();
                    let position = entry.state.position.clamped(book.spine.len());
                    println!("AZREADER_OPENED {id} {}", book.spine.len());
                    st.open = Some(OpenBook {
                        info: entry.info,
                        state: entry.state,
                        container,
                        book,
                        weights,
                    });
                    st.chapter = None;
                    st.pending = None;
                    st.page = 0;
                    st.screen = Screen::Reader;
                    st.last_seek = None;
                    st.chrome = false;
                    if !st.phone && !st.pane_chosen {
                        // A desktop opens the strip of pages with the book; a phone keeps the page whole.
                        st.pane = Pane::Pages;
                        st.area = None;
                    }
                    st.notice.clear();
                    request_chapter(
                        st,
                        &mut info,
                        &handle,
                        position.chapter,
                        Target::Fraction(position.fraction),
                    );
                }
                Err(e) => st.notice = t_args("azreader-not-opened", &[("why", Arg::from(why(&e)))]),
            }
        }
        Done::File { name, format, result } => match result {
            Ok(bytes) => {
                st.notice = export_file(st, &handle, &mut info, &name, format.mime(), bytes);
            }
            Err(e) => st.notice = t_args("azreader-copy-failed", &[("why", Arg::from(e))]),
        },
        Done::Deleted { id, result } => match result {
            Ok(()) => {
                st.covers.remove(&id);
                st.notice = t("azreader-removed");
            }
            Err(e) => {
                st.removed.retain(|gone| *gone != id);
                st.notice = t_args("azreader-not-removed", &[("why", Arg::from(e))]);
                scan_library(st, &mut info, &handle);
            }
        },
    }
    Update::RefreshDom
}
