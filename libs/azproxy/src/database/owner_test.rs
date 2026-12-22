//! The flows of the owner's computer on the two machines of `bench_test.rs`, which run the real scripts. What the packages and MariaDB itself
//! do is tried on real systems (`smoke-database.sh`).

use super::{
    bench_tests::{Bench, Cut, Rows, SITE},
    *,
};

fn on(server: &str) -> Ask {
    Ask { site: SITE.to_string(), server: server.to_string(), network: Some("main".to_string()) }
}

fn rows(names: &[&str]) -> Rows {
    names.iter().map(|name| (*name).to_string()).collect()
}

/// Runs `check` for a cut before and after each of `total` calls, four at the same time.
fn everywhere(total: usize, check: impl Fn(usize, Cut) + Sync) {
    let all: Vec<(usize, Cut)> = (1..=total).flat_map(|at| [(at, Cut::Before), (at, Cut::After)]).collect();
    std::thread::scope(|scope| {
        for start in 0..4 {
            let (all, check) = (&all, &check);
            scope.spawn(move || all.iter().skip(start).step_by(4).for_each(|(at, cut)| check(*at, *cut)));
        }
    });
}

/// A bench whose site has a database on `one` with the row `first`, and a backup of it.
fn with_database() -> (Bench, String) {
    let bench = Bench::new();
    let done = bench.set_up(&on("one")).unwrap();
    assert!(done.missed.is_empty(), "{:?}", done.missed);
    bench.write("one", "first");
    assert!(bench.night("one"));
    let backup = bench.backups("one").keys().last().unwrap().clone();
    (bench, backup)
}

fn restore(bench: &Bench, from: &str) -> Result<Done, Failure> {
    bench.owner().restore(&on("one"), from, false, &mut |_| {})
}

#[test]
fn the_names_of_two_sites_never_meet() {
    let (a, b) = (names_of("a-b.example.org"), names_of("a.b.example.org"));
    assert!(a != b && a.starts_with("s_a_b_example_org_"));
    assert!(names_of(&format!("{}.example.org", "x".repeat(63))).len() <= 52);
    for name in [a.clone(), format!("{a}_r2"), format!("{a}_r10")] {
        assert!(is_name_of(&name, "a-b.example.org") && !is_name_of(&name, "a.b.example.org"), "{name}");
    }
    for bad in [format!("{a}_r"), format!("{a}_r2;"), format!("{a}2"), "mysql".to_string(), String::new()] {
        assert!(!is_name_of(&bad, "a-b.example.org"), "{bad:?}");
    }
}

/// The known answer of `SELECT PASSWORD('password')`.
#[test]
fn the_database_gets_the_hash_that_it_makes_itself() {
    assert_eq!(hash_of("password"), "*2470C0C06DEE42FD1618BB99005ADCA2EC9D1E19");
}

#[test]
fn a_plan_names_everything_and_changes_nothing() {
    let bench = Bench::new();
    let plan = bench.owner().plan(&on("one")).unwrap();
    assert_eq!((plan.servers.len(), plan.blocked.as_deref()), (2, None));
    let has = |kind: Kind, server: &str, part: &str| plan.items.iter().any(|item| item.kind == kind && item.server == server && item.name.contains(part));
    assert!(has(Kind::Package, "one", "mariadb-server") && has(Kind::File, "one", "90-azproxy.cnf") && has(Kind::Service, "one", "mariadb") && has(Kind::Timer, "one", "backup"));
    assert!(has(Kind::Database, "one", "s_wp_example_org_") && has(Kind::User, "one", "s_wp_example_org_") && has(Kind::Site, "one", SITE) && has(Kind::Site, "two", SITE) && has(Kind::Secret, "two", SECRET));
    assert!(!plan.items.iter().any(|item| item.server == "two" && matches!(item.kind, Kind::Package | Kind::File | Kind::Service)), "the other server gets no database");
    assert_eq!(plan.notes, [Note::Empty], "what the site has now stays behind");
    assert!(bench.log().iter().all(|call| call.ends_with("root look") || call.contains("database here")), "{:?}", bench.log());
    let alone = bench.owner().plan(&Ask { network: None, ..on("one") }).unwrap();
    assert!(alone.notes.contains(&Note::Alone));
}

