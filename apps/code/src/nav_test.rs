use super::*;

fn location(name: &str, container: &str, exact: bool) -> Location {
    Location {
        path: PathBuf::from("/w/src/lib.rs"),
        line: 11,
        column: 4,
        end_line: 20,
        kind: LocKind::Item(Kind::Fn),
        name: name.to_string(),
        container: container.to_string(),
        exact,
    }
}

fn item(name: &str, depth: u32, line: u32, end_line: u32) -> OutlineItem {
    OutlineItem { name: name.to_string(), kind: Kind::Fn, depth, line, end_line, column: 4, vis: 0, flags: 0, detail: format!("fn {name}()") }
}

#[test]
fn a_definition_row_names_the_item_its_container_and_its_place() {
    let row = row_of_location(&location("start", "Server", true), "src/lib.rs");
    assert_eq!(row.label, "start  Server  src/lib.rs:12");
    assert_eq!((row.line, row.column), (11, 4));
    assert_eq!(row.icon, "functions");
    assert_eq!(row.path, PathBuf::from("/w/src/lib.rs"));
}

#[test]
fn a_location_that_only_the_name_led_to_says_so() {
    let row = row_of_location(&location("start", "", false), "a.rs");
    assert_eq!(row.label, "start  a.rs:12  ~");
}

#[test]
fn a_symbol_row_has_the_kind_icon() {
    let sym = Symbol {
        name: "Config".to_string(),
        kind: Kind::Struct,
        container: "app".to_string(),
        path: PathBuf::from("/w/src/app.rs"),
        line: 3,
        column: 0,
        score: 400,
        test: false,
    };
    let row = row_of_symbol(&sym, "src/app.rs");
    assert_eq!((row.label.as_str(), row.icon), ("Config  app  src/app.rs:4", "data_object"));
}

#[test]
fn every_kind_has_an_icon() {
    for byte in 1..=20u8 {
        let kind = Kind::from_u8(byte).expect("a kind");
        assert!(!kind_icon(kind).is_empty(), "{kind:?}");
    }
}

#[test]
fn the_outline_rows_are_indented_by_depth() {
    let items = vec![item("outer", 0, 0, 30), item("inner", 1, 5, 10)];
    let rows = rows_of_outline(Path::new("/w/a.rs"), &items);
    assert_eq!(rows[0].label, "outer  fn outer()");
    assert_eq!(rows[1].label, "  inner  fn inner()");
    assert_eq!((rows[1].line, rows[1].column), (5, 4));
}

#[test]
fn a_long_detail_is_cut() {
    let mut long = item("f", 0, 0, 1);
    long.detail = "x".repeat(500);
    let rows = rows_of_outline(Path::new("/w/a.rs"), &[long]);
    assert!(rows[0].label.chars().count() < 100, "{}", rows[0].label.chars().count());
}

#[test]
fn the_item_around_a_line_is_the_deepest_that_reaches_it() {
    let items = vec![item("outer", 0, 0, 30), item("inner", 1, 5, 10), item("later", 1, 12, 20)];
    assert_eq!(item_around(&items, 7).map(|i| i.name.as_str()), Some("inner"));
    assert_eq!(item_around(&items, 11).map(|i| i.name.as_str()), Some("outer"));
    assert_eq!(item_around(&items, 12).map(|i| i.name.as_str()), Some("later"));
    assert_eq!(item_around(&items, 40), None);
}

#[test]
fn the_back_list_gives_the_last_place_first_and_is_cut() {
    let mut back = Back::default();
    assert!(back.is_empty() && back.pop().is_none());
    let place = |n: usize| BackPlace { path: PathBuf::from("/a.rs"), line: n, column: 0 };
    back.push(place(1));
    back.push(place(1));
    assert_eq!(back.len(), 1, "the same place twice in a row is one");
    back.push(place(2));
    assert_eq!(back.pop(), Some(place(2)));
    assert_eq!(back.pop(), Some(place(1)));
    for n in 0..MAX_BACK + 20 {
        back.push(place(n));
    }
    assert_eq!(back.len(), MAX_BACK);
    assert_eq!(back.pop(), Some(place(MAX_BACK + 19)));
}

#[test]
fn every_navigation_command_has_a_name_words_and_an_icon_of_its_own() {
    let mut names: Vec<&str> = ALL.iter().map(|c| c.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), ALL.len(), "no two commands share a name");
    for command in ALL {
        assert!(command.label().starts_with("azcode-nav-"), "{command:?}");
        assert!(!command.icon().is_empty(), "{command:?}");
    }
}

#[test]
fn the_symbols_of_the_folder_and_the_way_back_need_no_file() {
    let without: Vec<NavCommand> = ALL.iter().copied().filter(|c| !c.needs_file()).collect();
    assert_eq!(without, vec![NavCommand::NavigateBack, NavCommand::GoToSymbol]);
}

#[test]
fn the_package_test_is_a_navigation_command_that_needs_a_file() {
    assert!(ALL.contains(&NavCommand::TestPackage));
    assert_eq!(NavCommand::TestPackage.name(), "test-package");
    assert!(NavCommand::TestPackage.needs_file());
}
