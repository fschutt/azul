//! The sidebar's plan: what the rows are, which are buttons of the rail, what a tag leads back to; the
//! rows of the list the Preview follows; the rules of the quick access, the sheets and the Preview.

use super::*;

fn words() -> Words {
    Words {
        smart_lists: "Smart lists".into(),
        lists: "Lists".into(),
        tags: "Tags".into(),
        new_list: "New list".into(),
    }
}

fn smart() -> Vec<SmartInput> {
    [
        ("Today", "today", 5),
        ("Upcoming", "date_range", 12),
        ("Scheduled", "event", 15),
        ("Flagged", "flag", 3),
        ("All", "inbox", 21),
        ("Completed", "task_alt", 0),
    ]
    .into_iter()
    .map(|(label, icon, count)| SmartInput {
        label: label.into(),
        icon,
        count,
    })
    .collect()
}

fn list(index: usize, name: &str, open: usize) -> ListInput {
    ListInput {
        index,
        name: name.into(),
        open,
        color: "#2f6fd6".into(),
    }
}

/// Release (alone), Azlin launch (Design, Website), Shopping (alone).
fn lists() -> Vec<ListEntry> {
    vec![
        ListEntry::List(list(0, "Release", 4)),
        ListEntry::Group {
            name: "Azlin launch".into(),
            open: 5,
            members: vec![list(1, "Design", 2), list(2, "Website", 3)],
        },
        ListEntry::List(list(3, "Shopping", 3)),
    ]
}

fn tags() -> Vec<(String, usize)> {
    vec![("errand".to_string(), 1), ("home".to_string(), 2)]
}

fn input<'a>(
    words: &'a Words,
    smart: &'a [SmartInput],
    lists: &'a [ListEntry],
    tags: &'a [(String, usize)],
    folded: &'a BTreeSet<String>,
    shown: Shown,
) -> NavInput<'a> {
    NavInput {
        words,
        smart,
        lists,
        tags,
        shown,
        folded,
        groups_open: [true, true, true],
    }
}

fn labels(section: &NavSection) -> Vec<&str> {
    section.rows.iter().map(|r| r.label.as_str()).collect()
}

fn planned(shown: Shown, folded: &BTreeSet<String>) -> Vec<NavSection> {
    plan(&input(&words(), &smart(), &lists(), &tags(), folded, shown))
}

// ---- tags ----

#[test]
fn a_tag_leads_back_to_its_target_for_every_kind_of_row() {
    for target in [
        NavTarget::Smart(0),
        NavTarget::Smart(SMART_COUNT - 1),
        NavTarget::List(0),
        NavTarget::List(MAX_LISTS - 1),
        NavTarget::Group(0),
        NavTarget::Group(MAX_GROUPS - 1),
        NavTarget::Tag(0),
        NavTarget::Tag(MAX_TAGS - 1),
        NavTarget::NewList,
    ] {
        assert_eq!(target_of(tag_of(target)), Some(target), "{target:?}");
    }
}

#[test]
fn zero_and_a_number_no_row_has_lead_nowhere() {
    assert_eq!(target_of(0), None);
    assert_eq!(target_of(SMART_BASE + SMART_COUNT), None);
    assert_eq!(target_of(LIST_BASE - 1), None);
    assert_eq!(target_of(LIST_BASE + MAX_LISTS), None);
    assert_eq!(target_of(GROUP_BASE + MAX_GROUPS), None);
    assert_eq!(target_of(TAG_BASE + MAX_TAGS), None);
    assert_eq!(target_of(NEW_LIST_TAG - 1), None);
    assert_eq!(target_of(NEW_LIST_TAG + 1), None);
    assert_eq!(target_of(usize::MAX), None);
}

#[test]
fn a_place_past_the_limit_is_held_to_the_last_tag_of_its_range() {
    assert_eq!(tag_of(NavTarget::List(usize::MAX)), tag_of(NavTarget::List(MAX_LISTS - 1)));
    assert_eq!(tag_of(NavTarget::Group(usize::MAX)), tag_of(NavTarget::Group(MAX_GROUPS - 1)));
    assert_eq!(tag_of(NavTarget::Tag(usize::MAX)), tag_of(NavTarget::Tag(MAX_TAGS - 1)));
    assert_eq!(tag_of(NavTarget::Smart(99)), tag_of(NavTarget::Smart(SMART_COUNT - 1)));
}

