//! The two blocks of the ribbon's first tabs.
//!
//! The File tab shows the location (azul's `LocationBar`): "Presentations" as the parent line, the shown deck's title big and bold under
//! it. The crumb opens the list of decks and the `...` beside the title opens File's pages (Info, New, Open, Save, Export, Close,
//! Options, About), which are the body of the frame while FILE is selected, with the band's search line under the location. The title
//! is renamed in the band of the Home tab.
//!
//! The Home tab shows the band, the same rows as in the other document apps:
//!
//! - line 1, small: the slide counter (`3:11sl`, the slide shown of all the slides of the deck); with no deck open the line is hidden;
//! - the title of the shown deck, big and editable with a pencil, which a phone and a touch platform leave out (a tap on the title edits
//!   it; Enter or leaving the line gives the deck the title typed, one undo step, and the sidebar's row follows; Escape gives it up);
//! - the search bar, which also takes `/commands` (`ui_search`).
//!
//! The count in words is there on demand as well: the command `/slide count` says it in the status line ([`where_text`]), and File > Info
//! has the number of slides.
//!
//! At the side of the rows stand four buttons of one size in a grid of two by two: the "+" that inserts, the text, a new slide and the
//! shapes (`insert`: the "+", the text and the shape button open a list). On a desktop the groups of the Home tab follow the band.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, LocationOnEventCallbackType, RefAny, TextInputOnFocusLostCallbackType,
        TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType, Update,
    },
    dom::{Dom, VirtualKeyCode},
    widgets::{
        LocationBar, LocationCrumb, LocationEvent, LocationEventKind, OnTextInputReturn, TextInputState, TextInputValid,
    },
};
use azul_appkit::{
    edit_line::band_button,
    command_bar::command_bar,
    home_band::{Binding, HomeBand, Row, LEAD_PX},
    l10n::{t, t_args, Arg},
    pages_view::location_with_search,
};

use crate::{
    app::{command, AppState, BackstagePage, Command, NEW_SLIDE_LAYOUT},
    commands::on_command,
    ids,
    insert::Overflow,
    limits,
};

/// The tag of the "Presentations" crumb.
const PRESENTATIONS: usize = 1;

/// What the band names: the title of the shown deck. With nothing open it is the app's own name.
#[must_use]
pub(crate) fn place(st: &AppState) -> String {
    st.editor().map_or_else(|| "AzShow".to_string(), |e| e.deck.title.clone())
}

/// What line 1 of the band shows: the slide on the canvas, of all the slides of the deck, as `3:11sl`. `None` with no deck open.
#[must_use]
pub(crate) fn slide_counter(st: &AppState) -> Option<String> {
    st.editor().map(|e| azul_appkit::edit_line_rules::counter(e.current + 1, e.deck.slides.len(), "sl"))
}

/// Where the person is, as `/slide count` says it: the slide on the canvas and how many there are.
#[must_use]
pub(crate) fn where_text(st: &AppState) -> String {
    match st.editor() {
        Some(e) => t_args(
            "azshow-where",
            &[("n", Arg::from((e.current + 1).to_string())), ("count", Arg::from(e.deck.slides.len().to_string()))],
        ),
        None => t("azshow-status-no-deck"),
    }
}

/// One button of the band: it runs `cmd`, a screen reader hears `name`. A button with a `reason` is idle and says why.
fn band_icon(app: &RefAny, icon: &str, name: &str, cmd: Command, reason: Option<&str>, phone: bool) -> Dom {
    band_button(icon, name, command(app, cmd), on_command as ButtonOnClickCallbackType, None, reason, phone)
}

/// Why the band's new-slide button is idle, as a key of the resources: the deck holds the most slides it can (`limits::MAX_SLIDES`). `None`
/// while a slide can be added, and with no deck open (the button has nothing to add to and does nothing).
#[must_use]
pub(crate) fn new_slide_reason(st: &AppState) -> Option<&'static str> {
    let ed = st.editor()?;
    (!limits::can_add_slides(ed.deck.slides.len(), 1)).then_some("azshow-new-slide-full")
}

const fn done(update: Update) -> OnTextInputReturn {
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// What is typed in the title is kept; the window is not rebuilt for it (the line shows its own text).
extern "C" fn on_title_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.rename_text = state.get_text().as_str().to_string();
        st.renaming = true;
    }
    done(Update::DoNothing)
}

