use super::*;
use azlin_proto::units::UnixSecs;

/// Writes `body` as `f` in `dir`. The sticky file is a real one (the start merges its copies): a
/// memory of signed rows whose revoked keys are `body`'s comma-separated names.
fn put(dir: &Path, f: StateFile, body: &str) {
    let p = dir.join(f.name());
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    if f == StateFile::ControlSticky {
        let mut s = azlin_proto::rowsig::Sticky::default();
        for k in body.split(',') {
            s.revoked_keys.insert(k.to_string(), (1, 2));
        }
        std::fs::write(p, serde_json::to_vec(&s).unwrap()).unwrap();
        return;
    }
    std::fs::write(p, body).unwrap();
}

/// `f` in `dir`, as [`put`] wrote it (the sticky file: its revoked keys' names, sorted, joined
/// by commas).
fn get(dir: &Path, f: StateFile) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(f.name())).ok()?;
    if f == StateFile::ControlSticky {
        let s: azlin_proto::rowsig::Sticky = serde_json::from_str(&text).unwrap();
        let keys: Vec<String> = s.revoked_keys.keys().cloned().collect();
        return Some(keys.join(","));
    }
    Some(text)
}

/// A marker from before the move counter: ordered by its time.
fn mark(dir: &Path, since: i64) {
    mark_moves(dir, since, 0);
}

/// A marker written after `moves` home moves.
fn mark_moves(dir: &Path, since: i64, moves: u64) {
    std::fs::write(
        dir.join(MARKER),
        serde_json::to_vec(&Marker { since, moves }).unwrap(),
    )
    .unwrap();
}

/// The move counter `dir` keeps (`state-home-moves.json`), if it keeps one.
fn moves_in(dir: &Path) -> Option<u64> {
    read_moves(dir).unwrap()
}

/// K1-2: the signed revocations, revoked keys, link blocks and highest row versions
/// (`control-sticky.json`) were not in the carried list. The first start with a new state home
/// (R01's SSD, `node replace --meta-disk`) forgot them and accepted replays. Now they move with
/// every other file of the node's state.
#[test]
fn k1_2_the_sticky_revocations_move_with_the_state_home() {
    let ssd = tempfile::tempdir().unwrap();
    let d0 = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    // the layout before R01: the first data disk held the node's state
    put(d0.path(), StateFile::ControlSticky, r#"{"revoked":["k1"]}"#);
    put(d0.path(), StateFile::ControlCache, "{}");
    put(d0.path(), StateFile::TlsKey, "-----BEGIN PRIVATE KEY-----");
    let home = StateHome::at(ssd.path());
    let dirs = vec![d0.path().to_path_buf(), d1.path().to_path_buf()];
    let s = settle(&home, &dirs, UnixSecs::new(1_000));
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(
        get(ssd.path(), StateFile::ControlSticky).as_deref(),
        Some(r#"{"revoked":["k1"]}"#),
        "the revocations stayed behind on the data disk"
    );
    assert!(s.carried.contains(&StateFile::ControlSticky));
    assert_eq!(
        get(ssd.path(), StateFile::TlsKey).as_deref(),
        Some("-----BEGIN PRIVATE KEY-----")
    );
    // moved, not copied
    assert_eq!(get(d0.path(), StateFile::ControlSticky), None);
    assert_eq!(
        read_marker(ssd.path()).unwrap(),
        Some(Marker {
            since: 1_000,
            moves: 1
        })
    );
}

/// K4-12: events-unsent.json left on a data disk was copied (never moved) into the home at every
/// start that lacked it, so the same events were sent again after each restart.
#[test]
fn k4_12_events_left_on_a_data_disk_are_moved_and_not_sent_again() {
    let ssd = tempfile::tempdir().unwrap();
    let d0 = tempfile::tempdir().unwrap();
    put(
        d0.path(),
        StateFile::EventsUnsent,
        r#"[{"kind":"upgrade"}]"#,
    );
    let home = StateHome::at(ssd.path());
    let dirs = vec![d0.path().to_path_buf()];
    let first = settle(&home, &dirs, UnixSecs::new(1_000));
    assert!(first.carried.contains(&StateFile::EventsUnsent));
    assert!(get(ssd.path(), StateFile::EventsUnsent).is_some());
    assert_eq!(get(d0.path(), StateFile::EventsUnsent), None);
    // the node sent them and removed its file; the restart carries nothing back
    std::fs::remove_file(home.file(StateFile::EventsUnsent)).unwrap();
    let again = settle(&home, &dirs, UnixSecs::new(2_000));
    assert_eq!(again.carried, Vec::<StateFile>::new());
    assert_eq!(get(ssd.path(), StateFile::EventsUnsent), None);
}

/// K4-12: when the home flipped (the SSD did not mount at one boot, then did), the older home
/// kept its set because each file it held won. Now the newest home's set wins, whole.
#[test]
fn k4_12_when_the_home_flips_back_the_newer_set_wins() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    // the SSD's set from before; the data disk's from the boot without the SSD, newer
    mark(ssd.path(), 100);
    put(ssd.path(), StateFile::ControlSticky, "old");
    put(
        ssd.path(),
        StateFile::EventsUnsent,
        "sent already on the SSD's last run",
    );
    mark(d1.path(), 200);
    put(d1.path(), StateFile::ControlSticky, "new");
    let home = StateHome::at(ssd.path());
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(300));
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(s.took_from.as_deref(), Some(d1.path()));
    // the newer set wins, and the SSD's revocations from before the flip are merged into it
    assert_eq!(
        get(ssd.path(), StateFile::ControlSticky).as_deref(),
        Some("new,old")
    );
    // the newer set had no unsent events: the older set's do not come back
    assert_eq!(get(ssd.path(), StateFile::EventsUnsent), None);
    assert_eq!(get(d1.path(), StateFile::ControlSticky), None);
    assert_eq!(read_marker(d1.path()).unwrap(), None);
    assert_eq!(
        read_marker(ssd.path()).unwrap(),
        Some(Marker {
            since: 300,
            moves: 1
        })
    );
}

/// X-DELTA-INTEGRITY3-12: a file of the newer set that cannot be looked at is not "not held". The settling
/// removed the home's own file for it (the set is taken whole: what it does not hold, the home no
/// longer keeps): unsent events, revocations, pins went on a disk's silence. Now every file of the set
/// is looked at before anything moves or goes; one that cannot be looked at is a problem, and the home keeps
/// its files, the marker and the counters as they were (the next start tries again). RED by `exists()`/
/// `is_ok_and` (the old reads): the planted failure is never made and the events file is removed.
#[test]
fn x_delta_integrity3_12_a_file_of_the_newer_set_that_cannot_be_looked_at_removes_nothing_of_the_home(
) {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    put(ssd.path(), StateFile::ControlSticky, "old");
    put(
        ssd.path(),
        StateFile::EventsUnsent,
        "not yet sent on the SSD",
    );
    mark(d1.path(), 200);
    put(d1.path(), StateFile::ControlSticky, "new");
    let home = StateHome::at(ssd.path());
    // the newer set's events file cannot be looked at
    let planted =
        crate::util::present::fault::plant(&d1.path().join(StateFile::EventsUnsent.name()));
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(300));
    assert_eq!(planted.fired(), 1);
    assert_eq!(s.problems.len(), 1, "{:?}", s.problems);
    assert!(
        s.problems[0].contains(StateFile::EventsUnsent.name()),
        "{:?}",
        s.problems
    );
    assert_eq!(s.took_from, None, "a set taken on a guess");
    assert_eq!(
        get(ssd.path(), StateFile::EventsUnsent).as_deref(),
        Some("not yet sent on the SSD"),
        "the home's file was removed because its source could not be asked"
    );
    assert_eq!(
        get(ssd.path(), StateFile::ControlSticky).as_deref(),
        Some("old")
    );
    assert_eq!(
        get(d1.path(), StateFile::ControlSticky).as_deref(),
        Some("new")
    );
    assert_eq!(
        read_marker(ssd.path()).unwrap(),
        Some(Marker {
            since: 100,
            moves: 0
        }),
        "the marker moved"
    );
    // the next start, the disk answering again, settles as it always did
    drop(planted);
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(300));
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(s.took_from.as_deref(), Some(d1.path()));
    assert_eq!(get(ssd.path(), StateFile::EventsUnsent), None);
}