// the ranges of the tags do not overlap (constants: checked when this is compiled)
const _: () = assert!(SMART_BASE + SMART_COUNT <= LIST_BASE);
const _: () = assert!(LIST_BASE + MAX_LISTS <= GROUP_BASE);
const _: () = assert!(GROUP_BASE + MAX_GROUPS <= TAG_BASE);
const _: () = assert!(TAG_BASE + MAX_TAGS <= NEW_LIST_TAG);

#[test]
fn the_crumb_of_the_location_shows_all_and_all_is_the_fifth_smart_list() {
    assert_eq!(SMART_ALL, 4);
    assert_eq!(target_of(tag_of(NavTarget::Smart(SMART_ALL))), Some(NavTarget::Smart(4)));
}

// ---- badges and colors ----

#[test]
fn a_count_is_a_badge_and_none_is_no_badge() {
    assert_eq!(badge(0), "");
    assert_eq!(badge(12), "12");
}

#[test]
fn a_color_is_read_from_its_hex_and_nothing_else() {
    assert_eq!(hex_rgb("#2f6fd6"), Some((0x2f, 0x6f, 0xd6)));
    assert_eq!(hex_rgb(" #ffffff "), Some((255, 255, 255)));
    assert_eq!(hex_rgb("2f6fd6"), None, "no hash");
    assert_eq!(hex_rgb("#2f6"), None, "short");
    assert_eq!(hex_rgb("#2f6fdg"), None, "not hex");
    assert_eq!(hex_rgb("#2f6fd\u{e9}"), None, "not ascii");
    assert_eq!(hex_rgb(""), None);
}

// ---- the plan ----

#[test]
fn the_sidebar_has_the_smart_lists_the_lists_and_the_tags() {
    let sections = planned(Shown::Smart(0), &BTreeSet::new());
    let kinds: Vec<SectionKind> = sections.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, vec![SectionKind::Smart, SectionKind::Lists, SectionKind::Tags]);
    assert_eq!(sections[0].title, "Smart lists");
    assert_eq!(
        labels(&sections[0]),
        vec!["Today", "Upcoming", "Scheduled", "Flagged", "All", "Completed"]
    );
    assert_eq!(
        labels(&sections[1]),
        vec!["Release", "Azlin launch", "Design", "Website", "Shopping", "New list"]
    );
    assert_eq!(labels(&sections[2]), vec!["#errand", "#home"]);
}

#[test]
fn every_row_carries_its_count_and_a_list_without_tasks_carries_none() {
    let sections = planned(Shown::Smart(0), &BTreeSet::new());
    let badges: Vec<&str> = sections[0].rows.iter().map(|r| r.badge.as_str()).collect();
    assert_eq!(badges, vec!["5", "12", "15", "3", "21", ""], "Completed shows no count");
    let list_badges: Vec<&str> = sections[1].rows.iter().map(|r| r.badge.as_str()).collect();
    assert_eq!(list_badges, vec!["4", "5", "2", "3", "3", ""], "a group shows the sum of its lists");
    let none = vec![ListEntry::List(list(0, "Empty", 0))];
    let sections = plan(&input(&words(), &smart(), &none, &[], &BTreeSet::new(), Shown::Smart(0)));
    assert_eq!(sections[1].rows[0].badge, "");
}

#[test]
fn the_row_of_what_is_shown_is_the_selected_one() {
    let selected = |sections: &[NavSection]| -> Vec<String> {
        sections
            .iter()
            .flat_map(|s| s.rows.iter().filter(|r| r.selected).map(|r| r.label.clone()))
            .collect()
    };
    let folded = BTreeSet::new();
    assert_eq!(selected(&planned(Shown::Smart(0), &folded)), vec!["Today"]);
    assert_eq!(selected(&planned(Shown::Smart(4), &folded)), vec!["All"]);
    assert_eq!(selected(&planned(Shown::List(2), &folded)), vec!["Website"]);
    assert_eq!(selected(&planned(Shown::List(3), &folded)), vec!["Shopping"]);
    assert_eq!(selected(&planned(Shown::Tag(1), &folded)), vec!["#home"]);
    assert!(selected(&planned(Shown::Search, &folded)).is_empty(), "a search lights no row");
}

