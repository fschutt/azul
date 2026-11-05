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

fn mark(dir: &Path, since: i64) {
    std::fs::write(
        dir.join(MARKER),
        serde_json::to_vec(&Marker { since }).unwrap(),
    )
    .unwrap();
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
        Some(Marker { since: 1_000 })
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
        Some(Marker { since: 300 })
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
    // a home already marked keeps its time
    assert_eq!(
        read_marker(ssd.path()).unwrap(),
        Some(Marker { since: 300 })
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
const NOT_IN_HOME: [(&str, &str); 13] = [
    ("current.json", "meta/snapshots: moves with the metadata"),
    ("previous.json", "meta/snapshots: moves with the metadata"),
    ("offsite.json", "meta/: moves with the metadata"),
    ("cursor.json", "in the off-site copy"),
    ("state-home.json", "the home's own marker"),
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
        Some(Marker { since: 100 }),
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

/// The generation rows of `gens`, as the node writes them (`master-generations.json`, and the map
/// keys' `map-keys.json`).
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

/// The generations a rows file in `dir` holds.
fn gens_in(dir: &Path, f: StateFile) -> Option<Vec<u32>> {
    let bytes = std::fs::read(dir.join(f.name())).ok()?;
    let rows: Vec<azlin_proto::master::GenerationRow> = serde_json::from_slice(&bytes).unwrap();
    Some(rows.iter().map(|r| r.gen).collect())
}

/// A map file of `cluster` at `epoch`, stamped with where it came from.
fn map_file(cluster: &str, epoch: u64, from: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "v": 1,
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
    std::fs::write(ssd.path().join(StateFile::MapKeys.name()), rows(&[5])).unwrap();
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
    std::fs::write(ssd.path().join(StateFile::MapKeys.name()), rows(&[1, 3])).unwrap();
    std::fs::write(d1.path().join(StateFile::MapKeys.name()), rows(&[2, 3])).unwrap();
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