/// X-DELTA-INTEGRITY3-12, the first settling (no marker anywhere: the layout before the state home): a
/// home file that cannot be looked at is not "lacking" (a copy carried over it may be older), and a
/// copy on a data disk that cannot be looked at is not "none" (it may be the newest): each is a problem
/// and the file is carried from no one on a guess. RED by `exists()`/`ok()?`: the home's file is carried
/// over and the other disk's copy is passed over.
#[test]
fn x_delta_integrity3_12_a_home_file_or_a_copy_that_cannot_be_looked_at_is_a_problem_not_a_lack() {
    // (a) the home's file cannot be looked at: the copy on the data disk is not carried over it
    let ssd = tempfile::tempdir().unwrap();
    let d0 = tempfile::tempdir().unwrap();
    put(d0.path(), StateFile::TlsKey, "-----BEGIN PRIVATE KEY-----");
    let home = StateHome::at(ssd.path());
    let planted = crate::util::present::fault::plant(&ssd.path().join(StateFile::TlsKey.name()));
    let s = settle(&home, &[d0.path().to_path_buf()], UnixSecs::new(1_000));
    assert_eq!(planted.fired(), 1);
    assert!(
        s.problems
            .iter()
            .any(|p| p.contains(StateFile::TlsKey.name())),
        "{:?}",
        s.problems
    );
    assert!(
        !s.carried.contains(&StateFile::TlsKey),
        "carried over a file that may be there"
    );
    assert_eq!(get(ssd.path(), StateFile::TlsKey), None);
    assert_eq!(
        get(d0.path(), StateFile::TlsKey).as_deref(),
        Some("-----BEGIN PRIVATE KEY-----")
    );
    drop(planted);
    // (b) a copy on the second data disk cannot be looked at: the first disk's older copy is not taken
    // as the newest
    let ssd = tempfile::tempdir().unwrap();
    let (d0, d1) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    put(d0.path(), StateFile::TlsKey, "older");
    let home = StateHome::at(ssd.path());
    let planted = crate::util::present::fault::plant(&d1.path().join(StateFile::TlsKey.name()));
    let s = settle(
        &home,
        &[d0.path().to_path_buf(), d1.path().to_path_buf()],
        UnixSecs::new(1_000),
    );
    assert_eq!(planted.fired(), 1);
    assert!(
        s.problems
            .iter()
            .any(|p| p.contains(&d1.path().display().to_string())),
        "{:?}",
        s.problems
    );
    assert_eq!(
        get(ssd.path(), StateFile::TlsKey),
        None,
        "an older copy was taken for the newest"
    );
}

/// The home that is the newest keeps its set, and a stale set on a data disk is removed, so it
/// cannot win later when the home flips to that disk.
#[test]
fn an_older_set_on_a_data_disk_never_wins_and_is_removed() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 300);
    put(ssd.path(), StateFile::ControlSticky, "mine");
    mark(d1.path(), 200);
    put(d1.path(), StateFile::ControlSticky, "stale");
    put(d1.path(), StateFile::EventsUnsent, "stale events");
    let home = StateHome::at(ssd.path());
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(400));
    assert_eq!(s.took_from, None);
    // the home keeps its set; the stale copy's revocations are merged in before it goes
    assert_eq!(
        get(ssd.path(), StateFile::ControlSticky).as_deref(),
        Some("mine,stale")
    );
    assert_eq!(get(d1.path(), StateFile::ControlSticky), None);
    assert_eq!(get(d1.path(), StateFile::EventsUnsent), None);
    // a home already marked keeps its marker as it is
    assert_eq!(
        read_marker(ssd.path()).unwrap(),
        Some(Marker {
            since: 300,
            moves: 0
        })
    );
}

/// The release floor is max-merged over every copy: it is copied when the home lacks one, and
/// the data disks keep theirs.
#[test]
fn the_release_floor_is_copied_and_stays_on_the_data_disks() {
    let ssd = tempfile::tempdir().unwrap();
    let d0 = tempfile::tempdir().unwrap();
    put(
        d0.path(),
        StateFile::ReleaseFloor,
        r#"{"highest":"2026.10.30"}"#,
    );
    let home = StateHome::at(ssd.path());
    settle(&home, &[d0.path().to_path_buf()], UnixSecs::new(1_000));
    assert!(get(ssd.path(), StateFile::ReleaseFloor).is_some());
    assert!(get(d0.path(), StateFile::ReleaseFloor).is_some());
}

/// A carry that fails removes nothing anywhere and marks nothing: the next start tries again.
#[test]
fn a_failed_carry_removes_nothing_and_marks_nothing() {
    let ssd = tempfile::tempdir().unwrap();
    let d0 = tempfile::tempdir().unwrap();
    put(d0.path(), StateFile::ControlSticky, "revocations");
    put(d0.path(), StateFile::ControlCache, "{}");
    // the cache's copy into the home fails (a disk that does not take the write)
    let home = StateHome::at(ssd.path());
    crate::util::durable::fail_next_stage(&home.file(StateFile::ControlCache));
    let s = settle(&home, &[d0.path().to_path_buf()], UnixSecs::new(1_000));
    assert!(
        !crate::util::durable::stage_fault_waits(&home.file(StateFile::ControlCache)),
        "the fault never fired"
    );
    assert!(!s.problems.is_empty());
    assert_eq!(read_marker(ssd.path()).unwrap(), None);
    assert_eq!(
        get(d0.path(), StateFile::ControlSticky).as_deref(),
        Some("revocations"),
        "a source was removed although the carry failed"
    );
}

/// Where the state files that are not in the home live (each one's own place), by name.
const NOT_IN_HOME: [(&str, &str); 14] = [
    ("current.json", "meta/snapshots: moves with the metadata"),
    ("previous.json", "meta/snapshots: moves with the metadata"),
    ("offsite.json", "meta/: moves with the metadata"),
    ("cursor.json", "in the off-site copy"),
    ("state-home.json", "the home's own marker"),
    (
        "state-home-moves.json",
        "the marker's move counter, on the home and on every data disk",
    ),
    ("state.json", "each data disk's burn-in directory"),
    ("disklife.json", "each data disk"),
    ("compact.json", "each shard directory"),
    ("scrub.json", "each shard directory"),
    ("manifest.json", "/run/azlin/next, the hand-over to init"),
    ("approvers.json", "/run/azlin/next, the hand-over to init"),
    (
        "fake-health.json",
        "/run/azlin/health, init's readings (dev)",
    ),
    (
        "blank-disks.json",
        "/run/azlin/health, init's list of blank disks",
    ),
];