#[test]
fn a_folded_group_hides_its_lists_and_keeps_every_tag() {
    let folded: BTreeSet<String> = ["Azlin launch".to_string()].into_iter().collect();
    let sections = planned(Shown::Smart(0), &folded);
    assert_eq!(labels(&sections[1]), vec!["Release", "Azlin launch", "Shopping", "New list"]);
    let group = &sections[1].rows[1];
    assert_eq!(group.disclosure, Some(false), "folded: its triangle points right");
    assert_eq!(group.tag, tag_of(NavTarget::Group(0)));
    // a list keeps its tag whether its group is open or not
    let open = planned(Shown::Smart(0), &BTreeSet::new());
    let shopping = |sections: &[NavSection]| sections[1].rows.iter().find(|r| r.label == "Shopping").map(|r| r.tag);
    assert_eq!(shopping(&open), shopping(&sections));
    assert_eq!(shopping(&open), Some(tag_of(NavTarget::List(3))));
}

#[test]
fn a_group_row_has_a_triangle_and_its_lists_stand_one_step_in() {
    let sections = planned(Shown::Smart(0), &BTreeSet::new());
    let rows = &sections[1].rows;
    assert_eq!(rows[1].disclosure, Some(true));
    assert_eq!(rows[1].icon, "folder");
    assert_eq!((rows[2].depth, rows[3].depth), (1, 1));
    assert_eq!((rows[0].depth, rows[4].depth), (0, 0));
    assert!(rows.iter().filter(|r| r.disclosure.is_some()).count() == 1);
}

#[test]
fn the_rail_has_the_smart_lists_the_lists_and_the_groups_but_no_list_in_a_group_and_no_tag() {
    let sections = planned(Shown::Smart(0), &BTreeSet::new());
    assert!(sections[0].rows.iter().all(|r| r.in_rail));
    let rail: Vec<&str> = sections[1].rows.iter().filter(|r| r.in_rail).map(|r| r.label.as_str()).collect();
    assert_eq!(rail, vec!["Release", "Azlin launch", "Shopping"], "the row New list is no button of the rail");
    assert!(sections[2].rows.iter().all(|r| !r.in_rail));
}

#[test]
fn a_list_icon_wears_its_color_and_the_other_rows_none() {
    let sections = planned(Shown::Smart(0), &BTreeSet::new());
    assert_eq!(sections[1].rows[0].tint, Some((0x2f, 0x6f, 0xd6)));
    assert_eq!(sections[1].rows[1].tint, None, "a group has no color");
    assert!(sections[0].rows.iter().all(|r| r.tint.is_none()));
    let odd = vec![ListEntry::List(ListInput {
        color: "blue".into(),
        ..list(0, "Odd", 1)
    })];
    let sections = plan(&input(&words(), &smart(), &odd, &[], &BTreeSet::new(), Shown::Smart(0)));
    assert_eq!(sections[1].rows[0].tint, None, "a color that is no hex is no tint");
}

#[test]
fn new_list_is_the_last_row_of_the_lists_with_its_own_icon_and_tag() {
    let sections = planned(Shown::Smart(0), &BTreeSet::new());
    let row = sections[1].rows.last().expect("a last row");
    assert_eq!(row.label, "New list");
    assert_eq!(row.icon, "playlist_add");
    assert_eq!((row.depth, row.badge.as_str(), row.selected, row.tint), (0, "", false, None));
    assert_eq!(target_of(row.tag), Some(NavTarget::NewList));
    assert!(!accepts_drops(row.tag), "no task is dropped on it");
    assert_eq!(drop_effect(Some(NavTarget::NewList)), DropEffect::Nothing);
    // a shown search or list never lights it
    for shown in [Shown::Search, Shown::List(0), Shown::Tag(0)] {
        assert!(!planned(shown, &BTreeSet::new())[1].rows.last().is_some_and(|r| r.selected));
    }
}

#[test]
fn the_sections_know_whether_they_are_open_and_which_group_each_is() {
    let words = words();
    let (smart, lists, tags) = (smart(), lists(), tags());
    let folded = BTreeSet::new();
    let mut i = input(&words, &smart, &lists, &tags, &folded, Shown::Smart(0));
    i.groups_open = [true, false, true];
    let sections = plan(&i);
    assert_eq!(sections.iter().map(|s| s.open).collect::<Vec<_>>(), vec![true, false, true]);
    assert_eq!(group_of(&sections, 0), Some(0));
    assert_eq!(group_of(&sections, 1), Some(1));
    assert_eq!(group_of(&sections, 2), Some(2));
    assert_eq!(group_of(&sections, 3), None);
}

