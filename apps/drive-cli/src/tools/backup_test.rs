use std::{fs, sync::Arc};

use azlin_drop::Seeded;
use azul_storage::verbs::retention::{object_key, record_key};
use serde_json::Value;

use crate::{
    tools::proc::ProcSpec,
    tools_harness::{Effect, LocalOpener, Out, Program, World, NOW},
};

fn sqlite3(stdout: &[u8], copy: Option<&'static [u8]>) -> Program {
    let effect: Effect = Arc::new(move |spec: &ProcSpec| {
        let wanted = spec.args.iter().find_map(|a| a.strip_prefix(".backup '"));
        if let (Some(path), Some(bytes)) = (wanted, copy) {
            fs::write(path.trim_end_matches('\''), bytes).unwrap();
        }
    });
    Program {
        stdout: stdout.to_vec(),
        version: String::from("3.45.1"),
        effect: Some(effect),
        ..Program::default()
    }
}

fn world(name: &str) -> World {
    let mut w = World::new(name);
    w.keygen("backups");
    w
}

fn backup(w: &mut World, db: &str, more: &[&str]) -> Out {
    let mut args = vec!["backup", "db", "sqlite", db];
    args.extend_from_slice(more);
    w.run(&args, b"")
}

/// The names in a folder of the drive that end like this.
fn names(w: &World, folder: &str, ending: &str) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(w.bucket.join(folder))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(ending))
        .collect();
    found.sort();
    found
}

fn stored(w: &World, set: &str) -> usize {
    names(w, &format!("backups/{set}"), ".azb").len()
}

/// The set that a server named itself: `db1-3f9a2c-sqlite-db`.
fn own_set(w: &World, folder: &str, what: &str) -> String {
    let found = names(w, folder, &format!("-{what}"));
    assert_eq!(found.len(), 1, "{found:?}");
    found[0].clone()
}

