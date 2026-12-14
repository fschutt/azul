use azul_storage::testing::TempDir;

use super::*;

fn home(dir: &TempDir) -> Home {
    Home::new(dir.path().join("home"))
}

#[test]
fn a_site_with_no_list_has_no_build_and_a_recorded_build_is_found_by_its_number() {
    let dir = TempDir::new("azproxy-builds");
    let home = home(&dir);
    assert!(read(&home, "a.example.org").unwrap().is_empty());
    record(&home, "a.example.org", Build { version: 1, root: [1; 32], time: 100 }).unwrap();
    record(&home, "a.example.org", Build { version: 2, root: [2; 32], time: 200 }).unwrap();
    assert_eq!(root_of(&home, "a.example.org", 1).unwrap(), [1; 32]);
    assert_eq!(root_of(&home, "a.example.org", 2).unwrap(), [2; 32]);
    let text = std::fs::read_to_string(home.builds_file("a.example.org")).unwrap();
    assert_eq!(text, format!("azproxy-builds 1\nbuild 1 {} 100\nbuild 2 {} 200\n", "01".repeat(32), "02".repeat(32)));
    assert!(read(&home, "b.example.org").unwrap().is_empty(), "each site has its own list");
}

#[test]
fn the_newest_build_of_a_number_counts() {
    let dir = TempDir::new("azproxy-builds");
    let home = home(&dir);
    record(&home, "a.example.org", Build { version: 5, root: [1; 32], time: 100 }).unwrap();
    record(&home, "a.example.org", Build { version: 5, root: [9; 32], time: 300 }).unwrap();
    assert_eq!(root_of(&home, "a.example.org", 5).unwrap(), [9; 32]);
}

#[test]
fn a_number_that_was_not_built_is_refused_with_the_numbers_there_are() {
    let dir = TempDir::new("azproxy-builds");
    let home = home(&dir);
    let none = root_of(&home, "a.example.org", 3).unwrap_err();
    assert_eq!((none.exit, none.code.as_str()), (2, "unknown-version"));
    assert!(none.message.contains("(the newest it has: none)") && none.message.contains("--site a.example.org"), "{}", none.message);
    for version in [4, 2, 3] {
        record(&home, "a.example.org", Build { version, root: [version as u8; 32], time: 1 }).unwrap();
    }
    let refused = root_of(&home, "a.example.org", 9).unwrap_err();
    assert!(refused.message.contains("(the newest it has: 2, 3, 4)"), "{}", refused.message);
}

#[test]
fn the_list_keeps_the_last_builds_and_a_damaged_list_is_never_written_over() {
    let dir = TempDir::new("azproxy-builds");
    let home = home(&dir);
    for version in 0..(MAX_BUILDS as u64 + 5) {
        record(&home, "a.example.org", Build { version, root: [1; 32], time: version }).unwrap();
    }
    let builds = read(&home, "a.example.org").unwrap();
    assert_eq!((builds.len(), builds[0].version), (MAX_BUILDS, 5), "the oldest go");
    std::fs::write(home.builds_file("a.example.org"), "azproxy-builds 1\nbuild x y z\n").unwrap();
    assert_eq!(read(&home, "a.example.org").unwrap_err().code, "builds-file");
    assert_eq!(record(&home, "a.example.org", Build { version: 1, root: [1; 32], time: 1 }).unwrap_err().code, "builds-file");
    std::fs::write(home.builds_file("a.example.org"), "azproxy-builds 2\n").unwrap();
    assert_eq!(read(&home, "a.example.org").unwrap_err().code, "builds-file");
}
