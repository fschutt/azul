//! The sidebar's plan: what the rows are, which are buttons of the rail, what a tag leads back to.

use super::*;

fn words() -> Words {
    Words {
        all: "All notes".into(),
        pinned: "Pinned".into(),
        trash: "Trash".into(),
        notebooks: "Notebooks".into(),
        tags: "Tags".into(),
        pages: "Pages in Design".into(),
        no_pages: "No pages".into(),
        more_pages: "more pages".into(),
    }
}

fn nb(path: &str, count: usize, depth: usize, has_children: bool) -> NotebookRow {
    NotebookRow {
        path: path.into(),
        name: path.rsplit('/').next().unwrap_or(path).into(),
        count,
        depth,
        has_children,
    }
}

/// Home (Recipes), Notes, Work (Design, Release).
fn notebooks() -> Vec<NotebookRow> {
    vec![
        nb("Home", 4, 0, true),
        nb("Home/Recipes", 4, 1, false),
        nb("Notes", 2, 0, false),
        nb("Work", 14, 0, true),
        nb("Work/Design", 12, 1, false),
        nb("Work/Release", 2, 1, false),
    ]
}

fn page(title: &str, pinned: bool) -> PageRow {
    PageRow {
        title: title.into(),
        pinned,
    }
}

fn open_all() -> BTreeSet<String> {
    ["Home", "Work"].into_iter().map(String::from).collect()
}

fn input<'a>(
    words: &'a Words,
    notebooks: &'a [NotebookRow],
    tags: &'a [(String, usize)],
    pages: &'a [PageRow],
    expanded: &'a BTreeSet<String>,
) -> NavInput<'a> {
    NavInput {
        words,
        counts: (20, 2, 1),
        notebooks,
        tags,
        shown: Shown::Notebook(4),
        pages,
        open_page: Some(0),
        expanded,
        groups_open: [true, true, true],
        phone: false,
    }
}

fn labels(section: &NavSection) -> Vec<&str> {
    section.rows.iter().map(|r| r.label.as_str()).collect()
}

// ---- tags ----

#[test]
fn a_tag_leads_back_to_its_target_for_every_kind_of_row() {
    for target in [
        NavTarget::All,
        NavTarget::Pinned,
        NavTarget::Trash,
        NavTarget::Notebook(0),
        NavTarget::Notebook(5),
        NavTarget::Notebook(MAX_NOTEBOOKS - 1),
        NavTarget::Tag(0),
        NavTarget::Tag(MAX_TAGS - 1),
        NavTarget::Page(0),
        NavTarget::Page(MAX_PAGES - 1),
    ] {
        assert_eq!(target_of(tag_of(target)), Some(target), "{target:?}");
    }
}

#[test]
fn zero_the_more_pages_row_and_a_number_no_row_has_lead_nowhere() {
    assert_eq!(target_of(0), None);
    assert_eq!(target_of(MORE_PAGES_TAG), None);
    assert_eq!(target_of(4), None);
    assert_eq!(target_of(NOTEBOOK_BASE - 1), None);
    assert_eq!(target_of(NOTEBOOK_BASE + MAX_NOTEBOOKS), None);
    assert_eq!(target_of(TAG_BASE + MAX_TAGS), None);
    assert_eq!(target_of(usize::MAX), None);
}

#[test]
fn a_count_past_the_limit_is_held_to_the_last_tag_of_its_range() {
    assert_eq!(tag_of(NavTarget::Notebook(usize::MAX)), tag_of(NavTarget::Notebook(MAX_NOTEBOOKS - 1)));
    assert_eq!(tag_of(NavTarget::Page(usize::MAX)), tag_of(NavTarget::Page(MAX_PAGES - 1)));
    assert_eq!(tag_of(NavTarget::Tag(usize::MAX)), tag_of(NavTarget::Tag(MAX_TAGS - 1)));
}