#[test]
fn without_tags_that_section_is_left_out_and_the_lists_section_stays_for_its_new_list_row() {
    let words = words();
    let smart = smart();
    let folded = BTreeSet::new();
    let only_tags = vec![("a".to_string(), 1)];
    let sections = plan(&input(&words, &smart, &[], &only_tags, &folded, Shown::Smart(0)));
    let kinds: Vec<SectionKind> = sections.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, vec![SectionKind::Smart, SectionKind::Lists, SectionKind::Tags]);
    assert_eq!(group_of(&sections, 1), Some(1));
    assert_eq!(group_of(&sections, 2), Some(2));
    let nothing = plan(&input(&words, &smart, &[], &[], &folded, Shown::Smart(0)));
    let kinds: Vec<SectionKind> = nothing.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, vec![SectionKind::Smart, SectionKind::Lists]);
    assert_eq!(labels(&nothing[1]), vec!["New list"], "no list yet: the row alone");
}

#[test]
fn more_lists_than_the_limit_are_dropped_and_counted() {
    let many: Vec<ListEntry> = (0..MAX_LISTS + 5).map(|i| ListEntry::List(list(i, "L", 1))).collect();
    let words = words();
    let smart = smart();
    let folded = BTreeSet::new();
    let sections = plan(&input(&words, &smart, &many, &[], &folded, Shown::Smart(0)));
    assert_eq!(sections[1].rows.len(), MAX_LISTS + 1, "the lists up to the limit and the row New list");
    assert_eq!(lists_dropped(MAX_LISTS + 5), 5);
    assert_eq!(lists_dropped(3), 0);
}

#[test]
fn a_tag_is_shown_with_its_hash() {
    let sections = planned(Shown::Smart(0), &BTreeSet::new());
    assert_eq!(sections[2].rows[0].label, "#errand");
    assert_eq!(sections[2].rows[0].icon, "sell");
}

// ---- the rail's quick access ----

#[test]
fn the_most_used_quick_button_is_the_last_one() {
    assert_eq!(QUICK.last(), Some(&Quick::NewTask));
    assert_eq!(QUICK.first(), Some(&Quick::Search));
}

#[test]
fn a_quick_tag_leads_back_to_its_button() {
    for quick in QUICK {
        assert_eq!(quick_of(quick_tag(quick)), Some(quick));
    }
    assert_eq!(quick_of(0), None);
    assert_eq!(quick_of(QUICK.len() + 1), None);
}

#[test]
fn the_buttons_that_act_on_a_task_wait_while_none_is_selected() {
    let state_of = |plan: &[QuickPlan], quick: Quick| plan.iter().find(|p| p.quick == quick).map(|p| p.state);
    let none = quick_plan(QuickInput { selected: false, flagged: false, done: false });
    assert_eq!(state_of(&none, Quick::Flag), Some(QuickState::Disabled));
    assert_eq!(state_of(&none, Quick::Complete), Some(QuickState::Disabled));
    assert_eq!(state_of(&none, Quick::Search), Some(QuickState::Plain));
    assert_eq!(state_of(&none, Quick::NewTask), Some(QuickState::Plain));
    let one = quick_plan(QuickInput { selected: true, flagged: false, done: false });
    assert_eq!(state_of(&one, Quick::Flag), Some(QuickState::Off));
    assert_eq!(state_of(&one, Quick::Complete), Some(QuickState::Off));
}

#[test]
fn a_flagged_or_completed_task_shows_its_button_pressed() {
    let on = quick_plan(QuickInput { selected: true, flagged: true, done: true });
    let state_of = |quick: Quick| on.iter().find(|p| p.quick == quick).map(|p| p.state);
    assert_eq!(state_of(Quick::Flag), Some(QuickState::On));
    assert_eq!(state_of(Quick::Complete), Some(QuickState::On));
}

// ---- the task's sheet ----

#[test]
fn the_destructive_row_of_the_sheet_is_the_last_and_the_only_one() {
    assert_eq!(SHEET.last().map(|r| (r.action, r.danger)), Some((SheetAction::Delete, true)));
    assert_eq!(SHEET.iter().filter(|r| r.danger).count(), 1);
}

#[test]
fn a_sheet_tag_leads_back_to_its_row() {
    for (i, row) in SHEET.iter().enumerate() {
        assert_eq!(sheet_row_of(sheet_tag(i)).map(|r| r.action), Some(row.action));
    }
    assert_eq!(sheet_row_of(0).map(|r| r.action), None);
    assert_eq!(sheet_row_of(SHEET.len() + 1).map(|r| r.action), None);
}