/// Whether `line` declares a file name: `const NAME: &str = "name.json";` (or `.pem`), not an
/// absolute path. The name, if so.
fn file_const(line: &str) -> Option<String> {
    let t = line.trim();
    if !(t.starts_with("const ")
        || t.starts_with("pub const ")
        || t.starts_with("pub(crate) const "))
        || !t.contains(": &str = \"")
    {
        return None;
    }
    let v = t.split_once(": &str = \"")?.1.split_once('"')?.0;
    let named = (v.ends_with(".json") || v.ends_with(".pem")) && !v.starts_with('/');
    named.then(|| v.to_string())
}

/// The needle of the scan below: a line that declares a state file's name, with its own cases.
fn file_name_needle() -> azlin_proto::pins::gate::Needle {
    azlin_proto::pins::gate::Needle::line(
        "a state file's name",
        |l| usize::from(file_const(l).is_some()),
        &["pub const STATE_FILE: &str = \"x.json\";"],
        &[
            "pub const STATE_FILE: &str = \"/run/azlin/x.json\";",
            "const NOTE: &str = \"x.txt\";",
        ],
    )
}

/// K1-2's class: a file of node state the registry does not list is left behind when the home
/// moves. Every file name s3d and util declare is a registry file or has its place elsewhere
/// ([`NOT_IN_HOME`]); a new one needs one or the other. The files are every one azinit compiles
/// under s3d/ and util/, read as the shared gate reads them (`azlin_proto::pins::gate`: test
/// items and comments left out by the lexer, a file it cannot read fails it).
#[test]
fn k1_2_every_state_file_name_is_in_the_registry_or_lives_elsewhere() {
    use azlin_proto::pins::gate::{self, Root};
    let needle = file_name_needle();
    gate::self_test(std::slice::from_ref(&needle));
    let files: Vec<gate::Code> = gate::files(&[Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }])
    .into_iter()
    .filter(|f| {
        f.rel.starts_with("iso/crates/azinit/src/s3d/")
            || f.rel.starts_with("iso/crates/azinit/src/util/")
    })
    .collect();
    assert!(files.len() > 60, "s3d and util: {} files", files.len());
    let registered: Vec<&str> = StateFile::ALL.iter().map(|f| f.name()).collect();
    let mut found = 0;
    let mut unplaced = Vec::new();
    for h in gate::hits(&files, std::slice::from_ref(&needle)) {
        let Some(name) = file_const(&h.text) else {
            continue;
        };
        found += 1;
        if !registered.contains(&name.as_str()) && !NOT_IN_HOME.iter().any(|(n, _)| *n == name) {
            unplaced.push(format!("{}:{}: {name}", h.rel, h.line));
        }
    }
    assert!(found >= 20, "the scan found the file names ({found})");
    assert!(
        unplaced.is_empty(),
        "state files neither in the registry (s3d::state::StateFile) nor placed elsewhere: {unplaced:#?}"
    );
}

/// ARCH27 RF12 (STATE_FILES and its kind were kept by hand, and a new file took `Move` from a
/// `_` arm): the registry is one table, the rows of `registry!` in state.rs. [`StateFile::ALL`],
/// which `settle` walks, is those rows in order, each with the carry its row states; only the
/// release floor's copies all count (R01). Two files never share a name.
#[test]
fn rf12_the_state_registry_is_one_table_and_each_row_states_its_carry() {
    use azlin_proto::pins::source::{lex, Tok};
    let toks = lex(include_str!("state.rs"));
    let at = toks
        .windows(3)
        .position(|w| w[0].is_ident("registry") && w[1].is_punct('!') && w[2].is_punct('{'))
        .expect("the registry's table, `registry! { .. }`, in state.rs");
    // the rows: `File => <its name>, <its carry>;`
    let body = &toks[at + 3..];
    let mut rows: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i + 2 < body.len() && !body[i].is_punct('}') {
        let Tok::Ident(file) = &body[i] else {
            panic!("a row starts with its file: {:?}", &body[i..]);
        };
        assert!(
            body[i + 1].is_punct('=') && body[i + 2].is_punct('>'),
            "{file}: `File => name, Carry;`"
        );
        let mut depth = 0;
        let mut j = i + 3;
        while j < body.len() && !(depth == 0 && body[j].is_punct(';')) {
            if body[j].is_punct('(') {
                depth += 1;
            } else if body[j].is_punct(')') {
                depth -= 1;
            }
            j += 1;
        }
        let carry = body[j - 1]
            .ident()
            .expect("a row ends with its carry")
            .to_string();
        assert!(
            body[j - 2].is_punct(','),
            "{file}: the carry after the name"
        );
        rows.push((file.clone(), carry));
        i = j + 1;
    }
    assert!(rows.len() >= 15, "the table's rows: {rows:?}");
    assert_eq!(rows.len(), StateFile::ALL.len(), "{rows:?}");
    for ((file, carry), f) in rows.iter().zip(StateFile::ALL) {
        assert_eq!(&format!("{f:?}"), file, "ALL is the table's order");
        assert_eq!(
            &format!("{:?}", f.carry()),
            carry,
            "{file}'s carry is its row's"
        );
    }
    let highest: Vec<StateFile> = StateFile::ALL
        .into_iter()
        .filter(|f| f.carry() == Carry::Highest)
        .collect();
    assert_eq!(highest, vec![StateFile::ReleaseFloor]);
    // the memory of signed rows is merged over every copy (REVIEW28 B1-1); the pins (dev builds
    // only) stay with the set
    let merged: Vec<StateFile> = StateFile::ALL
        .into_iter()
        .filter(|f| f.carry() == Carry::Merge)
        .collect();
    assert_eq!(
        merged,
        vec![
            StateFile::ControlSticky,
            StateFile::MasterGenerations,
            StateFile::ClusterMap,
            StateFile::MapKeys
        ]
    );
    let mut names: Vec<&str> = StateFile::ALL.iter().map(|f| f.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), StateFile::ALL.len(), "two files share a name");
}

/// Each replace stages in a file of its own, so a crash between a write and its rename leaves one
/// behind; the start removes the ones of the home's files and nothing else.
#[test]
fn the_start_removes_the_staging_files_a_crash_left_in_the_home() {
    let ssd = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    put(ssd.path(), StateFile::ControlSticky, "kept");
    let left = ssd.path().join("control-sticky.json.4242.7.new");
    std::fs::write(&left, b"half").unwrap();
    let other = ssd.path().join("unrelated.4242.7.new");
    std::fs::write(&other, b"not ours").unwrap();
    let home = StateHome::at(ssd.path());
    let s = settle(&home, &[], UnixSecs::new(200));
    assert!(s.removed.contains(&left), "{:?}", s.removed);
    assert!(!left.exists());
    assert!(
        other.exists(),
        "a file that is no staging of the home's was removed"
    );
    assert_eq!(
        get(ssd.path(), StateFile::ControlSticky).as_deref(),
        Some("kept")
    );
}

