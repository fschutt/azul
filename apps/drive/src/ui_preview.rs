//! The preview: azul's `Preview` docked at the window's right on a desktop and at its foot on a
//! phone, showing THE ITEM ITSELF - the picture, the text, the PDF page, the sound, the video - and
//! nothing else. What there is to say about it (its name, kind, size and date, where it is and how
//! it syncs, Open and Copy link) is behind the (?) of the pane's header (the widget's
//! `PreviewDetail`, a popover); a one-line banner stands at the pane's top only when something
//! needs saying (a sync conflict, a failed transfer, only the start of a long text shown: the widget's
//! `PreviewBanner`), its words in short and its own (?) for the rest.
//!
//! The pane comes for one selected item that it can show and goes again (`pane` has the rules, [`come_and_go`] runs them); the View tab can
//! make it stay, or turn it off, as its cross does. A small handle at the edge brings it back ([`with_handle`]). A phone's is a sheet from
//! below that is swiped away.
//!
//! The pane shows the selected item (the first one while none is). While the sheet of a phone is there, the selection IS the
//! row at the TOP EDGE of the folder view while the list scrolls ([`follow_scroll`], from the view's
//! scroll callback; the rules are `follow`'s): the pane is a virtual view of its own, so a change
//! of the row draws that pane again ([`redraw_pane`]) and the rows in place - not the window; a
//! tap pins a row until the list scrolls again. A desktop's scroll leaves the selection alone.
//!
//! The pane's size - its width at the right, its height at the foot - is the user's drag, kept in
//! the settings.

use azcloud_kit::sync::session::FileState;
use azul::{
    callbacks::{ButtonOnClickCallbackType, PreviewOnEventCallbackType, TimerCallbackInfo, TimerCallbackReturn},
    dom::{DomId, NodeId},
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::{
        Preview, PreviewBanner, PreviewBannerTone, PreviewDetail, PreviewDock, PreviewEvent,
        PreviewEventKind, SidebarSurface,
    },
};
use azul_appkit::{drawer, l10n::label};

use crate::{
    actions,
    browse::Entry,
    follow, ids,
    jobs::PreviewContent,
    look,
    model::{clamped_preview_size, PaneShows, PaneWhen, Settings},
    pane::{self, By, Step, Under},
    preview::{is_playable_audio, no_preview_reason, preview_kind},
    save_settings, sync_view, ui_panes, ui_view, with_state, DriveState, PreviewState,
};

// ==== The pane comes and goes ====

/// Why the preview has only a sentence for a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotShown {
    /// Its bytes are not where the preview would read them.
    Synced(&'static str),
    /// Nothing here draws such a file.
    Kind(&'static str),
}

impl NotShown {
    /// The key of the sentence.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            NotShown::Synced(key) | NotShown::Kind(key) => key,
        }
    }

    /// The word for scripts.
    pub(crate) const fn word(self) -> &'static str {
        match self {
            NotShown::Synced(_) => "synced",
            NotShown::Kind(_) => "none",
        }
    }
}

/// Why the preview cannot show the file.
pub(crate) fn not_shown(s: &DriveState, entry: &Entry) -> Option<NotShown> {
    // A synced file in the cloud only, or one that a plain drive's listing shows from its sync index.
    let note = s.current_drive_id().and_then(|drive| {
        let state = s.sync_view.store.file_state(&drive, &entry.key)?;
        sync_view::preview_note(&state, sync_view::from_index(s, &drive, &entry.key))
    });
    note.map(NotShown::Synced).or_else(|| no_preview_reason(preview_kind(&entry.name)).filter(|_| !is_playable_audio(&entry.name)).map(NotShown::Kind))
}

/// The item that the pane is good for now: the one that is selected alone, if the pane has something to show of it.
pub(crate) fn wanted(s: &DriveState) -> Option<String> {
    let entry = s.single_selected().filter(|_| s.selection.len() == 1)?;
    let is_good = match s.settings.pane_shows {
        PaneShows::Preview => !entry.is_folder && not_shown(s, entry).is_none(),
        PaneShows::Details => true,
    };
    is_good.then(|| entry.key.clone())
}

/// Whether the preview's own content is fetched: the pane is there, or it comes in a moment.
pub(crate) fn loads(s: &DriveState) -> bool {
    s.settings.pane_shows == PaneShows::Preview
        && match s.settings.pane_when {
            PaneWhen::Auto => s.has_room_for_pane() && (s.pane.is_there() || wanted(s).is_some()),
            PaneWhen::Always => true,
            PaneWhen::Off => false,
        }
}