/// Enter gives the deck the title typed, Escape gives it up.
extern "C" fn on_title_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let typed = match data.downcast_ref::<AppState>() {
        Some(st) if st.renaming => st.rename_text.clone(),
        _ => return done(Update::DoNothing),
    };
    match key {
        Some(VirtualKeyCode::Return) => done(crate::commands::run(&mut data, Command::Rename(typed), &mut info)),
        Some(VirtualKeyCode::Escape) => {
            if let Some(mut st) = data.downcast_mut::<AppState>() {
                st.renaming = false;
                st.rename_text.clear();
            }
            done(Update::RefreshDom)
        }
        _ => done(Update::DoNothing),
    }
}

/// Leaving the title gives the deck the title typed, when something was typed.
extern "C" fn on_title_blur(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> Update {
    let typed = match data.downcast_ref::<AppState>() {
        Some(st) if st.renaming => st.rename_text.clone(),
        _ => return Update::DoNothing,
    };
    crate::commands::run(&mut data, Command::Rename(typed), &mut info)
}

/// The location block of the File tab. While the File pages are the body the band's search line stands under it: it searches the names of
/// the pages and of their settings.
#[must_use]
pub(crate) fn location(app: &RefAny, st: &AppState, window_width: f32) -> Dom {
    let block = LocationBar::create(place(st))
        .with_parent(LocationCrumb::create(t("azshow-location-presentations"), PRESENTATIONS))
        .with_editable(false)
        .with_more(true)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType)
        .dom();
    if !crate::backstage::shown(st) {
        return block;
    }
    location_with_search(block, command_bar::<AppState>(app, st, window_width))
}

/// The block's reports: the crumb opens the list of decks, `...` File's other pages.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    let cmd = match event.kind {
        LocationEventKind::CrumbClicked if event.tag == PRESENTATIONS => Command::OpenBackstage(BackstagePage::Open),
        LocationEventKind::MoreClicked => Command::OpenBackstage(BackstagePage::Info),
        _ => return Update::DoNothing,
    };
    crate::commands::run(&mut data, cmd, &mut info)
}

/// The four buttons of the band's grid, in the order of its cells: the icon, the key of the name, the command a press runs and why the
/// button is idle (a key of the resources).
#[must_use]
pub(crate) fn quadrant(st: &AppState) -> [(&'static str, &'static str, Command, Option<&'static str>); 4] {
    [
        ("add", "azshow-quick-insert", Command::Overflow(Overflow::Insert), None),
        ("text_format", "azshow-quick-text", Command::Overflow(Overflow::Text), None),
        ("add_box", "azshow-new-slide", Command::NewSlide(NEW_SLIDE_LAYOUT), new_slide_reason(st)),
        ("category", "azshow-shapes", Command::Overflow(Overflow::Shapes), None),
    ]
}

/// The band of the Home tab. On a phone it is the whole tab, on a desktop the groups follow it.
#[must_use]
pub(crate) fn band(app: &RefAny, st: &AppState, phone: bool, window_width: f32) -> Dom {
    let open = st.editor().is_some();
    let title = Binding::create(ids::TITLE.as_str(), &place(st), "azshow-deck-title")
        .with_pencil(open)
        .with_on_text(app.clone(), on_title_text as TextInputOnTextInputCallbackType)
        .with_on_key(app.clone(), on_title_key as TextInputOnVirtualKeyDownCallbackType)
        .with_on_focus_lost(app.clone(), on_title_blur as TextInputOnFocusLostCallbackType);
    // Where the person is: the slide shown, of all the slides of the deck.
    let place_row = slide_counter(st).map_or(Row::Hidden, Row::Text);
    // The four buttons of the grid: the "+" that inserts (its list: table, pictures, shapes and charts, text box, video), the text
    // button (its list changes the selected text), a new slide and the shapes (their list).
    let band =
        HomeBand::create(ids::BAND.as_str(), place_row, Row::Edit(title), command_bar::<AppState>(app, st, window_width))
        .with_buttons(
            quadrant(st)
                .into_iter()
                .map(|(icon, key, cmd, reason)| band_icon(app, icon, key, cmd, reason, phone))
                .collect::<Vec<Dom>>(),
        )
        .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(LEAD_PX).dom()
    }
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;