// the ranges of the tags do not overlap (constants: checked when this is compiled)
const _: () = assert!(NOTEBOOK_BASE + MAX_NOTEBOOKS <= TAG_BASE);
const _: () = assert!(TAG_BASE + MAX_TAGS <= PAGE_BASE);
const _: () = assert!(PAGE_BASE + MAX_PAGES <= MORE_PAGES_TAG);
const _: () = assert!(TRASH_TAG < NOTEBOOK_BASE);

// ---- the notebooks that show ----

#[test]
fn a_closed_notebook_hides_its_sections_and_keeps_every_tag() {
    let list = notebooks();
    let open = open_all();
    assert_eq!(visible_notebooks(&list, &open), vec![0, 1, 2, 3, 4, 5]);
    let work_only: BTreeSet<String> = ["Work".to_string()].into_iter().collect();
    assert_eq!(visible_notebooks(&list, &work_only), vec![0, 2, 3, 4, 5], "Home is closed: Recipes is hidden");
    assert_eq!(visible_notebooks(&list, &BTreeSet::new()), vec![0, 2, 3], "everything closed: the top level");
}

#[test]
fn a_notebook_nested_two_deep_closes_with_the_one_above_it() {
    let list = vec![
        nb("A", 3, 0, true),
        nb("A/B", 3, 1, true),
        nb("A/B/C", 3, 2, false),
        nb("D", 0, 0, false),
    ];
    let a_open: BTreeSet<String> = ["A".to_string()].into_iter().collect();
    assert_eq!(visible_notebooks(&list, &a_open), vec![0, 1, 3], "B is closed: C is hidden");
    let both: BTreeSet<String> = ["A".to_string(), "A/B".to_string()].into_iter().collect();
    assert_eq!(visible_notebooks(&list, &both), vec![0, 1, 2, 3]);
    // A closed while B is "open" in the set: B's open state is kept for later, C stays hidden
    let b_only: BTreeSet<String> = ["A/B".to_string()].into_iter().collect();
    assert_eq!(visible_notebooks(&list, &b_only), vec![0, 3]);
}

// ---- the plan ----

#[test]
fn the_sections_are_the_library_the_notebooks_the_pages_of_the_shown_section_and_the_tags() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let tags = vec![("plan".to_string(), 3)];
    let pages = vec![page("Release notes", false)];
    let sections = plan(&input(&w, &list, &tags, &pages, &open));
    let kinds: Vec<SectionKind> = sections.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, vec![SectionKind::Library, SectionKind::Notebooks, SectionKind::Pages, SectionKind::Tags]);
    assert_eq!(sections[0].title, "", "the library has no title row");
    assert_eq!(sections[0].open, None);
    assert_eq!(sections[1].title, "Notebooks");
    assert_eq!(sections[2].title, "Pages in Design");
    assert_eq!(sections[3].title, "Tags");
    assert!(sections[1..].iter().all(|s| s.open == Some(true)));
}

#[test]
fn the_library_rows_say_their_counts_and_the_shown_one_is_selected() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let mut i = input(&w, &list, &[], &[], &open);
    i.shown = Shown::Pinned;
    let sections = plan(&i);
    let library = &sections[0];
    assert_eq!(labels(library), vec!["All notes", "Pinned", "Trash"]);
    let badges: Vec<&str> = library.rows.iter().map(|r| r.badge.as_str()).collect();
    assert_eq!(badges, vec!["20", "2", "1"]);
    let selected: Vec<bool> = library.rows.iter().map(|r| r.selected).collect();
    assert_eq!(selected, vec![false, true, false]);
    assert!(library.rows.iter().all(|r| r.in_rail), "the library is the rail's navigation");
    assert_eq!(library.rows[0].tag, tag_of(NavTarget::All));
}

#[test]
fn a_row_without_pages_carries_no_zero() {
    assert_eq!(badge(0), "");
    assert_eq!(badge(7), "7");
    let (w, list, open) = (words(), vec![nb("Empty", 0, 0, false)], BTreeSet::new());
    let mut i = input(&w, &list, &[], &[], &open);
    i.counts = (0, 0, 0);
    let sections = plan(&i);
    assert!(sections[0].rows.iter().all(|r| r.badge.is_empty()));
    assert!(sections[1].rows[0].badge.is_empty());
}