/// Test review 3: a damaged marker read as "no marker", with no event. On a data disk, settle then
/// removed that disk's set, possibly the newest, without reading it; on the home, an older marked
/// set won whole and removed the home's files it lacked, the sticky revocations among them. A
/// damaged marker now moves, removes and marks nothing, and the start refuses to go on.
#[test]
fn a_damaged_marker_moves_nothing_and_is_a_problem() {
    // the newer set on d1, its marker damaged
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    put(
        ssd.path(),
        StateFile::ControlSticky,
        "the home's revocations",
    );
    put(d1.path(), StateFile::ControlSticky, "the newer revocations");
    put(d1.path(), StateFile::EventsUnsent, "unsent");
    std::fs::write(d1.path().join(MARKER), b"{torn").unwrap();
    let home = StateHome::at(ssd.path());
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(300));
    assert_eq!(s.damaged.len(), 1, "{s:?}");
    assert!(s.damaged[0].contains(MARKER), "{:?}", s.damaged);
    assert_eq!(
        get(d1.path(), StateFile::ControlSticky).as_deref(),
        Some("the newer revocations"),
        "the set behind a damaged marker was removed"
    );
    assert!(get(d1.path(), StateFile::EventsUnsent).is_some());
    assert_eq!(
        get(ssd.path(), StateFile::ControlSticky).as_deref(),
        Some("the home's revocations")
    );
    assert_eq!(
        read_marker(ssd.path()).unwrap(),
        Some(Marker {
            since: 100,
            moves: 0
        }),
        "re-marked"
    );
    // the home's marker damaged, an older marked set on d1
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    std::fs::write(ssd.path().join(MARKER), b"not json").unwrap();
    put(
        ssd.path(),
        StateFile::ControlSticky,
        "the home's revocations",
    );
    mark(d1.path(), 50);
    put(d1.path(), StateFile::ControlSticky, "old");
    let home = StateHome::at(ssd.path());
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(300));
    assert!(!s.damaged.is_empty());
    assert_eq!(s.took_from, None);
    assert_eq!(
        get(ssd.path(), StateFile::ControlSticky).as_deref(),
        Some("the home's revocations"),
        "an older set won over a home whose marker does not read"
    );
    assert_eq!(
        get(d1.path(), StateFile::ControlSticky).as_deref(),
        Some("old")
    );
    assert!(s.removed.is_empty() && s.carried.is_empty());
}

/// Test review 3 (P1): the registry's name scan is a hand-kept list. These run the writers of the
/// home's files that do not take a registry path from the start (the release floor, the audit
/// mark, the TLS key, the off-site repair's list) against a home and compare
/// what is there with the registry. The map's, the PG engine's and the control plane's writers,
/// which pick names in the home themselves, run in their own modules' tests
/// (`k1_2_the_*_writes_only_registry_files_in_the_state_home`).
#[test]
fn k1_2_every_file_written_in_the_state_home_is_a_registry_file() {
    let d = tempfile::tempdir().unwrap();
    let home = StateHome::at(d.path());
    let mut floor = crate::s3d::release_floor::Floor::load(&home.file(StateFile::ReleaseFloor));
    floor.ran("2026.10.31");
    floor.save(&home.file(StateFile::ReleaseFloor)).unwrap();
    crate::s3d::repair::newcomer_at_start(&home.file(StateFile::Audit), true).unwrap();
    crate::s3d::repair::write_last_pass(&home.file(StateFile::Audit), 5).unwrap();
    crate::s3d::tls_node::load_or_make_key(&home.file(StateFile::TlsKey)).unwrap();
    let o = crate::s3d::offsite::Offsite::kept_in(Some(home.file(StateFile::OffsiteTried)));
    o.tried.lock().unwrap().insert(
        [1; 16],
        crate::s3d::offsite::Asked {
            at: 1,
            outcome: crate::s3d::offsite::Outcome::Gone,
        },
    );
    o.save_tried();
    // the heartbeat's events not sent at a stop, and the resolver's last good answers (with the
    // operator's forget requests) (TESTREVIEW27: these two writers were never run against a home)
    let mut q = crate::s3d::status::EventQueue::new();
    q.push(crate::util::logging::Event {
        at: 1,
        level: log::Level::Warn,
        kind: "test".into(),
        message: "not sent before the stop".into(),
    });
    assert_eq!(q.save(&home.file(StateFile::EventsUnsent)).unwrap(), 1);
    let dns = crate::util::dns::NodeResolver::with_options(
        Vec::new(),
        Some(home.file(StateFile::DnsCache)),
        crate::util::dns::Options::default(),
    );
    assert_eq!(dns.forget_request("gone.example", 5), Some(false));
    settle(&home, &[], UnixSecs::new(1_000));
    let left = crate::s3d::state::unregistered_files(d.path());
    assert!(
        left.is_empty(),
        "files in the home the registry does not carry: {left:?}"
    );
    for f in [
        StateFile::ReleaseFloor,
        StateFile::Audit,
        StateFile::TlsKey,
        StateFile::OffsiteTried,
        StateFile::EventsUnsent,
        StateFile::DnsCache,
    ] {
        assert!(
            home.file(f).exists(),
            "{f:?} was not written: the check saw nothing"
        );
    }
    // the check itself sees a stray file
    std::fs::write(d.path().join("stray.json"), b"{}").unwrap();
    assert_eq!(
        crate::s3d::state::unregistered_files(d.path()),
        vec!["stray.json".to_string()]
    );
}

/// DURABLE27 round 2 ("least sure" #1): when the home flipped back to the SSD, the data disk's
/// newer set won whole and the SSD's own sticky revocations, revoked keys and higher row versions
/// from before the flip were dropped: a Turso writer could undo them or replay older rows. Every
/// copy is merged now: united revocations, the highest version per row.
#[test]
fn round2_a_home_flipping_back_merges_the_older_copy_s_revocations() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    let mut on_ssd = azlin_proto::rowsig::Sticky::default();
    on_ssd
        .revoked_keys
        .insert("AZK_REVOKED_ON_SSD".into(), (10, 20));
    on_ssd.versions.insert("nodes:1".into(), 9);
    let mut on_d1 = azlin_proto::rowsig::Sticky::default();
    on_d1
        .revoked_keys
        .insert("AZK_REVOKED_ON_D1".into(), (30, 40));
    on_d1.versions.insert("nodes:1".into(), 4);
    on_d1.versions.insert("buckets:b".into(), 2);
    mark(ssd.path(), 100);
    std::fs::write(
        ssd.path().join(STICKY),
        serde_json::to_vec(&on_ssd).unwrap(),
    )
    .unwrap();
    mark(d1.path(), 200);
    std::fs::write(d1.path().join(STICKY), serde_json::to_vec(&on_d1).unwrap()).unwrap();
    let home = StateHome::at(ssd.path());
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(300));
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(
        s.took_from.as_deref(),
        Some(d1.path()),
        "the newer set still wins"
    );
    let merged: azlin_proto::rowsig::Sticky =
        serde_json::from_slice(&std::fs::read(home.file(StateFile::ControlSticky)).unwrap())
            .unwrap();
    assert!(
        merged.revoked_keys.contains_key("AZK_REVOKED_ON_SSD"),
        "the SSD's revocation from before the flip was dropped: {merged:?}"
    );
    assert!(merged.revoked_keys.contains_key("AZK_REVOKED_ON_D1"));
    assert_eq!(
        merged.versions["nodes:1"], 9,
        "an older row version would be accepted again"
    );
    assert_eq!(merged.versions["buckets:b"], 2);
    // a sticky copy that does not read stops the moves instead of being dropped
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    mark(d1.path(), 200);
    std::fs::write(d1.path().join(STICKY), b"{torn").unwrap();
    let s = settle(
        &StateHome::at(ssd.path()),
        &[d1.path().to_path_buf()],
        UnixSecs::new(300),
    );
    assert!(!s.problems.is_empty());
    assert!(
        d1.path().join(STICKY).exists(),
        "a copy that does not read was removed"
    );
}

const STICKY: &str = crate::s3d::control::STICKY_FILE;

// ---- REVIEW28 B1-1: the node's memory of signed rows is merged, not replaced ----------------------

