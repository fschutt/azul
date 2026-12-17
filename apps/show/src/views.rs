//! The editor's views: the slide canvas under the selection adorner, the column (or grid) of
//! slide thumbnails beside it, the slide sorter, the outline and the notes page, the notes field,
//! the status bar - and the callbacks of their widgets.

use std::collections::HashMap;

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, NumberInputOnValueChangeCallbackType, RefAny,
        SelectionAdornerOnEventCallbackType, StatusBarOnViewSelectCallbackType, TextAreaOnFocusLostCallbackType,
        TextAreaOnTextInputCallbackType, TextInputOnFocusLostCallbackType, ThumbnailStripOnEventCallbackType, Update,
    },
    css::{EventFilter, FocusEventFilter},
    dom::{Dom, DomId, VirtualKeyCode},
    image::ImageRef,
    menu::{Menu, MenuItem, MenuItemIcon, MenuItemState, StringMenuItem},
    option::OptionMenuItemIcon,
    str::String as AzString,
    svg::{CssPath, CssPathSelector},
    widgets::{
        AdornerFrame, AdornerItem, Button, ButtonType, NumberInput, NumberInputState, OnTextInputReturn, RichTextEditorState,
        SelectionAdorner, SelectionAdornerEvent, SelectionAdornerEventKind, SliderState, StatusBar, StatusBarSegment,
        StatusBarView, StatusBarViewSwitcher, StatusBarZoom, TextArea, TextAreaState, TextInputState,
        TextInputValid, ThumbnailItem, ThumbnailStrip, ThumbnailStripEvent, ThumbnailStripEventKind,
        ThumbnailStripLayout,
    },
};

use azul_appkit::{
    edit_line::EditLine,
    l10n::{t, t_args, Arg},
};

use crate::{
    app::{command, AppState, Command, OpenDeck, Play, TransitionFrom, View, NEW_SLIDE_LAYOUT},
    commands::{self, on_command},
    editor::Editor,
    limits,
    model::{Deck, ElementKind, Frame, PlaceholderRole, Slide, TextBody},
    pane,
    render::{self, RenderOptions},
    s,
};

// ==== The slide rail and the sorter ====

/// A slide's preview, `width` px wide.
fn preview(deck: &Deck, slide: &Slide, width: f32, media: &HashMap<String, ImageRef>) -> Dom {
    let scale = width / deck.size.width();
    render::slide_dom(deck, slide, &RenderOptions::still(scale, media))
}

/// The thumbnails of the deck's slides, `width` px wide each: a column beside the slide on a
/// desktop, a grid under it on a phone and in the slide sorter.
#[must_use]
pub fn strip(app: &RefAny, d: &OpenDeck, layout: ThumbnailStripLayout, width: f32) -> Dom {
    let ed = &d.editor;
    let height = width * ed.deck.size.height() / ed.deck.size.width();
    let mut items = Vec::with_capacity(ed.deck.slides.len());
    for (i, slide) in ed.deck.slides.iter().enumerate() {
        let title = slide.title();
        let name = if title.is_empty() {
            t_args("azshow-slide-n", &[("n", Arg::from((i + 1).to_string()))])
        } else {
            t_args("azshow-slide-n-title", &[("n", Arg::from((i + 1).to_string())), ("title", Arg::from(&title))])
        };
        let badge = if !slide.build_steps().is_empty() {
            "auto_awesome"
        } else if slide.transition.kind != crate::model::TransitionKind::None {
            "animation"
        } else {
            ""
        };
        let mut item = ThumbnailItem::create(preview(&ed.deck, slide, width, &d.media), s(&format!("{}", i + 1)), s(&name))
            .with_selected(ed.rail.contains(i as u64))
            .with_hidden(slide.hidden)
            .with_badge(s(badge));
        if let Some(section) = &slide.section {
            item = item
                .with_section(s(section))
                .with_section_collapsed(ed.folded.contains(&slide.id));
        }
        items.push(item);
    }
    ThumbnailStrip::create(items)
        .with_layout(layout)
        .with_active(ed.current)
        .with_thumb_size(width, height)
        .with_accessibility_name(s("azshow-slides"))
        .with_rename_sections(true)
        .with_on_event(app.clone(), on_strip_event as ThumbnailStripOnEventCallbackType)
        .dom()
}

/// The widest a slide of the organizing view is, px: wide enough to read, narrow enough that one column stays a column on a wide screen.
pub const SORTER_MAX_SLIDE_PX: f32 = 480.0;
/// The narrowest, px.
pub const SORTER_MIN_SLIDE_PX: f32 = 160.0;

/// How wide a slide of the organizing view is in a view `room_width` px wide: the room less the padding, the number column and the
/// indent of a section, between the two limits above.
#[must_use]
pub fn sorter_slide_width(room_width: f32) -> f32 {
    (room_width - 16.0 - 24.0 - 16.0 - 16.0 - 8.0).clamp(SORTER_MIN_SLIDE_PX, SORTER_MAX_SLIDE_PX)
}

