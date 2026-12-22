//! The ribbon: azul's tab ribbon over the whole width. The tabs are File - the LOCATION, `ui_location` -,
//! Home, Share and View; the tab strip is the window's title bar (no title row). Each tab's band is as
//! tall as the others', and on a phone a swipe on the band flips to the next tab and the tab headers
//! are icon squares (the widget's rules, `Ribbon::with_tab_style` and `with_button_face` are the
//! one phone rule asked of the app).
//!
//! - Home: New contact; Edit, Favorite, Delete of the selected contact; Call and Mail; Import and
//!   Merge duplicates.
//! - Share: Share (where the platform has a share sheet), Copy vCard; Export contact, Export list;
//!   Print contact, Print list.
//! - View: the order (first name, last name); the Preview and the sidebar shown or hidden.
//!
//! A command that needs a contact (or a number, or an address) is greyed with its reason while
//! there is none (`nav::why_not`).

use azul::{
    callbacks::{ButtonOnClickCallbackType, RibbonOnTabClickCallbackType},
    prelude::*,
    widgets::{Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, SidebarState, TabStyle},
};
use azul_appkit::{
    l10n::{label, t},
    shell::{dress_ribbon_in_words, Strip},
};

use crate::{
    actions::{self, Action},
    book::SortBy,
    ids,
    nav::{self, Need},
    ui::{self, ContactsApp, Facts},
    ui_location,
};

/// How many tabs the ribbon has: File, Home, Share and View.
pub(crate) const TAB_COUNT: usize = 4;

