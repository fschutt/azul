use super::*;

/// A server whose last write is `last`, and which has the writes of `state`.
fn at(last: &str, state: &str) -> Position {
    Position::mariadb(last, state, "").unwrap()
}

#[test]
fn a_mariadb_position_covers_what_came_before_it() {
    assert!(at("0-1-100", "0-1-100").covers(&at("0-1-99", "0-1-99")));
    assert!(!at("0-1-98", "0-1-98").covers(&at("0-1-99", "0-1-99")));
    assert!(!at("0-1-100", "0-1-100").covers(&at("0-1-5,1-7-1", "0-1-5,1-7-1")), "a domain that is missing");
    assert_eq!(Position::mariadb("", "", ""), None);
    for wrong in ["0-1", "x-1-2", "0-1-2-3"] {
        assert_eq!(Position::mariadb(wrong, "", ""), None, "{wrong}");
        assert_eq!(Position::mariadb("0-1-1", wrong, ""), None, "{wrong}");
    }
}

#[test]
fn the_same_number_of_another_server_is_another_write() {
    // Server 1 died with the writes up to 5000. Server 2 had 4990 of them, became the primary and made 5 more.
    let old = at("0-1-5000", "0-1-5000");
    let new = at("0-2-4995", "0-1-4990,0-2-4995");
    assert!(!old.covers(&new) && !new.covers(&old));
    assert!(old.has_more_than(&new) && new.has_more_than(&old), "they went different ways");
    // A replica that follows the new primary has both parts.
    let good = at("0-2-4995", "0-1-4990,0-2-4995");
    assert!(good.covers(&new) && good.covers(&at("0-1-4990", "0-1-4990")) && !good.has_more_than(&new));
}

#[test]
fn a_replica_that_writes_no_log_is_known_by_what_it_applied() {
    let replica = Position::mariadb("0-1-50", "", "0-1-50").unwrap();
    assert!(replica.covers(&at("0-1-50", "0-1-50")) && !replica.covers(&at("0-1-51", "0-1-51")));
}

#[test]
fn a_mysql_position_with_a_hole_does_not_cover_the_hole() {
    const A: &str = "3e11fa47-71ca-11e1-9e33-c80aa9429562";
    let at = |ranges: &str| Position::mysql(&format!("{A}:{ranges}")).unwrap();
    assert!(at("1-80").covers(&at("1-77")));
    assert!(at("1-80").covers(&at("5")));
    assert!(at("1-80").has_more_than(&at("1-77")) && !at("1-77").has_more_than(&at("1-80")));
    assert!(!at("1-70:72-80").covers(&at("1-77")));
    assert!(!at("1-80").covers(&Position::mariadb("0-1-1", "", "").unwrap()));
    assert!(Position::mysql(&format!("{A}:1-5,\n{A}:tag:1-3")).unwrap().covers(&Position::mysql(&format!("{A}:tag:2")).unwrap()));
    assert_eq!(Position::mysql("nothing"), None);
}

#[test]
fn the_writes_that_two_servers_share_are_counted() {
    assert_eq!(at("0-2-95", "0-1-90,0-2-95").shared_with(&at("0-1-100", "0-1-100")), 90);
    assert_eq!(at("0-1-100", "0-1-100").shared_with(&at("0-1-90", "0-1-90")), 90);
    const A: &str = "3e11fa47-71ca-11e1-9e33-c80aa9429562";
    let at = |ranges: &str| Position::mysql(&format!("{A}:{ranges}")).unwrap();
    assert_eq!(at("1-10:20-30").shared_with(&at("5-25")), 6 + 6);
    assert_eq!(at("1-10").shared_with(&at("20-30")), 0);
}

#[test]
fn a_position_has_a_cap() {
    const A: &str = "3e11fa47-71ca-11e1-9e33-c80aa9429562";
    let ranges = |count: u64| (0..count).map(|at| (at * 3 + 1).to_string()).collect::<Vec<_>>().join(":");
    assert!(Position::mysql(&format!("{A}:{}", ranges(512))).is_some());
    assert_eq!(Position::mysql(&format!("{A}:{}", ranges(513))), None);
    let many = (0..600).map(|server| format!("0-{server}-1")).collect::<Vec<_>>().join(",");
    assert_eq!(Position::mariadb("0-1-1", &many, ""), None);
}