/// The switch of the View tab, and its key, for the preview or the details. What shows is turned off. What does not show comes: by itself
/// from now on when there is something for it, else to stay.
pub(crate) fn switch(s: &mut DriveState, what: PaneShows) {
    if s.preview_shown() && s.settings.pane_shows == what {
        s.settings.pane_when = PaneWhen::Off;
        return;
    }
    s.settings.pane_shows = what;
    let wanted = wanted(s);
    s.settings.pane_when = if wanted.is_some() && s.has_room_for_pane() { PaneWhen::Auto } else { PaneWhen::Always };
    s.pane.set(wanted.as_deref());
}

/// How long the pane waits after what the person does now, ms.
fn wait_now(info: &CallbackInfo, s: &DriveState) -> u64 {
    let by = if info.get_current_keyboard_state().current_virtual_keycode.is_some() {
        By::Keys
    } else {
        let edge = s.window_width - s.preview_px();
        let under_pane = info.get_cursor_relative_to_viewport().into_option().is_some_and(|at| at.x >= edge);
        By::Click(if under_pane { Under::Pane } else { Under::Files })
    };
    let double_click = u64::from(info.get_system_style().input.double_click_time_ms).clamp(200, 900);
    pane::wait_ms(s.view_layout(), s.phone, by, double_click)
}

/// The selection may have changed: the pane comes, goes or stays.
pub(crate) fn come_and_go(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.settings.pane_when != PaneWhen::Auto {
        return;
    }
    let wanted = wanted(s);
    if !s.pane.is_news(wanted.as_deref()) {
        return;
    }
    let wait = wait_now(info, s);
    match s.pane.wants(wanted.as_deref(), wait) {
        Step::Stays => {}
        Step::Changed => came_or_went(info, app, s),
        Step::Waits(number) => {
            let get_time = info.get_system_time_fn();
            info.add_timer(
                TimerId::unique(),
                Timer::create(RefAny::new(Wait { app: app.clone(), number }), on_waited, get_time)
                    .with_delay(Duration::System(SystemTimeDiff::from_millis(wait))),
            );
        }
    }
}

/// What a wait carries.
struct Wait {
    app: RefAny,
    number: u64,
}

/// A wait is over: the pane comes or goes, unless the selection changed again.
extern "C" fn on_waited(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mut info = info.callback_info;
    let Some((mut handle, number)) = data.downcast_ref::<Wait>().map(|wait| (wait.app.clone(), wait.number)) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let app = handle.clone();
    let Some(mut guard) = handle.downcast_mut::<DriveState>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let s = &mut *guard;
    let wanted = wanted(s);
    if s.settings.pane_when != PaneWhen::Auto || !s.pane.waited(number, wanted.as_deref()) {
        return TimerCallbackReturn::terminate_unchanged();
    }
    came_or_went(&mut info, &app, s);
    TimerCallbackReturn::terminate_and_refresh_dom()
}

/// The pane came, went or shows something else: the files have another width.
pub(crate) fn came_or_went(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if !s.quick_look {
        s.clear_preview();
    }
    s.view_width = 0.0;
    if s.phone {
        s.view_scroll.1 = 0.0;
    }
    // The icons may have flowed into other rows: the item stays in view.
    if let Some(key) = s.selection.focus().map(str::to_string) {
        ui_view::reveal_item(info, s, &key);
    }
    actions::load_preview(info, app, s);
    actions::print_panes(s);
}

/// Whether the handle stands at the edge: there is something to show, and no pane that shows it or is about to.
pub(crate) fn has_handle(s: &DriveState) -> bool {
    let is_away = match s.settings.pane_when {
        PaneWhen::Auto => !s.has_room_for_pane() || s.pane.is_put_away(),
        PaneWhen::Always => false,
        PaneWhen::Off => true,
    };
    is_away && wanted(s).is_some()
}

/// The files with the handle at their edge that brings the pane back.
pub(crate) fn with_handle(s: &DriveState, app: &RefAny, files: Dom) -> Dom {
    if !has_handle(s) {
        return files;
    }
    let (icon, place) = if s.phone {
        ("expand_less", "left: 50%; margin-left: -36px; bottom: 0px; width: 72px; height: 28px; border-radius: 14px 14px 0px 0px;")
    } else {
        ("chevron_left", "right: 0px; top: 50%; margin-top: -32px; width: 18px; height: 64px; border-radius: 9px 0px 0px 9px;")
    };
    let handle = Dom::create_div()
        .with_css(format!("position: absolute; z-index: 4; {place} {}", look::PANE_HANDLE))
        .with_child(Dom::create_icon(AzString::from(icon)).with_css("font-size: 18px;"))
        .with_callback(EventFilter::Hover(HoverEventFilter::Click), app.clone(), on_handle)
        .with_id(ids::PREVIEW_HANDLE)
        .with_accessibility_name(label("azdrive-preview-show"));
    Dom::create_div()
        .with_css("position: relative; display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; min-height: 0px;")
        .with_child(files)
        .with_child(handle)
}