/// The organizing view (the slide sorter): the slides in ONE endless column that scrolls, a section as a header with a fold control and
/// a pen, its slides indented under it, and a plus at the end of the column that adds a slide.
#[must_use]
pub fn sorter(app: &RefAny, st: &AppState, d: &OpenDeck, room_width: f32) -> Dom {
    let width = sorter_slide_width(room_width);
    let mut add = Button::with_type(s(""), ButtonType::Link)
        .with_icon(s("add"))
        .with_on_click(command(app, Command::NewSlide(NEW_SLIDE_LAYOUT)), on_command as ButtonOnClickCallbackType);
    if let Some(reason) = crate::ui_location::new_slide_reason(st) {
        add = add.with_disabled(s(reason));
    }
    Dom::create_div()
        .with_id(crate::ids::SORTER)
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; min-height: 0px; overflow-y: auto; \
             overflow-x: hidden; padding: 8px 8px 24px 8px;",
        )
        .with_child(strip(app, d, ThumbnailStripLayout::Column, width).with_css("flex-grow: 0; flex-shrink: 0; overflow-y: visible;"))
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; justify-content: center; flex-shrink: 0; padding: 8px 0px;")
                .with_child(add.dom().with_id(crate::ids::SORTER_ADD).with_accessibility_name(s("azshow-new-slide"))),
        )
}

/// The rail's and the sorter's events.
pub extern "C" fn on_strip_event(mut data: RefAny, mut info: CallbackInfo, event: ThumbnailStripEvent) -> Update {
    // the handle the menu's entries run their commands through
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    // the first slides of a file that is still opening are read-only: a slide can be chosen, not moved or deleted (`crate::opening`)
    if st.is_frozen() && matches!(event.kind, ThumbnailStripEventKind::Move | ThumbnailStripEventKind::Delete) {
        return Update::DoNothing;
    }
    commands::sync_editing(st, &mut info);
    let sorter = st.view == View::Sorter;
    let frozen = st.is_frozen();
    let Some(ed) = st.open.get_mut(st.active).map(|d| &mut d.editor) else {
        return Update::DoNothing;
    };
    match event.kind {
        ThumbnailStripEventKind::Select => {
            ed.rail_select(event.index, event.shift, event.ctrl);
            println!("AZSHOW_SLIDE {}", ed.current + 1);
        }
        ThumbnailStripEventKind::Activate => {
            ed.go_to(event.index);
            if sorter {
                st.view = View::Normal;
                println!("AZSHOW_VIEW {}", View::Normal.label());
            }
            println!("AZSHOW_SLIDE {}", ed.current + 1);
        }
        ThumbnailStripEventKind::Move => {
            ed.move_slides(event.index, event.target);
            let order: Vec<String> = ed.deck.slides.iter().map(|sl| sl.id.to_string()).collect();
            println!("AZSHOW_ORDER {}", order.join(","));
        }
        ThumbnailStripEventKind::Delete => ed.delete_slides(),
        ThumbnailStripEventKind::SectionToggled => ed.toggle_fold(event.index),
        // the pen of a header: its title is typed in the row over the slides
        ThumbnailStripEventKind::SectionRename => {
            if let Some(slide) = ed.deck.slides.get(event.index) {
                st.renaming_section = Some((slide.id, slide.section.clone().unwrap_or_default()));
            }
        }
        ThumbnailStripEventKind::SelectAll => ed.rail_select_all(),
        // The rail of the slides is not windowed, so no scroll of it is ever sent.
        ThumbnailStripEventKind::Scroll => return Update::DoNothing,
        // A slide outside the selection is chosen first, as a click chooses it, and the menu of the selection opens.
        ThumbnailStripEventKind::ContextMenu => {
            if !ed.rail.contains(event.index as u64) {
                ed.rail_select(event.index, false, false);
            }
            info.open_menu(slide_menu(&app, &slide_menu_entries(ed, frozen)));
        }
    }
    Update::RefreshDom
}

/// One entry of the slide menu: the key of its label, what it runs and how it stands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SlideMenuEntry {
    pub label: &'static str,
    pub command: Command,
    /// The command cannot run now: the entry is greyed.
    pub greyed: bool,
    /// A check mark, on or off; `None` for an entry that is no switch.
    pub checked: Option<bool>,
    /// A line between this entry and the one before it.
    pub rule: bool,
}

/// The entries of the menu of the slides the rail has selected (a right click, a press and hold, the Menu key or Shift+F10 on a
/// slide): the commands of the Home tab's Slides group that act on slides, in the order PowerPoint's thumbnail menu has them. A deck that
/// is still opening can be read and not changed (`crate::opening`); a deck with the most slides it can hold cannot get another one.
#[must_use]
pub(crate) fn slide_menu_entries(ed: &Editor, frozen: bool) -> Vec<SlideMenuEntry> {
    let slides = ed.deck.slides.len();
    let picked = ed.selected_slides().len().max(1);
    let entry = |label, command, greyed, checked, rule| SlideMenuEntry { label, command, greyed, checked, rule };
    vec![
        entry("azshow-new-slide", Command::NewSlide(NEW_SLIDE_LAYOUT), frozen || !limits::can_add_slides(slides, 1), None, false),
        entry("azshow-slide-duplicate", Command::DuplicateSlides, frozen || !limits::can_add_slides(slides, picked), None, false),
        entry("azshow-slide-delete", Command::DeleteSlides, frozen || slides <= 1, None, false),
        entry("azshow-slide-add-section", Command::AddSection, frozen, None, true),
        entry("azshow-slide-reset", Command::ResetSlide, frozen, None, false),
        entry("azshow-hide-slide", Command::ToggleHidden, frozen, Some(ed.slide().hidden), false),
    ]
}

