//! The ribbon: azul's tab ribbon over the whole width. The tabs are File - the LOCATION, `ui_band` -, Home and View; the tab strip is
//! the window's title bar (no title row). Each tab's band is as tall as the others', and on a phone a swipe on the band flips to the
//! next tab and the tab headers are icon squares (the widget's rules, `Ribbon::with_tab_style` and `with_button_face`).
//!
//! - Home: New conversation and Join by link; Call, People and Mute of the open conversation; Mark read; Storage.
//! - View: the thread pane and the sidebar shown or hidden.
//!
//! A command that needs a conversation is greyed with its reason while there is none.

use azul::{
    callbacks::{ButtonOnClickCallbackType, RibbonOnTabClickCallbackType},
    prelude::*,
    widgets::{Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, SidebarState, TabStyle},
};
use azul_appkit::{
    l10n::{label, t},
    shell::{dress_ribbon, Strip},
};
use azul_chat_core::space::SpaceState;

use crate::{
    actions::{self, Action},
    ids,
    ui::{self, ChatApp, Facts, Reading},
    ui_band,
};

/// How many tabs the ribbon has: File, Home and View.
pub(crate) const TAB_COUNT: usize = 3;

/// The ribbon; `strip` is the room the OS's window controls take at the tab strip's ends and the width the ribbon is laid out in.
pub(crate) fn ribbon(s: &ChatApp, app: &RefAny, strip: &Strip, facts: &Facts) -> Dom {
    let space = s.current_space();
    let in_conversation = space.is_some() && matches!(s.reading, Reading::Conversation);
    let live = in_conversation && space.is_some_and(|sp| sp.state == SpaceState::Active);
    let muted = space.is_some_and(|sp| sp.muted);
    let pinned = space.is_some_and(|sp| sp.pinned);
    let button = |icon: &str, words: &str, action: Action| {
        RibbonButton::create(icon, label(words))
            .with_on_click(actions::action_ref(app, action), actions::on_action as ButtonOnClickCallbackType)
    };
    let big = |icon: &str, words: &str, action: Action| RibbonItem::LargeButton(button(icon, words, action));
    // A command that needs a conversation: greyed with its reason while there is none.
    let needing = |ok: bool, built: RibbonButton| {
        RibbonItem::LargeButton(if ok { built } else { built.with_disabled(t("azchat-needs-conversation")) })
    };
    let toggle = |icon: &str, words: &str, action: Action, on: bool| RibbonItem::SmallButton(button(icon, words, action).with_toggled(on));

    let file = RibbonTab::create(label("azchat-tab-file")).with_icon("folder").with_location(ui_band::location(s, app));
    let mut home = RibbonTab::create(label("azchat-tab-home")).with_icon("home").with_location(ui_band::band(s, app, strip.phone));
    // A phone's Home is the band alone: Join and Storage are the rail's and File's.
    if !strip.phone {
        home = home
            .with_group(
                RibbonGroup::create(label("azchat-group-new"))
                    .with_item(big("add_comment", "azchat-new-conversation", Action::NewConversation))
                    .with_item(big("link", "azchat-join-by-link", Action::JoinByLink)),
            )
            .with_group(
                RibbonGroup::create(label("azchat-group-conversation"))
                    .with_item(needing(live, button("call", "azchat-call", Action::Call)))
                    .with_item(needing(in_conversation, button("group", "azchat-people", Action::ShowMembers)))
                    .with_item(needing(
                        in_conversation,
                        button(if muted { "notifications_off" } else { "notifications" }, "azchat-mute", Action::ToggleMute).with_toggled(muted),
                    ))
                    .with_item(needing(in_conversation, button("push_pin", "azchat-pin", Action::TogglePin).with_toggled(pinned))),
            )
            .with_group(
                RibbonGroup::create(label("azchat-group-messages"))
                    .with_item(needing(in_conversation && facts.unread > 0, button("done_all", "azchat-mark-read", Action::MarkRead))),
            )
            .with_group(
                RibbonGroup::create(label("azchat-group-data")).with_item(big("cloud_sync", "azchat-storage-title", Action::OpenStorage)),
            );
    }
    let view = RibbonTab::create(label("azchat-tab-view")).with_icon("visibility").with_group(
        RibbonGroup::create(label("azchat-group-layout"))
            .with_item(toggle("forum", "azchat-cmd-thread-pane", Action::ToggleThreadPane, s.preview_open))
            .with_item(toggle("view_sidebar", "azchat-cmd-sidebar", Action::ToggleSidebar, s.sidebar == SidebarState::Expanded)),
    );
    let tabs = vec![file, home, view];
    debug_assert_eq!(tabs.len(), TAB_COUNT);
    let ribbon = Ribbon::create(tabs)
        .with_active_tab(s.ribbon_tab)
        .with_on_tab_click(app.clone(), on_ribbon_tab as RibbonOnTabClickCallbackType)
        // The tabs are buttons on the leather: a finger's size and ONE ICON each on a phone, text on a desktop.
        .with_tab_style(if strip.phone { TabStyle::TouchPills } else { TabStyle::Pills });
    // The kit's options of every app frame: the tab row is the title bar, a button shows its words OR its icon (never both), the
    // phone's rail keeps clear of the band, the chevron folds the band away, the strip takes the status bar's band.
    dress_ribbon(ribbon, strip).dom_desktop().with_id(ids::RIBBON)
}

/// A ribbon tab was clicked: it is shown.
extern "C" fn on_ribbon_tab(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    ui::with_app(&mut data, &mut info, |s, _info, _| s.ribbon_tab = index)
}