extern "C" fn on_handle(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    with_state(&mut data, &mut info, |info, app, s| {
        let when = if s.has_room_for_pane() { PaneWhen::Auto } else { PaneWhen::Always };
        actions::set_pane_when(info, app, s, when);
    })
}

/// The cross of the pane.
extern "C" fn on_close(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| actions::set_pane_when(info, app, s, PaneWhen::Off))
}

// ==== The widget ====

/// The preview for the window now, there or away.
pub(crate) fn preview(s: &DriveState, app: &RefAny, dark: bool) -> Preview {
    let details = s.settings.pane_shows == PaneShows::Details;
    let pane = if details {
        ui_view::on_page(ui_panes::details_pane(s))
    } else {
        pane_dom(s, app, dark)
    };
    let mut preview = Preview::create(Dom::create_div(), pane)
        .with_title(label(if details {
            "azdrive-pane-details"
        } else {
            "azdrive-preview-title"
        }))
        .with_open(s.preview_shown())
        .with_size(if s.phone {
            s.settings.preview_height
        } else {
            s.settings.preview_width
        })
        .with_form(s.form)
        .with_surface(SidebarSurface::Theme)
        .with_header_end(drawer::close_button("azdrive-preview-close", app.clone(), on_close as ButtonOnClickCallbackType, s.phone).with_id(ids::PREVIEW_CLOSE))
        .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType);
    if !details {
        // What there is to say about the item: behind the (?), never in the pane.
        if let Some(info) = ui_panes::preview_info(s, app) {
            preview = preview.with_detail(PreviewDetail::create(label("azdrive-preview-details"), info));
        }
        if let Some(banner) = banner(s) {
            preview = preview.with_banner(banner_widget(&banner));
        }
    }
    preview
}

/// The pane's content: a plain DOM on a desktop, a virtual view of its own on a phone (so the item
/// at the list's top edge can change without a new window).
fn pane_dom(s: &DriveState, app: &RefAny, dark: bool) -> Dom {
    if !s.phone {
        return content(s, app, dark);
    }
    Dom::create_virtual_view(RefAny::new(PaneRef { app: app.clone(), dark }), pane_view)
        .with_id(ids::PREVIEW_VIEW)
        .with_css("flex-grow: 1; min-height: 0px; width: 100%;")
}

/// The preview as the window shows it: the item on its stage.
fn content(s: &DriveState, app: &RefAny, dark: bool) -> Dom {
    ui_view::on_page(ui_panes::preview_pane(s, app, dark))
}

/// What the phone's pane carries.
struct PaneRef {
    app: RefAny,
    dark: bool,
}

fn rect(w: f32, h: f32) -> LogicalRect {
    LogicalRect::create(LogicalPosition::create(0.0, 0.0), LogicalSize::create(w, h))
}

/// The phone's pane as a virtual view: the content, read from the state when the view draws.
extern "C" fn pane_view(mut data: RefAny, info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    let Some((app, dark)) = data.downcast_ref::<PaneRef>().map(|r| (r.app.clone(), r.dark)) else {
        return VirtualViewReturn::default();
    };
    let mut state = app.clone();
    let Some(s) = state.downcast_ref::<DriveState>() else {
        return VirtualViewReturn::default();
    };
    let size = info.bounds.get_logical_size();
    let (w, h) = (size.width.max(1.0), size.height.max(1.0));
    // The view's document is the box it draws in, as the folder's lines are: the stage fills it.
    let root = Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; width: {w}px; height: {h}px;"
        ))
        .with_child(content(&s, &app, dark));
    VirtualViewReturn::with_dom(root, rect(w, h), rect(w, h))
}

/// Draws the phone's pane again in place (its virtual view reads the state when it draws), without
/// a new window DOM. `false` when there is no such pane (a desktop, the pane closed).
pub(crate) fn redraw_pane(info: &mut CallbackInfo) -> bool {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, ids::PREVIEW_VIEW);
    let Some(raw) = node.into_raw().checked_sub(1) else {
        return false;
    };
    info.trigger_virtual_view_rerender(dom, NodeId { inner: raw });
    true
}

