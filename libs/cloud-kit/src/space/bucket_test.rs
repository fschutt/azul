use super::*;

#[test]
fn every_key_of_a_drive_has_its_place() {
    let expected = [
        (".azlin/meta/manifest", Place::Manifest),
        (".azlin/meta/log/0000000000000001-ab", Place::Beside),
        (".azlin/meta/checkpoints/0000000000000001-ab", Place::Beside),
        (".azlin/meta/wal/3f09.pack", Place::Pack),
        (".azlin/meta/wal/3f09.idx", Place::Pack),
        (".azlin/meta/leases/maintenance", Place::Nowhere),
        (".azlin/meta/leaving", Place::Nowhere),
        (".azlin/keys/chain", Place::Nowhere),
        ("data/3f/3f09", Place::Files),
        ("", Place::Files),
    ];
    for (key, place) in expected {
        assert_eq!(Place::of(key), place, "{key}");
    }
}
