//! The one path from a plan to azul's `Sidebar`: what a plan says is what the widget is handed.

use azul::widgets::{SidebarCollab, SidebarStatusShape};

use super::*;
use crate::sidebar_rules::{tree, Glyph, Page, Pie, Sub, Tone};

extern "C" fn nothing(_: RefAny, _: azul::callbacks::CallbackInfo, _: SidebarEvent) -> azul::callbacks::Update {
    azul::callbacks::Update::DoNothing
}

fn place(state: SidebarState) -> Place {
    Place { state, form: FormFactor::Desktop, surface: SidebarSurface::Theme }
}

fn event(kind: SidebarEventKind, state: SidebarState) -> SidebarEvent {
    SidebarEvent { kind, index: 0, tag: 0, expand: true, state }
}

#[test]
fn a_default_row_of_the_plan_is_azuls_own_default_row() {
    let plain = Row { label: "Inbox".to_string(), ..Row::default() };
    assert_eq!(row(&plain), SidebarRow::create("Inbox"), "a plan that says nothing changes nothing of the widget's row");
}

#[test]
fn every_fact_of_a_row_reaches_the_widget() {
    let plan = Row {
        tag: 12,
        depth: 2,
        label: "Projects".to_string(),
        icon: "folder",
        badge: "329".to_string(),
        tooltip: "Projects, 329 unread".to_string(),
        dom_id: "nav-projects".to_string(),
        disclosure: Some(true),
        selected: true,
        in_rail: false,
        mark: Some(false),
        tint: Some((10, 20, 30)),
        pie: Some(Pie { fraction: 0.5, tone: Tone::Warning }),
        collab: Some(false),
        glyph: Some(Glyph { icon: "lock", tip: "Locked".to_string() }),
        accepts_drops: true,
        quiet: true,
    };
    let built = row(&plan);
    assert_eq!((built.tag, built.depth, built.selected, built.in_rail), (12, 2, true, false));
    assert_eq!((built.label.as_str(), built.icon.as_str(), built.badge.as_str()), ("Projects", "folder", "329"));
    assert_eq!((built.tooltip.as_str(), built.dom_id.as_str()), ("Projects, 329 unread", "nav-projects"));
    assert_eq!((built.has_children, built.expanded), (true, true));
    assert_eq!(built.mark, SidebarRowMark::Unchecked);
    assert_eq!(built.tint.into_option(), Some(ColorU::rgb(10, 20, 30)));
    assert!((built.pie_fraction - 0.5).abs() < 0.001);
    assert_eq!(built.pie_tone, PieTone::Warning);
    assert_eq!((built.status_icon.as_str(), built.status_tip.as_str()), ("lock", "Locked"));
    assert_eq!((built.accepts_drops, built.quiet), (true, true));
    assert_eq!(built.collab, SidebarCollab::Off);
    assert_eq!(row(&Row { collab: Some(true), ..Row::default() }).collab, SidebarCollab::On);
}

#[test]
fn a_sub_page_has_no_triangle_and_is_no_rail_button() {
    let pages = vec![Page {
        row: Row { label: "Servers".to_string(), icon: "dns", ..Row::default() },
        subs: vec![Sub { number: 1, label: "Versions".to_string() }, Sub { number: 2, label: "Keys".to_string() }],
    }];
    let built = rows(&tree(&pages, (0, 2), false));
    assert_eq!(built.len(), 3);
    assert!(built.iter().all(|row| !row.has_children), "nothing folds: every sub page shows");
    assert_eq!(built.iter().map(|row| row.depth).collect::<Vec<_>>(), [0, 1, 1]);
    assert_eq!(built.iter().map(|row| row.in_rail).collect::<Vec<_>>(), [true, false, false]);
    assert_eq!(built.iter().map(|row| row.selected).collect::<Vec<_>>(), [false, false, true]);
}

#[test]
fn a_section_folds_only_when_the_plan_says_so() {
    let fixed = section(&Section::fixed("Pages", vec![Row::page(1, "Overview", "dashboard")]));
    assert_eq!(fixed, SidebarSection::create("Pages").with_rows(vec![SidebarRow::create("Overview").with_icon("dashboard").with_tag(1)]));
    let folding = section(&Section::folding("Channels", Vec::new(), false));
    assert_eq!(folding, SidebarSection::create("Channels").with_rows(Vec::<SidebarRow>::new()).with_collapsible(false));
    assert_ne!(folding, SidebarSection::create("Channels").with_rows(Vec::<SidebarRow>::new()));
}

#[test]
fn a_tool_keeps_its_tag_state_place_group_and_swatch() {
    let plain = tool(&Tool::plain(4, "Compose", "edit"));
    assert_eq!(plain, SidebarQuickAction::create("Compose", "edit").with_tag(4));
    let bold = tool(&Tool {
        tag: 9,
        label: "Bold".to_string(),
        icon: "format_bold",
        state: ToolState::On,
        place: ToolPlace::Both,
        group: "Character".to_string(),
        swatch: Some((200, 0, 0, 128)),
    });
    assert_eq!((bold.tag, bold.state, bold.place), (9, SidebarQuickState::On, SidebarToolPlace::Both));
    assert_eq!(bold.group.as_str(), "Character");
    assert_eq!(bold.swatch.into_option(), Some(ColorU { r: 200, g: 0, b: 0, a: 128 }));
    assert_eq!(tool_state(ToolState::Disabled), SidebarQuickState::Disabled);
    assert_eq!(tool_state(ToolState::Off), SidebarQuickState::Off);
    assert_eq!(tool_place(ToolPlace::Zone), SidebarToolPlace::Zone);
}