// ==== The item at the top edge ====

/// The key of the item at the top edge of the folder view now, from where it last scrolled to;
/// `None` for no item.
#[must_use]
pub(crate) fn top_key(s: &DriveState) -> Option<String> {
    let first = ui_view::items_in_view(s).start;
    ui_view::shown_order(s).get(first).map(|e| e.key.clone())
}

/// The folder view scrolled to `offset` (`settled`: the scroll ended). On a phone the selection and
/// the preview follow the row at its top edge (`follow`): the row is selected at once, the pane and
/// the rows draw it again in place - only they, not the window - and, once the scroll has settled,
/// the item's own picture or text is asked for, so a long scroll reads no file it passed.
pub(crate) fn follow_scroll(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    offset: f32,
    settled: bool,
) {
    if !s.follows_scroll() || ui_view::uses_icon_grid(s) {
        return;
    }
    let top = top_key(s);
    let selected = s.selection.keys();
    let selected: Vec<&str> = selected.iter().map(String::as_str).collect();
    let step = s.follow.scrolled(offset, top.as_deref(), &selected);
    if let follow::Step::Select(key) = step {
        s.selection.click(&key);
        let wanted = wanted(s);
        s.pane.moves_to(&key, wanted.as_deref());
        s.type_ahead.clear();
        s.print_selection();
        println!("AZDRIVE_FOLLOW {key} {offset:.0}");
        redraw_pane(info);
        ui_view::redraw_rows(info);
    }
    if follow::load_due(settled) {
        actions::load_preview(info, app, s);
    }
}

/// A scroll of the folder view began (or goes on): while the list moves - a flick or a wheel notch
/// glides on after the last input and reports nothing of its own - a timer reads where it is every
/// [`follow::WATCH_MS`] ms and lets the selection and the preview follow its top edge; it ends itself
/// when the list has rested. One timer at a time.
pub(crate) fn start_watch(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if !s.follows_scroll() || ui_view::uses_icon_grid(s) {
        return;
    }
    if !s.follow.start_watch(s.view_scroll.0) {
        return;
    }
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_watch, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(follow::WATCH_MS))),
    );
}

/// Where the folder view is scrolled to now, if it is there.
fn scroll_offset(info: &CallbackInfo) -> Option<f32> {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, ids::FOLDER_ROWS);
    let raw = node.into_raw().checked_sub(1)?;
    info.get_scroll_offset_for_node(dom, NodeId { inner: raw })
        .into_option()
        .map(|p| p.y)
}

/// A read of the watch: the selection and the preview follow the row at the top edge while the list
/// moves; the read that finds it rested is the settled one (the preview's own content is asked for)
/// and the timer ends.
extern "C" fn on_watch(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mut callback_info = info.callback_info;
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<DriveState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let s = &mut *guard;
    if !s.follow.is_watching() {
        return TimerCallbackReturn::terminate_unchanged();
    }
    let Some(offset) = scroll_offset(&callback_info) else {
        s.follow.end_watch();
        return TimerCallbackReturn::terminate_unchanged();
    };
    match s.follow.watch(offset) {
        follow::Watch::Moving => {
            s.view_scroll.0 = offset;
            follow_scroll(&mut callback_info, &app, s, offset, false);
            TimerCallbackReturn::continue_unchanged()
        }
        follow::Watch::Resting => TimerCallbackReturn::continue_unchanged(),
        follow::Watch::Settled => {
            s.view_scroll.0 = offset;
            follow_scroll(&mut callback_info, &app, s, offset, true);
            TimerCallbackReturn::terminate_unchanged()
        }
    }
}

// ==== What the pane's size does ====

/// The size the user dragged the pane to, kept for its dock: the width at the right, the height at
/// the foot.
pub(crate) fn keep_size(settings: &mut Settings, bottom: bool, size: f32) {
    let size = clamped_preview_size(size);
    if bottom {
        settings.preview_height = size;
    } else {
        settings.preview_width = size;
    }
}

/// A sheet that is let go lower than this was swiped away, px: the widget's lowest open height is 212.
const SWIPED_AWAY_PX: f32 = 110.0;

/// Whether the sheet of a phone was swiped away, and not only made smaller.
#[must_use]
pub(crate) fn is_swiped_away(when: PaneWhen, bottom: bool, size: f32) -> bool {
    match when {
        PaneWhen::Auto => bottom && size <= SWIPED_AWAY_PX,
        PaneWhen::Always | PaneWhen::Off => false,
    }
}

