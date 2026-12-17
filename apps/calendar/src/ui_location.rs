//! The location block at the head of the ribbon's File tab (azul's `LocationBar`): the year (and
//! the month) as the trail, the month, the week's days or the day big and bold under it. The old
//! FILE menu is gone: its pages (Info, Open & Export, Print, Calendars, Options, About) are the
//! dialogs the `...` beside the name opens (a desktop's menu, a phone's action sheet), and the
//! pen is "go to a date": type "24 Dec", "2026-12-24", "24.12.", "+1w" or "today" and the view
//! follows what is typed.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, LocationOnEventCallbackType, TextInputOnFocusLostCallbackType,
        TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType,
    },
    dom::VirtualKeyCode,
    menu::{Menu, MenuItem, MenuPopupPosition, StringMenuItem},
    prelude::*,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::{
    edit_line::{band_button, quick_icon},
    home_band::{Binding, HomeBand, Row, LEAD_PX},
    l10n::{label, t, DateStyle},
};
use chrono::Datelike;

use crate::{
    args::BackstagePage,
    chrome, editor_ui, ids,
    nav::{self, Place, Say},
    ui_frame,
    ui_sheet::SheetFor,
    views::{self, ViewKind},
    CalState,
};

/// The English names of the months: the keys of appkit's words are `kit-month-<name>`.
static MONTH_NAMES: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// The place's words in the window's language.
struct Words;

impl Say for Words {
    fn year(&self, year: i32) -> String {
        year.to_string()
    }

    fn month(&self, month: u32) -> String {
        let name = MONTH_NAMES[(month.clamp(1, 12) - 1) as usize];
        t(&format!("kit-month-{name}"))
    }

    fn day(&self, day: chrono::NaiveDate) -> String {
        crate::day_text(DateStyle::ShortDate, day)
    }

    fn range(&self, first: chrono::NaiveDate, last: chrono::NaiveDate) -> String {
        let head = if first.month() == last.month() && first.year() == last.year() {
            DateStyle::DayOnly
        } else {
            DateStyle::DayShortMonth
        };
        format!(
            "{} - {}",
            crate::day_text(head, first),
            crate::day_text(DateStyle::DayShortMonth, last)
        )
    }

    fn list(&self) -> String {
        t("azcalendar-next-7-days")
    }
}

/// The place the window shows now.
#[must_use]
pub(crate) fn place(s: &CalState) -> Place {
    nav::place_of(s.view, s.anchor, views::visible_range(s.view, s.anchor), &Words)
}

fn text_return(update: Update) -> OnTextInputReturn {
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// Takes the day `text` names: the view goes there, and a text that is no day puts the notice up. An empty text leaves the view as it is.
pub(crate) fn commit_goto(s: &mut CalState, text: &str) {
    match nav::jump_of(text, s.today, s.anchor) {
        nav::Jump::To(day) => s.set_anchor(day),
        nav::Jump::Stay => {}
        nav::Jump::NotADate => s.notice = azul_appkit::l10n::Text::key("azcalendar-goto-not-a-date"),
    }
}

/// The first line of the band reports text: it is kept until Enter goes there.
extern "C" fn on_jump_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<CalState>() {
        let (typed, cut) = nav::capped_goto(state.get_text().as_str());
        if cut {
            eprintln!("[azcalendar] the first line of the band keeps its first {} characters", nav::MAX_GOTO_CHARS);
        }
        s.jump_draft = Some(typed);
    }
    text_return(Update::DoNothing)
}