#[test]
fn a_site_gets_its_database_on_every_server_with_one_password_that_nobody_sees() {
    let bench = Bench::new();
    let mut steps = Vec::new();
    let done = bench.owner().set_up(&on("one"), &mut azul_crypto::rng::testing::SeqRng::new(&[7; 64]), &mut |step| steps.push(step.word)).unwrap();
    assert_eq!((done.servers.len(), done.missed.len(), done.backup.is_some()), (2, 0, true));
    assert_eq!(steps, ["look", "packages", "database", "connect", "backup", "check"]);
    let database = names_of(SITE);
    assert_eq!((bench.uses("one"), bench.uses("two")), (Some(("one".to_string(), database.clone())), Some(("one".to_string(), database))));
    bench.write("two", "over the link");
    assert_eq!(bench.read("one"), rows(&["over the link"]));
    let secret = |name: &str| std::fs::read_to_string(bench.machine(name).join("root/secrets").join(SITE).join(SECRET)).unwrap();
    assert!(secret("one") == secret("two") && secret("one").trim().len() == 48);
    assert!(bench.log().iter().all(|call| !call.contains(secret("one").trim())), "the password is in no command line");
    // No site ever runs on a database without a clock for its backups.
    let at = |part: &str| bench.log().iter().position(|call| call.contains(part)).unwrap();
    assert!(at("root packages") < at("root timer") && at("root timer") < at("set --site") && at("set --site") < at("root database") && at("root database") < at("relay bind"));
}

#[test]
fn a_second_run_changes_no_password_and_brings_a_server_in_that_was_away() {
    let bench = Bench::new();
    bench.away("two", true);
    let done = bench.set_up(&on("one")).unwrap();
    assert_eq!((done.servers.as_slice(), done.missed[0].0.as_str()), (["one".to_string()].as_slice(), "two"));
    bench.write("one", "first");
    bench.away("two", false);
    assert!(bench.set_up(&on("one")).unwrap().missed.is_empty());
    assert_eq!(bench.read("two"), rows(&["first"]), "the rows stay");
    let before = bench.log().len();
    assert_eq!(bench.set_up(&on("one")).unwrap().servers.len(), 2);
    assert!(bench.log()[before..].iter().all(|call| !call.contains("bind") && !call.contains("set --site")), "{:?}", &bench.log()[before..]);
}

/// The site has a database at a provider, whose password goes by the name everybody uses. Wherever a set-up breaks off, that one works.
#[test]
fn a_set_up_that_breaks_off_anywhere_leaves_the_database_of_before_and_its_password() {
    let total = {
        let bench = Bench::new();
        bench.cut_at(None);
        bench.set_up(&on("one")).unwrap();
        bench.calls()
    };
    everywhere(total, |at, cut| {
        let bench = Bench::new();
        for server in ["one", "two"] {
            let root = bench.machine(server).join("root");
            crate::relay::store::secret_write(&root.join("secrets"), SITE, "DB_PASSWORD", b"of the provider").unwrap();
            let config = crate::relay::store::RelayConfig { site: SITE.to_string(), engine: crate::relay::backend::BackendKind::MySql, address: Some("mysql://u@db.example.net:4000/blog".to_string()), secret_name: "DB_PASSWORD".to_string(), ..Default::default() };
            crate::relay::store::save_config(&crate::relay::store::relay_dir_for(&root, SITE), &config).unwrap();
        }
        // The copy of the owner, in the folder of an earlier version, is the only one in the world.
        let own = bench.home.dir().join("secrets").join(SITE).join("DB_PASSWORD");
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, "of the provider").unwrap();
        bench.cut_at(Some((at, cut)));
        let _ = bench.set_up(&on("one"));
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "of the provider", "{at} {cut:?}");
        for server in ["one", "two"] {
            let root = bench.machine(server).join("root");
            assert_eq!(std::fs::read_to_string(root.join("secrets").join(SITE).join("DB_PASSWORD")).unwrap(), "of the provider", "{at} {cut:?}");
        }
        // The same call again ends it.
        bench.cut_at(None);
        let done = bench.set_up(&on("one")).unwrap();
        assert!(done.missed.is_empty(), "{at} {cut:?}: {:?}", done.missed);
        bench.write("two", "first");
        assert_eq!(bench.read("one"), rows(&["first"]));
        assert!(bench.night("one"));
    });
}