/// `entries` as a menu: each runs its command as the ribbon's button does.
fn slide_menu(app: &RefAny, entries: &[SlideMenuEntry]) -> Menu {
    let mut items = Vec::with_capacity(entries.len() + 1);
    for e in entries {
        if e.rule {
            items.push(MenuItem::Separator);
        }
        let mut item = StringMenuItem::create(s(e.label)).with_callback(command(app, e.command.clone()), on_command);
        if e.greyed {
            item.menu_item_state = MenuItemState::Greyed;
        }
        if let Some(on) = e.checked {
            item.icon = OptionMenuItemIcon::Some(MenuItemIcon::Checkbox(on));
        }
        items.push(MenuItem::String(item));
    }
    Menu::create(items)
}

// ==== The canvas ====

/// The slide's shadow on the canvas: flat's black one on its grey ground; under flora a leaf's
/// (flora.css `--fl-shadow-2`'s first layer, deepened to carry a slide), warm by day, black at
/// night, on the desk.
const SLIDE_SHADOW: &str = "box-shadow: 0px 2px 8px rgba(0, 0, 0, 0.45); flex-shrink: 0; \
                            @theme(flora) { box-shadow: 0px 2px 8px rgba(48, 45, 38, 0.3); \
                            @media (prefers-color-scheme: dark) { box-shadow: 0px 2px 8px \
                            rgba(0, 0, 0, 0.55); } }";

/// The canvas's box: the slide centred in a scroll box that takes the room the main view leaves it.
const CANVAS_BASE: &str = "display: flex; flex-direction: column; align-items: center; justify-content: center; \
                           flex-grow: 1; min-height: 0px; min-width: 0px; overflow: auto;";

/// The canvas's ground: the desk the slide lies on.
const CANVAS_GROUND: &str = "background: #8f8f8f; @theme(flora) { background: system:under-page-background; }";

/// The slide under the selection adorner at `scale`, centred in a scroll box.
#[must_use]
pub fn canvas(app: &RefAny, st: &AppState, d: &OpenDeck, scale: f32, phone: bool) -> Dom {
    let ed = &d.editor;
    let deck = &ed.deck;
    let slide = ed.slide();
    let opts = RenderOptions {
        scale,
        editing: ed.editing,
        text: ed.text.as_ref(),
        prompts: true,
        step: None,
        playing: None,
        media: &d.media,
        // the first slides of a file that is still opening are read-only (`crate::opening`): nothing on them takes typing or a drag
        hooks: if d.is_loading() { None } else { Some(app) },
        element_ids: false,
    };
    let content = match st.preview.as_ref().filter(|p| p.slide == ed.current) {
        Some(play) => preview_dom(deck, slide, play, &opts),
        None => render::slide_dom(deck, slide, &opts),
    }
    .with_id(crate::ids::SLIDE);
    let items: Vec<AdornerItem> = slide
        .elements
        .iter()
        .map(|e| AdornerItem {
            frame: AdornerFrame {
                x: e.frame.x,
                y: e.frame.y,
                width: e.frame.w,
                height: e.frame.h,
                rotation: e.frame.rotation,
            },
            selected: ed.selection.contains(e.id),
        })
        .collect();
    let mut adorner = SelectionAdorner::create(content, deck.size.width(), deck.size.height())
        .with_scale(scale)
        .with_items(items)
        .with_guides(st.guides.clone())
        .with_nudge(1.0)
        .with_accessibility_name(s(&t_args(
            "azshow-slide-of",
            &[("n", Arg::from((ed.current + 1).to_string())), ("count", Arg::from(deck.slides.len().to_string()))],
        )));
    if !d.is_loading() {
        adorner = adorner.with_on_event(app.clone(), on_adorner_event as SelectionAdornerOnEventCallbackType);
    }
    if let Some(m) = st.marquee {
        adorner = adorner.with_marquee(m);
    }
    if let Some(i) = ed.editing.and_then(|id| slide.index_of(id)) {
        adorner = adorner.with_editing(i);
    }
    let margin = if phone { pane::PHONE_CANVAS_MARGIN } else { pane::CANVAS_MARGIN };
    Dom::create_div()
        .with_id(crate::ids::CANVAS)
        .with_css(format!("{CANVAS_BASE} padding: {margin}px; {CANVAS_GROUND}"))
        .with_child(
            Dom::create_div()
                .with_css(SLIDE_SHADOW)
                .with_child(adorner.dom()),
        )
}

