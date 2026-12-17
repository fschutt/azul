use azul_storage::testing::TempDir;

use super::*;

const HOST: &str = "a.example.org";

#[test]
fn a_site_with_no_list_has_no_build_and_a_recorded_build_is_found_in_the_list() {
    let dir = TempDir::new("sdt-builds");
    assert!(read(dir.path(), HOST).unwrap().is_empty());
    assert_eq!(highest(dir.path(), HOST).unwrap(), None);
    record(dir.path(), HOST, Build { version: 1, root: [1; 32], time: 100 }).unwrap();
    record(dir.path(), HOST, Build { version: 2, root: [2; 32], time: 200 }).unwrap();
    let text = fs::read_to_string(file(dir.path(), HOST).unwrap()).unwrap();
    assert_eq!(text, format!("azproxy-builds 1\nbuild 1 {} 100\nbuild 2 {} 200\n", "01".repeat(32), "02".repeat(32)));
    assert_eq!(read(dir.path(), HOST).unwrap().iter().map(|build| build.version).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(highest(dir.path(), HOST).unwrap(), Some(2));
    assert!(read(dir.path(), "b.example.org").unwrap().is_empty(), "each site has its own list");
}

#[test]
fn the_list_keeps_the_last_builds_and_a_damaged_list_is_never_written_over() {
    let dir = TempDir::new("sdt-builds");
    for version in 0..(MAX_BUILDS as u64 + 5) {
        record(dir.path(), HOST, Build { version, root: [1; 32], time: version }).unwrap();
    }
    let builds = read(dir.path(), HOST).unwrap();
    assert_eq!((builds.len(), builds[0].version), (MAX_BUILDS, 5), "the oldest go");
    let path = file(dir.path(), HOST).unwrap();
    for damaged in ["azproxy-builds 1\nbuild x y z\n", "azproxy-builds 2\n", "azproxy-builds 1\nlist 1 2 3\n", "azproxy-builds 1\nbuild 1 ab 5\n"] {
        fs::write(&path, damaged).unwrap();
        assert_eq!(read(dir.path(), HOST).unwrap_err().code, "sdt-builds-file", "{damaged:?}");
        assert_eq!(record(dir.path(), HOST, Build { version: 1, root: [1; 32], time: 1 }).unwrap_err().code, "sdt-builds-file");
        assert_eq!(fs::read_to_string(&path).unwrap(), damaged, "the damaged list is as it was");
    }
}

#[test]
fn a_host_that_is_no_host_names_no_file() {
    let dir = TempDir::new("sdt-builds");
    for bad in ["", "../x", "a/b", "A.example.org", ".a", "a..b", "a b"] {
        assert_eq!(file(dir.path(), bad).unwrap_err().code, "sdt-site-name", "{bad:?}");
        assert!(read(dir.path(), bad).is_err() && record(dir.path(), bad, Build { version: 1, root: [0; 32], time: 0 }).is_err());
    }
    assert!(!dir.path().join("builds").exists());
}

#[test]
fn a_list_is_made_private_and_no_part_file_is_left() {
    let dir = TempDir::new("sdt-builds");
    record(dir.path(), HOST, Build { version: 1, root: [1; 32], time: 1 }).unwrap();
    record(dir.path(), HOST, Build { version: 2, root: [2; 32], time: 2 }).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(file(dir.path(), HOST).unwrap()).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(dir.path().join("builds")).unwrap().permissions().mode() & 0o777, 0o700);
    }
    let mut names: Vec<String> = fs::read_dir(dir.path().join("builds")).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().to_string()).collect();
    names.sort();
    assert_eq!(names, [format!("{HOST}.lock"), format!("{HOST}.txt")], "the list, and the lock file that the writers of the list take turns by");
}

#[test]
fn eight_runs_that_record_a_build_at_the_same_moment_keep_every_line() {
    let dir = TempDir::new("sdt-builds");
    std::thread::scope(|scope| {
        for runner in 0..8u64 {
            let home = dir.path();
            scope.spawn(move || {
                for number in 0..10u64 {
                    let version = runner * 10 + number + 1;
                    record(home, HOST, Build { version, root: [u8::try_from(version).unwrap(); 32], time: version }).unwrap();
                }
            });
        }
    });
    let mut versions: Vec<u64> = read(dir.path(), HOST).unwrap().iter().map(|build| build.version).collect();
    versions.sort_unstable();
    assert_eq!(versions, (1..=80).collect::<Vec<u64>>(), "a line that two runs wrote at the same moment is not lost");
}

#[test]
fn a_list_over_its_cap_is_refused() {
    let dir = TempDir::new("sdt-builds");
    let path = file(dir.path(), HOST).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, format!("azproxy-builds 1\n{}", "build 1 x 1\n".repeat(8000))).unwrap();
    let error = read(dir.path(), HOST).unwrap_err();
    assert_eq!(error.code, "sdt-builds-file");
    assert!(error.detail.contains("is over 65536 bytes"), "{}", error.detail);
}

#[test]
fn the_ledger_gives_the_id_of_a_host_and_the_next_number_after_the_highest_build() {
    let dir = TempDir::new("sdt-builds");
    let meta = crate::sitemeta::parse(
        &format!("format = 2\nmin_azproxy = \"0.2.0\"\n\n[site]\nname = \"A\"\nhosts = [\"{HOST}\", \"www.example.org\"]\nkind = \"static\"\n"),
        &crate::sitemeta::Options { mode: crate::sitemeta::Mode::Author, program_version: "0.2.0".to_string() },
        &crate::Limits::default(),
    )
    .unwrap();
    let mut ledger = LocalLedger { home: dir.path() };
    assert_eq!(ledger.highest_version(&meta).unwrap(), None);
    let id = ledger.site_id(&meta).unwrap();
    assert_eq!(ledger.site_id(&meta).unwrap(), id, "the id is kept");
    assert_eq!(proxy::host_site_id(dir.path(), HOST, &mut OsRng).unwrap(), id, "it is the id of the first host");
    record(dir.path(), HOST, Build { version: 7, root: [7; 32], time: 7 }).unwrap();
    record(dir.path(), "www.example.org", Build { version: 9, root: [9; 32], time: 9 }).unwrap();
    assert_eq!(ledger.highest_version(&meta).unwrap(), Some(7), "the list of the first host counts");
}
