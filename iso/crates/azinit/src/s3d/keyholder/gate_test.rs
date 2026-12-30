//! Who reads the seed of the server. The rule holds for code that nobody has written yet.
//!
//! On a server the store is started with a seed that init has made up, and the real one goes to the program with the keys. Code that made a key
//! from the seed of the settings would work in every test in one process and give a wrong key on a server.

use std::path::Path;

use azlin_proto::pins::gate::code;

/// The places that may: the local keeper is made from it, and the keys of a node in the test cluster, both in `s3d/mod.rs`. What
/// `store/faults.rs` calls a seed is the number from which its faults are drawn.
const READS: &[(&str, usize)] = &[("mod.rs", 2), ("store/faults.rs", 2)];

/// How often `text` has `.seed` with no letter after it.
fn reads(text: &str) -> usize {
    let after = |(at, word): (usize, &str)| text[at + word.len()..].chars().next();
    let places = text.match_indices(".seed").map(after);
    let ends = |next: Option<char>| !next.is_some_and(|c| c.is_alphanumeric() || c == '_');
    places.filter(|next| ends(*next)).count()
}

#[test]
fn the_store_makes_no_key_from_the_seed_in_its_settings() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/s3d");
    let mut folders = vec![root.clone()];
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(&root).unwrap().to_str().unwrap();
            let name = name.replace('\\', "/");
            if path.is_dir() {
                if name != "keyholder" {
                    folders.push(path);
                }
                continue;
            }
            let test = ["_test.rs", "_tests.rs"]
                .iter()
                .any(|end| name.ends_with(end));
            if !name.ends_with(".rs") || test {
                continue;
            }
            let times = reads(&code(&std::fs::read_to_string(&path).unwrap()));
            if times > 0 {
                found.push((name, times));
            }
        }
    }
    found.sort();
    let found: Vec<(&str, usize)> = found.iter().map(|(name, n)| (&**name, *n)).collect();
    assert_eq!(found, READS);
}
