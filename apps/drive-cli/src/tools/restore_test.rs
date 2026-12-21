use std::{fs, sync::Arc};

use crate::{
    tools::proc::ProcSpec,
    tools_harness::{Effect, Program, World},
};

/// sqlite plays a log that lies beside a file into it: the restored database was the old one again,
/// and `PRAGMA integrity_check` said it was whole.
#[test]
fn nothing_is_restored_beside_the_log_of_the_database_that_was_there() {
    let mut w = World::new("restore-wal");
    w.keygen("backups");
    let effect: Effect = Arc::new(|spec: &ProcSpec| {
        if let Some(path) = spec.args.iter().find_map(|a| a.strip_prefix(".backup '")) {
            fs::write(path.trim_end_matches('\''), b"SQLite format 3\0 good pages").unwrap();
        }
    });
    w.program(
        "sqlite3",
        Program {
            stdout: b"ok\n".to_vec(),
            version: String::from("3.45.1"),
            effect: Some(effect),
            ..Program::default()
        },
    );
    assert_eq!(
        w.run(&["backup", "db", "sqlite", "/srv/app.db", "--set", "sqlite-app"], b"").code,
        0
    );

    let to = w.path("app.db").display().to_string();
    fs::write(&to, b"the damaged database").unwrap();
    let beside = |ending: &str| std::path::PathBuf::from(format!("{to}{ending}"));
    let args = [
        "restore",
        "db",
        "sqlite",
        "sqlite-app",
        "--to",
        &to,
        "--overwrite-confirm",
        &to,
    ];
    for ending in ["-wal", "-journal"] {
        fs::write(beside(ending), b"its log").unwrap();
        fs::write(beside("-shm"), b"an index").unwrap();
        let refused = w.run(&args, b"");
        assert_eq!(refused.code, 73, "{ending}: {}", refused.stderr);
        assert!(
            refused.stderr.contains(&format!("{to}{ending}")),
            "{}",
            refused.stderr
        );
        assert_eq!(fs::read(&to).unwrap(), b"the damaged database");
        assert!(beside("-shm").exists(), "a refusal touches nothing");
        fs::remove_file(beside(ending)).unwrap();
    }
    // What our own backup of a database nobody has open leaves: an empty log and its index.
    fs::write(beside("-wal"), b"").unwrap();
    let done = w.run(&args, b"");
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(fs::read(&to).unwrap(), b"SQLite format 3\0 good pages");
    assert!(
        !beside("-wal").exists() && !beside("-shm").exists(),
        "they went with the old one"
    );
}
