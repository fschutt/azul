use azul_storage::testing::TempDir;

use super::*;

#[test]
fn the_last_three_are_kept_over_a_start_and_a_damaged_file_names_none() {
    let dir = TempDir::new("azproxy-client-before");
    let store = Store::new(dir.path());
    std::fs::create_dir_all(store.state_dir()).unwrap();
    let digest = |letter: &str| letter.repeat(64);
    let mut before = Before::default();
    assert_eq!(load(&store), before);
    for letter in ["a", "b", "c", "b", "d"] {
        before.add(&digest(letter));
    }
    assert_eq!(before.digests(), [digest("c"), digest("b"), digest("d")]);
    keep(&store, &before).unwrap();
    assert_eq!(load(&store), before);
    for damaged in ["", "0\n../x\n", "x\n", &format!("0\n{}\n", "A".repeat(64))] {
        std::fs::write(file_of(&store), damaged).unwrap();
        assert_eq!(load(&store), Before::default(), "{damaged}");
    }
}