/// The generation rows of `gens`, as the node writes them (`master-generations.json`).
fn rows(gens: &[u32]) -> Vec<u8> {
    let rows: Vec<azlin_proto::master::GenerationRow> = gens
        .iter()
        .map(|g| azlin_proto::master::GenerationRow {
            gen: *g,
            pubkey: format!("key of {g}"),
            vouched_by: None,
            vouch: None,
            activated_at: 10,
        })
        .collect();
    serde_json::to_vec_pretty(&rows).unwrap()
}

/// The rows of the map keys `gens`, as the node writes them (`map-keys.json`).
fn key_rows(gens: &[u32]) -> Vec<u8> {
    let rows: Vec<azlin_proto::placement::sign::KeyRow> = gens
        .iter()
        .map(|g| azlin_proto::placement::sign::KeyRow {
            gen: *g,
            cluster: "eu1".into(),
            uses: "map".into(),
            lowest: 0,
            pubkey: format!("key of {g}"),
            vouch: "the root's word".into(),
            activated_at: 10,
        })
        .collect();
    serde_json::to_vec_pretty(&rows).unwrap()
}

/// The generations a rows file in `dir` holds.
fn gens_in(dir: &Path, f: StateFile) -> Option<Vec<u64>> {
    let bytes = std::fs::read(dir.join(f.name())).ok()?;
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    Some(rows.iter().map(|r| r["gen"].as_u64().unwrap()).collect())
}

/// A map file of `cluster` at `epoch`, stamped with where it came from.
fn map_file(cluster: &str, epoch: u64, from: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "memory": { "cluster": cluster, "epoch": epoch, "hash": format!("h{epoch}") },
        "row": { "from": from },
    }))
    .unwrap()
}

fn map_from(dir: &Path) -> Option<String> {
    let v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join(StateFile::ClusterMap.name())).ok()?)
            .ok()?;
    Some(v["row"]["from"].as_str()?.to_string())
}

/// The home flipped to a data disk (the SSD did not mount at one boot), which relearned from
/// Turso, and flipped back: the newer set won whole and replaced the SSD's generations, map and
/// map keys with what the data disk had relearned, or removed them where the data disk had none.
/// A Turso restored from an old export would then be believed. The memory files are merged.
#[test]
fn round3_a_home_flipping_back_keeps_the_older_copy_s_generations() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    mark(d1.path(), 200);
    std::fs::write(
        ssd.path().join(StateFile::MasterGenerations.name()),
        rows(&[1]),
    )
    .unwrap();
    std::fs::write(
        d1.path().join(StateFile::MasterGenerations.name()),
        rows(&[2]),
    )
    .unwrap();
    let home = StateHome::at(ssd.path());
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(300));
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(s.took_from.as_deref(), Some(d1.path()));
    assert_eq!(
        gens_in(ssd.path(), StateFile::MasterGenerations),
        Some(vec![1, 2]),
        "the SSD's generation from before the flip was dropped"
    );
    assert!(s.merged.contains(&StateFile::MasterGenerations));
    assert_eq!(gens_in(d1.path(), StateFile::MasterGenerations), None);
    // the data disk holds none: the SSD's file is not removed
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    mark(d1.path(), 200);
    std::fs::write(
        ssd.path().join(StateFile::MasterGenerations.name()),
        rows(&[1]),
    )
    .unwrap();
    std::fs::write(ssd.path().join(StateFile::MapKeys.name()), key_rows(&[5])).unwrap();
    put(
        d1.path(),
        StateFile::EventsUnsent,
        "whatever the newer set holds",
    );
    let s = settle(
        &StateHome::at(ssd.path()),
        &[d1.path().to_path_buf()],
        UnixSecs::new(300),
    );
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(
        gens_in(ssd.path(), StateFile::MasterGenerations),
        Some(vec![1]),
        "the newer set held none, and the SSD's file was removed"
    );
    assert_eq!(gens_in(ssd.path(), StateFile::MapKeys), Some(vec![5]));
}

#[test]
fn round3_a_home_flipping_back_keeps_the_higher_map_epoch() {
    for (on_ssd, on_d1, winner) in [(9, 7, "ssd"), (7, 9, "d1"), (8, 8, "d1")] {
        let ssd = tempfile::tempdir().unwrap();
        let d1 = tempfile::tempdir().unwrap();
        mark(ssd.path(), 100);
        mark(d1.path(), 200);
        std::fs::write(
            ssd.path().join(StateFile::ClusterMap.name()),
            map_file("eu1", on_ssd, "ssd"),
        )
        .unwrap();
        std::fs::write(
            d1.path().join(StateFile::ClusterMap.name()),
            map_file("eu1", on_d1, "d1"),
        )
        .unwrap();
        let s = settle(
            &StateHome::at(ssd.path()),
            &[d1.path().to_path_buf()],
            UnixSecs::new(300),
        );
        assert_eq!(s.problems, Vec::<String>::new());
        assert_eq!(
            map_from(ssd.path()).as_deref(),
            Some(winner),
            "ssd epoch {on_ssd}, d1 epoch {on_d1}: the lower epoch won"
        );
    }
    // the memory of another cluster than the first copy's is not this node's
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    mark(d1.path(), 200);
    std::fs::write(
        ssd.path().join(StateFile::ClusterMap.name()),
        map_file("eu1", 3, "ssd"),
    )
    .unwrap();
    std::fs::write(
        d1.path().join(StateFile::ClusterMap.name()),
        map_file("other", 99, "d1"),
    )
    .unwrap();
    settle(
        &StateHome::at(ssd.path()),
        &[d1.path().to_path_buf()],
        UnixSecs::new(300),
    );
    assert_eq!(
        map_from(ssd.path()).as_deref(),
        Some("d1"),
        "the taken set's copy is the first, and the other cluster's epoch is not compared"
    );
}

#[test]
fn round3_a_home_flipping_back_unites_the_map_key_rows() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    mark(d1.path(), 200);
    std::fs::write(
        ssd.path().join(StateFile::MapKeys.name()),
        key_rows(&[1, 3]),
    )
    .unwrap();
    std::fs::write(d1.path().join(StateFile::MapKeys.name()), key_rows(&[2, 3])).unwrap();
    let s = settle(
        &StateHome::at(ssd.path()),
        &[d1.path().to_path_buf()],
        UnixSecs::new(300),
    );
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(
        gens_in(ssd.path(), StateFile::MapKeys),
        Some(vec![1, 2, 3]),
        "one row per generation, all of them"
    );
}

/// The home that is the newest keeps its set, and an older copy on a data disk is merged in
/// before it is removed.
#[test]
fn round3_an_older_sets_memory_is_merged_before_it_is_removed() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 300);
    mark(d1.path(), 200);
    std::fs::write(
        ssd.path().join(StateFile::MasterGenerations.name()),
        rows(&[2]),
    )
    .unwrap();
    std::fs::write(
        d1.path().join(StateFile::MasterGenerations.name()),
        rows(&[1]),
    )
    .unwrap();
    std::fs::write(
        d1.path().join(StateFile::ClusterMap.name()),
        map_file("eu1", 5, "d1"),
    )
    .unwrap();
    let s = settle(
        &StateHome::at(ssd.path()),
        &[d1.path().to_path_buf()],
        UnixSecs::new(400),
    );
    assert_eq!(s.took_from, None);
    assert_eq!(
        gens_in(ssd.path(), StateFile::MasterGenerations),
        Some(vec![1, 2])
    );
    assert_eq!(
        map_from(ssd.path()).as_deref(),
        Some("d1"),
        "the home had no map: the older copy's is kept"
    );
    assert_eq!(gens_in(d1.path(), StateFile::MasterGenerations), None);
    assert_eq!(map_from(d1.path()), None);
}