#[test]
fn a_restore_moves_the_site_to_a_new_database_and_the_way_back_is_the_one_before() {
    let (bench, backup) = with_database();
    bench.write("one", "a mistake");
    let mut steps = Vec::new();
    let done = bench.owner().restore(&on("one"), &backup, false, &mut |step| steps.push(step.word)).unwrap();
    assert_eq!((done.missed.len(), done.unsaved, steps.as_slice()), (0, None, ["backup", "load", "connect", "check"].as_slice()));
    assert_eq!((bench.read("one"), bench.read("two")), (rows(&["first"]), rows(&["first"])));
    assert_eq!(bench.databases("one").len(), 2, "the one from before stays");
    bench.owner().go_back(&on("one"), &mut |_| {}).unwrap();
    assert_eq!((bench.read("one"), bench.read("two")), (rows(&["first", "a mistake"]), rows(&["first", "a mistake"])));
    assert!(restore(&bench, "../../etc/passwd").is_err() && restore(&bench, "2020-01-01T000000Z.sql.gz").is_err());
    assert_eq!(bench.read("one"), rows(&["first", "a mistake"]));
}

/// The bench itself checks after each script that no database in use went and no row that is in no backup. Here the connection is cut at every
/// call of a restore, before it and after it; the site is written to, the night comes, and the owner restores again, twice.
#[test]
fn a_restore_that_breaks_off_anywhere_loses_nothing_then_or_later() {
    let total = {
        let (bench, backup) = with_database();
        restore(&bench, &backup).unwrap();
        bench.write("one", "second");
        bench.cut_at(None);
        restore(&bench, &backup).unwrap();
        bench.calls()
    };
    assert!(total >= 10, "{total} calls");
    everywhere(total, |at, cut| {
        let (bench, backup) = with_database();
        // There is one from before already, which the next restore lets go.
        restore(&bench, &backup).unwrap();
        bench.write("two", "second");
        bench.cut_at(Some((at, cut)));
        let _ = restore(&bench, &backup);
        bench.cut_at(None);
        for server in ["one", "two"] {
            bench.write(server, &format!("on {server} after the break"));
        }
        assert!(bench.night("one"), "{at} {cut:?}");
        // What the site of the database shows is in the backup of that night, whatever the note said before.
        let saved = bench.backups("one").into_values().last().unwrap();
        assert_eq!(saved, bench.read("one"), "{at} {cut:?}: the night saved another database than the one in use");
        bench.set_up(&on("one")).unwrap();
        assert_eq!(bench.uses("one"), bench.uses("two"), "{at} {cut:?}");
        for _ in 0..2 {
            restore(&bench, &backup).unwrap();
            assert_eq!((bench.read("one"), bench.read("two")), (rows(&["first"]), rows(&["first"])), "{at} {cut:?}");
        }
        let all: Rows = bench.backups("one").into_values().flatten().collect();
        let here: Rows = bench.databases("one").iter().flat_map(|name| std::fs::read_to_string(bench.machine("one").join("dbs").join(name).join("rows")).unwrap().lines().map(|line| line.trim_start_matches("ROW ").to_string()).collect::<Vec<_>>()).collect();
        for row in ["first", "second", "on one after the break", "on two after the break"] {
            assert!(all.contains(row) || here.contains(row), "{at} {cut:?}: {row:?} is nowhere any more");
        }
    });
}