#[test]
fn the_complete_and_flag_rows_say_what_a_tap_does_now() {
    assert_eq!(complete_row(false), ("task_alt", "aztasks-cmd-complete"));
    assert_eq!(complete_row(true), ("undo", "aztasks-open-again"));
    assert_eq!(flag_row(false), ("outlined_flag", "aztasks-cmd-flag"));
    assert_eq!(flag_row(true), ("flag", "aztasks-unflag"));
}

// ---- File's `...` ----

#[test]
fn files_old_items_are_all_behind_the_more_button_once_each() {
    // (a phone has no keys to name and no window to close: those two are the menu's alone)
    let named = |a| MORE.iter().any(|r| matches!(r, MoreRow::Item { action, .. } if *action == a));
    assert!(named(MoreAction::Shortcuts) && named(MoreAction::Close));
    let actions: Vec<MoreAction> = more_sheet_rows().into_iter().map(|row| row.2).collect();
    assert_eq!(
        actions,
        vec![
            MoreAction::NewList,
            MoreAction::Import,
            MoreAction::ImportOther,
            MoreAction::Export,
            MoreAction::Settings,
            MoreAction::About,
        ]
    );
    // a separator never opens or closes the menu and never stands twice in a row
    assert!(matches!(MORE.first(), Some(MoreRow::Item { .. })));
    assert!(matches!(MORE.last(), Some(MoreRow::Item { .. })));
    assert!(MORE.windows(2).all(|w| !(matches!(w[0], MoreRow::Separator) && matches!(w[1], MoreRow::Separator))));
}

#[test]
fn a_more_tag_leads_back_to_its_action_and_the_lines_are_no_rows() {
    for (i, (_, _, action)) in more_sheet_rows().into_iter().enumerate() {
        assert_eq!(more_of(more_tag(i)), Some(action));
    }
    assert_eq!(more_of(0), None);
    assert_eq!(more_of(more_sheet_rows().len() + 1), None);
}

#[test]
fn only_the_export_needs_tasks() {
    assert!(needs_tasks(MoreAction::Export));
    for action in [MoreAction::NewList, MoreAction::Import, MoreAction::Settings, MoreAction::Close] {
        assert!(!needs_tasks(action), "{action:?}");
    }
}

// ---- the place ----

#[test]
fn the_place_is_the_crumb_over_the_big_name_and_a_list_in_a_group_has_its_group_between() {
    let place = place_of("Tasks", "", "Today");
    assert_eq!(place.trail, vec![("Tasks".to_string(), tag_of(NavTarget::Smart(SMART_ALL)))]);
    assert_eq!(place.name, "Today");
    let place = place_of("Tasks", "Azlin launch", "Design");
    assert_eq!(
        place.trail,
        vec![
            ("Tasks".to_string(), tag_of(NavTarget::Smart(SMART_ALL))),
            ("Azlin launch".to_string(), 0)
        ]
    );
    assert_eq!(place.name, "Design");
}

// ---- the rows the Preview follows ----

fn section(has_title: bool, completed: bool, tasks: &[usize]) -> SectionInfo {
    SectionInfo {
        has_title,
        completed,
        tasks: tasks.to_vec(),
    }
}

#[test]
fn a_titled_section_has_a_header_row_and_an_untitled_one_has_none() {
    let (built, left) = plan_list(&[section(true, false, &[3, 4]), section(false, false, &[7])], false, MAX_ROWS);
    assert_eq!(left, 0);
    assert_eq!(rows_of(&built), vec![None, Some(3), Some(4), Some(7)]);
}

#[test]
fn the_completed_section_always_has_its_fold_row_and_shows_its_tasks_only_unfolded() {
    let sections = [section(false, false, &[0]), section(true, true, &[5, 6])];
    let (folded, _) = plan_list(&sections, false, MAX_ROWS);
    assert_eq!(rows_of(&folded), vec![Some(0), None], "the fold row stays, the tasks are folded away");
    let (open, _) = plan_list(&sections, true, MAX_ROWS);
    assert_eq!(rows_of(&open), vec![Some(0), None, Some(5), Some(6)]);
    // a completed section with no title is still folded by its row
    let (bare, _) = plan_list(&[section(false, true, &[1])], false, MAX_ROWS);
    assert_eq!(rows_of(&bare), vec![None]);
}