#[test]
fn the_notebooks_are_a_tree_with_counts_and_a_triangle_for_the_ones_with_sections() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let sections = plan(&input(&w, &list, &[], &[], &open));
    let tree = &sections[1];
    assert_eq!(labels(tree), vec!["Home", "Recipes", "Notes", "Work", "Design", "Release"]);
    let depths: Vec<usize> = tree.rows.iter().map(|r| r.depth).collect();
    assert_eq!(depths, vec![0, 1, 0, 0, 1, 1]);
    let disclosure: Vec<Option<bool>> = tree.rows.iter().map(|r| r.disclosure).collect();
    assert_eq!(disclosure, vec![Some(true), None, None, Some(true), None, None]);
    assert_eq!(tree.rows[4].badge, "12");
    assert!(tree.rows[4].selected, "Design is the shown section");
    assert_eq!(tree.rows.iter().filter(|r| r.selected).count(), 1);
    assert_eq!(tree.rows[0].icon, "menu_book");
    assert_eq!(tree.rows[1].icon, "folder");
}

#[test]
fn a_closed_notebook_shows_its_triangle_closed_and_none_of_its_sections() {
    let (w, list) = (words(), notebooks());
    let open: BTreeSet<String> = ["Work".to_string()].into_iter().collect();
    let sections = plan(&input(&w, &list, &[], &[], &open));
    let tree = &sections[1];
    assert_eq!(labels(tree), vec!["Home", "Notes", "Work", "Design", "Release"]);
    assert_eq!(tree.rows[0].disclosure, Some(false));
    // a section keeps its tag whether its notebook is open or not
    assert_eq!(tree.rows[3].tag, tag_of(NavTarget::Notebook(4)));
}

#[test]
fn a_phones_rail_has_no_notebooks_which_would_all_be_the_same_book() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let mut on_a_phone = input(&w, &list, &[], &[], &open);
    on_a_phone.phone = true;
    let sections = plan(&on_a_phone);
    let in_rail: Vec<&str> = sections.iter().flat_map(|s| s.rows.iter()).filter(|r| r.in_rail).map(|r| r.label.as_str()).collect();
    assert_eq!(in_rail, vec!["All notes", "Pinned", "Trash"]);
    // the drawer lists them as before
    assert!(sections.iter().flat_map(|s| s.rows.iter()).any(|r| r.label == "Work"));
}

#[test]
fn only_the_library_and_the_top_level_notebooks_are_buttons_of_the_rail() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let tags = vec![("plan".to_string(), 3)];
    let pages = vec![page("Release notes", true), page("Ideas", false)];
    let sections = plan(&input(&w, &list, &tags, &pages, &open));
    let in_rail: Vec<(&str, bool)> = sections
        .iter()
        .flat_map(|s| s.rows.iter())
        .map(|r| (r.label.as_str(), r.in_rail))
        .collect();
    assert_eq!(
        in_rail,
        vec![
            ("All notes", true),
            ("Pinned", true),
            ("Trash", true),
            ("Home", true),
            ("Recipes", false),
            ("Notes", true),
            ("Work", true),
            ("Design", false),
            ("Release", false),
            ("Release notes", false),
            ("Ideas", false),
            ("#plan", false),
        ]
    );
}

#[test]
fn the_page_in_the_main_view_is_the_selected_row_of_the_pages_and_a_pinned_page_wears_a_pin() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let pages = vec![page("Release notes", true), page("Ideas", false), page("Checklist", false)];
    let mut i = input(&w, &list, &[], &pages, &open);
    i.open_page = Some(1);
    let sections = plan(&i);
    let rows = &sections[2].rows;
    assert_eq!(labels(&sections[2]), vec!["Release notes", "Ideas", "Checklist"]);
    let selected: Vec<bool> = rows.iter().map(|r| r.selected).collect();
    assert_eq!(selected, vec![false, true, false]);
    let icons: Vec<&str> = rows.iter().map(|r| r.icon).collect();
    assert_eq!(icons, vec!["push_pin", "description", "description"]);
    assert_eq!(rows[2].tag, tag_of(NavTarget::Page(2)));
    // no page open: none is selected
    i.open_page = None;
    assert!(plan(&i)[2].rows.iter().all(|r| !r.selected));
}

