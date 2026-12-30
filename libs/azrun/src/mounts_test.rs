use std::os::unix::fs::PermissionsExt;

use azlin_sdt::{
    sitemeta::{self, Mode as SdtMode, Options},
    sitemeta_run::{MountSource, PreviewMode},
};

use super::*;
use crate::{
    plan::{Announce, Mode},
    testkit::{author_toml, Scratch},
};

fn plan(scratch: &Scratch, mode: Mode, preview: PreviewMode) -> Plan {
    let dir = scratch.path().join("version");
    fs::create_dir_all(dir.join("tree")).unwrap();
    let text = author_toml("blog.test", "memory_mb = 64", "");
    let meta = sitemeta::parse(&text, &Options { mode: SdtMode::Author, program_version: "0.2.0".to_string() }, &azlin_sdt::limits::Limits::default()).unwrap();
    let announce = Announce { site: "blog.test".to_string(), version: 2, dir, mode, secrets: vec![("APP_SECRET".to_string(), "value-of-the-secret".to_string())], relay: None, outside: None, apart: false };
    let mut plan = Plan::from_meta(&announce, &meta).unwrap();
    for mount in &mut plan.run.mounts {
        if let MountSource::Persist { preview: have, .. } = &mut mount.source {
            *have = preview;
        }
    }
    plan
}

fn home(scratch: &Scratch) -> PathBuf {
    scratch.path().join("home")
}

#[test]
fn the_live_version_gets_the_tree_and_the_live_folder_of_each_persistent_mount() {
    let scratch = Scratch::new("mounts");
    let plan = plan(&scratch, Mode::Live, PreviewMode::Copy);
    let paths = prepare(&home(&scratch), &plan, false, 1000).unwrap();
    assert_eq!(paths.len(), 3);
    // The app reads there which of its folders are full, and cannot write: a folder that is written has `persist`.
    assert_eq!((paths[2].guest.as_str(), paths[2].host.clone(), paths[2].persist.is_none()), (notes::GUEST_FULL, notes::full_folder(&home(&scratch), "blog.test"), true));
    assert_eq!((paths[0].guest.as_str(), paths[0].host.as_path()), ("/app", plan.tree.as_path()));
    assert_eq!(paths[1].host, home(&scratch).join("mounts/blog.test/db"));
    assert!(paths[1].host.is_dir());
    assert_eq!(fs::metadata(&paths[1].host).unwrap().permissions().mode() & 0o777, 0o750);
    let persist = paths[1].persist.as_ref().unwrap();
    assert_eq!((persist.name.as_str(), persist.quota_mb, persist.exclusive, persist.live), ("db", 1, true, true));
}

#[test]
fn a_preview_copies_the_live_folder_and_the_copy_is_thrown_away() {
    let scratch = Scratch::new("mounts2");
    let live_plan = plan(&scratch, Mode::Live, PreviewMode::Copy);
    let live = prepare(&home(&scratch), &live_plan, false, 1000).unwrap();
    fs::write(live[1].host.join("posts.sqlite"), b"live data").unwrap();
    let preview_plan = plan(&scratch, Mode::Preview, PreviewMode::Copy);
    let preview = prepare(&home(&scratch), &preview_plan, true, 1000).unwrap();
    assert_ne!(preview[1].host, live[1].host);
    assert_eq!(fs::read(preview[1].host.join("posts.sqlite")).unwrap(), b"live data");
    assert!(!preview[1].persist.as_ref().unwrap().live, "a preview's own copy is not checked against the quota");
    fs::write(preview[1].host.join("posts.sqlite"), b"changed in the preview").unwrap();
    assert_eq!(fs::read(live[1].host.join("posts.sqlite")).unwrap(), b"live data", "the live folder is not touched");
    drop_preview(&home(&scratch), "blog.test", 2);
    assert!(!preview[1].host.exists());
}

#[test]
fn a_preview_with_empty_or_ro_gets_a_folder_of_its_own_and_never_the_live_one() {
    let scratch = Scratch::new("mounts3");
    let live = prepare(&home(&scratch), &plan(&scratch, Mode::Live, PreviewMode::Copy), false, 1000).unwrap();
    fs::write(live[1].host.join("a"), b"x").unwrap();
    let empty = prepare(&home(&scratch), &plan(&scratch, Mode::Preview, PreviewMode::Empty), true, 1000).unwrap();
    assert!(empty[1].host.is_dir() && fs::read_dir(&empty[1].host).unwrap().next().is_none());
    let read_only = prepare(&home(&scratch), &plan(&scratch, Mode::Preview, PreviewMode::ReadOnly), true, 1000).unwrap();
    assert!(read_only[1].host.is_dir() && read_only[1].host != live[1].host && fs::read_dir(&read_only[1].host).unwrap().next().is_none());
    let behind = |paths: &[MountPath]| paths[1].persist.as_ref().unwrap().behind.clone();
    assert_eq!((behind(&read_only), behind(&empty), behind(&live)), (Some(live[1].host.clone()), None, None), "the static routes read the live folder, and no app is given it");
    fs::write(read_only[1].host.join("b"), b"from the preview").unwrap();
    drop_preview(&home(&scratch), "blog.test", 2);
    assert_eq!(fs::read(live[1].host.join("a")).unwrap(), b"x");
    assert!(!live[1].host.join("b").exists());
}

