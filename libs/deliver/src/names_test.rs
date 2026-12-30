//! What the sealing side takes from the client of the storage.

use std::{collections::BTreeSet, fs, path::Path};

/// The program that seals and deletes has no network: its unit gives it none. So it takes from the client of the storage only what checks a
/// paper, and never the client itself. The program that uploads is another one, under another user.
#[test]
fn the_sealing_side_takes_the_check_of_a_paper_from_the_client_and_no_connection() {
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        if file.contains("_test") || file.starts_with("test") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        for after in text.split("azlin_client::").skip(1) {
            let named = after.strip_prefix('{').map_or_else(
                || after.split(|c: char| !c.is_alphanumeric()).next().unwrap(),
                |list| list.split('}').next().unwrap(),
            );
            names.extend(named.split(',').map(|name| name.trim().to_string()));
        }
    }
    let allowed = ["Anchors", "Named", "NoMap", "NotProved", "Stored"].map(str::to_string);
    assert_eq!(names, BTreeSet::from(allowed));
}
