use super::*;

fn english() -> azul_appkit::l10n::FluentWordsGuard {
    crate::l10n::in_english()
}

fn names(trail: &[(String, Place)]) -> Vec<&str> {
    trail.iter().map(|(name, _)| name.as_str()).collect()
}

/// A folder's trail starts at This PC, goes through its drive and every folder, the open folder
/// last; a crumb carries the place a click on it goes to.
#[test]
fn a_folders_trail_runs_from_this_pc_through_the_drive_to_the_open_folder() {
    let _words = english();
    let place = Place::folder("home", "Documents/Reports/");
    let trail = trail_of(&place, "Home");
    assert_eq!(names(&trail), [browse::this_pc().as_str(), "Home", "Documents", "Reports"]);
    assert_eq!(trail[0].1, Place::ThisPc);
    assert_eq!(trail[1].1, Place::folder("home", ""));
    assert_eq!(trail[2].1, Place::folder("home", "Documents/"));
    assert_eq!(trail[3].1, place, "the last crumb is the open place");
}

/// A drive's root has This PC over it; This PC and Quick access have no parents.
#[test]
fn a_drives_root_has_this_pc_over_it_and_the_overviews_have_none() {
    let _words = english();
    let root = trail_of(&Place::folder("home", ""), "Home");
    assert_eq!(names(&root), [browse::this_pc().as_str(), "Home"]);
    assert_eq!(names(&trail_of(&Place::ThisPc, "This PC")), [browse::this_pc()]);
    assert_eq!(names(&trail_of(&Place::QuickAccess, "Quick access")), ["Quick access"]);
}

fn drives() -> Vec<(String, String)> {
    vec![("home".to_string(), "Home".to_string())]
}

const ITEMS: [(&str, &str, bool); 4] = [
    ("Documents", "Documents/", true),
    ("Downloads", "Downloads/", true),
    ("notes.txt", "notes.txt", false),
    ("Notes-old.txt", "Notes-old.txt", false),
];

/// Nothing typed closes the field and goes nowhere.
#[test]
fn an_empty_field_goes_nowhere() {
    assert_eq!(goal_of("", &drives(), &ITEMS), Goal::Stay);
    assert_eq!(goal_of("   ", &drives(), &ITEMS), Goal::Stay);
}

/// A path is read as the old path box read it: the drive by its name without regard to case, the
/// folders after it; "This PC" is the overview.
#[test]
fn a_typed_path_goes_to_its_place() {
    let _words = english();
    assert_eq!(
        goal_of("home/Documents", &drives(), &ITEMS),
        Goal::Place(Place::folder("home", "Documents/"))
    );
    assert_eq!(goal_of("This PC", &drives(), &ITEMS), Goal::Place(Place::ThisPc));
    assert_eq!(
        goal_of("Home", &drives(), &ITEMS),
        Goal::Place(Place::folder("home", "")),
        "a path wins over a name"
    );
}

/// A name of an item of the folder: the exact one without regard to case, a folder opens and a
/// file is selected.
#[test]
fn an_items_name_goes_to_the_item() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        goal_of("documents", &drives(), &ITEMS),
        Goal::Folder("Documents/".to_string())
    );
    assert_eq!(
        goal_of("NOTES.TXT", &drives(), &ITEMS),
        Goal::File("notes.txt".to_string()),
        "the exact name, though another holds it too"
    );
}

/// A part of a name goes to the one item that holds it; with several there is no one, and with
/// none there is nothing.
#[test]
fn a_part_of_a_name_goes_to_the_one_item_that_holds_it() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        goal_of("down", &drives(), &ITEMS),
        Goal::Folder("Downloads/".to_string())
    );
    assert_eq!(goal_of("do", &drives(), &ITEMS), Goal::Nowhere, "two folders hold it");
    assert_eq!(goal_of("zzz", &drives(), &ITEMS), Goal::Nowhere);
    assert_eq!(goal_of("a", &drives(), &[]), Goal::Nowhere, "an empty folder has no item");
}

/// The field reports Escape with the text it held and a lost keyboard with none: no text while
/// text was typed is a click elsewhere.
#[test]
fn a_report_without_text_while_text_was_typed_is_a_click_elsewhere() {
    assert!(cancel_is_blur("", "doc"));
    assert!(!cancel_is_blur("doc", "doc"), "Escape carries the text");
    assert!(!cancel_is_blur("", ""), "nothing was narrowed: nothing to keep");
    assert!(!cancel_is_blur("", "  "));
}

/// The facts of the place stand at the end of the crumb line, the first line of the block; the name line under it is as it was.
#[test]
fn the_facts_of_the_place_stand_at_the_end_of_the_crumb_line() {
    let mut block = LocationBar::create(AzString::from("Reports"))
        .with_parent(LocationCrumb::create(AzString::from("This PC"), 0))
        .dom();
    let (crumbs_before, lines) = (block.children.as_slice()[0].children.as_slice().len(), block.children.as_slice().len());
    put_at_crumb_end(&mut block, "11 items \u{b7} 1 of 11 selected");
    assert_eq!(block.children.as_slice().len(), lines, "no line is added to the block");
    assert_eq!(block.children.as_slice()[0].children.as_slice().len(), crumbs_before + 1);
}

/// No words, nothing is put.
#[test]
fn no_facts_put_nothing_at_the_crumb_line() {
    let mut block = LocationBar::create(AzString::from("Reports")).dom();
    let crumbs_before = block.children.as_slice()[0].children.as_slice().len();
    put_at_crumb_end(&mut block, "");
    assert_eq!(block.children.as_slice()[0].children.as_slice().len(), crumbs_before);
}

/// A phone's line of parents holds the nearest ones; the outer ones give way to three dots, and one parent always stays.
#[test]
fn a_long_trail_keeps_the_nearest_parents_on_a_phone() {
    assert_eq!(folded_parents(&["This PC", "Home", "Documents"], 34), 0);
    assert_eq!(folded_parents(&["This PC", "Home", "Documents", "Reports", "2026"], 34), 3, "... / Reports / 2026");
    assert_eq!(folded_parents(&["This PC", "A folder with a name longer than the whole line"], 34), 1);
    assert_eq!(folded_parents(&["A folder with a name longer than the whole line"], 34), 0);
    assert_eq!(folded_parents(&[], 34), 0);
}

/// Going up, the row that leads back is the folder one came from, or the one in between.
#[test]
fn the_way_out_of_a_folder_ends_on_its_row() {
    let way = |place: &str, left: &str| browse::row_towards(&Place::folder("home", place), &Place::folder("home", left));
    assert_eq!(way("", "Documents/").as_deref(), Some("Documents/"));
    assert_eq!(way("Documents/", "Documents/Reports/2026/").as_deref(), Some("Documents/Reports/"));
    assert_eq!(way("Documents/", "Documents/"), None);
    assert_eq!(way("Documents/Reports/", "Documents/"), None, "the way in has no row");
    assert_eq!(way("Doc/", "Documents/"), None);
    assert_eq!(browse::row_towards(&Place::folder("nas", ""), &Place::folder("home", "Documents/")), None);
    assert_eq!(browse::row_towards(&Place::ThisPc, &Place::folder("home", "")), None);
}