#[test]
fn rows_past_the_limit_are_left_out_and_counted_not_folded() {
    let sections = [section(true, false, &[0, 1, 2]), section(true, false, &[3, 4])];
    let (built, left) = plan_list(&sections, false, 4);
    assert_eq!(left, 1);
    assert_eq!(rows_of(&built), vec![None, Some(0), Some(1), Some(2), None, Some(3)]);
    let (none, left) = plan_list(&sections, false, 0);
    assert_eq!(left, 5);
    assert_eq!(rows_of(&none), vec![None, None], "the headers stay");
}

#[test]
fn a_folded_completed_section_leaves_nothing_out() {
    let (_, left) = plan_list(&[section(true, true, &[1, 2, 3])], false, 1);
    assert_eq!(left, 0);
}

#[test]
fn the_row_of_a_task_is_its_place_among_headers_and_tasks() {
    let rows = vec![None, Some(3), Some(4), None, Some(7)];
    assert_eq!(row_of(&rows, 3), Some(1));
    assert_eq!(row_of(&rows, 7), Some(4));
    assert_eq!(row_of(&rows, 9), None);
    assert_eq!(order_of(&rows), vec![3, 4, 7]);
}

#[test]
fn an_arrow_key_steps_to_the_next_task_and_the_ends_hold() {
    let order = [3, 4, 7];
    assert_eq!(step(&order, Some(3), true), Some(4));
    assert_eq!(step(&order, Some(7), true), Some(7), "the end holds");
    assert_eq!(step(&order, Some(3), false), Some(3), "the start holds");
    assert_eq!(step(&order, Some(7), false), Some(4));
    assert_eq!(step(&order, None, true), Some(3), "with none selected, the first");
    assert_eq!(step(&order, Some(99), false), Some(3), "a task outside the list: the first");
    assert_eq!(step(&[], Some(1), true), None);
}

// ---- the Preview ----

#[test]
fn a_desktops_dock_stays_while_the_switch_is_on_and_a_phones_pane_waits_for_a_choice() {
    assert!(preview_open(true, false, 0, false), "a desktop's dock says what to do");
    assert!(preview_open(true, false, 3, false));
    assert!(!preview_open(false, false, 3, false), "the View tab switched it off");
    assert!(!preview_open(true, true, 0, false), "a phone has no pane over nothing");
    assert!(preview_open(true, true, 1, false));
    assert!(preview_open(true, true, 0, true), "a list's settings are something to show");
    assert!(!preview_open(false, true, 1, true));
}

#[test]
fn the_details_are_within_what_the_widget_holds_and_each_kind_stands_once() {
    assert!(DETAILS.len() <= 6, "the widget holds six (?) buttons");
    for (i, a) in DETAILS.iter().enumerate() {
        for b in &DETAILS[i + 1..] {
            assert_ne!(a.kind, b.kind);
            assert_ne!(a.icon, b.icon, "a phone shows icons only: they must differ");
            assert_ne!(a.label, b.label);
        }
    }
}

// ---- the sample ----

#[test]
fn the_sample_waits_for_the_load_fills_an_empty_folder_and_never_twice() {
    assert_eq!(sample_step(false, 0), SampleStep::AfterLoad);
    assert_eq!(sample_step(false, 9), SampleStep::AfterLoad);
    assert_eq!(sample_step(true, 0), SampleStep::Add);
    assert_eq!(sample_step(true, 1), SampleStep::Skip);
}

// ---- the layouts ----

#[test]
fn a_board_shows_only_for_a_list_and_the_month_only_for_scheduled() {
    assert_eq!(layout_now(true, false, true, false), Layout::Board);
    assert_eq!(layout_now(true, false, false, true), Layout::List, "the month switch is Scheduled's");
    assert_eq!(layout_now(false, true, false, true), Layout::Month);
    assert_eq!(layout_now(false, true, true, false), Layout::List, "the board switch is a list's");
    assert_eq!(layout_now(false, false, true, true), Layout::List, "Today has only the list");
}

#[test]
fn a_layout_says_why_it_cannot_be_chosen() {
    assert_eq!(layout_why_not(Layout::List, false, false), None);
    assert_eq!(layout_why_not(Layout::Board, true, false), None);
    assert_eq!(layout_why_not(Layout::Board, false, true), Some("aztasks-layout-board-needs-list"));
    assert_eq!(layout_why_not(Layout::Month, false, true), None);
    assert_eq!(layout_why_not(Layout::Month, true, false), Some("aztasks-layout-month-needs-scheduled"));
    assert_eq!(LAYOUTS, [Layout::List, Layout::Board, Layout::Month]);
}