#[test]
fn a_preview_before_any_version_was_live_works_on_the_live_folders() {
    let scratch = Scratch::new("mounts4");
    let first = prepare(&home(&scratch), &plan(&scratch, Mode::Preview, PreviewMode::Copy), false, 1000).unwrap();
    assert_eq!(first[1].host, home(&scratch).join("mounts/blog.test/db"));
    assert!(first[1].persist.as_ref().unwrap().live);
}

#[test]
fn a_copy_over_its_cap_stops_with_a_sentence() {
    let scratch = Scratch::new("mounts5");
    let from = scratch.path().join("from");
    fs::create_dir_all(&from).unwrap();
    fs::write(from.join("big"), vec![0u8; 3000]).unwrap();
    let error = copy_tree(&from, &scratch.path().join("to"), 1000, 100).unwrap_err();
    assert!(error.contains("stops here"), "{error}");
    fs::write(from.join("small"), b"x").unwrap();
    fs::remove_file(from.join("big")).unwrap();
    let error = copy_tree(&from, &scratch.path().join("to2"), 1000, 0).unwrap_err();
    assert!(error.contains("entries"), "{error}");
    copy_tree(&from, &scratch.path().join("to3"), 1000, 100).unwrap();
    assert_eq!(fs::read(scratch.path().join("to3/small")).unwrap(), b"x");
}

#[test]
fn the_secrets_are_files_of_mode_0400_in_a_folder_of_mode_0700() {
    let scratch = Scratch::new("mounts6");
    let plan = plan(&scratch, Mode::Live, PreviewMode::Copy);
    let dir = write_secrets(&scratch.path().join("run"), &plan).unwrap();
    assert_eq!(fs::read_to_string(dir.join("APP_SECRET")).unwrap(), "value-of-the-secret");
    assert_eq!(fs::metadata(dir.join("APP_SECRET")).unwrap().permissions().mode() & 0o777, 0o400);
    assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
}

#[test]
fn the_quota_check_looks_at_the_live_folders_only() {
    let scratch = Scratch::new("mounts7");
    let live = prepare(&home(&scratch), &plan(&scratch, Mode::Live, PreviewMode::Copy), false, 1000).unwrap();
    fs::write(live[1].host.join("big"), vec![0u8; 2 * 1024 * 1024]).unwrap();
    let found = check_quotas(&home(&scratch), "blog.test", &live, 1000);
    assert_eq!(found.len(), 1);
    assert!(found[0].1.over);
    let full = live.iter().find(|path| path.guest == notes::GUEST_FULL).unwrap();
    assert!(full.host.join("db").is_file() && full.persist.is_none(), "the app reads there that its folder db is full");
}

#[test]
fn a_lock_folder_that_an_ended_process_left_next_to_a_sqlite_file_is_the_only_thing_removed() {
    let scratch = Scratch::new("mounts-locks");
    let plan = plan(&scratch, Mode::Live, PreviewMode::Copy);
    let paths = prepare(&home(&scratch), &plan, false, 1000).unwrap();
    let db = &paths[1].host;
    let sqlite = |name: &str| {
        let mut bytes = b"SQLite format 3\0".to_vec();
        bytes.extend_from_slice(&[0u8; 100]);
        fs::write(db.join(name), bytes).unwrap();
    };
    sqlite(".ht.sqlite");
    fs::create_dir(db.join(".ht.sqlite.lock")).unwrap();
    sqlite("held.sqlite");
    fs::create_dir(db.join("held.sqlite.lock")).unwrap();
    fs::write(db.join("held.sqlite.lock/owner"), b"x").unwrap();
    fs::write(db.join("notes.txt"), b"not a database").unwrap();
    fs::create_dir(db.join("notes.txt.lock")).unwrap();
    sqlite("file.sqlite");
    fs::write(db.join("file.sqlite.lock"), b"a file").unwrap();
    fs::create_dir(db.join("orphan.sqlite.lock")).unwrap();
    assert_eq!(clear_stale_locks(&paths), 1);
    assert!(!db.join(".ht.sqlite.lock").exists() && db.join(".ht.sqlite").is_file());
    for stays in ["held.sqlite.lock", "notes.txt.lock", "file.sqlite.lock", "orphan.sqlite.lock"] {
        assert!(db.join(stays).exists(), "{stays} stays");
    }
    assert_eq!(clear_stale_locks(&paths), 0, "a second look finds no lock");
    assert_eq!(clear_stale_locks(&paths[..1]), 0, "the tree of the version is not looked at");
}