fn status(w: &World, set: &str) -> Value {
    let text = fs::read_to_string(w.path(&format!("state/status/{set}.json"))).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// sqlite3 ends with 0 after a dump it broke off (a locked database, a damaged page): its text ends
/// with ROLLBACK. It was stored as a good backup, and the keep rules removed a good one for it.
#[test]
fn a_dump_that_was_broken_off_is_no_backup_and_removes_none() {
    let mut w = world("backup-cut-dump");
    let whole = b"BEGIN TRANSACTION;\nCREATE TABLE t(a);\nINSERT INTO t VALUES(1);\nCOMMIT;\n";
    w.program("sqlite3", sqlite3(whole, None));
    let how = ["--method", "dump", "--keep-last", "1", "--set", "sqlite-app"];
    let good = backup(&mut w, "/srv/app.db", &how);
    assert_eq!(good.code, 0, "{}", good.stderr);
    assert_eq!(stored(&w, "sqlite-app"), 1);

    w.program(
        "sqlite3",
        sqlite3(b"BEGIN TRANSACTION;\nROLLBACK; -- due to errors\n", None),
    );
    w.clock.set(NOW + 86_400);
    let cut = backup(&mut w, "/srv/app.db", &how);
    assert_eq!(cut.code, 10, "{}", cut.stderr);
    assert!(
        cut.stderr.contains("does not end with COMMIT;"),
        "{}",
        cut.stderr
    );
    assert_eq!(
        stored(&w, "sqlite-app"),
        1,
        "the good one is still there, alone"
    );
    assert_eq!(status(&w, "sqlite-app")["ok"], false);
    assert_eq!(status(&w, "sqlite-app")["last_success"], NOW);
}

/// `.backup` copies damaged pages as they are and ends with 0. The copy may be all there is, so it is
/// stored; it takes no older backup's place, and the run ends with an error.
#[test]
fn a_copy_of_a_damaged_database_is_stored_and_removes_no_older_one() {
    let mut w = world("backup-damaged-copy");
    let pages: Option<&'static [u8]> = Some(b"SQLite format 3\0 pages");
    w.program("sqlite3", sqlite3(b"ok\n", pages));
    let keep = ["--keep-last", "1", "--set", "sqlite-app"];
    assert_eq!(backup(&mut w, "/srv/app.db", &keep).code, 0);

    let said = b"*** in database main ***\nPage 2: btreeInitPage() returns error code 11\n";
    let malformed = Program {
        code_when: Some(Arc::new(|spec| {
            i32::from(spec.args.iter().any(|a| a.contains("quick_check")))
        })),
        stderr: String::from("Error: stepping, database disk image is malformed (11)"),
        ..sqlite3(b"", pages)
    };
    for (at, program) in [(1, sqlite3(said, pages)), (2, malformed)] {
        w.program("sqlite3", program);
        w.clock.set(NOW + at * 60);
        let out = backup(&mut w, "/srv/app.db", &keep);
        assert_eq!(out.code, 1, "{}", out.stderr);
        assert!(
            out.stderr.contains("the database is damaged"),
            "{}",
            out.stderr
        );
        assert_eq!(
            stored(&w, "sqlite-app"),
            1 + at as usize,
            "stored beside the good one"
        );
        assert_eq!(status(&w, "sqlite-app")["code"], "database-damaged");
        assert_eq!(status(&w, "sqlite-app")["last_success"], NOW);
    }
}

/// A database whose program brings a collation of its own is whole: sqlite3 only cannot say so.
#[test]
fn a_copy_that_cannot_be_checked_is_a_backup_with_a_warning() {
    let mut w = world("backup-unchecked-copy");
    let own_collation = Program {
        code_when: Some(Arc::new(|spec| {
            i32::from(spec.args.iter().any(|a| a.contains("quick_check")))
        })),
        stderr: String::from("Error: in prepare, no such collation sequence: icu_root"),
        ..sqlite3(b"", Some(b"SQLite format 3\0 pages"))
    };
    w.program("sqlite3", own_collation);
    let out = backup(&mut w, "/srv/app.db", &["--keep-last", "1", "--set", "sqlite-app"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("no such collation"), "{}", out.stderr);
    assert_eq!(stored(&w, "sqlite-app"), 1);
    // A settings file of the user's must not dress the answer up.
    let asked = w
        .starts()
        .into_iter()
        .find(|s| s.args.iter().any(|a| a.contains("quick_check")))
        .unwrap();
    assert!(
        asked.args.contains(&"-noheader".to_string()) && asked.args.contains(&"-list".to_string())
    );
    let read_only = asked.args.contains(&"-readonly".to_string());
    assert!(
        !read_only,
        "the sqlite3 of a Mac opens no WAL copy read-only"
    );

    // A NULL where the table says NOT NULL by now: the file is whole.
    w.program(
        "sqlite3",
        sqlite3(b"NULL value in t.a\n", Some(b"SQLite format 3\0 pages")),
    );
    w.clock.set(NOW + 60);
    let out = backup(&mut w, "/srv/app.db", &["--keep-last", "1", "--set", "sqlite-app"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("NULL value in t.a"), "{}", out.stderr);
    assert_eq!(stored(&w, "sqlite-app"), 1, "the keep rules went on");
}

/// A server's sqlite3 is often older than the SQLite inside a program. It calls a schema with newer words
/// malformed, and the healthy database was damaged every night: a restore passed its backups over.
#[test]
fn a_schema_this_sqlite3_does_not_know_is_no_damage() {
    let answers = |stderr: &str| Program {
        code_when: Some(Arc::new(|spec| {
            i32::from(spec.args.iter().any(|a| a.contains("quick_check"))) * 11
        })),
        stderr: stderr.to_string(),
        ..sqlite3(b"", Some(b"SQLite format 3\0 pages"))
    };
    let newer = [
        "Error: in prepare, malformed database schema (newer) - near \"STRICT\": syntax error (11)",
        "Error: in prepare, malformed database schema (t) - unknown table option: STRICT (11)",
    ];
    let damaged = [
        "Error: in prepare, malformed database schema (t) - invalid rootpage (11)",
        "Error: in prepare, malformed database schema (i) - orphan index (11)",
        "Error: in prepare, file is not a database (26)",
    ];
    let said = newer.iter().map(|text| (text, 0)).chain(damaged.iter().map(|text| (text, 1)));
    for (n, (text, code)) in said.enumerate() {
        let mut w = world("backup-newer-schema");
        w.program("sqlite3", answers(text));
        w.clock.set(NOW + n as u64);
        let out = backup(&mut w, "/srv/app.db", &["--set", "app"]);
        assert_eq!(out.code, code, "{text}: {}", out.stderr);
        assert_eq!(out.stderr.contains("could not check the copy"), code == 0, "{text}: {}", out.stderr);
        let list = w.run(&["backup", "list", "app"], b"").out();
        assert_eq!(list.contains("copy of a damaged database"), code == 1, "{text}: {list}");
    }
}

/// Two databases with one file name had one set: the keep rules of the one removed the backups of
/// the other.
#[test]
fn a_second_database_of_the_same_name_needs_a_set_of_its_own() {
    let mut w = world("backup-same-name");
    w.program(
        "sqlite3",
        sqlite3(b"ok\n", Some(b"SQLite format 3\0 pages")),
    );
    let keep = ["--keep-last", "1"];
    assert_eq!(backup(&mut w, "/srv/blog/db.sqlite3", &keep).code, 0);
    w.clock.set(NOW + 60);
    let other = backup(&mut w, "/srv/shop/db.sqlite3", &keep);
    assert_eq!(other.code, 64, "{}", other.stderr);
    assert!(
        other.stderr.contains("/srv/blog/db.sqlite3") && other.stderr.contains("--set NAME"),
        "{}",
        other.stderr
    );
    let set = own_set(&w, "backups", "sqlite-db");
    assert_eq!(stored(&w, &set), 1, "the blog's backup is still there");
    assert_eq!(status(&w, &set)["ok"], true, "and so is its status");

    let named = backup(
        &mut w,
        "/srv/shop/db.sqlite3",
        &["--set", "shop", "--keep-last", "1"],
    );
    assert_eq!(named.code, 0, "{}", named.stderr);
    w.clock.set(NOW + 120);
    let again = backup(&mut w, "/srv/shop/../blog/./db.sqlite3", &keep);
    assert_eq!(
        again.code, 0,
        "the first one goes on, however it is spelled: {}",
        again.stderr
    );

    w.program(
        "pg_dump",
        Program {
            stdout: b"a dump".to_vec(),
            ..Program::default()
        },
    );
    for (at, more) in [&[][..], &["--host", "localhost"], &["--port", "5432"]]
        .into_iter()
        .enumerate()
    {
        w.clock.set(NOW + 200 + at as u64);
        let out = w.run(
            &[&["backup", "db", "postgres", "shop"][..], more].concat(),
            b"",
        );
        assert_eq!(out.code, 0, "{more:?}: {}", out.stderr);
    }
    let elsewhere = w.run(&["backup", "db", "postgres", "shop", "--host", "db2"], b"");
    assert_eq!(elsewhere.code, 64, "{}", elsewhere.stderr);
}

/// Two databases of one name in two folders of the drive never shared a backup: the second one was
/// refused every night, because they share a status file.
#[test]
fn two_databases_of_one_name_in_two_folders_are_both_backed_up() {
    let mut w = world("backup-two-folders");
    w.program(
        "sqlite3",
        sqlite3(b"ok\n", Some(b"SQLite format 3\0 pages")),
    );
    for (night, (db, folder)) in [
        ("/srv/blog/db.sqlite3", "backups/blog"),
        ("/srv/shop/db.sqlite3", "backups/shop"),
        ("/srv/blog/db.sqlite3", "backups/blog"),
    ]
    .into_iter()
    .enumerate()
    {
        w.clock.set(NOW + night as u64 * 60);
        let out = backup(&mut w, db, &["--folder", folder, "--keep-last", "5"]);
        assert_eq!(out.code, 0, "{db}: {}", out.stderr);
    }
    let count = |folder: &str| {
        let set = own_set(&w, folder, "sqlite-db");
        names(&w, &format!("{folder}/{set}"), ".azb").len()
    };
    assert_eq!((count("backups/blog"), count("backups/shop")), (2, 1));
}

const DAY: u64 = 86_400;

/// Two servers of one name on one drive.
fn two_servers(name: &str) -> (World, World) {
    let one = server(name, b"the first server");
    let mut two = server(&format!("{name}-2"), b"the second server");
    two.bucket.clone_from(&one.bucket);
    two.parts.opener = Box::new(LocalOpener(one.bucket.clone()));
    (one, two)
}

fn server(name: &str, seed: &'static [u8]) -> World {
    let mut w = World::new(name);
    w.parts.entropy = Box::new(Seeded::new(seed));
    w.keygen("backups");
    w.program(
        "pg_dump",
        Program {
            stdout: b"a dump".to_vec(),
            ..Program::default()
        },
    );
    w
}

/// What a version that knew no servers left: a status file, and backups that say nobody's name.
fn has_an_old_set(w: &World) {
    let dir = w.path("state/status");
    fs::create_dir_all(&dir).unwrap();
    let text = format!("{{\"version\":1,\"set\":\"postgres-shop\",\"ok\":true,\"last_success\":{}}}", NOW - DAY);
    fs::write(dir.join("postgres-shop.json"), text).unwrap();
}

fn old_backup(w: &World, at: u64) {
    let key = w.bucket.join(object_key("backups/postgres-shop", at, "pgdump"));
    fs::create_dir_all(key.parent().unwrap()).unwrap();
    fs::write(key, b"AZBK an older version made this").unwrap();
}

fn night(w: &mut World, at: u64, more: &[&str]) -> Out {
    w.clock.set(at);
    w.run(&[&["backup", "db", "postgres", "shop"][..], more].concat(), b"")
}

/// The backup that the last run of this server made.
fn latest(w: &World, set: &str) -> std::path::PathBuf {
    w.bucket.join(status(w, set)["key"].as_str().expect("the last run stored one"))
}

fn there(w: &World, set: &str, at: u64) -> bool {
    w.bucket.join(object_key(&format!("backups/{set}"), at, "pgdump")).exists()
}

/// Two servers share a set of an older version. The keep rules of the later one removed the backup that
/// the earlier one had made that night, every night.
#[test]
fn two_servers_in_one_old_set_both_keep_their_backups() {
    let (mut one, mut two) = two_servers("backup-old-set");
    has_an_old_set(&one);
    has_an_old_set(&two);
    old_backup(&one, NOW - 2 * DAY);
    old_backup(&one, NOW - DAY + 300);
    for at in (0..3).map(|n| NOW + n * DAY) {
        for w in [&mut one, &mut two] {
            let out = night(w, at, &["--keep-daily", "1"]);
            assert_eq!(out.code, 0, "in the same second: {}", out.stderr);
        }
        assert!(latest(&one, "postgres-shop").exists() && latest(&two, "postgres-shop").exists(), "both of this night");
    }
    assert!(there(&one, "postgres-shop", NOW - 2 * DAY) && there(&one, "postgres-shop", NOW - DAY + 300), "nobody's");
    assert_eq!(stored(&one, "postgres-shop"), 4, "and of each server the older ones are gone");
    assert_eq!(names(&one, "backups/postgres-shop", ".by").len(), 2, "with their records");
    assert_eq!(names(&one, "backups", ""), ["postgres-shop"], "an old set goes on");
    assert_eq!(status(&one, "postgres-shop")["kept"], 1);
}

/// Containers and cloned machines often have one name.
#[test]
fn two_servers_of_one_name_have_two_sets() {
    let (mut one, mut two) = two_servers("backup-one-name");
    for at in [NOW, NOW + DAY] {
        for (w, at) in [(&mut one, at), (&mut two, at)] {
            let out = night(w, at, &["--keep-last", "5"]);
            assert_eq!(out.code, 0, "{}", out.stderr);
        }
    }
    let sets = names(&one, "backups", "-postgres-shop");
    assert_eq!(sets.len(), 2, "{sets:?}");
    for set in &sets {
        assert!(set.starts_with("db1-"), "{set}");
        assert_eq!(stored(&one, set), 2, "the second night goes where the first one went");
    }
    let shown = one.run(&["backup", "status"], b"").out();
    assert_eq!(shown.lines().count(), 2, "{shown}");
    assert!(sets.iter().all(|set| shown.contains(&format!("{set}: 2 backups, "))), "{shown}");
    assert!(!shown.contains("not removed"), "{shown}");
}

/// A server whose state folder is gone after each run, as in a container.
fn container(w: &World) {
    fs::create_dir_all(w.path("root")).unwrap();
    fs::write(w.path("root/.dockerenv"), b"").unwrap();
}

fn started_empty(w: &World) {
    let _ = fs::remove_dir_all(w.path("state"));
}

/// A container job from before sets had names of servers. It must not stop, and it cannot know which
/// backups are its own: it removes none, and says so each time.
#[test]
fn an_old_container_job_goes_on_and_removes_nothing() {
    let mut w = server("backup-container", b"a container");
    container(&w);
    w.set("AZDRIVE_PING_URL", "https://hc.example.test/abc");
    old_backup(&w, NOW - DAY);
    for day in 0..3u64 {
        started_empty(&w);
        let out = night(&mut w, NOW + day * DAY, &["--keep-last", "1"]);
        assert_eq!(out.code, 0, "{}", out.stderr);
        let said: Vec<&str> = out.stderr.lines().filter(|line| line.contains("old backups are not removed")).collect();
        assert_eq!(said.len(), 1, "one line, every time: {}", out.stderr);
        assert!(said[0].contains("Add --set postgres-shop and AZDRIVE_SERVER="), "{}", said[0]);
        let (url, body) = w.pings().pop().unwrap();
        assert!(url.ends_with("/abc") && body.contains("old backups are not removed"), "{url}: {body}");
        assert_eq!(stored(&w, "postgres-shop"), 2 + day as usize);
    }
    assert!(there(&w, "postgres-shop", NOW - DAY));
    assert_eq!(status(&w, "postgres-shop")["ok"], true);
    let shown = w.run(&["backup", "status"], b"");
    assert!(shown.out().starts_with("postgres-shop: 4 backups, "), "{}", shown.out());
    assert!(shown.out().ends_with(", old backups are not removed\n"), "{}", shown.out());
    assert_eq!(w.run(&["backup", "status", "--json"], b"").json()["old_backups_removed"], false);
    let prune = w.run(&["backup", "prune", "postgres-shop", "--keep-last", "1"], b"");
    assert!(prune.stderr.contains("removed 0, left 4 alone ("), "how many and how much: {}", prune.stderr);

    // With what the line says to add, the keep rules go on, for its own backups.
    w.set("AZDRIVE_SERVER", "shop-cron-1");
    for day in 3..6u64 {
        started_empty(&w);
        let out = night(&mut w, NOW + day * DAY, &["--set", "postgres-shop", "--keep-last", "1"]);
        assert_eq!(out.code, 0, "{}", out.stderr);
        assert!(!out.stderr.contains("not removed"), "{}", out.stderr);
    }
    assert_eq!(stored(&w, "postgres-shop"), 5, "one of its own, and the four that are nobody's");
}

/// Copies of one container start in the same second.
#[test]
fn two_containers_of_one_name_lose_no_backup() {
    let (mut one, mut two) = two_servers("backup-two-containers");
    container(&one);
    container(&two);
    for day in 0..3u64 {
        for w in [&mut one, &mut two] {
            started_empty(w);
            let out = night(w, NOW + day * DAY, &["--keep-daily", "1"]);
            assert_eq!(out.code, 0, "{}", out.stderr);
        }
        assert_eq!(stored(&one, "postgres-shop"), 2 * (day as usize + 1));
    }
}

/// Two jobs of one set in one second: the later one was refused after its dump.
#[test]
fn a_second_that_is_taken_is_passed_over() {
    let mut w = server("backup-one-second", b"a server");
    for more in 1..=3 {
        let out = night(&mut w, NOW, &["--set", "shop"]);
        assert_eq!(out.code, 0, "{}", out.stderr);
        assert_eq!(stored(&w, "shop"), more);
    }
}

/// A state folder that cannot be written stops no backup.
#[test]
fn a_server_without_an_id_goes_on_in_the_old_set() {
    let mut w = server("backup-no-id", b"a server");
    fs::create_dir_all(w.path("state/server.json")).unwrap();
    let out = night(&mut w, NOW, &["--keep-last", "1"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("old backups are not removed"), "{}", out.stderr);
    assert_eq!(names(&w, "backups", ""), ["postgres-shop"]);
}

/// The owner prunes for servers that may only write.
#[test]
fn a_prune_leaves_other_servers_alone_unless_it_is_told() {
    let (mut one, mut two) = two_servers("backup-prune-servers");
    let set = "postgres-shop";
    old_backup(&one, NOW - 2 * DAY);
    old_backup(&one, NOW - DAY);
    for at in [NOW, NOW + DAY] {
        assert_eq!(night(&mut one, at, &["--set", set]).code, 0);
        assert_eq!(night(&mut two, at, &["--set", set]).code, 0);
    }
    let mut owner = server("backup-prune-owner", b"the owner");
    owner.bucket.clone_from(&one.bucket);
    owner.parts.opener = Box::new(LocalOpener(one.bucket.clone()));
    let prune = ["backup", "prune", set, "--keep-last", "1"];
    let out = owner.run(&[&prune[..], &["--quiet"]].concat(), b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(
        out.stderr.contains("none was removed, left 6 alone (") && out.stderr.contains("--all-servers"),
        "a prune on a schedule that does nothing says so: {}",
        out.stderr
    );
    assert_eq!(stored(&one, set), 6);

    assert_eq!(one.run(&prune, b"").code, 0);
    assert!(!there(&one, set, NOW) && latest(&one, set).exists());
    assert_eq!(stored(&one, set), 5, "a server removes its own");

    azul_storage::testing::arrive_as_named(&one.bucket);
    let all = owner.run(&[&prune[..], &["--all-servers"]].concat(), b"");
    assert_eq!(all.code, 0, "{}", all.stderr);
    assert!(all.stderr.contains("2 of them say no server"), "{}", all.stderr);
    assert!(latest(&one, set).exists() && latest(&two, set).exists() && there(&one, set, NOW - DAY), "the newest of each");
    assert_eq!(stored(&one, set), 3);
}

/// A machine that was cloned with its name, its id and its state folder has the mark of the one it was
/// made from. Whichever of the two ended first removed the other's backup of the night before.
#[test]
fn a_cloned_server_and_its_original_keep_their_backups() {
    for named in [&[][..], &["--set", "shop"]] {
        let (mut one, mut two) = two_servers("backup-clone");
        let how = [&["--keep-daily", "2"][..], named].concat();
        assert_eq!(night(&mut one, NOW, &how).code, 0);
        let set = names(&one, "backups", "shop").remove(0);
        for folder in ["", "status", "made"] {
            fs::create_dir_all(two.path("state").join(folder)).unwrap();
        }
        for file in ["server.json".to_string(), format!("status/{set}.json"), format!("made/{set}")] {
            fs::copy(one.path("state").join(&file), two.path("state").join(&file)).unwrap();
        }
        let link = one.path("link.json").display().to_string();
        two.set("AZDRIVE_LINK", &link);
        let mut made = Vec::new();
        for at in (1..5).map(|n| NOW + n * DAY) {
            // The clone starts later and is done first.
            let clone = night(&mut two, at + 5, &how);
            let original = night(&mut one, at, &how);
            assert_eq!((clone.code, original.code), (0, 0), "{}{}", clone.stderr, original.stderr);
            made.push([latest(&two, &set), latest(&one, &set)]);
        }
        for [clone, original] in &made[2..] {
            assert!(original.exists() && clone.exists(), "the last two nights of both: {:?}", names(&one, &format!("backups/{set}"), ".azb"));
        }
        assert_eq!(stored(&one, &set), 4);
    }
}

/// A clone and its original start in one second and have one name for everything: nothing but the backups
/// shows that there are two.
#[test]
fn a_clone_is_noticed_and_the_two_part_their_seconds() {
    let (mut one, mut two) = two_servers("backup-clone-second");
    let how = ["--set", "shop", "--keep-daily", "3"];
    assert_eq!(night(&mut one, NOW, &how).code, 0);
    fs::create_dir_all(two.path("state/made")).unwrap();
    for file in ["server.json", "made/shop"] {
        fs::copy(one.path("state").join(file), two.path("state").join(file)).unwrap();
    }
    let first = night(&mut two, NOW + DAY, &how);
    assert!(!first.stderr.contains("a copy of this server"), "{}", first.stderr);
    for n in 1..=4 {
        for w in [&mut one, &mut two] {
            let out = night(w, NOW + n * DAY + 3600, &how);
            assert_eq!(out.code, 0, "{}", out.stderr);
            assert!(n == 1 || out.stderr.contains("a copy of this server is at work"), "night {n}: {}", out.stderr);
        }
    }
    assert!((1..=4).any(|n| !there(&one, "shop", NOW + n * DAY + 3600)), "{:?}", names(&one, "backups/shop", ".azb"));
    assert_eq!(stored(&one, "shop"), 6, "three days of each");
}

/// Points the run at the state folder of a job of the system.
fn system_job(w: &mut World, name: &str) {
    let dir = w.path("root/var/lib/azdrive").join(name);
    fs::create_dir_all(&dir).unwrap();
    w.set("AZDRIVE_STATE_DIR", &dir.display().to_string());
}

/// The jobs of the system have a state folder each. A job that does nothing but prune found no id in its
/// own and removed nothing, and cron never showed that.
#[test]
fn a_prune_job_knows_the_backups_of_the_other_jobs() {
    let mut w = server("backup-prune-job", b"a server");
    system_job(&mut w, "nightly");
    for at in [NOW, NOW + DAY, NOW + 2 * DAY] {
        assert_eq!(night(&mut w, at, &["--quiet"]).code, 0);
    }
    let set = own_set(&w, "backups", "postgres-shop");
    system_job(&mut w, "prune");
    let out = w.run(&["backup", "prune", &set, "--keep-last", "2", "--quiet"], b"");
    assert_eq!((out.code, out.stderr.as_str()), (0, ""));
    assert_eq!(stored(&w, &set), 2);
}

/// Two jobs of the system never remove each other's backups: two files of one name, and one database with
/// two rhythms. For a while the jobs of a computer were one server, and the later one did, every night.
#[test]
fn two_jobs_of_one_computer_never_remove_each_others_backups() {
    for named in [&[][..], &["--set", "shared"]] {
        let mut w = world("backup-two-jobs");
        w.program("sqlite3", sqlite3(b"ok\n", Some(b"SQLite format 3\0 pages")));
        for night in 0..3 {
            for (n, job) in ["blog", "shop"].into_iter().enumerate() {
                system_job(&mut w, job);
                w.clock.set(NOW + night * DAY + n as u64 * 900);
                let how = [&["--keep-daily", "1"][..], named].concat();
                let out = backup(&mut w, &format!("/srv/{job}/db.sqlite3"), &how);
                assert_eq!(out.code, 0, "{job}: {}", out.stderr);
            }
            let kept: usize = names(&w, "backups", "").iter().map(|set| stored(&w, set)).sum();
            assert_eq!(kept, 2, "night {night}: the last one of each job");
        }
    }

    let mut w = server("backup-two-rhythms", b"a server");
    for day in 0..4 {
        system_job(&mut w, "nightly");
        assert_eq!(night(&mut w, NOW + day * DAY, &["--keep-daily", "30", "--set", "shop"]).code, 0);
        system_job(&mut w, "hourly");
        for hour in 1..4 {
            assert_eq!(night(&mut w, NOW + day * DAY + hour * 3600, &["--keep-last", "2", "--set", "shop"]).code, 0);
        }
    }
    assert_eq!(stored(&w, "shop"), 4 + 2, "the days of the one and the last hours of the other");
    // A prune on this computer applies its rules to each job's by itself.
    system_job(&mut w, "prune");
    assert_eq!(w.run(&["backup", "prune", "shop", "--keep-last", "1"], b"").code, 0);
    assert_eq!(stored(&w, "shop"), 2);
}

/// Two servers with one schedule look for a free name in the same second, before either has stored its
/// dump: the later upload was refused, or took the place of the other, every night. Once a server sees
/// another one in the set it draws its second.
#[test]
fn a_server_that_sees_another_one_draws_its_second() {
    let (mut one, mut two) = two_servers("backup-own-second");
    assert_eq!(night(&mut one, NOW, &["--set", "shop"]).code, 0);
    // What two uploads of one name leave where the drive does not refuse the second: two records.
    let (key, mark) = (object_key("backups/shop", NOW, "pgdump"), "00000000000000b2");
    fs::write(two.bucket.join(record_key(&key, mark).unwrap()), b"{}").unwrap();
    let on_the_dot = |w: &World| (1..=6).filter(|n| there(w, "shop", NOW + n * DAY)).count();
    for n in 1..=6 {
        assert_eq!(night(&mut one, NOW + n * DAY, &["--set", "shop"]).code, 0);
    }
    assert!(on_the_dot(&one) < 6, "none of the six nights moved: {:?}", names(&one, "backups/shop", ".azb"));
    assert_eq!(stored(&one, "shop"), 7);
    let list = one.run(&["backup", "list", "shop"], b"").out();
    assert!(list.contains("  several servers\n"), "{list}");
    let status = one.run(&["backup", "status"], b"").out();
    assert!(status.contains("old backups are not removed"), "{status}");

    // Alone in a set, a server keeps the time of its run.
    for n in 0..3 {
        assert_eq!(night(&mut two, NOW + n * DAY, &["--set", "alone"]).code, 0);
    }
    assert!((0..3).all(|n| there(&two, "alone", NOW + n * DAY)));
}

/// A page goes bad, and some nights later the database is repaired without the rows of that page: they
/// are only in the backups from before. The damaged copies counted, and those were removed for them.
#[test]
fn damaged_copies_never_count_for_the_keep_rules() {
    let mut w = world("backup-damaged-then-well");
    let pages: Option<&'static [u8]> = Some(b"SQLite format 3\0 pages");
    let bad = b"*** in database main ***\nPage 2: btreeInitPage() returns error code 11\n";
    for (n, said) in [&b"ok\n"[..], bad, bad, b"ok\n"].into_iter().enumerate() {
        w.program("sqlite3", sqlite3(said, pages));
        w.clock.set(NOW + n as u64 * DAY);
        let _ = backup(&mut w, "/srv/app.db", &["--keep-last", "2", "--set", "sqlite-app"]);
    }
    let good = w.bucket.join(object_key("backups/sqlite-app", NOW, "sqlite"));
    assert!(good.exists(), "the last good one before the damage");
    assert_eq!(stored(&w, "sqlite-app"), 4);
    // The rules of the owner count them by themselves, too.
    let prune = ["backup", "prune", "sqlite-app", "--keep-last", "2", "--all-servers"];
    azul_storage::testing::arrive_as_named(&w.bucket);
    assert_eq!(w.run(&prune, b"").code, 0);
    assert!(good.exists());
}

/// A restore of the newest backup took the copy of the damaged database, and said so when it had written it.
#[test]
fn the_last_good_backup_is_taken_and_not_the_damaged_copy() {
    let mut w = world("backup-newest-damaged");
    let pages: Option<&'static [u8]> = Some(b"SQLite format 3\0 pages");
    let bad = b"*** in database main ***\nPage 2: btreeInitPage() returns error code 11\n";
    for (n, said) in [&b"ok\n"[..], bad].into_iter().enumerate() {
        w.program("sqlite3", sqlite3(said, pages));
        w.clock.set(NOW + n as u64 * DAY);
        let _ = backup(&mut w, "/srv/app.db", &["--set", "app"]);
    }
    let (good, damaged) = (object_key("backups/app", NOW, "sqlite"), object_key("backups/app", NOW + DAY, "sqlite"));
    let out = w.run(&["backup", "verify", "app"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains(&format!("backup verify {good}")) && out.stderr.contains(&damaged), "{}", out.stderr);
    let list = w.run(&["backup", "list", "app"], b"").out();
    assert!(list.contains(&format!("{damaged}  copy of a damaged database, or made without --pre and --post\n")), "{list}");
    // An older one lacks what came after it: a restore asks which one to take.
    let to = w.path("back.db").display().to_string();
    let restored = w.run(&["restore", "db", "sqlite", "app", "--to", &to], b"");
    assert_eq!(restored.code, 65, "{}", restored.stderr);
    assert!(restored.stderr.contains(&good) && restored.stderr.contains(&damaged), "{}", restored.stderr);
    assert!(!w.path("back.db").exists());
    w.program("sqlite3", sqlite3(b"ok\n", pages));
    let named = w.run(&["restore", "db", "sqlite", &good, "--to", &to], b"");
    assert_eq!(named.code, 0, "{}", named.stderr);
    let by_name = w.run(&["backup", "verify", &damaged], b"");
    assert!(by_name.stderr.contains(&format!("backup verify {damaged}")), "{}", by_name.stderr);
}

/// The answer of sqlite3 was cut to what is shown before it was read: the half line at its end was no
/// rule that a row breaks, so a healthy database was damaged every night.
#[test]
fn many_rows_that_break_a_rule_are_no_damage() {
    let mut w = world("backup-many-nulls");
    let said = "NULL value in t.a\n".repeat(30);
    w.program("sqlite3", sqlite3(said.as_bytes(), Some(b"SQLite format 3\0 pages")));
    let out = backup(&mut w, "/srv/app.db", &["--keep-last", "1", "--set", "sqlite-app"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
}

/// Two servers in one set: the newest backup may be the other one's, and a restore of it replaces a
/// database with somebody else's rows.
#[test]
fn a_set_of_several_servers_says_whose_backup_is_taken() {
    let (mut one, mut two) = two_servers("backup-whose");
    two.parts.host = "db2".to_string();
    let public = one.path("keys/backups.pub").display().to_string();
    two.set("AZDRIVE_RECIPIENT", &public);
    assert_eq!(night(&mut one, NOW, &["--set", "shop"]).code, 0);
    assert_eq!(night(&mut two, NOW + DAY, &["--set", "shop"]).code, 0);
    let secret = one.path("keys/backups.key").display().to_string();
    let out = one.run(&["backup", "verify", "shop", "--secret-file", &secret], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("shop has the backups of 2 servers") && out.stderr.contains(" on db2"), "{}", out.stderr);
    let list = one.run(&["backup", "list", "shop"], b"").out();
    assert_eq!(list.lines().filter(|line| line.contains("  server ")).count(), 2, "{list}");
}

/// `postgres-shop` ended when the server went on under its own name: its newest backup is an old one.
#[test]
fn an_old_set_says_that_a_newer_one_goes_on() {
    let (mut one, mut two) = two_servers("backup-old-and-new");
    assert_eq!(night(&mut one, NOW, &["--set", "postgres-shop"]).code, 0);
    let secret = one.path("keys/backups.key").display().to_string();
    let public = one.path("keys/backups.pub").display().to_string();
    two.set("AZDRIVE_RECIPIENT", &public);
    assert_eq!(night(&mut two, NOW + DAY, &[]).code, 0);
    let new = names(&one, "backups", "-postgres-shop").remove(0);
    let old = one.run(&["backup", "verify", "postgres-shop", "--secret-file", &secret], b"");
    assert_eq!(old.code, 0, "{}", old.stderr);
    assert!(old.stderr.contains(&format!("the set {new} has a backup of")), "{}", old.stderr);
    let latest = one.run(&["backup", "verify", &new, "--secret-file", &secret], b"");
    assert!(latest.code == 0 && !latest.stderr.contains("the set "), "{}", latest.stderr);
    let none = one.run(&["backup", "verify", "shop", "--secret-file", &secret], b"");
    assert_eq!(none.code, 66, "{}", none.stderr);
    assert!(none.stderr.contains("postgres-shop") && none.stderr.contains(&new), "{}", none.stderr);
}

/// A job that ran every night with a password in a form that is refused for new jobs goes on, and says so.
#[test]
fn an_old_job_with_a_password_in_it_still_runs_and_warns() {
    let mut w = world("backup-old-password");
    w.program(
        "mysqldump",
        Program {
            stdout: b"a dump".to_vec(),
            ..Program::default()
        },
    );
    let out = w.run(&["backup", "db", "mysql", "shop", "--", "-pSECRET"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(
        out.stderr.contains("--password-file") && !out.stderr.contains("SECRET"),
        "{}",
        out.stderr
    );
}