/// A copy of a memory file that does not decode: the sticky file's stops the move (its test is
/// above); another file's is left out of the merge and said, and the rest of the memory is kept.
/// When it is the only copy it is carried as it was.
#[test]
fn round3_a_torn_copy_is_left_out_of_the_merge_and_the_good_one_is_kept() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    mark(d1.path(), 200);
    std::fs::write(
        ssd.path().join(StateFile::MasterGenerations.name()),
        rows(&[1]),
    )
    .unwrap();
    std::fs::write(
        d1.path().join(StateFile::MasterGenerations.name()),
        b"{torn",
    )
    .unwrap();
    let s = settle(
        &StateHome::at(ssd.path()),
        &[d1.path().to_path_buf()],
        UnixSecs::new(300),
    );
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(
        gens_in(ssd.path(), StateFile::MasterGenerations),
        Some(vec![1]),
        "the torn copy replaced the good one"
    );
    assert_eq!(s.left_out, vec![StateFile::MasterGenerations]);
    // the only copy is torn: carried as it was (a start that cannot read it says so)
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(d1.path(), 200);
    std::fs::write(
        d1.path().join(StateFile::ClusterMap.name()),
        b"ClusterMap of d1",
    )
    .unwrap();
    let s = settle(
        &StateHome::at(ssd.path()),
        &[d1.path().to_path_buf()],
        UnixSecs::new(300),
    );
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(
        std::fs::read(ssd.path().join(StateFile::ClusterMap.name())).unwrap(),
        b"ClusterMap of d1"
    );
}

/// A crash at any step is redone by the next start, and a start that has nothing to merge writes
/// nothing: settling twice changes nothing.
#[test]
fn round3_settling_twice_changes_nothing() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 100);
    mark(d1.path(), 200);
    std::fs::write(
        ssd.path().join(StateFile::MasterGenerations.name()),
        rows(&[1]),
    )
    .unwrap();
    std::fs::write(
        d1.path().join(StateFile::MasterGenerations.name()),
        rows(&[2]),
    )
    .unwrap();
    std::fs::write(
        d1.path().join(StateFile::ClusterMap.name()),
        map_file("eu1", 4, "d1"),
    )
    .unwrap();
    put(d1.path(), StateFile::ControlSticky, "k1");
    let home = StateHome::at(ssd.path());
    let dirs = vec![d1.path().to_path_buf()];
    let first = settle(&home, &dirs, UnixSecs::new(300));
    assert_eq!(first.problems, Vec::<String>::new());
    let before: Vec<Option<Vec<u8>>> = StateFile::ALL
        .iter()
        .map(|f| std::fs::read(home.file(*f)).ok())
        .collect();
    let again = settle(&home, &dirs, UnixSecs::new(400));
    assert_eq!(again.problems, Vec::<String>::new());
    assert_eq!(again.carried, Vec::<StateFile>::new());
    assert_eq!(again.merged, Vec::<StateFile>::new());
    assert_eq!(again.removed, Vec::<std::path::PathBuf>::new());
    let after: Vec<Option<Vec<u8>>> = StateFile::ALL
        .iter()
        .map(|f| std::fs::read(home.file(*f)).ok())
        .collect();
    assert_eq!(before, after, "a second settle changed a file");
}

// ---- REVIEW28 B1-13: the order of two homes is a counter, not the clock -----------------------------

/// The scenario of the register row: the SSD did not mount at one boot and the node ran with a data
/// disk as its home, with a clock a week behind (a bad RTC); the marker it wrote was ordered by that
/// clock, so when the SSD came back its older set (marker time later than the data disk's) won over
/// the newer one. Now every disk keeps the move counter, the boot without the SSD counts on from
/// what the data disk kept, and the newer home is the one that moved last whatever the clocks said.
/// (RED not run: the old marker has no counter and the old order took the SSD's later time.)
#[test]
fn b1_13_a_flip_boot_whose_clock_is_behind_does_not_hand_the_win_to_the_older_ssd() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    let on_d1 = vec![d1.path().to_path_buf()];
    // boot A: the SSD is the home and the clock is right
    put(ssd.path(), StateFile::EventsUnsent, "the SSD's events");
    let a = settle(&StateHome::at(ssd.path()), &on_d1, UnixSecs::new(1_000_000));
    assert_eq!(a.problems, Vec::<String>::new());
    assert_eq!(
        moves_in(d1.path()),
        Some(1),
        "the data disk keeps the counter"
    );
    // boot B: the SSD did not mount; the data disk is the home; its clock is a week behind
    let behind = 1_000_000 - 7 * 86_400;
    put(
        d1.path(),
        StateFile::EventsUnsent,
        "the events of the boot without the SSD",
    );
    let b = settle(&StateHome::at(d1.path()), &on_d1, UnixSecs::new(behind));
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(
        read_marker(d1.path()).unwrap(),
        Some(Marker {
            since: behind,
            moves: 2
        }),
        "the boot without the SSD counted on from the data disk's counter"
    );
    // boot C: the SSD is back and the clock is right again
    let c = settle(&StateHome::at(ssd.path()), &on_d1, UnixSecs::new(1_000_600));
    assert_eq!(c.problems, Vec::<String>::new());
    assert_eq!(
        c.took_from.as_deref(),
        Some(d1.path()),
        "the older set won because the clock of the newer home was behind"
    );
    assert_eq!(
        get(ssd.path(), StateFile::EventsUnsent).as_deref(),
        Some("the events of the boot without the SSD")
    );
    assert_eq!(
        read_marker(ssd.path()).unwrap(),
        Some(Marker {
            since: 1_000_600,
            moves: 3
        })
    );
    assert_eq!(moves_in(d1.path()), Some(3));
    assert_eq!(moves_in(ssd.path()), Some(3));
}

/// The order itself: a higher counter is the newer home whatever the times say, the same counter
/// goes by time, equal markers leave the set where it is, a marker from before the counter (0) is
/// ordered by its time among its own kind and is older than any with a counter.
#[test]
fn b1_13_two_homes_are_ordered_by_their_counter_then_by_their_time() {
    // (the SSD's counter and time, the data disk's, who wins)
    let cases: [((u64, i64), (u64, i64), &str); 7] = [
        ((1, 9_000), (2, 5), "d1"),
        ((2, 5), (1, 9_000), "ssd"),
        ((3, 100), (3, 200), "d1"),
        ((3, 200), (3, 100), "ssd"),
        ((3, 100), (3, 100), "ssd"),
        ((0, 100), (0, 200), "d1"),
        ((0, 9_000), (1, 5), "d1"),
    ];
    for ((ssd_moves, ssd_since), (d1_moves, d1_since), winner) in cases {
        let ssd = tempfile::tempdir().unwrap();
        let d1 = tempfile::tempdir().unwrap();
        mark_moves(ssd.path(), ssd_since, ssd_moves);
        mark_moves(d1.path(), d1_since, d1_moves);
        put(ssd.path(), StateFile::EventsUnsent, "ssd");
        put(d1.path(), StateFile::EventsUnsent, "d1");
        let s = settle(
            &StateHome::at(ssd.path()),
            &[d1.path().to_path_buf()],
            UnixSecs::new(1_000_000),
        );
        assert_eq!(s.problems, Vec::<String>::new());
        assert_eq!(
            get(ssd.path(), StateFile::EventsUnsent).as_deref(),
            Some(winner),
            "ssd ({ssd_moves}, {ssd_since}) against d1 ({d1_moves}, {d1_since})"
        );
        assert_eq!(s.took_from.is_some(), winner == "d1");
    }
}