/// The canvas while a preview plays (`AppState::preview`): the slide's
/// transition from the slide before it, or one click of its builds, at the
/// preview's progress - drawn as the show draws it, with nothing in editing.
fn preview_dom(deck: &Deck, slide: &Slide, play: &Play, opts: &RenderOptions<'_>) -> Dom {
    play.count_frame();
    let p = play.progress();
    let shown = RenderOptions {
        editing: None,
        text: None,
        prompts: false,
        hooks: None,
        element_ids: true,
        ..*opts
    };
    match play.transition {
        Some(from) => {
            // The slide before with all its builds played.
            let from = match from {
                TransitionFrom::Slide(i) => {
                    deck.slides.get(i).map(|s| (s, s.build_steps().len()))
                }
                TransitionFrom::Black => None,
            };
            let to = RenderOptions {
                step: Some(0),
                ..shown
            };
            let (w, h) = (deck.size.width() * opts.scale, deck.size.height() * opts.scale);
            let layers = render::transition_layers(deck, from, slide, slide.transition.kind, p, &to);
            render::stage(w, h, layers)
        }
        None => {
            // The slide as the show has it after this click, the click playing.
            let step = play
                .ids
                .first()
                .and_then(|id| slide.build_step_of(*id))
                .map_or(0, |s| s + 1);
            let build = RenderOptions {
                step: Some(step),
                playing: Some((play.ids.as_slice(), p)),
                ..shown
            };
            render::slide_dom(deck, slide, &build)
        }
    }
}

fn frame_of(f: &AdornerFrame) -> Frame {
    Frame {
        x: f.x,
        y: f.y,
        w: f.width,
        h: f.height,
        rotation: f.rotation,
    }
}

/// The canvas's events: select, move / resize / rotate, marquee, edit, nudge.
pub extern "C" fn on_adorner_event(mut data: RefAny, mut info: CallbackInfo, event: SelectionAdornerEvent) -> Update {
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let indices: Vec<usize> = event.indices.as_ref().iter().map(|&i| i as usize).collect();
    let frames: Vec<Frame> = event.frames.as_ref().iter().map(frame_of).collect();
    let leaves_text = matches!(
        event.kind,
        SelectionAdornerEventKind::Select | SelectionAdornerEventKind::Clear | SelectionAdornerEventKind::Escape
    );
    if leaves_text {
        commands::sync_editing(st, &mut info);
    }
    let Some(ed) = st.open.get_mut(st.active).map(|d| &mut d.editor) else {
        return Update::DoNothing;
    };
    match event.kind {
        SelectionAdornerEventKind::Select => {
            if let Some(&i) = indices.first() {
                ed.select_element(i, event.shift, event.ctrl);
            }
        }
        SelectionAdornerEventKind::Clear => ed.clear_selection(),
        SelectionAdornerEventKind::Transform => {
            ed.transform(&indices, &frames, false);
            st.guides = event.guides.as_ref().to_vec();
        }
        SelectionAdornerEventKind::Commit | SelectionAdornerEventKind::Nudge => {
            ed.transform(&indices, &frames, true);
            st.guides.clear();
            if let (Some(&i), Some(f)) = (indices.first(), frames.first()) {
                if let Some(e) = ed.slide().elements.get(i) {
                    println!(
                        "AZSHOW_FRAME {} {:.0} {:.0} {:.0} {:.0} {:.0}",
                        e.id, f.x, f.y, f.w, f.h, f.rotation
                    );
                }
            }
        }
        SelectionAdornerEventKind::Marquee => st.marquee = event.frames.as_ref().first().copied(),
        SelectionAdornerEventKind::MarqueeEnd => {
            st.marquee = None;
            ed.select_indices(&indices);
        }
        SelectionAdornerEventKind::Activate => {
            if let Some(&i) = indices.first() {
                if ed.activate(i) {
                    // The text's editing host, or a table's first cell.
                    st.focus_text = ed.editing.map(|id| match ed.slide().element(id).map(|e| &e.kind) {
                        Some(ElementKind::Table { .. }) => crate::text::cell_id(id, 0, 0),
                        _ => crate::text::host_id(id),
                    });
                    crate::focus_text_soon(&mut info, &handle);
                }
            }
        }
        SelectionAdornerEventKind::Delete => ed.delete_selection(),
        SelectionAdornerEventKind::Escape => {
            if ed.editing.is_some() {
                ed.stop_editing();
            } else {
                ed.clear_selection();
            }
        }
    }
    Update::RefreshDom
}

/// The shared editor reports an edit of the text being edited (typing,
/// Enter / Backspace across paragraphs, a format, its undo): the body takes
/// the editor's document, the editor's state is kept for the next frame (no
/// rebuild: the editor shows it).
pub extern "C" fn on_text_change(mut data: RefAny, _info: CallbackInfo, state: RichTextEditorState) -> Update {
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let Some(ed) = guard.editor_mut() else {
        return Update::DoNothing;
    };
    if let Some(body) = ed.edited_body_mut() {
        if crate::text::set_from_rich(body, &state.doc) {
            ed.dirty = true;
        }
    }
    ed.text = Some(state);
    Update::DoNothing
}

// ==== A table edited in place ====

/// A cell's payload: the app and which cell it is.
struct CellRef {
    app: RefAny,
    element: u64,
    row: usize,
    col: usize,
}

/// `td`, cell `row`, `col` of table `element`, as an editing host of its
/// own: typing is folded into the cell, Enter stays in it, Tab / Shift+Tab
/// go to the next / previous cell (Tab in the last cell adds a row).
#[must_use]
pub fn editable_cell(td: Dom, app: &RefAny, element: u64, row: usize, col: usize) -> Dom {
    let data = RefAny::new(CellRef {
        app: app.clone(),
        element,
        row,
        col,
    });
    td.with_id(AzString::from(crate::text::cell_id(element, row, col)))
        .with_contenteditable(true)
        .with_css("cursor: text; min-width: 24px;")
        .with_callback(EventFilter::Focus(FocusEventFilter::TextChanged), data.clone(), on_cell_text)
        .with_callback(EventFilter::Focus(FocusEventFilter::VirtualKeyDown), data, on_cell_key)
}

