use azul_storage::testing::TempDir;

use super::*;

/// The map was saved after its lock was given back: of two connections the older map could be written
/// last. After a restart the last UID was given again, to another message.
#[test]
fn the_file_always_holds_the_newest_map() {
    let dir = TempDir::new("uids-order");
    let folder = dir.0.join(UIDS_DIR);
    let maps = UidMaps::in_folder(folder.clone()).with_clock(|| 100);
    maps.number("Inbox", &[String::from("0.eml")]);
    for round in 1..=40u32 {
        let names: Vec<String> = (0..=round).map(|i| format!("{i}.eml")).collect();
        std::thread::scope(|scope| {
            scope.spawn(|| maps.number("Inbox", &names));
            for i in 0..4 {
                let maps = &maps;
                scope.spawn(move || maps.record("Inbox", "0.eml", &format!("state {round} {i}")));
            }
        });
        let now = maps.number("Inbox", &names);
        let read = UidMaps::in_folder(folder.clone())
            .with_clock(|| 100)
            .number("Inbox", &names);
        assert_eq!(
            (read.validity, read.next, read.highest_modseq, read.uids),
            (now.validity, now.next, now.highest_modseq, now.uids),
            "round {round}"
        );
    }
}