#[test]
fn a_section_without_pages_says_so_in_one_row_that_goes_nowhere() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let sections = plan(&input(&w, &list, &[], &[], &open));
    let rows = &sections[2].rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, "No pages");
    assert_eq!(target_of(rows[0].tag), None);
    assert!(!rows[0].selected && !rows[0].in_rail);
}

#[test]
fn more_pages_than_the_limit_end_with_a_row_that_says_so() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let pages: Vec<PageRow> = (0..MAX_PAGES + 7).map(|i| page(&format!("p{i}"), false)).collect();
    let sections = plan(&input(&w, &list, &[], &pages, &open));
    let rows = &sections[2].rows;
    assert_eq!(rows.len(), MAX_PAGES + 1);
    assert_eq!(rows[MAX_PAGES - 1].label, format!("p{}", MAX_PAGES - 1));
    assert_eq!(rows[MAX_PAGES].tag, MORE_PAGES_TAG);
    assert_eq!(rows[MAX_PAGES].label, "more pages");
    assert_eq!(target_of(rows[MAX_PAGES].tag), None);
}

#[test]
fn the_tags_section_is_there_only_when_the_library_has_tags_and_marks_the_shown_one() {
    let (w, list, open) = (words(), notebooks(), open_all());
    assert_eq!(plan(&input(&w, &list, &[], &[], &open)).len(), 3);
    let tags = vec![("plan".to_string(), 3), ("ideas".to_string(), 1)];
    let mut i = input(&w, &list, &tags, &[], &open);
    i.shown = Shown::Tag(1);
    let sections = plan(&i);
    let tags_section = &sections[3];
    assert_eq!(labels(tags_section), vec!["#plan", "#ideas"]);
    assert_eq!(tags_section.rows[1].badge, "1");
    assert!(tags_section.rows[1].selected && !tags_section.rows[0].selected);
    // no notebook is selected while a tag is shown
    assert!(sections[1].rows.iter().all(|r| !r.selected));
}

#[test]
fn a_section_index_names_its_group_for_the_open_and_close_of_the_title_rows() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let tags = vec![("plan".to_string(), 3)];
    let sections = plan(&input(&w, &list, &tags, &[], &open));
    assert_eq!(group_of(&sections, 0), None, "the library has no title row to open");
    assert_eq!(group_of(&sections, 1), Some(0));
    assert_eq!(group_of(&sections, 2), Some(1));
    assert_eq!(group_of(&sections, 3), Some(2));
    assert_eq!(group_of(&sections, 4), None);
}

#[test]
fn a_collapsed_group_is_reported_closed() {
    let (w, list, open) = (words(), notebooks(), open_all());
    let mut i = input(&w, &list, &[], &[], &open);
    i.groups_open = [false, true, false];
    let sections = plan(&i);
    assert_eq!(sections[1].open, Some(false));
    assert_eq!(sections[2].open, Some(true));
}

// ---- the location's trail ----

#[test]
fn a_path_is_a_trail_from_the_outermost_notebook_to_the_section() {
    assert_eq!(
        path_crumbs("Work/Design"),
        vec![("Work".to_string(), "Work".to_string()), ("Design".to_string(), "Work/Design".to_string())]
    );
    assert_eq!(path_crumbs("Notes"), vec![("Notes".to_string(), "Notes".to_string())]);
    assert!(path_crumbs("").is_empty());
    assert_eq!(path_crumbs("/A//B/").len(), 2, "empty segments are none");
}

// ---- the own quick-access buttons and the sheet ----