fn cell_of(data: &mut RefAny) -> Option<(RefAny, u64, usize, usize)> {
    let c = data.downcast_ref::<CellRef>()?;
    Some((c.app.clone(), c.element, c.row, c.col))
}

/// Typing in a cell: its text (the engine's edit of the cell's text node)
/// becomes the cell's.
extern "C" fn on_cell_text(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, element, row, col)) = cell_of(&mut data) else {
        return Update::DoNothing;
    };
    let cell = info.get_hit_node();
    let edits = info.get_unsynced_text_edits();
    let mut text = None;
    let mut max_revision = 0u64;
    for edit in edits.as_ref() {
        max_revision = max_revision.max(edit.revision);
        if info.get_node_child_index_path(cell, edit.node).into_option().is_some() {
            text = Some(edit.text.as_str().to_string());
        }
    }
    if max_revision > 0 {
        info.mark_text_revision_synced(max_revision);
    }
    let Some(text) = text else {
        return Update::DoNothing;
    };
    if let Some(mut st) = app.downcast_mut::<AppState>() {
        // read-only while the file opens (`crate::opening`): the field is built again from the deck
        if st.is_frozen() {
            return Update::RefreshDom;
        }
        if let Some(ed) = st.editor_mut() {
            if ed.set_cell(element, row, col, &text) {
                println!("AZSHOW_CELL {element} {row} {col}");
            }
        }
    }
    Update::DoNothing
}

/// Enter stays in the cell; Tab / Shift+Tab move between the cells.
extern "C" fn on_cell_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, element, row, col)) = cell_of(&mut data) else {
        return Update::DoNothing;
    };
    let keyboard = info.get_current_keyboard_state();
    let Some(key) = keyboard.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let shift = info.get_key_modifiers().shift;
    match key {
        VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter => {
            info.prevent_default();
            Update::DoNothing
        }
        VirtualKeyCode::Tab => {
            info.prevent_default();
            let back = shift;
            let mut added = false;
            let target = {
                let Some(mut st) = app.downcast_mut::<AppState>() else {
                    return Update::DoNothing;
                };
                let Some(ed) = st.editor_mut() else {
                    return Update::DoNothing;
                };
                let shape = match ed.slide().element(element).map(|e| &e.kind) {
                    Some(ElementKind::Table { rows, .. }) => {
                        rows.iter().map(Vec::len).collect::<Vec<usize>>()
                    }
                    _ => return Update::DoNothing,
                };
                match next_cell(&shape, row, col, back) {
                    Some(at) => Some(at),
                    None if !back => {
                        // Tab in the last cell: a new row, its first cell.
                        added = true;
                        ed.add_table_row(element).map(|r| (r, 0))
                    }
                    None => None,
                }
            };
            let Some((r, c)) = target else {
                return Update::DoNothing;
            };
            let id = crate::text::cell_id(element, r, c);
            if added {
                // The new row is there after the rebuild: focus it then.
                if let Some(mut st) = app.downcast_mut::<AppState>() {
                    st.focus_text = Some(id);
                }
                crate::focus_text_soon(&mut info, &app);
                return Update::RefreshDom;
            }
            info.set_focus_to_path(
                DomId { inner: 0 },
                CssPath {
                    selectors: vec![CssPathSelector::Id(AzString::from(id))].into(),
                },
            );
            Update::DoNothing
        }
        _ => Update::DoNothing,
    }
}

/// The cell after (`back`: before) `row`, `col` in a table whose rows have
/// `shape[r]` cells, row by row; `None` past either end.
#[must_use]
pub fn next_cell(shape: &[usize], row: usize, col: usize, back: bool) -> Option<(usize, usize)> {
    if back {
        if col > 0 {
            return Some((row, col - 1));
        }
        (0..row).rev().find(|r| shape[*r] > 0).map(|r| (r, shape[r] - 1))
    } else {
        if col + 1 < shape.get(row).copied().unwrap_or(0) {
            return Some((row, col + 1));
        }
        (row + 1..shape.len()).find(|r| shape[*r] > 0).map(|r| (r, 0))
    }
}

// ==== Notes ====

/// The box of the notes field: no border and no background (the card under it is the surface), as tall as four lines to start with, and
/// Calmet UI Italic, the face of a hint ([`azul_appkit::typeface::HINT_TEXT_CSS`]).
#[must_use]
pub fn notes_box_css() -> String {
    format!(
        "position: relative; cursor: text; box-sizing: border-box; flex-grow: 1; height: 96px; min-height: 96px; padding: 4px 2px; \
         border: none; background: transparent; overflow-x: hidden; overflow-y: auto; text-align: left; white-space: pre-wrap; \
         font-size: 15px; color: system:text; {}",
        azul_appkit::typeface::HINT_TEXT_CSS
    )
}

/// The text of the notes field: the same face as its box, wrapping long lines.
#[must_use]
pub fn notes_line_css() -> String {
    format!(
        "display: block; flex-grow: 0; position: relative; font-size: 15px; color: system:text; white-space: pre-wrap; {}",
        azul_appkit::typeface::HINT_TEXT_CSS
    )
}