#[test]
fn an_undoing_that_breaks_off_is_finished_by_the_same_button() {
    everywhere(12, |at, cut| {
        let (bench, backup) = with_database();
        bench.write("one", "second");
        restore(&bench, &backup).unwrap();
        bench.cut_at(Some((at, cut)));
        let first = bench.owner().go_back(&on("one"), &mut |_| {});
        bench.cut_at(None);
        match first {
            // The person reads that it did not work, and presses the button again.
            Err(_) => drop(bench.owner().go_back(&on("one"), &mut |_| {}).unwrap()),
            // It worked but for a server, which the window offers to connect.
            Ok(done) if !done.missed.is_empty() => drop(bench.set_up(&on("one")).unwrap()),
            Ok(_) => {}
        }
        assert_eq!((bench.read("one"), bench.read("two")), (rows(&["first", "second"]), rows(&["first", "second"])), "{at} {cut:?}");
        assert!(bench.night("one"));
        assert_eq!(bench.backups("one").into_values().last().unwrap(), rows(&["first", "second"]), "{at} {cut:?}");
    });
}

/// A server that missed the restore goes on writing to the database from before. It is connected with the set-up, and its rows are saved
/// before that database ever goes.
#[test]
fn what_a_server_wrote_that_missed_a_restore_is_in_a_backup() {
    let (bench, backup) = with_database();
    bench.away("two", true);
    let done = restore(&bench, &backup).unwrap();
    assert_eq!(done.missed.len(), 1);
    bench.write("two", "an order");
    bench.away("two", false);
    bench.set_up(&on("one")).unwrap();
    assert_eq!((bench.read("one"), bench.read("two")), (rows(&["first"]), rows(&["first"])));
    restore(&bench, &backup).unwrap();
    let kept: Vec<String> = bench.backups("one").into_iter().filter(|(_, rows)| rows.contains("an order")).map(|(name, _)| name).collect();
    assert!(kept.len() == 1 && kept[0].ends_with("-before.sql.gz"), "{kept:?}");
    // And it can be restored like any other.
    restore(&bench, &kept[0]).unwrap();
    assert!(bench.read("two").contains("an order"));
}

/// What a restore is for: a database that cannot be read any more, or is gone.
#[test]
fn a_damaged_database_is_restored_and_the_one_from_before_stays() {
    let (bench, backup) = with_database();
    restore(&bench, &backup).unwrap();
    bench.write("one", "second");
    bench.damage("one");
    assert!(!bench.night("one"), "the night says so");
    let before = bench.databases("one");
    let done = restore(&bench, &backup).unwrap();
    assert!(done.unsaved.is_some() && done.missed.is_empty());
    assert_eq!(bench.read("two"), rows(&["first"]));
    assert!(before.iter().all(|name| bench.databases("one").contains(name)), "nothing went that could not be saved");
    // The database was dropped by hand.
    let (_, name) = bench.uses("one").unwrap();
    std::fs::remove_dir_all(bench.machine("one").join("dbs").join(name)).unwrap();
    let gone = bench.uses("one");
    assert!(restore(&bench, &backup).unwrap().unsaved.is_some());
    assert_eq!(bench.read("one"), rows(&["first"]));
    assert_ne!(bench.uses("one"), gone, "the new one stood beside it under another name while it was loaded");
}

#[test]
fn a_load_that_fails_leaves_the_site_where_it_is() {
    let (bench, backup) = with_database();
    let (uses, databases) = (bench.uses("one"), bench.databases("one"));
    std::fs::write(bench.machine("one").join("load-fails"), "").unwrap();
    assert_eq!(restore(&bench, &backup).unwrap_err().code, "database-restore");
    assert_eq!((bench.uses("one"), bench.databases("one")), (uses, databases));
}

/// A trigger may name its database. In a backup it names none, and a row with the same words keeps them.
#[test]
fn a_trigger_that_names_its_database_is_loaded_into_another_one() {
    let (bench, _) = with_database();
    let (_, name) = bench.uses("one").unwrap();
    let row = format!("ON {name}.posts");
    bench.write("one", &row);
    std::fs::write(bench.machine("one").join("dbs").join(&name).join("trigger"), "").unwrap();
    assert!(bench.night("one"));
    let newest = bench.backups("one").into_keys().next_back().unwrap();
    restore(&bench, &newest).unwrap();
    assert_ne!(bench.uses("one").unwrap().1, name);
    assert_eq!(bench.read("two"), rows(&["first", &row]));
}