// ---- a phone's planned month and board ----

#[test]
fn a_day_draws_a_dot_per_task_up_to_three_and_then_a_plus() {
    assert_eq!(dots_of(0), (0, false));
    assert_eq!(dots_of(1), (1, false));
    assert_eq!(dots_of(MONTH_DOTS), (MONTH_DOTS, false));
    assert_eq!(dots_of(MONTH_DOTS + 1), (MONTH_DOTS, true));
    assert_eq!(dots_of(500), (MONTH_DOTS, true));
}

#[test]
fn a_swipe_moves_one_column_and_the_ends_stop_it() {
    assert_eq!(column_step(0, 1, 3), 1);
    assert_eq!(column_step(1, 1, 3), 2);
    assert_eq!(column_step(2, 1, 3), 2, "the last column stops a swipe to the right");
    assert_eq!(column_step(1, -1, 3), 0);
    assert_eq!(column_step(0, -1, 3), 0, "the first column stops a swipe to the left");
    assert_eq!(column_step(7, 0, 3), 2, "a column that is not there is the last");
    assert_eq!(column_step(0, 5, 3), 2);
    assert_eq!(column_step(0, 1, 0), 0, "no columns: nowhere to go");
}

#[test]
fn the_start_row_says_what_a_tap_does_now_and_is_only_for_an_open_task_on_the_board() {
    assert_eq!(start_row(false), ("play_arrow", "aztasks-cmd-start"));
    assert_eq!(start_row(true), ("arrow_back", "aztasks-back-to-todo"));
    assert!(sheet_has(SheetAction::Start, true, false));
    assert!(!sheet_has(SheetAction::Start, false, false), "no board, no Doing to start into");
    assert!(!sheet_has(SheetAction::Start, true, true), "a completed task is opened again by the Complete row");
    for action in [SheetAction::Complete, SheetAction::Flag, SheetAction::Today, SheetAction::Tomorrow, SheetAction::MoveTo, SheetAction::Delete] {
        assert!(sheet_has(action, false, false) && sheet_has(action, true, true), "{action:?}");
    }
}

// ---- what a drop on a row of the sidebar does ----

#[test]
fn a_drop_on_a_list_moves_on_a_tag_tags_and_the_smart_lists_date_flag_and_complete() {
    assert_eq!(drop_effect(target_of(tag_of(NavTarget::List(3)))), DropEffect::MoveTo(3));
    assert_eq!(drop_effect(target_of(tag_of(NavTarget::Tag(7)))), DropEffect::Tag(7));
    assert_eq!(drop_effect(Some(NavTarget::Smart(SMART_TODAY))), DropEffect::DueToday);
    assert_eq!(drop_effect(Some(NavTarget::Smart(SMART_UPCOMING))), DropEffect::DueTomorrow);
    assert_eq!(drop_effect(Some(NavTarget::Smart(SMART_SCHEDULED))), DropEffect::DueTomorrow);
    assert_eq!(drop_effect(Some(NavTarget::Smart(SMART_FLAGGED))), DropEffect::Flag);
    assert_eq!(drop_effect(Some(NavTarget::Smart(SMART_COMPLETED))), DropEffect::Complete);
}

#[test]
fn all_a_group_and_a_row_that_is_none_take_nothing() {
    assert_eq!(drop_effect(Some(NavTarget::Smart(SMART_ALL))), DropEffect::Nothing);
    assert_eq!(drop_effect(Some(NavTarget::Group(0))), DropEffect::Nothing);
    assert_eq!(drop_effect(None), DropEffect::Nothing);
}

#[test]
fn a_row_accepts_drops_exactly_where_a_drop_does_something() {
    for place in 0..SMART_COUNT {
        let tag = tag_of(NavTarget::Smart(place));
        assert_eq!(accepts_drops(tag), place != SMART_ALL, "smart list {place}");
    }
    assert!(accepts_drops(tag_of(NavTarget::List(0))));
    assert!(accepts_drops(tag_of(NavTarget::Tag(0))));
    assert!(!accepts_drops(tag_of(NavTarget::Group(0))));
    assert!(!accepts_drops(0), "a tag no row has");
}