/// Every disk keeps the counter, a second settle writes nothing, a data disk that came later gets
/// it, a disk that is not there is not made, and a counter that does not read stops nothing: it is
/// said and written again with the highest known.
#[test]
fn b1_13_every_disk_keeps_the_counter_and_a_second_settle_writes_nothing() {
    let ssd = tempfile::tempdir().unwrap();
    let (d0, d1) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home = StateHome::at(ssd.path());
    let dirs = vec![d0.path().to_path_buf(), d1.path().to_path_buf()];
    let first = settle(&home, &dirs, UnixSecs::new(100));
    assert_eq!(first.problems, Vec::<String>::new());
    for d in [ssd.path(), d0.path(), d1.path()] {
        assert_eq!(moves_in(d), Some(1), "{}", d.display());
    }
    let bytes = |d: &Path| std::fs::read(d.join(MOVES_FILE)).unwrap();
    let before: Vec<Vec<u8>> = [ssd.path(), d0.path(), d1.path()]
        .iter()
        .map(|d| bytes(d))
        .collect();
    let marker = std::fs::read(ssd.path().join(MARKER)).unwrap();
    let again = settle(&home, &dirs, UnixSecs::new(200));
    assert_eq!(again.problems, Vec::<String>::new());
    let after: Vec<Vec<u8>> = [ssd.path(), d0.path(), d1.path()]
        .iter()
        .map(|d| bytes(d))
        .collect();
    assert_eq!(before, after, "a second settle wrote a counter");
    assert_eq!(
        std::fs::read(ssd.path().join(MARKER)).unwrap(),
        marker,
        "a second settle marked the home again"
    );
    // a data disk that came later gets the counter, a disk that is not there is not made
    let d2 = tempfile::tempdir().unwrap();
    let gone = ssd.path().join("not-mounted");
    let mut more = dirs.clone();
    more.push(d2.path().to_path_buf());
    more.push(gone.clone());
    let third = settle(&home, &more, UnixSecs::new(300));
    assert_eq!(third.problems, Vec::<String>::new());
    assert_eq!(moves_in(d2.path()), Some(1));
    assert!(!gone.exists(), "a disk that is not there was made");
    // a counter that does not read: said, written again with the highest known
    std::fs::write(d1.path().join(MOVES_FILE), b"{torn").unwrap();
    let fourth = settle(&home, &dirs, UnixSecs::new(400));
    assert_eq!(fourth.problems, Vec::<String>::new());
    assert_eq!(moves_in(d1.path()), Some(1));
}

/// The marker reads both ways (a new durable field is additive): one from before the counter has
/// none, and a release that does not know the counter reads past it.
#[test]
fn b1_13_the_marker_reads_both_ways() {
    #[derive(Serialize, Deserialize)]
    struct OldMarker {
        since: i64,
    }
    let old = serde_json::to_vec(&OldMarker { since: 7 }).unwrap();
    assert_eq!(
        serde_json::from_slice::<Marker>(&old).unwrap(),
        Marker { since: 7, moves: 0 }
    );
    let new = serde_json::to_vec(&Marker { since: 7, moves: 3 }).unwrap();
    assert_eq!(
        serde_json::from_slice::<OldMarker>(&new).unwrap().since,
        7,
        "an older release reads the marker it did not write"
    );
    assert_eq!(
        serde_json::to_vec(&Marker { since: 7, moves: 0 }).unwrap(),
        old,
        "a marker with no counter is written as before"
    );
}

/// RF20's property over the memory files: whichever of three disks is the home, and whichever is
/// the newest, the memory of all three (each has a revocation of its own, a row version of its
/// own) is in the home's file afterwards: no fact is lost to the order.
#[test]
fn rf20_whichever_disk_is_the_home_the_memory_of_all_three_is_joined() {
    let disks: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let paths: Vec<std::path::PathBuf> = disks.iter().map(|d| d.path().to_path_buf()).collect();
    for home in 0..3 {
        // fresh copies each round: every disk has its own marker (a counter of its own) and memory
        for (i, d) in paths.iter().enumerate() {
            for f in [STICKY, MARKER, MOVES_FILE] {
                let _ = std::fs::remove_file(d.join(f));
            }
            mark_moves(d, 100 + i as i64, 1 + i as u64);
            let mut s = azlin_proto::rowsig::Sticky::default();
            s.revoked_keys.insert(format!("key-of-{i}"), (1, 2));
            s.versions.insert(format!("row-{i}"), i as i64 + 1);
            std::fs::write(d.join(STICKY), serde_json::to_vec(&s).unwrap()).unwrap();
        }
        let others: Vec<std::path::PathBuf> = paths
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != home)
            .map(|(_, p)| p.clone())
            .collect();
        let s = settle(&StateHome::at(&paths[home]), &others, UnixSecs::new(1_000));
        assert_eq!(s.problems, Vec::<String>::new(), "home {home}");
        let joined: azlin_proto::rowsig::Sticky =
            serde_json::from_slice(&std::fs::read(paths[home].join(STICKY)).unwrap()).unwrap();
        let keys: Vec<&String> = joined.revoked_keys.keys().collect();
        assert_eq!(
            keys,
            vec!["key-of-0", "key-of-1", "key-of-2"],
            "home {home}: a revocation was lost to the order"
        );
        assert_eq!(
            joined.versions.len(),
            3,
            "home {home}: {:?}",
            joined.versions
        );
    }
}

// ---- ARCH28 AR6 G3: every registry row has a writer that is run ----------------------------------