#[test]
fn a_status_is_a_pie_or_a_badge_with_its_text_and_detail() {
    let sync = status(&Status::pie("Sync", 0.82, Tone::Busy).with_text("82 %"));
    assert_eq!(sync.shape, SidebarStatusShape::Pie);
    assert!((sync.fraction - 0.82).abs() < 0.001);
    assert_eq!((sync.label.as_str(), sync.text.as_str(), sync.tone), ("Sync", "82 %", PieTone::Busy));
    let unread = status(&Status::badge("Unread", "3", Tone::Danger).with_detail("3 unread"));
    assert_eq!(unread.shape, SidebarStatusShape::Badge);
    assert_eq!((unread.text.as_str(), unread.detail.as_str(), unread.tone), ("3", "3 unread", PieTone::Danger));
}

#[test]
fn the_whole_plan_is_the_whole_sidebar() {
    let plan = Plan {
        label: "Sections".to_string(),
        dom_id: "app-sidebar".to_string(),
        sections: vec![Section::fixed("", vec![Row::page(1, "Overview", "dashboard")])],
        tools: vec![Tool::plain(1, "New", "add")],
        statuses: vec![Status::badge("State", "2", Tone::Warning)],
        help: "Help".to_string(),
        user: User { label: "4f2a 91c0".to_string(), settings: "Settings".to_string(), sign_out: "Sign out".to_string() },
    };
    let built = build(&plan, &place(SidebarState::Rail), &RefAny::new(()), nothing);
    assert_eq!(built.sections.as_slice().len(), 1);
    assert_eq!(built.quick_access.as_slice().len(), 1);
    assert_eq!(built.statuses.as_slice().len(), 1);
    assert_eq!((built.label.as_str(), built.help.as_str(), built.dom_id.as_str()), ("Sections", "Help", "app-sidebar"));
    assert_eq!(built.user, SidebarUser::create("4f2a 91c0").with_settings("Settings").with_sign_out("Sign out"));
    assert_eq!((built.state, built.form, built.surface), (SidebarState::Rail, FormFactor::Desktop, SidebarSurface::Theme));
}

#[test]
fn a_plan_with_no_account_has_no_user_area() {
    let built = build(&Plan::default(), &place(SidebarState::Expanded), &RefAny::new(()), nothing);
    assert!(built.user.label.as_str().is_empty() && built.user.settings.as_str().is_empty() && built.user.sign_out.as_str().is_empty());
    assert!(built.help.as_str().is_empty() && built.quick_access.as_slice().is_empty());
}

#[test]
fn the_toggle_sets_the_state_it_reports() {
    let report = event(SidebarEventKind::StateChanged, SidebarState::Rail);
    assert_eq!(after_report(SidebarState::Expanded, &report, false), SidebarState::Rail);
    assert_eq!(after_report(SidebarState::Expanded, &report, true), SidebarState::Rail);
}

#[test]
fn a_choice_closes_a_phones_drawer_and_leaves_a_desktops_sidebar_open() {
    for kind in [
        SidebarEventKind::RowClicked,
        SidebarEventKind::HelpClicked,
        SidebarEventKind::QuickAction,
        SidebarEventKind::UserSettingsClicked,
        SidebarEventKind::UserSignOutClicked,
    ] {
        let report = event(kind, SidebarState::Expanded);
        assert_eq!(after_report(SidebarState::Expanded, &report, true), SidebarState::Rail, "{kind:?} on a phone");
        assert_eq!(after_report(SidebarState::Expanded, &report, false), SidebarState::Expanded, "{kind:?} on a desktop");
        assert_eq!(after_report(SidebarState::Rail, &report, true), SidebarState::Rail, "{kind:?} from the rail");
    }
}

#[test]
fn folding_a_section_or_a_folder_leaves_the_state_alone() {
    for kind in [SidebarEventKind::SectionToggled, SidebarEventKind::RowToggled] {
        let report = event(kind, SidebarState::Rail);
        assert_eq!(after_report(SidebarState::Expanded, &report, true), SidebarState::Expanded, "{kind:?}");
    }
}

#[test]
fn the_heading_of_a_section_reaches_the_widget() {
    let plan = Section { dom_id: "bar".to_string(), glyph: Some(Glyph { icon: "warning", tip: "Look".to_string() }), ..Section::folding("Mail", Vec::new(), false) };
    let built = section(&plan);
    assert_eq!((built.dom_id.as_str(), built.status_icon.as_str(), built.status_tip.as_str()), ("bar", "warning", "Look"));
    assert!(built.collapsible && !built.open);
    assert_eq!(section(&Section::fixed("Mail", Vec::new())), SidebarSection::create("Mail"));
}