/// The ink of the hint of an empty notes field.
pub const NOTES_HINT_CSS: &str = "color: system:secondary-text;";

/// The field of the shown slide's speaker notes: in the pane, and on the notes page. Its hint says what the field is for ("Speaker
/// notes") and goes when the first letter is typed; hint and notes are Calmet UI Italic.
#[must_use]
pub fn notes_field(app: &RefAny, notes: &str) -> Dom {
    TextArea::create()
        .with_text(s(notes))
        .with_placeholder(s("azshow-notes-prompt"))
        .with_container_style(azul_appkit::edit_line::bare_style(&notes_box_css()))
        .with_label_style(azul_appkit::edit_line::bare_style_with_hint(&notes_line_css(), NOTES_HINT_CSS))
        .with_accessibility_name(s("azshow-notes"))
        .with_on_text_input(app.clone(), on_notes_input as TextAreaOnTextInputCallbackType)
        .with_on_focus_lost(app.clone(), on_notes_done as TextAreaOnFocusLostCallbackType)
        .dom()
        .with_id(crate::ids::NOTES)
}

/// Typing in the notes: the slide's notes follow; a text over the cap is not taken (the field
/// keeps what it had) and the status bar says why.
extern "C" fn on_notes_input(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let text = state.get_text().to_string();
    let mut too_long = limits::over(&text, limits::MAX_NOTES_CHARS).is_some();
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        if st.is_frozen() {
            // read-only while the file opens (`crate::opening`): the field keeps what it had
            st.message = t("azshow-read-only-opening");
            too_long = true;
        } else if too_long {
            st.message = t_args("azshow-notes-too-long", &[("count", Arg::from(limits::MAX_NOTES_CHARS))]);
        } else if let Some(ed) = st.editor_mut() {
            ed.set_notes(&text);
        }
    }
    OnTextInputReturn {
        update: if too_long { Update::RefreshDom } else { Update::DoNothing },
        valid: if too_long { TextInputValid::No } else { TextInputValid::Yes },
    }
}

extern "C" fn on_notes_done(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> Update {
    let typed = state.get_text().to_string();
    let text = limits::over(&typed, limits::MAX_NOTES_CHARS).unwrap_or(typed.as_str());
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        if st.is_frozen() {
            return Update::RefreshDom;
        }
        if let Some(ed) = st.editor_mut() {
            ed.set_notes(text);
        }
    }
    Update::DoNothing
}

// ==== The outline ====

/// What an outline field edits.
struct OutlineField {
    app: RefAny,
    slide: usize,
    role: PlaceholderRole,
}