/// How a test writes one row of the registry.
enum Writes {
    /// This test runs the writer into a home.
    Here(fn(&StateHome)),
    /// The test of the module that owns the writer does, under this name.
    InTest(&'static str),
}

/// The writer of each registry row, one arm per row and no `_` arm: a row added to the registry
/// does not compile here until it says how it is written, so a hand-kept list of the writers
/// (floor, audit, TLS key, off-site, events, dns: the `Handovers` writer was missing from it) cannot
/// fall behind the table.
fn writes(f: StateFile) -> Writes {
    use crate::s3d::offsite::Offsite;
    use crate::util::durable::{Durable, DurableFile};
    match f {
        StateFile::ControlCache
        | StateFile::ControlSticky
        | StateFile::MasterPins
        | StateFile::MasterGenerations => {
            Writes::InTest("k1_2_the_control_plane_writes_only_registry_files_in_the_state_home")
        }
        StateFile::ClusterMap | StateFile::MapPins | StateFile::MapKeys => {
            Writes::InTest("k1_2_the_map_state_writes_only_registry_files_in_the_state_home")
        }
        StateFile::PgEngine | StateFile::PgMaps => {
            Writes::InTest("k1_2_the_pg_engine_writes_only_registry_files_in_the_state_home")
        }
        StateFile::GroupKeyPins | StateFile::GroupIdentity | StateFile::VoterBoxKeys => {
            Writes::InTest("k1_2_the_group_keys_write_only_registry_files_in_the_state_home")
        }
        StateFile::ReleaseFloor => Writes::Here(|home| {
            let path = home.file(StateFile::ReleaseFloor);
            let mut floor = crate::s3d::release_floor::Floor::load(&path);
            floor.ran("2026.10.31");
            floor.save(&path).unwrap();
        }),
        StateFile::Audit => Writes::Here(|home| {
            crate::s3d::repair::write_last_pass(&home.file(StateFile::Audit), 5).unwrap();
        }),
        StateFile::TlsKey => Writes::Here(|home| {
            crate::s3d::tls_node::load_or_make_key(&home.file(StateFile::TlsKey)).unwrap();
        }),
        StateFile::OffsiteTried => Writes::Here(|home| {
            let o = Offsite::kept_in(Some(home.file(StateFile::OffsiteTried)));
            o.tried.lock().unwrap().insert(
                [1; 16],
                crate::s3d::offsite::Asked {
                    at: 1,
                    outcome: crate::s3d::offsite::Outcome::Gone,
                },
            );
            o.save_tried();
        }),
        StateFile::OffsiteRestore => Writes::Here(|home| {
            Offsite::kept_in(None)
                .with_restore_file(home.file(StateFile::OffsiteRestore))
                .set_restore(azlin_proto::admin_doc::RestoreState::Failed {
                    error: "a restore that stopped".into(),
                });
        }),
        StateFile::EventsUnsent => Writes::Here(|home| {
            let mut q = crate::s3d::status::EventQueue::new();
            q.push(crate::util::logging::Event {
                at: 1,
                level: log::Level::Warn,
                kind: "test".into(),
                message: "not sent before the stop".into(),
            });
            assert_eq!(q.save(&home.file(StateFile::EventsUnsent)).unwrap(), 1);
        }),
        StateFile::DnsCache => Writes::Here(|home| {
            let dns = crate::util::dns::NodeResolver::with_options(
                Vec::new(),
                Some(home.file(StateFile::DnsCache)),
                crate::util::dns::Options::default(),
            );
            assert_eq!(dns.forget_request("gone.example", 5), Some(false));
        }),
        StateFile::GcDone => Writes::Here(|home| {
            crate::s3d::gc::save_done(
                &home.file(StateFile::GcDone),
                &crate::s3d::gc::Dropped::default(),
            )
            .unwrap();
        }),
        StateFile::LeaderJobs => Writes::Here(|home| {
            crate::s3d::leader_jobs::LeaderJobs::load(Some(home.file(StateFile::LeaderJobs)))
                .ran("cold_export", 1);
        }),
        StateFile::FrozenGenerations => Writes::Here(|home| {
            let (frozen, problem) = Durable::<std::collections::BTreeMap<String, i64>>::load(
                Some(DurableFile::new(home.file(StateFile::FrozenGenerations))),
                1 << 20,
            );
            assert_eq!(problem, None);
            let ((), saved) = frozen.update(|m| {
                m.insert("drive-a".into(), 3);
            });
            saved.unwrap();
        }),
        StateFile::Handovers => Writes::Here(|home| {
            let (handovers, problem) = Durable::<crate::s3d::upgrade::Handovers>::load(
                Some(DurableFile::new(home.file(StateFile::Handovers))),
                1 << 20,
            );
            assert_eq!(problem, None);
            let ((), saved) = handovers.update(|h| h.record("2026.11.1", UnixSecs::new(5)));
            saved.unwrap();
        }),
    }
}

/// AR6 G3 (K1-2): the writers of the state home were a hand-listed set, so a new one (`Handovers`)
/// was in none of the checks. Every registry row now names its writer ([`writes`], exhaustive);
/// each one run here writes its own registry file into a fresh home and nothing else (no stray
/// file, no other row's file); a row whose writer another module's test runs names that test, and
/// the test is there. (RED not run: it fails when a writer writes a name the registry lacks, a
/// second row's file, or no file; a new row does not compile until it is listed.)
#[test]
fn ar6_g3_every_registry_row_has_a_writer_that_writes_its_file_and_nothing_else() {
    let mut named: Vec<&str> = Vec::new();
    for f in StateFile::ALL {
        match writes(f) {
            Writes::Here(write) => {
                let d = tempfile::tempdir().unwrap();
                let home = StateHome::at(d.path());
                write(&home);
                assert!(
                    home.file(f).exists(),
                    "{f:?}: its writer wrote no {}",
                    f.name()
                );
                let others: Vec<StateFile> = StateFile::ALL
                    .into_iter()
                    .filter(|g| *g != f && home.file(*g).exists())
                    .collect();
                assert_eq!(
                    others,
                    Vec::<StateFile>::new(),
                    "{f:?}'s writer wrote other rows' files"
                );
                assert_eq!(
                    unregistered_files(d.path()),
                    Vec::<String>::new(),
                    "{f:?}'s writer wrote a file the registry lacks"
                );
            }
            Writes::InTest(name) => named.push(name),
        }
    }
    // the named tests are tests of this crate: they live in modules only a test build compiles
    // (`placed_tests.rs`, `pg/tests.rs`), which `gate::files` does not read - it lists what a build
    // ships - so the files are those a TEST build compiles (X-DELTA-NODE-INIT-17)
    use azlin_proto::pins::{gate, source};
    let root = gate::repo().join("iso/crates/azinit/src/lib.rs");
    let sources: Vec<String> = source::module_files(&root, true)
        .iter()
        .map(|p| std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .collect();
    assert!(
        sources.len() >= 100,
        "{} files of a test build",
        sources.len()
    );
    named.sort_unstable();
    named.dedup();
    assert!(!named.is_empty());
    for name in named {
        let needle = format!("fn {name}(");
        assert!(
            sources.iter().any(|src| src.contains(&needle)),
            "{name}: no such test in iso/crates/azinit/src"
        );
    }
}

/// ARCH30-3, a blind spot of the sweep (`symlink_metadata(..).is_ok_and(..)` asks what `exists()` asks, and no
/// entry of the lint names it): the last step of the settling removes the copies a set left on the other disks
/// ("moved, not copied"). A copy that cannot be looked at was skipped as "not a file": the stale copy stayed,
/// unsaid, to be acted on again or to win when the home flips. Now it is a problem naming the copy, and the next
/// start removes it. (RED by `is_ok_and`, the old read: the planted failure is never made and the copy is removed.)
#[test]
fn x_arch30_3_a_stale_copy_that_cannot_be_looked_at_is_a_problem_not_a_file_that_is_gone() {
    let ssd = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    mark(ssd.path(), 300);
    put(ssd.path(), StateFile::ControlSticky, "mine");
    mark(d1.path(), 200);
    put(d1.path(), StateFile::EventsUnsent, "stale events");
    let home = StateHome::at(ssd.path());
    let copy = d1.path().join(StateFile::EventsUnsent.name());
    let planted = crate::util::present::fault::plant(&copy);
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(400));
    assert_eq!(
        planted.fired(),
        1,
        "the removal asked about the copy (it read the failure as 'not a file')"
    );
    assert!(
        s.problems
            .iter()
            .any(|p| p.contains(StateFile::EventsUnsent.name())),
        "{:?}",
        s.problems
    );
    assert!(
        !s.removed.contains(&copy),
        "removed what it could not look at"
    );
    assert_eq!(
        get(d1.path(), StateFile::EventsUnsent).as_deref(),
        Some("stale events"),
        "a copy that could not be looked at is left where it is"
    );
    // the disk answers again: the next settling removes it
    drop(planted);
    let s = settle(&home, &[d1.path().to_path_buf()], UnixSecs::new(500));
    assert_eq!(s.problems, Vec::<String>::new());
    assert_eq!(get(d1.path(), StateFile::EventsUnsent), None);
}
