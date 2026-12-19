//! The location block at the head of the ribbon's File tab (azul's `LocationBar`): "AzChat" as the crumb, the name of what the main
//! view shows (a conversation, or the screen that replaced it) big and bold under it. File's old items are behind the `...` beside the
//! name: the storage and the settings.
//!
//! The Home tab shows the band (azlin-appkit's `HomeBand`), the same rows as in the other apps:
//!
//! - the small line: what the conversation is ("Channel, 5 people");
//! - the big line: its name (`#general`, the person of a direct message), or the name of the screen;
//! - the search bar, which looks through the messages that are loaded.
//!
//! At the side stand four buttons of one size in a grid of two by two: a new conversation, a call, the people, the bell. On a desktop
//! the groups of the Home tab follow the band. On a phone the band is the whole tab.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, LocationOnEventCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType,
    },
    dom::VirtualKeyCode,
    prelude::*,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::{
    edit_line::band_button,
    home_band::{HomeBand, Row, LEAD_PX},
    l10n::{t, t_args, Arg},
};
use azul_chat_core::space::{SpaceKind, SpaceState};

use crate::{
    actions::{self, Action},
    ids,
    ui::{ChatApp, Reading},
};

/// The longest search the field keeps, in characters.
const MAX_QUERY_CHARS: usize = 128;

/// What the band says: the small line over the big one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub small: Option<String>,
    pub big: String,
}

/// The place the window shows now.
#[must_use]
pub(crate) fn place(s: &ChatApp) -> Place {
    match &s.reading {
        Reading::New(_) => Place { small: None, big: t("azchat-new-conversation") },
        Reading::Join(_) => Place { small: None, big: t("azchat-join-by-link") },
        Reading::Members => Place { small: None, big: t("azchat-people") },
        Reading::Report(_) => Place { small: None, big: t("azchat-report-title") },
        Reading::Storage => Place { small: None, big: t("azchat-storage-title") },
        Reading::Conversation => match s.current_space() {
            None => Place { small: None, big: t("azchat-app-name") },
            Some(sp) => {
                let title = sp.shown_title(&s.me);
                let people = t_args("azchat-people-count", &[("count", Arg::from(sp.people.len()))]);
                let (small, big) = match (sp.state, sp.kind) {
                    (SpaceState::Request, _) => (t("azchat-kind-request"), title),
                    (_, SpaceKind::Channel) => (format!("{}, {people}", t("azchat-kind-channel")), format!("#{title}")),
                    (_, SpaceKind::Direct) => (t("azchat-kind-direct"), title),
                    (_, SpaceKind::Group) => (format!("{}, {people}", t("azchat-kind-group")), title),
                };
                Place { small: Some(small), big }
            }
        },
    }
}

/// The location block of the File tab.
pub(crate) fn location(s: &ChatApp, app: &RefAny) -> Dom {
    let place = place(s);
    LocationBar::create(place.big.as_str())
        .with_parent(LocationCrumb::create(t("azchat-app-name").as_str(), 0))
        .with_editable(false)
        .with_more(true)
        .with_form(s.form)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType)
        .dom()
}

/// One button of the band: it runs `action`. A `reason` makes it idle and says why.
fn band_action(app: &RefAny, icon: &str, name: &str, action: Action, toggled: Option<bool>, reason: Option<&str>, phone: bool) -> Dom {
    band_button(icon, name, actions::action_ref(app, action), actions::on_action as ButtonOnClickCallbackType, toggled, reason, phone)
        .with_id(ids::band_button(name))
}

/// The band of the Home tab. On a phone it is the whole tab, on a desktop the groups follow it.
#[must_use]
pub(crate) fn band(s: &ChatApp, app: &RefAny, phone: bool) -> Dom {
    let place = place(s);
    let space = s.current_space();
    let live = space.is_some_and(|sp| sp.state == SpaceState::Active);
    let idle = (space.is_none() || !matches!(s.reading, Reading::Conversation)).then_some("azchat-needs-conversation");
    let no_call = if live { idle } else { Some("azchat-needs-conversation") };
    let muted = space.is_some_and(|sp| sp.muted);
    let small = place.small.map_or(Row::Hidden, Row::Text);
    let band = HomeBand::create(ids::BAND.as_str(), small, Row::Text(place.big), search_field(s, app))
        .with_buttons(vec![
            band_action(app, "add_comment", "azchat-new-conversation", Action::NewConversation, None, None, phone),
            band_action(app, "call", "azchat-call", Action::Call, None, no_call, phone),
            band_action(app, "group", "azchat-people", Action::ShowMembers, None, idle, phone),
            band_action(app, if muted { "notifications_off" } else { "notifications" }, "azchat-mute", Action::ToggleMute, Some(muted), idle, phone),
        ])
        .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(LEAD_PX).dom()
    }
}

/// The search bar of the band's third row: the kit's search line, the same as in every app.
fn search_field(s: &ChatApp, app: &RefAny) -> Dom {
    azul_appkit::edit_line::search_line(
        ids::SEARCH.as_str(),
        s.query.as_str(),
        "azchat-search-placeholder",
        "azchat-search-placeholder",
        (app.clone(), on_search_text as TextInputOnTextInputCallbackType),
        (app.clone(), on_search_key as TextInputOnVirtualKeyDownCallbackType),
    )
}

/// Escape empties the search: the query and the text the field keeps.
extern "C" fn on_search_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let escape = info.get_current_keyboard_state().current_virtual_keycode.into_option() == Some(VirtualKeyCode::Escape);
    if !escape {
        return OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes };
    }
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        s.query.clear();
    }
    azul_appkit::edit_line::clear_field(&mut info, ids::SEARCH.as_str());
    OnTextInputReturn { update: Update::RefreshDom, valid: TextInputValid::Yes }
}

/// The search field was typed in: the messages that match are listed under it while the text stays.
extern "C" fn on_search_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let mut changed = false;
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        let text: String = state.get_text().as_str().chars().take(MAX_QUERY_CHARS).collect();
        changed = s.query != text;
        s.query = text;
    }
    OnTextInputReturn { update: if changed { Update::RefreshDom } else { Update::DoNothing }, valid: TextInputValid::Yes }
}

/// The block's reports: the crumb leaves a screen for the conversation, `...` opens File's items.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    match event.kind {
        LocationEventKind::CrumbClicked => actions::run(&mut data, &mut info, Action::BackToConversation),
        LocationEventKind::MoreClicked => crate::ui::with_app(&mut data, &mut info, |_s, info, app| {
            let items = vec![
                actions::menu_item(app, "azchat-storage-title", Action::OpenStorage, false),
                actions::menu_item(app, "azchat-settings", Action::Settings, false),
            ];
            actions::open_menu_below(info, items);
        }),
        // no pen: nothing is edited here
        _ => Update::DoNothing,
    }
}

/// The search words of a field's text, for `Log::search`: nothing for a text of blanks.
#[must_use]
pub(crate) fn needle(query: &str) -> &str {
    query.trim()
}