/// A full disk stops the site and the proxy: a backup that has no room is not loaded.
#[test]
fn a_restore_without_the_room_for_it_changes_nothing() {
    let (bench, backup) = with_database();
    let (uses, databases) = (bench.uses("one"), bench.databases("one"));
    std::fs::write(bench.machine("one").join("free"), "524288").unwrap();
    assert_eq!(restore(&bench, &backup).unwrap_err().code, "database-room");
    assert_eq!((bench.uses("one"), bench.databases("one")), (uses, databases));
}

/// What a database held that went after a restore stays for five weeks, and no other backup goes for it.
#[test]
fn the_last_state_of_a_database_that_went_stays_for_weeks_and_takes_no_place() {
    let (bench, _) = with_database();
    let nights = |count: usize| {
        for day in 0..count {
            bench.write("one", &format!("day {day}"));
            assert!(bench.night("one"));
        }
        let (gone, others): (Vec<String>, Vec<String>) = bench.backups("one").into_keys().partition(|name| name.ends_with("-before.sql.gz"));
        (gone.len(), others.len())
    };
    assert_eq!(nights(40), (0, 11));
    let newest = bench.backups("one").into_keys().next_back().unwrap();
    restore(&bench, &newest).unwrap();
    restore(&bench, &newest).unwrap();
    assert_eq!(nights(20), (1, 11));
    assert_eq!(nights(20), (0, 11));
}

/// Who looks for the last good day restores one backup after the other, and presses "Back up now" between.
#[test]
fn looking_for_the_last_good_day_deletes_none() {
    let (bench, _) = with_database();
    for day in 0..40 {
        bench.write("one", &format!("day {day}"));
        assert!(bench.night("one"));
    }
    let before = bench.backups("one");
    assert_eq!(before.len(), 11, "seven days and four weeks: {:?}", before.keys());
    for name in before.keys().rev().take(7) {
        bench.owner().back_up("one", SITE, true).unwrap();
        restore(&bench, name).unwrap();
        assert_eq!(bench.read("two"), before[name], "{name}");
    }
    assert!(before.keys().all(|name| bench.backups("one").contains_key(name)), "one of the days went");
}

#[test]
fn a_backup_that_was_damaged_later_is_found_out_and_never_gets_a_new_hash() {
    let (bench, backup) = with_database();
    let file = bench.machine("one").join("base/backups").join(SITE).join(&backup);
    let mut bytes = std::fs::read(&file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&file, bytes).unwrap();
    assert!(bench.night("one") && bench.night("one"));
    assert_eq!(restore(&bench, &backup).unwrap_err().code, "database-backup-damaged");
}

/// An empty database, after a set-up for example, lets no backup with rows go.
#[test]
fn a_backup_without_a_table_pushes_no_other_out() {
    let (bench, backup) = with_database();
    let (_, name) = bench.uses("one").unwrap();
    std::fs::write(bench.machine("one").join("dbs").join(&name).join("rows"), "").unwrap();
    std::fs::write(bench.machine("one").join("dbs").join(&name).join("tables"), "0\n").unwrap();
    for _ in 0..20 {
        assert!(bench.night("one"));
    }
    assert!(bench.backups("one").contains_key(&backup));
}

