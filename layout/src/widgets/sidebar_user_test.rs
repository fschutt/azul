//! The user area of the sidebar's foot: the account's label, the settings and "Sign out" as icon buttons,
//! its place between the help row and the status slot, and the one account button of a desktop's rail.

use super::*;

fn has_class(dom: &Dom, class: &str) -> bool {
    dom.root
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .any(|c| c.as_class() == Some(class))
}

fn collect<'a>(dom: &'a Dom, class: &str, out: &mut Vec<&'a Dom>) {
    if has_class(dom, class) {
        out.push(dom);
    }
    for child in dom.children.as_ref() {
        collect(child, class, out);
    }
}

fn all<'a>(dom: &'a Dom, class: &str) -> Vec<&'a Dom> {
    let mut v = Vec::new();
    collect(dom, class, &mut v);
    v
}

fn first<'a>(dom: &'a Dom, class: &str) -> Option<&'a Dom> {
    all(dom, class).into_iter().next()
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let azul_core::dom::NodeType::Text(t) = dom.root.get_node_type() {
        out.push(t.as_ref().as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn text_of(dom: &Dom) -> String {
    let mut v = Vec::new();
    texts(dom, &mut v);
    // an icon is a glyph of the icon font (private use) or an empty run, not words
    v.retain(|t| t.chars().any(|c| !c.is_whitespace() && !('\u{e000}'..='\u{f8ff}').contains(&c)));
    v.join(" ")
}

/// The event a node's click reports (its callback's carrier, read without a window).
fn click_event(dom: &Dom) -> Option<SidebarEvent> {
    dom.root.get_callbacks().as_ref().iter().find_map(|cb| {
        let mut data = cb.refany.clone();
        data.downcast_ref::<PartRef>().map(|p| p.event)
    })
}

fn name_of(dom: &Dom) -> String {
    dom.root
        .get_accessibility_info()
        .and_then(|a| a.accessibility_name.as_ref().map(|n| n.as_str().to_string()))
        .unwrap_or_default()
}

fn account() -> SidebarUser {
    SidebarUser::create(AzString::from("4e0c fcb4 e5f0"))
        .with_settings(AzString::from("Settings"))
        .with_sign_out(AzString::from("Sign out"))
}

fn workspace() -> Sidebar {
    let pages = SidebarSection::create(AzString::from(""))
        .with_row(SidebarRow::create(AzString::from("Servers")).with_icon(AzString::from("dns")).with_tag(1))
        .with_row(SidebarRow::create(AzString::from("Versions")).with_depth(1).with_in_rail(false).with_tag(2));
    Sidebar::create()
        .with_section(pages)
        .with_help(AzString::from("Help"))
        .with_status(SidebarStatus::badge(AzString::from("To look at"), AzString::from("2"), PieTone::Warning))
        .with_form(FormFactor::Desktop)
}

/// The parts of the foot, top to bottom.
fn foot_parts(dom: &Dom) -> Vec<&'static str> {
    first(dom, SIDEBAR_FOOT_CLASS)
        .map(|foot| {
            foot.children
                .as_ref()
                .iter()
                .map(|c| {
                    if has_class(c, SIDEBAR_HELP_CLASS) {
                        "help"
                    } else if has_class(c, SIDEBAR_USER_CLASS) {
                        "user"
                    } else if has_class(c, SIDEBAR_TOGGLE_CLASS) {
                        "toggle"
                    } else {
                        "status"
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_sidebar_without_a_user_has_no_user_area() {
    for state in [SidebarState::Expanded, SidebarState::Rail] {
        let dom = workspace().with_state(state).dom();
        assert!(first(&dom, SIDEBAR_USER_CLASS).is_none(), "{state:?}");
        assert_eq!(foot_parts(&dom), vec!["help", "status", "toggle"], "{state:?}");
    }
}

#[test]
fn a_user_with_no_label_and_no_button_is_not_drawn() {
    assert!(SidebarUser::default().is_empty());
    assert!(!account().is_empty());
    let dom = workspace().with_user(SidebarUser::default()).with_state(SidebarState::Expanded).dom();
    assert!(first(&dom, SIDEBAR_USER_CLASS).is_none());
}

#[test]
fn the_user_area_stands_under_help_and_over_the_status_slot_and_the_toggle_is_last() {
    let dom = workspace().with_user(account()).with_state(SidebarState::Expanded).dom();
    assert_eq!(foot_parts(&dom), vec!["help", "user", "status", "toggle"]);
}

#[test]
fn the_user_area_says_the_label_and_nothing_else_in_words() {
    let dom = workspace().with_user(account()).with_state(SidebarState::Expanded).dom();
    let user = first(&dom, SIDEBAR_USER_CLASS).expect("a user area");
    assert_eq!(text_of(user), "4e0c fcb4 e5f0", "a button of the user area is an icon, its words are its name");
    assert_eq!(name_of(user), "4e0c fcb4 e5f0");
    assert!(click_event(user).is_none(), "the label is a label, no button");
}

#[test]
fn the_settings_and_the_sign_out_are_named_buttons_that_report_their_own_kind() {
    let dom = workspace().with_user(account()).with_state(SidebarState::Expanded).dom();
    let settings = first(&dom, SIDEBAR_USER_SETTINGS_CLASS).expect("a settings button");
    let sign_out = first(&dom, SIDEBAR_USER_SIGN_OUT_CLASS).expect("a sign-out button");
    assert_eq!(name_of(settings), "Settings");
    assert_eq!(name_of(sign_out), "Sign out");
    assert_eq!(text_of(settings), "");
    assert_eq!(text_of(sign_out), "");
    let kind = |node: &Dom| click_event(node).expect("reports").kind;
    assert_eq!(kind(settings), SidebarEventKind::UserSettingsClicked);
    assert_eq!(kind(sign_out), SidebarEventKind::UserSignOutClicked);
    assert_eq!(click_event(sign_out).expect("reports").state, SidebarState::Expanded, "the state stays");
}

#[test]
fn a_button_without_words_is_left_out() {
    let only_label = SidebarUser::create(AzString::from("ada"));
    let dom = workspace().with_user(only_label).with_state(SidebarState::Expanded).dom();
    assert!(first(&dom, SIDEBAR_USER_CLASS).is_some());
    assert!(first(&dom, SIDEBAR_USER_SETTINGS_CLASS).is_none());
    assert!(first(&dom, SIDEBAR_USER_SIGN_OUT_CLASS).is_none());

    let only_sign_out = SidebarUser::create(AzString::from("")).with_sign_out(AzString::from("Sign out"));
    let dom = workspace().with_user(only_sign_out).with_state(SidebarState::Expanded).dom();
    assert!(first(&dom, SIDEBAR_USER_SETTINGS_CLASS).is_none());
    assert!(first(&dom, SIDEBAR_USER_SIGN_OUT_CLASS).is_some());
}

#[test]
fn the_rail_of_a_desktop_has_one_account_button_that_opens_the_sidebar() {
    let dom = workspace().with_user(account()).with_state(SidebarState::Rail).dom();
    assert_eq!(foot_parts(&dom), vec!["help", "user", "status", "toggle"]);
    let button = first(&dom, SIDEBAR_USER_CLASS).expect("an account button");
    assert_eq!(name_of(button), "4e0c fcb4 e5f0");
    let ev = click_event(button).expect("reports");
    assert_eq!((ev.kind, ev.state), (SidebarEventKind::StateChanged, SidebarState::Expanded));
    assert!(first(&dom, SIDEBAR_USER_SIGN_OUT_CLASS).is_none(), "nobody signs out by a slip on the rail");
    assert!(first(&dom, SIDEBAR_USER_SETTINGS_CLASS).is_none());
}

#[test]
fn the_rail_of_a_phone_leaves_the_account_to_the_drawer() {
    let phone = |state| workspace().with_user(account()).with_form(FormFactor::Phone).with_state(state).dom();
    assert!(first(&phone(SidebarState::Rail), SIDEBAR_USER_CLASS).is_none());
    let drawer = phone(SidebarState::Expanded);
    assert!(first(&drawer, SIDEBAR_USER_CLASS).is_some());
    assert!(first(&drawer, SIDEBAR_USER_SIGN_OUT_CLASS).is_some());
}

#[test]
fn the_account_button_of_the_rail_is_named_by_the_first_words_there_are() {
    let nameless = SidebarUser::create(AzString::from("")).with_sign_out(AzString::from("Sign out"));
    let dom = workspace().with_user(nameless).with_state(SidebarState::Rail).dom();
    assert_eq!(name_of(first(&dom, SIDEBAR_USER_CLASS).expect("an account button")), "Sign out");
}

#[test]
fn a_sub_page_row_without_a_triangle_is_shown_under_its_section_and_keeps_out_of_the_rail() {
    let open = workspace().with_state(SidebarState::Expanded).dom();
    assert_eq!(all(&open, SIDEBAR_ROW_CLASS).len(), 2, "both rows show: nothing folds");
    assert!(first(&open, SIDEBAR_DISCLOSURE_CLASS).is_none(), "a sub page has no triangle");
    let rail = workspace().with_state(SidebarState::Rail).dom();
    assert_eq!(all(&rail, SIDEBAR_BUTTON_CLASS).len(), 1, "the rail keeps the section's icon only");
}
