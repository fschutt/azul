use super::*;

use std::os::unix::fs::PermissionsExt;

use crate::testing::{mode_bits, under_umask_002};

#[cfg(unix)]
#[test]
fn a_lock_file_opened_private_is_0600_and_the_folders_above_it_are_0700_under_umask_002() {
    under_umask_002(
        module_path!(),
        "a_lock_file_opened_private_is_0600_and_the_folders_above_it_are_0700_under_umask_002",
        |base| {
            let lock = base.join("state").join("locks").join("one.lock");
            let file = open_private(
                &lock,
                std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false),
            )
            .unwrap();
            drop(file);
            assert_eq!(mode_bits(&lock), 0o600, "the lock file");
            assert_eq!(
                mode_bits(lock.parent().unwrap()),
                0o700,
                "the folder of the lock"
            );
            assert_eq!(
                mode_bits(lock.parent().unwrap().parent().unwrap()),
                0o700,
                "the folder above it"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn a_file_that_was_there_keeps_its_bits_when_it_is_opened_private_under_umask_002() {
    under_umask_002(
        module_path!(),
        "a_file_that_was_there_keeps_its_bits_when_it_is_opened_private_under_umask_002",
        |base| {
            let path = base.join("old.lock");
            std::fs::write(&path, b"x").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
            let file = open_private(
                &path,
                &std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false),
            )
            .unwrap();
            drop(file);
            assert_eq!(
                mode_bits(&path),
                0o640,
                "a file of the user keeps what the user gave it"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn an_append_only_journal_opened_private_is_0600_and_keeps_both_lines_under_umask_002() {
    under_umask_002(
        module_path!(),
        "an_append_only_journal_opened_private_is_0600_and_keeps_both_lines_under_umask_002",
        |base| {
            let journal = base.join("log").join("journal.jsonl");
            for line in ["first\n", "second\n"] {
                let mut file = open_private(
                    &journal,
                    &std::fs::OpenOptions::new().create(true).append(true),
                )
                .unwrap();
                file.write_all(line.as_bytes()).unwrap();
            }
            assert_eq!(
                std::fs::read_to_string(&journal).unwrap(),
                "first\nsecond\n"
            );
            assert_eq!(mode_bits(&journal), 0o600, "the journal");
            assert_eq!(
                mode_bits(journal.parent().unwrap()),
                0o700,
                "the folder of the journal"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn a_stream_written_in_pieces_through_a_private_open_is_0600_under_umask_002() {
    under_umask_002(
        module_path!(),
        "a_stream_written_in_pieces_through_a_private_open_is_0600_under_umask_002",
        |base| {
            let stream = base.join("incoming").join("version.part");
            let mut file = open_private(
                &stream,
                &std::fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true),
            )
            .unwrap();
            for piece in [&b"abc"[..], &b"def"[..]] {
                file.write_all(piece).unwrap();
            }
            drop(file);
            assert_eq!(std::fs::read(&stream).unwrap(), b"abcdef");
            assert_eq!(mode_bits(&stream), 0o600, "the stream file");
            assert_eq!(
                mode_bits(stream.parent().unwrap()),
                0o700,
                "the folder of the stream"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn a_rename_only_private_cache_is_0600_in_folders_of_0700_under_umask_002() {
    under_umask_002(
        module_path!(),
        "a_rename_only_private_cache_is_0600_in_folders_of_0700_under_umask_002",
        |base| {
            let cache = base.join("cache").join("windows").join("place.json");
            replace_cache_private(&cache, b"one").unwrap();
            assert_eq!(mode_bits(&cache), 0o600, "the cache file");
            assert_eq!(mode_bits(cache.parent().unwrap()), 0o700, "its folder");
            assert_eq!(
                mode_bits(cache.parent().unwrap().parent().unwrap()),
                0o700,
                "the folder above it"
            );
            replace_cache_private(&cache, b"two").unwrap();
            assert_eq!(std::fs::read(&cache).unwrap(), b"two");
            assert_eq!(
                mode_bits(&cache),
                0o600,
                "the cache file after a second write"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn the_files_of_a_database_are_made_0600_and_a_file_that_is_there_stays_under_umask_002() {
    under_umask_002(
        module_path!(),
        "the_files_of_a_database_are_made_0600_and_a_file_that_is_there_stays_under_umask_002",
        |base| {
            let db = base.join("data").join("index.db");
            let log = base.join("data").join("index.db-wal");
            private_database_files(&db).unwrap();
            assert_eq!(mode_bits(&db), 0o600, "the database file");
            assert_eq!(mode_bits(&log), 0o600, "the log of the database");
            assert_eq!(mode_bits(db.parent().unwrap()), 0o700, "the folder");
            assert_eq!(std::fs::metadata(&db).unwrap().len(), 0);
            std::fs::write(&db, b"content").unwrap();
            std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o640)).unwrap();
            private_database_files(&db).unwrap();
            assert_eq!(std::fs::read(&db).unwrap(), b"content");
            assert_eq!(mode_bits(&db), 0o600, "the database file again");
            assert_eq!(
                mode_bits(&log),
                0o640,
                "the log that was there keeps its bits"
            );
        },
    );
}