/// `one` is lost and is set up again under its name; `two` holds copies.
#[test]
fn a_server_that_is_set_up_again_says_who_has_copies_and_the_other_way_works() {
    let (bench, backup) = with_database();
    let copies = bench.machine("two").join("root/copies").join(SITE);
    std::fs::create_dir_all(&copies).unwrap();
    for name in [backup.as_str(), "index"] {
        std::fs::copy(bench.machine("one").join("base/backups").join(SITE).join(name), copies.join(name)).unwrap();
    }
    bench.new_machine("one");
    let plan = bench.owner().plan(&on("one")).unwrap();
    let held = plan.notes.iter().find_map(|note| if let Note::Copies(held) = note { Some(held.clone()) } else { None }).unwrap();
    assert_eq!((held[0].server.as_str(), held[0].newest.as_str()), ("two", backup.as_str()));
    assert!(plan.to_text().contains("two holds"), "{}", plan.to_text());
    // On the other server, from its copy.
    bench.set_up(&on("two")).unwrap();
    assert!(bench.read("one").is_empty());
    let list = bench.owner().backups(&on("two")).unwrap();
    assert!(list.copies.iter().any(|(name, _)| *name == backup));
    bench.owner().restore(&on("two"), &backup, true, &mut |_| {}).unwrap();
    assert_eq!((bench.read("one"), bench.read("two")), (rows(&["first"]), rows(&["first"])));
}

/// The site moved to `two`; `one` still has the old rows. Nothing on `one` takes the site away from the database it uses.
#[test]
fn the_old_database_of_a_server_that_the_site_left_takes_nothing_with_it() {
    let (bench, backup) = with_database();
    bench.set_up(&on("two")).unwrap();
    bench.write("one", "on the new one");
    assert_eq!(bench.uses("one").unwrap().0, "two");
    for failure in [restore(&bench, &backup).unwrap_err(), bench.owner().go_back(&on("one"), &mut |_| {}).unwrap_err()] {
        assert_eq!(failure.code, "database-away");
    }
    let plan = bench.owner().plan(&on("one")).unwrap();
    assert!(plan.notes.iter().any(|note| matches!(note, Note::Rows { tables: 1, newest: Some(_) })), "{:?}", plan.notes);
    let done = bench.owner().remove(&on("one"), Leave::WithLast, &mut |_| {}).unwrap();
    assert!(done.missed.is_empty() && done.server_gone);
    assert_eq!((bench.read("one"), bench.read("two")), (rows(&["on the new one"]), rows(&["on the new one"])));
}

#[test]
fn a_removal_saves_everything_first_and_can_be_finished_later() {
    let total = {
        let (bench, _) = with_database();
        bench.cut_at(None);
        bench.owner().remove(&on("one"), Leave::WithLast, &mut |_| {}).unwrap();
        bench.calls()
    };
    everywhere(total, |at, cut| {
        let (bench, _) = with_database();
        bench.write("two", "the last order");
        bench.cut_at(Some((at, cut)));
        let first = bench.owner().remove(&on("one"), Leave::WithLast, &mut |_| {});
        bench.cut_at(None);
        if !first.is_ok_and(|done| done.missed.is_empty()) {
            // When everything was gone already and only the answer was lost, there is nothing left to do.
            if let Err(failure) = bench.owner().remove(&on("one"), Leave::WithLast, &mut |_| {}) {
                assert_eq!(failure.code, "database-none", "{at} {cut:?}");
            }
        }
        assert_eq!((bench.uses("one"), bench.uses("two"), bench.databases("one")), (None, None, Vec::new()), "{at} {cut:?}");
        assert!(bench.backups("one").into_values().any(|rows| rows.contains("the last order")), "{at} {cut:?}");
    });
}

#[test]
fn a_database_that_cannot_be_saved_is_removed_only_when_the_owner_says_so() {
    let (bench, backup) = with_database();
    bench.damage("one");
    assert!(bench.owner().remove(&on("one"), Leave::WithLast, &mut |_| {}).is_err());
    assert!(bench.uses("one").is_some() && bench.uses("two").is_some(), "the site goes on as it is");
    // The bench would stop at rows that are in no backup; the damaged ones are.
    bench.owner().remove(&on("one"), Leave::AsTheyAre, &mut |_| {}).unwrap();
    assert!(bench.uses("one").is_none() && bench.backups("one").contains_key(&backup));
}