/// The pane is dragged (its size now), or let go (where it stays), or its foot row "Collapse" is clicked, which is its cross once more.
extern "C" fn on_preview(mut data: RefAny, mut info: CallbackInfo, event: PreviewEvent) -> Update {
    let bottom = event.dock == PreviewDock::Bottom;
    match event.kind {
        PreviewEventKind::Collapsed => on_close(data, info),
        PreviewEventKind::Resized => {
            if let Some(mut s) = data.downcast_mut::<DriveState>() {
                let before = s.settings.preview_height;
                s.pane.dragged(before);
                keep_size(&mut s.settings, bottom, event.size);
            }
            Update::DoNothing
        }
        PreviewEventKind::Settled => with_state(&mut data, &mut info, |info, app, s| {
            let before = s.pane.drag_ended();
            if is_swiped_away(s.settings.pane_when, bottom, event.size) {
                if let Some(height) = before {
                    s.settings.preview_height = height;
                }
                s.pane.put_away();
                came_or_went(info, app, s);
                return;
            }
            keep_size(&mut s.settings, bottom, event.size);
            save_settings(info, app, s);
        }),
    }
}

// ==== What needs saying ====

/// How urgent a banner is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// A plain remark (only the start of the file is shown).
    Info,
    /// It waits for the user (a sync conflict).
    Warning,
    /// It failed (a transfer).
    Danger,
}

/// What a banner at the pane's top says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Banner {
    /// A Material icon's name.
    pub icon: &'static str,
    /// The words in one line: a key of the resources.
    pub text: &'static str,
    pub tone: Tone,
    /// The rest, behind the banner's own (?): what went wrong, how much of the file is shown.
    pub detail: Option<String>,
}

/// The banner of an item whose sync is in `state`: a conflict waits for an answer, a failed transfer
/// says why; every other state is the item's own business and has none.
#[must_use]
pub(crate) fn banner_of(state: &FileState) -> Option<Banner> {
    match state {
        FileState::Conflict => Some(Banner {
            icon: "warning",
            text: "azdrive-sync-state-conflict",
            tone: Tone::Warning,
            detail: None,
        }),
        FileState::Error(why) => Some(Banner {
            icon: "error",
            text: "azdrive-sync-state-error-short",
            tone: Tone::Danger,
            detail: Some(why.clone()),
        }),
        _ => None,
    }
}

/// The banner of a text file whose preview shows only its start (`size` bytes in all): the pane holds
/// the text and nothing else, so the line over it says so.
#[must_use]
pub(crate) fn cut_banner(size: Option<u64>) -> Banner {
    Banner {
        icon: "content_cut",
        text: "azdrive-preview-cut-banner",
        tone: Tone::Info,
        detail: size.map(|bytes| {
            azul_appkit::l10n::t_args(
                "azdrive-preview-cut-detail",
                &[("size", azul_appkit::l10n::Arg::from(crate::browse::format_size(Some(bytes))))],
            )
        }),
    }
}

/// The banner of the item the preview shows now: its sync's trouble first, else that only the start of
/// its text is shown.
pub(crate) fn banner(s: &DriveState) -> Option<Banner> {
    let entry = s.preview_subject()?;
    if let Some(banner) = sync_view::entry_state(s, entry).and_then(|state| banner_of(&state)) {
        return Some(banner);
    }
    let cut = matches!(
        &s.preview,
        Some(PreviewState {
            key,
            content: Some(PreviewContent::Text { cut: true, .. }),
        }) if *key == entry.key
    );
    cut.then(|| cut_banner(entry.size))
}

/// The widget's banner of `banner`: its words, its tone, the rest behind its own (?).
fn banner_widget(banner: &Banner) -> PreviewBanner {
    let tone = match banner.tone {
        Tone::Info => PreviewBannerTone::Info,
        Tone::Warning => PreviewBannerTone::Warning,
        Tone::Danger => PreviewBannerTone::Danger,
    };
    let mut widget = PreviewBanner::create(label(banner.text), tone).with_icon(AzString::from(banner.icon));
    if let Some(detail) = &banner.detail {
        widget = widget.with_details(
            Dom::create_div()
                .with_css("padding: 10px 12px; font-size: 12px; max-width: 320px;")
                .with_child(Dom::create_span_with_text(AzString::from(detail.as_str()))),
        );
    }
    widget
}

#[cfg(test)]
#[path = "ui_preview_test.rs"]
mod ui_preview_test;