#[test]
fn the_own_quick_buttons_are_tagged_from_1000_up_and_lead_back_and_new_page_is_the_last() {
    for quick in OWN_QUICK {
        let tag = own_quick_tag(quick);
        assert!(tag >= OWN_QUICK_BASE, "the flow editor's buttons stay below 1000");
        assert_eq!(own_quick_of(tag), Some(quick));
    }
    assert_eq!(own_quick_of(0), None);
    assert_eq!(own_quick_of(5), None, "a formatting button is not ours");
    assert_eq!(own_quick_of(OWN_QUICK_BASE + OWN_QUICK.len()), None);
    // the rail anchors its buttons at the bottom: the last is the nearest to the thumb
    assert_eq!(OWN_QUICK[OWN_QUICK.len() - 1], OwnQuick::NewPage);
}

#[test]
fn a_sheet_tag_leads_back_to_its_row_and_the_destructive_row_is_last() {
    for (i, row) in SHEET.iter().enumerate() {
        assert_eq!(sheet_row_of(sheet_tag(i)).map(|r| r.action), Some(row.action));
    }
    assert!(sheet_row_of(0).is_none() && sheet_row_of(SHEET.len() + 1).is_none());
    assert!(SHEET.last().is_some_and(|r| r.danger && r.action == SheetAction::Delete));
    assert_eq!(SHEET.iter().filter(|r| r.danger).count(), 1);
}

// ---- File's old items ----

#[test]
fn the_more_menu_holds_every_old_item_once_with_lines_between_the_groups() {
    let actions: Vec<MoreAction> = MORE
        .iter()
        .filter_map(|r| match r {
            MoreRow::Item { action, .. } => Some(*action),
            MoreRow::Separator => None,
        })
        .collect();
    for (i, a) in actions.iter().enumerate() {
        assert!(!actions[i + 1..].contains(a), "{a:?} twice");
    }
    assert!(matches!(MORE[MORE.len() - 1], MoreRow::Item { action: MoreAction::Close, .. }));
    // no line first, last or twice in a row
    assert!(!matches!(MORE[0], MoreRow::Separator));
    for pair in MORE.windows(2) {
        assert!(!(matches!(pair[0], MoreRow::Separator) && matches!(pair[1], MoreRow::Separator)));
    }
}

#[test]
fn the_phone_sheet_has_the_same_items_without_the_lines_and_each_tag_leads_back() {
    let rows = more_sheet_rows();
    // every item of the menu but the page of the keys and Close: the file picker is the system's on a phone
    let items: Vec<MoreAction> = MORE
        .iter()
        .filter_map(|r| match r {
            MoreRow::Item { action: MoreAction::Shortcuts | MoreAction::Close, .. } | MoreRow::Separator => None,
            MoreRow::Item { action, .. } => Some(*action),
        })
        .collect();
    assert_eq!(rows.iter().map(|r| r.2).collect::<Vec<_>>(), items);
    assert!(rows.iter().any(|r| r.2 == MoreAction::OpenFile));
    for action in [MoreAction::NewPage, MoreAction::ExportMarkdown, MoreAction::Settings] {
        assert!(rows.iter().any(|r| r.2 == action), "{action:?}");
    }
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(more_of(more_tag(i)), Some(row.2));
    }
    assert_eq!(more_of(0), None);
    assert_eq!(more_of(rows.len() + 1), None);
}

#[test]
fn the_exports_and_the_history_need_a_page_and_nothing_else_does() {
    for action in [
        MoreAction::ExportPdf,
        MoreAction::ExportMarkdown,
        MoreAction::ExportText,
        MoreAction::History,
    ] {
        assert!(needs_page(action), "{action:?}");
    }
    for action in [
        MoreAction::NewPage,
        MoreAction::NewNotebook,
        MoreAction::OpenFile,
        MoreAction::ImportOther,
        MoreAction::Palette,
        MoreAction::Settings,
        MoreAction::Share,
        MoreAction::Close,
    ] {
        assert!(!needs_page(action), "{action:?}");
    }
}

#[test]
fn a_phones_drawer_starts_with_the_pages_open_and_the_notebooks_and_tags_shut() {
    assert_eq!(groups_at_start(false), [true, true, true]);
    assert_eq!(groups_at_start(true), [false, true, false]);
}