#[test]
fn the_backups_go_with_the_copies_also_on_a_server_that_was_off() {
    let (bench, backup) = with_database();
    let copies = bench.machine("two").join("root/copies").join(SITE);
    std::fs::create_dir_all(&copies).unwrap();
    for name in [backup.as_str(), "index"] {
        std::fs::copy(bench.machine("one").join("base/backups").join(SITE).join(name), copies.join(name)).unwrap();
    }
    bench.away("two", true);
    let done = bench.owner().remove(&on("one"), Leave::Nothing, &mut |_| {}).unwrap();
    assert_eq!(done.missed[0].0, "two");
    assert!(copies.exists());
    bench.away("two", false);
    assert!(bench.owner().remove(&on("one"), Leave::Nothing, &mut |_| {}).unwrap().missed.is_empty());
    assert!(!copies.exists() && bench.backups("one").is_empty() && bench.uses("two").is_none());
    assert_eq!(bench.owner().remove(&on("one"), Leave::WithLast, &mut |_| {}).unwrap_err().code, "database-none");
}

/// `one` was lost and is set up again with an empty database, and the owner takes that one away again with its backups. The copies on `two` are
/// the last ones of the database that was lost.
#[test]
fn the_last_copies_of_a_lost_database_stay_and_are_named() {
    for two_is_off in [false, true] {
        let (bench, backup) = with_database();
        let copies = bench.machine("two").join("root/copies").join(SITE);
        std::fs::create_dir_all(&copies).unwrap();
        for name in [backup.as_str(), "index"] {
            std::fs::copy(bench.machine("one").join("base/backups").join(SITE).join(name), copies.join(name)).unwrap();
        }
        bench.new_machine("one");
        bench.later(3);
        bench.set_up(&on("one")).unwrap();
        bench.away("two", two_is_off);
        let mut done = bench.owner().remove(&on("one"), Leave::Nothing, &mut |_| {}).unwrap();
        if two_is_off {
            assert_eq!(done.missed.len(), 1);
            bench.away("two", false);
            done = bench.owner().remove(&on("one"), Leave::Nothing, &mut |_| {}).unwrap();
        }
        assert!(done.missed.is_empty() && copies.join(&backup).exists());
        assert_eq!((done.left.len(), done.left[0].server.as_str(), done.left[0].newest.as_str()), (1, "two", backup.as_str()));
    }
}

/// A restore that names no network asks one server and misses none. The others are cut off by it, and until then `two` writes to the database
/// that goes.
#[test]
fn a_restore_of_one_server_saves_what_the_others_write_until_they_are_cut_off() {
    let (bench, backup) = with_database();
    bench.away("two", true);
    restore(&bench, &backup).unwrap();
    bench.away("two", false);
    let (_, old) = bench.uses("two").unwrap();
    bench.keeps_open("one", &old);
    let done = bench.owner().restore(&Ask { network: None, ..on("one") }, &backup, false, &mut |_| {}).unwrap();
    assert!(done.missed.is_empty() && !bench.databases("one").contains(&old));
    assert!(bench.backups("one").into_values().any(|rows| rows.contains("written before the cut")));
}

/// Without a server that was missed the databases of earlier restores go one by one, and what a server used until now stays once more.
#[test]
fn databases_from_before_earlier_restores_go_when_nobody_can_write_to_them() {
    let (bench, backup) = with_database();
    bench.away("two", true);
    restore(&bench, &backup).unwrap();
    restore(&bench, &backup).unwrap();
    bench.away("two", false);
    let first = names_of(SITE);
    // `two` was on the first one until this call.
    restore(&bench, &backup).unwrap();
    assert!(bench.databases("one").contains(&first), "{:?}", bench.databases("one"));
    restore(&bench, &backup).unwrap();
    assert!(!bench.databases("one").contains(&first) && bench.databases("one").len() == 2, "{:?}", bench.databases("one"));
}