/// The ribbon; `strip` is the room the OS's window controls take at the tab strip's ends and the
/// width the ribbon is laid out in.
pub(crate) fn ribbon(s: &ContactsApp, app: &RefAny, strip: &Strip, facts: &Facts) -> Dom {
    let has_contact = s.at_hand().is_some();
    let (has_phone, has_email) = s.reachable();
    let favorite = s.at_hand().is_some_and(|i| s.book[i].favorite);
    // The pieces take keys of the resources (appkit's label).
    let button = |icon: &str, words: &str, action: Action| {
        RibbonButton::create(icon, label(words))
            .with_on_click(actions::action_ref(app, action), actions::on_action as ButtonOnClickCallbackType)
    };
    let big = |icon: &str, words: &str, action: Action| RibbonItem::LargeButton(button(icon, words, action));
    // A command that needs a contact, a number or an address: greyed with its reason while there is none.
    let needing = |need: Need, built: RibbonButton| {
        RibbonItem::LargeButton(match nav::why_not(need, has_contact, has_phone, has_email) {
            Some(why) => built.with_disabled(t(why)),
            None => built,
        })
    };
    let toggle = |icon: &str, words: &str, action: Action, on: bool| {
        let built = button(icon, words, action).with_toggled(on);
        // a finger's size on a phone
        if strip.phone { RibbonItem::LargeButton(built) } else { RibbonItem::SmallButton(built) }
    };

    let file = RibbonTab::create(label("azcontacts-tab-file"))
        .with_icon("folder")
        .with_location(ui_location::location(s, app));
    let mut home = RibbonTab::create(label("azcontacts-tab-home"))
        .with_icon("home")
        .with_location(ui_location::band(s, app, strip.phone, strip.width));
    // A phone's Home is the band alone: Call and Mail are the long press sheet's and Import is File's.
    if !strip.phone {
        home = home
            .with_group(
                RibbonGroup::create(label("azcontacts-group-new")).with_item(big("person_add", "azcontacts-new-contact", Action::New)),
            )
            .with_group(
                RibbonGroup::create(label("azcontacts-group-contact"))
                    .with_item(needing(Need::Contact, button("edit", "azcontacts-edit", Action::Edit)))
                    .with_item(needing(
                        Need::Contact,
                        button("star", "azcontacts-favorite", Action::ToggleFavorite).with_toggled(favorite),
                    ))
                    .with_item(needing(Need::Contact, button("delete", "azcontacts-delete", Action::Delete))),
            )
            .with_group(
                RibbonGroup::create(label("azcontacts-group-reach"))
                    .with_item(needing(Need::Phone, button("call", "azcontacts-cmd-call", Action::Call(0))))
                    .with_item(needing(Need::Email, button("mail", "azcontacts-mail", Action::Mail(0)))),
            )
            .with_group(
                RibbonGroup::create(label("azcontacts-group-manage"))
                    .with_item(big("file_upload", "azcontacts-import", Action::Import))
                    .with_item(big("merge", "azcontacts-cmd-merge", Action::Duplicates)),
            );
    }
    let mut share_group = RibbonGroup::create(label("azcontacts-group-share"));
    // the platform's share sheet is offered only where there is one
    if s.can_share {
        share_group = share_group.with_item(needing(Need::Contact, button("share", "azcontacts-cmd-share", Action::Share)));
    }
    share_group = share_group.with_item(needing(Need::Contact, button("content_copy", "azcontacts-copy-vcard", Action::CopyVcard)));
    let nothing_to_list = facts.list.view.is_empty();
    let listing = |built: RibbonButton| {
        RibbonItem::LargeButton(if nothing_to_list { built.with_disabled(t("azcontacts-nothing-to-export")) } else { built })
    };
    let share = RibbonTab::create(label("azcontacts-tab-share"))
        .with_icon("share")
        .with_group(share_group)
        .with_group(
            RibbonGroup::create(label("azcontacts-group-export"))
                .with_item(needing(Need::Contact, button("file_download", "azcontacts-cmd-export-contact", Action::ExportContact)))
                .with_item(listing(button("file_download", "azcontacts-cmd-export-list", Action::ExportList))),
        )
        .with_group(
            RibbonGroup::create(label("azcontacts-group-print"))
                .with_item(needing(Need::Contact, button("print", "azcontacts-cmd-print-contact", Action::PrintContact)))
                .with_item(listing(button("print", "azcontacts-cmd-print-list", Action::PrintList))),
        );
    let mut layout = RibbonGroup::create(label("azcontacts-group-layout"))
        .with_item(toggle("chrome_reader_mode", "azcontacts-cmd-preview", Action::TogglePreview, s.preview_open));
    // a phone's drawer opens from its rail, and the order stands over the list
    if !strip.phone {
        layout = layout.with_item(toggle("view_sidebar", "azcontacts-cmd-sidebar", Action::ToggleSidebar, s.sidebar == SidebarState::Expanded));
    }
    let mut view = RibbonTab::create(label("azcontacts-tab-view")).with_icon("visibility").with_group(layout);
    if !strip.phone {
        view = view.with_group(
            RibbonGroup::create(label("azcontacts-group-sort"))
                .with_item(toggle("sort_by_alpha", "azcontacts-first-name", Action::Sort(SortBy::First), s.sort == SortBy::First))
                .with_item(toggle("sort_by_alpha", "azcontacts-last-name", Action::Sort(SortBy::Last), s.sort == SortBy::Last)),
        );
    }
    let tabs = vec![file, home, share, view];
    debug_assert_eq!(tabs.len(), TAB_COUNT);
    let ribbon = Ribbon::create(tabs)
        .with_active_tab(s.ribbon_tab)
        .with_on_tab_click(app.clone(), on_ribbon_tab as RibbonOnTabClickCallbackType)
        // The tabs are buttons on the leather: a finger's size and ONE ICON each on a phone, text on a desktop.
        .with_tab_style(if strip.phone { TabStyle::TouchPills } else { TabStyle::Pills });
    // The kit's options of every app frame: the tab row is the title bar, a button shows its words OR its icon (never both),
    // the phone's rail keeps clear of the band, the chevron folds the band away, the strip takes the status bar's band.
    // On a phone the buttons are words: one icon stands for several of them here.
    dress_ribbon_in_words(ribbon, strip).dom_desktop().with_id(ids::RIBBON)
}

/// A ribbon tab was clicked: it is shown.
extern "C" fn on_ribbon_tab(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    ui::with_app(&mut data, &mut info, |s, _info, _| s.ribbon_tab = index)
}