extern "C" fn on_outline_title(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> Update {
    let (mut app, slide, role) = match data.downcast_ref::<OutlineField>() {
        Some(f) => (f.app.clone(), f.slide, f.role),
        None => return Update::DoNothing,
    };
    let typed = state.get_text().to_string();
    let text = limits::over(&typed, limits::MAX_OUTLINE_CHARS).unwrap_or(typed.as_str());
    if let Some(mut st) = app.downcast_mut::<AppState>() {
        // read-only while the file opens (`crate::opening`): the field is built again from the deck
        if st.is_frozen() {
            return Update::RefreshDom;
        }
        if let Some(ed) = st.editor_mut() {
            ed.set_placeholder_text(slide, role, text);
        }
    }
    Update::RefreshDom
}

extern "C" fn on_outline_body(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> Update {
    let (mut app, slide, role) = match data.downcast_ref::<OutlineField>() {
        Some(f) => (f.app.clone(), f.slide, f.role),
        None => return Update::DoNothing,
    };
    let typed = state.get_text().to_string();
    let text = limits::over(&typed, limits::MAX_OUTLINE_CHARS).unwrap_or(typed.as_str());
    if let Some(mut st) = app.downcast_mut::<AppState>() {
        // read-only while the file opens (`crate::opening`): the field is built again from the deck
        if st.is_frozen() {
            return Update::RefreshDom;
        }
        if let Some(ed) = st.editor_mut() {
            ed.set_placeholder_text(slide, role, text);
        }
    }
    Update::RefreshDom
}

fn text_of(slide: &Slide, role: PlaceholderRole) -> Option<String> {
    slide.placeholder(role).and_then(|e| e.body()).map(TextBody::text)
}

/// The DOM id of the title line of slide `index` in the outline.
#[must_use]
pub fn outline_title_id(index: usize) -> String {
    format!("{}{index}", crate::ids::OUTLINE_TITLE_PREFIX)
}

/// The outline: every slide's number and title (a line with the pen in front: the title can be changed), its body's lines under it.
#[must_use]
pub fn outline(app: &RefAny, ed: &Editor, phone: bool) -> Dom {
    let mut list = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; overflow-y: auto; padding: 8px;");
    for (i, slide) in ed.deck.slides.iter().enumerate() {
        let field = |role| {
            RefAny::new(OutlineField {
                app: app.clone(),
                slide: i,
                role,
            })
        };
        let mut row = Dom::create_div()
            .with_css("display: flex; flex-direction: column; margin: 0px 0px 10px 0px;")
            .with_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row; align-items: center;")
                    .with_child(
                        Button::create(s(&format!("{}", i + 1)))
                            .with_on_click(command(app, Command::GoToSlide(i)), on_command as ButtonOnClickCallbackType)
                            .dom(),
                    )
                    .with_child(
                        EditLine::create(
                            &outline_title_id(i),
                            &slide.title(),
                            &t_args("azshow-outline-slide-title", &[("n", Arg::from((i + 1).to_string()))]),
                        )
                        .with_placeholder("azshow-outline-title")
                        .with_on_focus_lost(field(PlaceholderRole::Title), on_outline_title as TextInputOnFocusLostCallbackType)
                        .dom(phone),
                    ),
            );
        let body_role = [PlaceholderRole::Body, PlaceholderRole::Subtitle]
            .into_iter()
            .find(|r| slide.placeholder(*r).is_some());
        if let Some(role) = body_role {
            row.add_child(
                TextArea::create()
                    .with_text(s(&text_of(slide, role).unwrap_or_default()))
                    .with_placeholder(s("azshow-outline-bullets"))
                    .with_accessibility_name(s(&t_args("azshow-outline-slide-text", &[("n", Arg::from((i + 1).to_string()))])))
                    .with_on_focus_lost(field(role), on_outline_body as TextAreaOnFocusLostCallbackType)
                    .dom(),
            );
        }
        list.add_child(row);
    }
    list
}

// ==== The notes page ====

/// The column of the notes pages on the desk.
const NOTES_PAGES_BASE: &str = "display: flex; flex-direction: column; align-items: center; flex-grow: 1; \
                                min-width: 0px; min-height: 0px; overflow-y: auto; padding: 24px;";

/// The notes page: every slide over its notes, the current one first. The pages are as wide as
/// the room (`room_width`, px) lets them be, up to 640 px.
#[must_use]
pub fn notes_page(app: &RefAny, d: &OpenDeck, room_width: f32) -> Dom {
    let ed = &d.editor;
    let mut pages = Dom::create_div()
        .with_css(format!("{NOTES_PAGES_BASE} {CANVAS_GROUND}"))
        .with_id(crate::ids::NOTES_PAGE);
    let width = room_width.clamp(240.0, 640.0);
    for (i, slide) in ed.deck.slides.iter().enumerate() {
        let notes = if i == ed.current {
            notes_field(app, &slide.notes)
        } else {
            Dom::create_p_with_text(if slide.notes.is_empty() { s("azshow-no-notes") } else { AzString::from(slide.notes.as_str()) })
                .with_css("margin: 0px; font-size: 0.875rem; color: #262626;")
        };
        pages.add_child(
            Dom::create_div()
                .with_css(format!(
                    "display: flex; flex-direction: column; width: {width:.0}px; background: #ffffff; \
                     padding: 24px; margin: 0px 0px 24px 0px; flex-shrink: 0;"
                ))
                .with_child(preview(&ed.deck, slide, width - 48.0, &d.media))
                .with_child(Dom::create_div().with_css("height: 16px;"))
                .with_child(notes),
        );
    }
    pages
}

// ==== Size and position ====

/// What a size field sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameField {
    X,
    Y,
    W,
    H,
    Rotation,
}

struct FrameFieldData {
    app: RefAny,
    field: FrameField,
}

extern "C" fn on_frame_field(mut data: RefAny, _info: CallbackInfo, state: NumberInputState) -> Update {
    let (mut app, field) = match data.downcast_ref::<FrameFieldData>() {
        Some(d) => (d.app.clone(), d.field),
        None => return Update::DoNothing,
    };
    let Some(mut st) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    // read-only while the file opens (`crate::opening`): the field is built again from the deck
    if st.is_frozen() {
        return Update::RefreshDom;
    }
    let Some(ed) = st.editor_mut() else {
        return Update::DoNothing;
    };
    let Some(&i) = ed.selected_indices().first() else {
        return Update::DoNothing;
    };
    let mut f = ed.slide().elements[i].frame;
    let v = limits::frame_value(state.number);
    match field {
        FrameField::X => f.x = v,
        FrameField::Y => f.y = v,
        FrameField::W => f.w = v.max(1.0),
        FrameField::H => f.h = v.max(1.0),
        FrameField::Rotation => f.rotation = v.rem_euclid(360.0),
    }
    ed.transform(&[i], &[f], true);
    Update::RefreshDom
}

fn frame_field(app: &RefAny, label: &str, field: FrameField, value: f32) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; margin: 0px 8px 4px 0px;")
        .with_child(Dom::create_p_with_text(s(label)).with_css("margin: 0px 6px 0px 0px; min-width: 2.5rem; font-size: 0.75rem;"))
        .with_child(
            NumberInput::create(value.round())
                .with_accessibility_name(s(label))
                .with_on_value_change(
                    RefAny::new(FrameFieldData {
                        app: app.clone(),
                        field,
                    }),
                    on_frame_field as NumberInputOnValueChangeCallbackType,
                )
                .dom(),
        )
}