#[test]
fn a_set_up_after_a_removal_takes_the_data_that_azproxy_left_and_no_other() {
    let (bench, _) = with_database();
    std::fs::write(bench.machine("one").join("mysql/ibdata1"), "of azproxy").unwrap();
    bench.owner().remove(&on("one"), Leave::WithLast, &mut |_| {}).unwrap();
    assert_eq!(bench.owner().plan(&on("one")).unwrap().blocked, None);
    // Somebody ran a server of his own on it afterwards, and removed it.
    std::fs::write(bench.machine("one").join("mysql/ibdata1"), "of somebody else, and longer").unwrap();
    assert_eq!(bench.owner().plan(&on("one")).unwrap().blocked.as_deref(), Some("data-left"));
    assert_eq!(bench.set_up(&on("one")).unwrap_err().code, "database-data-left");
    assert!(!bench.machine("one").join("installed").exists());
    // And one that is installed and not of azproxy.
    std::fs::write(bench.machine("two").join("installed"), "").unwrap();
    assert_eq!(bench.set_up(&on("two")).unwrap_err().code, "database-not-ours");
}

#[test]
fn a_service_of_a_user_and_a_server_of_another_network_are_refused_before_anything_is_sent() {
    let bench = Bench::new();
    assert!(bench.owner().plan(&Ask { network: Some("other".to_string()), ..on("one") }).is_err());
    assert!(bench.owner().plan(&Ask { site: "../x".to_string(), ..on("one") }).is_err());
    let record = crate::home::ProxyRecord { mode: Mode::User, ..bench.home.record("one").unwrap() };
    bench.home.save_record(&record).unwrap();
    assert_eq!(bench.set_up(&on("one")).unwrap_err().code, "database-user-mode");
    assert!(bench.log().is_empty());
}

/// apt takes no package away to make room, and nobody's data is started on.
#[test]
fn the_packages_are_installed_without_taking_anything_away() {
    let installs: Vec<&str> = STEPS.lines().filter(|line| line.contains("quiet apt-get") && line.contains(" install ")).collect();
    assert_eq!(installs.len(), 2, "one for the set-up, one for the update");
    assert!(installs.iter().all(|line| line.contains("--no-remove")), "{installs:?}");
    let at = |part: &str| STEPS.find(part).unwrap();
    assert!(at("if left_data; then fail data-left") < at("--no-remove --no-install-recommends install mariadb-server"));
}

/// The words of the scripts each have a sentence: a person never reads the word alone.
#[test]
fn every_error_of_the_scripts_has_a_sentence() {
    let mut seen = 0;
    for text in [STEPS, NIGHTLY] {
        for start in ["fail ", "note "] {
            for rest in text.split(start).skip(1) {
                let (word, after) = rest.split_at(rest.find(|letter: char| !letter.is_ascii_lowercase() && letter != '-').unwrap_or(rest.len()));
                let is_call = if start == "fail " { after.starts_with(' ') && after[1..].starts_with(|letter: char| letter.is_ascii_digit()) } else { after.starts_with(" \"$") };
                if is_call {
                    assert!(sentence(word).is_some(), "{word}");
                    seen += 1;
                }
            }
        }
    }
    assert!(seen > 25, "{seen}");
}

/// A server that misses two restores one after the other still writes to the database from before the first one.
#[test]
fn a_server_that_misses_two_restores_keeps_the_database_it_writes_to() {
    let (bench, backup) = with_database();
    bench.away("two", true);
    assert_eq!(restore(&bench, &backup).unwrap().missed.len(), 1);
    bench.write("two", "an order");
    assert_eq!(restore(&bench, &backup).unwrap().missed.len(), 1);
    bench.write("two", "an order after the second");
    assert!(bench.read("two").contains("an order"));
}

/// The database from before a restore has rows that no backup has: a removal that keeps the backups saves them too.
#[test]
fn a_removal_saves_the_database_from_before_a_restore_too() {
    let (bench, backup) = with_database();
    bench.away("two", true);
    restore(&bench, &backup).unwrap();
    bench.write("two", "an order");
    bench.away("two", false);
    bench.set_up(&on("one")).unwrap();
    bench.owner().remove(&on("one"), Leave::WithLast, &mut |_| {}).unwrap();
    assert!(bench.backups("one").into_values().any(|rows| rows.contains("an order")));
}