/// Enter goes to the day the text names, Escape gives it up.
extern "C" fn on_jump_key(mut data: RefAny, info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = match (key, data.downcast_mut::<CalState>()) {
        (Some(VirtualKeyCode::Return), Some(mut s)) => {
            s.jump_draft = None;
            commit_goto(&mut s, state.get_text().as_str());
            Update::RefreshDom
        }
        (Some(VirtualKeyCode::Escape), Some(mut s)) => {
            s.jump_draft = None;
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    };
    text_return(update)
}

/// Leaving the first line puts the shown day back in it.
extern "C" fn on_jump_blur(mut data: RefAny, _info: CallbackInfo, _state: TextInputState) -> Update {
    let Some(mut s) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    if s.jump_draft.take().is_some() {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The views of the quick actions at the right end of the search line, the shown one lit.
static QUICK_VIEWS: [(ViewKind, ButtonOnClickCallbackType); 5] = [
    (ViewKind::Day, chrome::on_view_day),
    (ViewKind::WorkWeek, chrome::on_view_work_week),
    (ViewKind::Week, chrome::on_view_week),
    (ViewKind::Month, chrome::on_view_month),
    (ViewKind::Schedule, chrome::on_view_schedule),
];

/// The band of the Home tab. On a phone it is the whole tab, on a desktop the groups follow it.
///
/// Line 1, small and in a monospace font: the shown day as an address (`2026-12-17`); a person types a day over it ("24 Dec", "+1w",
/// "today") and Enter goes there. Line 2: the range shown. Line 3: the search bar and, on a desktop, the views as quick actions.
#[must_use]
pub(crate) fn band(s: &CalState, app: &RefAny, phone: bool, window_width: f32) -> Dom {
    let place = place(s);
    let button = |icon: &str, name: &str, callback: ButtonOnClickCallbackType| {
        band_button(icon, name, app.clone(), callback, None, None, phone)
    };
    let jump_text = s.jump_draft.clone().unwrap_or_else(|| nav::jump_text(s.anchor));
    let jump = Binding::create(ids::JUMP_FIELD.as_str(), &jump_text, "azcalendar-jump-field")
        .with_on_text(app.clone(), on_jump_text as TextInputOnTextInputCallbackType)
        .with_on_key(app.clone(), on_jump_key as TextInputOnVirtualKeyDownCallbackType)
        .with_on_focus_lost(app.clone(), on_jump_blur as TextInputOnFocusLostCallbackType);
    let band = HomeBand::create(
        ids::BAND.as_str(),
        Row::Edit(jump),
        Row::Text(place.name.clone()),
        crate::commands::bar_dom(app, window_width),
    )
    .with_buttons(vec![
        button("event", "azcalendar-new-appointment", editor_ui::on_new_appointment),
        button("video_call", "azcalendar-new-meeting", editor_ui::on_new_meeting),
        button("today", "azcalendar-today", chrome::on_today),
        button("date_range", "azcalendar-next-7-days", chrome::on_next_seven_days),
    ])
    .with_quick_actions(
        QUICK_VIEWS
            .iter()
            .map(|(view, callback)| quick_icon(view.icon(), view.label(), app.clone(), *callback, Some(s.view == *view), None))
            .collect(),
    )
    .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(LEAD_PX).dom()
    }
}

/// The location block of the File tab.
pub(crate) fn location(s: &CalState, app: &RefAny) -> Dom {
    let place = place(s);
    let mut bar = LocationBar::create(place.name.as_str())
        .with_editable(true)
        .with_editing(s.goto_editing, s.goto_text.as_str())
        .with_placeholder(label("azcalendar-goto-placeholder"))
        .with_more(true)
        .with_form(s.form)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType);
    for (name, tag) in &place.crumbs {
        bar = bar.with_parent(LocationCrumb::create(name.as_str(), *tag));
    }
    bar.dom()
}

/// The block's reports: a crumb zooms out to the month, the pen goes to a date, `...` opens File's
/// pages.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    let app = data.clone();
    let Some(mut s) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    match event.kind {
        LocationEventKind::CrumbClicked => {
            if s.view != ViewKind::Month {
                s.set_view(ViewKind::Month);
            }
        }
        LocationEventKind::EditStarted => {
            s.goto_editing = true;
            // empty: the field shows the name
            s.goto_text.clear();
        }
        LocationEventKind::EditChanged => {
            let (typed, cut) = nav::capped_goto(event.text.as_str());
            if cut {
                eprintln!("[azcalendar] the go-to field keeps its first {} characters", nav::MAX_GOTO_CHARS);
            }
            s.goto_text = typed;
            if let Some(day) = nav::parse_goto(&s.goto_text, s.today, s.anchor) {
                if day != s.anchor {
                    s.set_anchor(day);
                }
            }
        }
        LocationEventKind::EditCommitted => {
            s.goto_editing = false;
            s.goto_text.clear();
            commit_goto(&mut s, event.text.as_str());
        }
        LocationEventKind::EditCancelled => {
            s.goto_editing = false;
            s.goto_text.clear();
        }
        LocationEventKind::MoreClicked => {
            if ui_frame::phone_now(&s) {
                s.sheet = Some(SheetFor::File);
            } else {
                drop(s);
                open_file_menu(&app, &mut info);
                return Update::DoNothing;
            }
        }
    }
    Update::RefreshDom
}

// ---- File's old items on a desktop: a menu ----

/// A page, for the callback of its menu entry.
struct PageRef {
    app: RefAny,
    page: BackstagePage,
}

/// File's pages as a drop-down menu under the `...`.
fn open_file_menu(app: &RefAny, info: &mut CallbackInfo) {
    let items: Vec<MenuItem> = nav::FILE_ITEMS
        .iter()
        .map(|(name, _, page)| {
            MenuItem::String(
                StringMenuItem::create(label(name)).with_callback(
                    RefAny::new(PageRef {
                        app: app.clone(),
                        page: *page,
                    }),
                    on_file_item,
                ),
            )
        })
        .collect();
    let menu = Menu::create(items).with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
}

/// A menu entry chosen: that page opens.
extern "C" fn on_file_item(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, page)) = data.downcast_ref::<PageRef>().map(|r| (r.app.clone(), r.page)) else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    chrome::open_backstage(&mut s, page);
    Update::RefreshDom
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;
#[cfg(test)]
#[path = "ui_band_title_test.rs"]
mod ui_band_title_test;