/// The ribbon's Size & Position item: the first selected object's X, Y, rotation, width and
/// height as fields (two rows of them). `None` while nothing is selected.
#[must_use]
pub fn size_position(app: &RefAny, ed: &Editor) -> Option<Dom> {
    let &i = ed.selected_indices().first()?;
    let e = ed.slide().elements.get(i)?;
    let row = |fields: Vec<Dom>| {
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center;")
            .with_children(fields)
    };
    Some(
        Dom::create_div()
            .with_css("display: flex; flex-direction: column; justify-content: center; padding: 0px 8px;")
            .with_child(row(vec![
                frame_field(app, "X", FrameField::X, e.frame.x),
                frame_field(app, "Y", FrameField::Y, e.frame.y),
                frame_field(app, "azshow-rotation", FrameField::Rotation, e.frame.rotation),
            ]))
            .with_child(row(vec![
                frame_field(app, "azshow-width", FrameField::W, e.frame.w),
                frame_field(app, "azshow-height", FrameField::H, e.frame.h),
            ])),
    )
}

// ==== The status bar ====

extern "C" fn on_view_select(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let view = View::ALL.get(index).copied().unwrap_or(View::Normal);
    commands::run(&mut data, Command::View(view), &mut info)
}

extern "C" fn on_zoom_slider(mut data: RefAny, _info: CallbackInfo, slider: SliderState) -> Update {
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    // a value that is no number leaves the zoom as it is
    if slider.value.is_finite() {
        st.zoom = Some(slider.value.round().clamp(crate::app::ZOOM_MIN, crate::app::ZOOM_MAX));
    }
    Update::RefreshDom
}

/// The status bar: slide n of m, the language, the notes toggle, the message, the view buttons
/// and the zoom. A phone shows the slide, a write on its way and the message and nothing to
/// press: the view keys, the notes toggle and the zoom's keys and slider are 20 px controls, none
/// of them a finger's (the ribbon and the rail have the same things at a finger's size).
#[must_use]
pub fn status_bar(app: &RefAny, st: &AppState, zoom_percent: f32, phone: bool, main_width: f32) -> Dom {
    let slide_label = st.editor().map_or_else(
        || t("azshow-status-no-deck"),
        |e| {
            let n = [("n", Arg::from((e.current + 1).to_string())), ("count", Arg::from(e.deck.slides.len().to_string()))];
            t_args("azshow-status-slide", &n)
        },
    );
    // A phone has no status bar to keep up: where the person is stands in the File band. What the app has to say (a message, a job that
    // runs) is still said, in a bar that exists only while there is something to say.
    if phone {
        // the line of a job that runs (with Cancel) and the message
        let mut segments = crate::opening::job_segments(app, st);
        if !st.message.is_empty() {
            segments.push(StatusBarSegment::create(s(&st.message)));
        }
        return if segments.is_empty() { Dom::create_div() } else { StatusBar::create(segments).dom() };
    }
    let mut segments = vec![StatusBarSegment::create(s(&slide_label))];
    if pane::status_shows_language(main_width) {
        segments.push(StatusBarSegment::create(s("azshow-status-language")));
    }
    segments.push(
        StatusBarSegment::create(s(if st.pane_holds_notes() { "azshow-status-notes" } else { "azshow-status-notes-hidden" }))
            .with_icon(s("notes"))
            .with_on_click(command(app, Command::ToggleNotes), on_command as ButtonOnClickCallbackType),
    );
    if st.is_saving() {
        segments.push(StatusBarSegment::create(s("azshow-status-saving")).with_icon(s("cloud_upload")));
    }
    segments.extend(crate::opening::job_segments(app, st));
    if !st.message.is_empty() {
        segments.push(StatusBarSegment::create(s(&st.message)));
    }
    let views: Vec<StatusBarView> = View::ALL.iter().map(|v| StatusBarView { icon: s(v.icon()) }).collect();
    // The slider spans the buttons' whole range: a fixed 10..190 window
    // snapped a 400 % zoom back on the first drag (DEDUP_OFFICE D28).
    let zoom = StatusBarZoom::create(zoom_percent, crate::app::ZOOM_MIN, crate::app::ZOOM_MAX)
        .with_on_zoom_out(command(app, Command::Zoom(-10)), on_command as ButtonOnClickCallbackType)
        .with_on_zoom_in(command(app, Command::Zoom(10)), on_command as ButtonOnClickCallbackType)
        .with_on_slider_change(app.clone(), on_zoom_slider);
    StatusBar::create(segments)
        .with_views(
            StatusBarViewSwitcher::create(views)
                .with_active_view(st.view.index())
                .with_on_select(app.clone(), on_view_select as StatusBarOnViewSelectCallbackType),
        )
        .with_zoom(zoom)
        .dom()
}

#[cfg(test)]
mod tests {
    use super::next_cell;

    #[test]
    fn the_next_cell_goes_row_by_row() {
        let shape = [2, 2, 2];
        assert_eq!(next_cell(&shape, 0, 0, false), Some((0, 1)));
        assert_eq!(next_cell(&shape, 0, 1, false), Some((1, 0)), "the end of a row: the next row");
        assert_eq!(next_cell(&shape, 2, 1, false), None, "past the last cell: a new row");
        assert_eq!(next_cell(&shape, 1, 0, true), Some((0, 1)), "Shift+Tab: the previous row's last cell");
        assert_eq!(next_cell(&shape, 0, 0, true), None);
        assert_eq!(next_cell(&[2, 0, 1], 0, 1, false), Some((2, 0)), "an empty row is skipped");
    }
}

#[cfg(test)]
#[path = "views_menu_test.rs"]
mod views_menu_test;