#[test]
fn a_folder_holds_files_when_one_lies_anywhere_in_it_and_nobody_takes_an_unreadable_one_for_empty() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("mounts-files");
    let folder = scratch.path().join("uploads");
    assert!(!has_files(&folder, 100).unwrap(), "it is not there");
    fs::create_dir_all(folder.join("2026/12")).unwrap();
    assert!(!has_files(&folder, 100).unwrap(), "folders and the mark of the runner are no files");
    fs::write(folder.join("2026/12/a.png"), "x").unwrap();
    assert!(has_files(&folder, 100).unwrap());
    fs::remove_file(folder.join("2026/12/a.png")).unwrap();
    assert!(has_files(&folder, 1).unwrap(), "more than is looked through");
    let closed = folder.join("2026");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let looked = has_files(&folder, 100);
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o750)).unwrap();
    // root reads everything.
    assert!(looked.is_err() || looked.is_ok_and(|files| !files));
    fs::write(scratch.path().join("plain"), "x").unwrap();
    assert!(has_files(&scratch.path().join("plain"), 100).is_err());
}

/// The live site swaps a folder for a link while its files are copied for a preview.
#[test]
fn a_copy_for_a_preview_takes_no_file_of_another_site_along() {
    let scratch = Scratch::new("copy");
    let (live, foreign) = (scratch.path().join("live"), scratch.path().join("other-site"));
    for (folder, text) in [(live.join("2026"), "of this site"), (foreign.clone(), "of the other")] {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a"), text).unwrap();
    }
    let app = crate::testkit::Swapper::start(&live.join("2026"), &foreign);
    let copied = std::cell::Cell::new(0);
    for number in app.tries(5_000, &copied) {
        let to = scratch.path().join(format!("copy-{number}"));
        // drop: a folder that is on its way to another name may be an error of the copy; what counts is what was copied
        let _ = copy_tree(&live, &to, 1 << 20, 1000);
        for name in ["2026", "2026.aside"] {
            let text = std::fs::read_to_string(to.join(name).join("a")).unwrap_or_default();
            assert_ne!(text, "of the other", "copy {number}");
            copied.set(copied.get() + u64::from(text == "of this site"));
        }
    }
    app.stop();
    let to = scratch.path().join("last");
    copy_tree(&live, &to, 1 << 20, 1000).unwrap();
    assert_eq!(std::fs::read_to_string(to.join("2026/a")).unwrap(), "of this site");
}

/// The app of `blog.test` puts a link to the folder of another site in the place of its own one.
#[test]
fn a_link_in_the_place_of_a_folder_of_an_app_ends_its_start_and_leads_nobody_out() {
    let scratch = Scratch::new("mounts-replaced");
    let plan = plan(&scratch, Mode::Live, PreviewMode::Copy);
    let own = home(&scratch).join("mounts/blog.test/db");
    let other = home(&scratch).join("mounts/bank.test/db");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("secret"), "x").unwrap();
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&other, &own).unwrap();
    let why = prepare(&home(&scratch), &plan, false, 1000).unwrap_err();
    assert!(why.contains("mounts/blog.test/db: it is a link") && why.ends_with("so the app does not get it"), "{why}");
    assert!(matches!(of_app(&own), Err(Refused::Another)));
    assert!(has_files(&own, 1000).is_err() && copy_tree(&own, &scratch.path().join("copy"), 1000, 1000).is_err());
    assert_eq!(crate::quota::usage(&own, 1000).files, 0);
    assert!(crate::files::open(&own, "secret").is_none() && crate::files::open(&other, "secret").is_some());
    // The administrator moves the folders of a site to a larger disk by a link further up.
    fs::remove_file(&own).unwrap();
    let larger = scratch.path().join("larger");
    fs::rename(own.parent().unwrap(), &larger).unwrap();
    std::os::unix::fs::symlink(&larger, own.parent().unwrap()).unwrap();
    prepare(&home(&scratch), &plan, false, 1000).unwrap();
    assert!(larger.join("db").is_dir());
}

/// The runner looks for the databases of a site before and after a job.
#[test]
fn a_named_pipe_beside_a_database_holds_no_job() {
    let scratch = Scratch::new("pipe");
    let home = home(&scratch);
    let paths = prepare(&home, &plan(&scratch, Mode::Live, PreviewMode::Copy), true, 1000).unwrap();
    azul_testroom::named_pipe(&paths.iter().find(|path| path.persist.is_some()).unwrap().host.join("x.sqlite"));
    assert!(crate::testkit::ends(move || assert!(databases(&paths).is_empty())));
}
