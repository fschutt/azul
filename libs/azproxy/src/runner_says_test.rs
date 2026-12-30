use std::os::unix::fs::PermissionsExt;

use azul_storage::testing::TempDir;

use super::*;

#[test]
fn the_socket_of_the_runner_follows_the_names_of_the_instance() {
    assert_eq!(socket_for(Path::new("/var/lib/azproxy")), PathBuf::from("/run/azrun/azrun.sock"));
    assert_eq!(socket_for(Path::new("/var/lib/azproxy-blog")), PathBuf::from("/run/azrun-blog/azrun.sock"));
    assert_eq!(socket_for(Path::new("/var/lib/azproxy-Bad_Name")), PathBuf::from("/var/lib/azproxy-Bad_Name/azrun.sock"));
    assert_eq!(socket_for(Path::new("/srv/azproxy-blog")), PathBuf::from("/srv/azproxy-blog/azrun.sock"));
    assert_eq!(socket_for(Path::new("/home/me/trial")), PathBuf::from("/home/me/trial/azrun.sock"));
}

#[test]
fn a_proxy_without_a_runner_says_what_to_install_and_one_with_a_socket_is_silent() {
    let dir = TempDir::new("app");
    let sentence = missing_runner(dir.path()).unwrap();
    assert!(sentence.contains("azproxy install --runner") && sentence.contains("sdt-kind-wasix") && sentence.contains("azrun.sock"), "{sentence}");
    fs::write(dir.path().join("azrun.sock"), b"").unwrap();
    assert_eq!(missing_runner(dir.path()), None);
}

#[test]
fn a_runner_whose_folder_keeps_this_user_out_is_named_as_there_with_no_access() {
    let dir = TempDir::new("app");
    let closed = dir.path().join("closed");
    fs::create_dir(&closed).unwrap();
    fs::write(closed.join("azrun.sock"), b"").unwrap();
    // The socket of a proxy is looked at through a link, so that the folder that keeps the user out can be a folder of the test.
    std::os::unix::fs::symlink(closed.join("azrun.sock"), dir.path().join("azrun.sock")).unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let sentence = missing_runner(dir.path());
    let reached = fs::metadata(closed.join("azrun.sock")).is_ok();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
    if reached {
        // The user that runs the test is not kept out by a folder (root).
        return;
    }
    let sentence = sentence.unwrap();
    assert!(sentence.contains("the app runner is there") && sentence.contains("cannot reach its socket") && sentence.contains("the group azrun") && !sentence.contains("has none"), "{sentence}");
}

#[test]
fn a_server_whose_runner_never_kept_a_folder_has_no_files_of_an_app() {
    let dir = TempDir::new("runner-home");
    assert!(!has_folders(&dir.path().join("none")), "there was no runner");
    assert!(!has_folders(dir.path()), "the home is there and empty");
    fs::create_dir(dir.path().join("mounts")).unwrap();
    assert!(!has_folders(dir.path()));
    fs::create_dir(dir.path().join("mounts/blog.example.org")).unwrap();
    assert!(has_folders(dir.path()), "it may have files, whether it runs or not");
}

#[test]
fn the_status_says_whether_each_app_has_a_user_of_its_own() {
    let read = |word: &str| AppUsers::read(&serde_json::json!({ "users": word }));
    let one = read("one for all");
    assert_eq!((one.clone(), one.problem()), (AppUsers::Said(Users::One), None));
    assert!(one.line().is_some_and(|line| line.starts_with("one user for all sites")));
    assert_eq!(read("one for each site"), AppUsers::Said(Users::Each));
    assert!(AppUsers::read(&serde_json::json!({})).problem().is_some(), "a runner that does not say it");
}

#[test]
fn the_status_names_a_kernel_that_keeps_no_walls() {
    let read = |word: &str| Walls::read(&serde_json::json!({ "walls": word }));
    for (word, kept) in [("files and ports", Kept::FilesAndPorts), ("files", Kept::Files), ("sandbox of macOS", Kept::Profile)] {
        assert_eq!((read(word), read(word).problem()), (Walls::Said(kept), None));
    }
    assert!(read("engine only").problem().is_some_and(|why| why.contains("Landlock")));
    assert!(read("not asked").problem().is_some_and(|why| why.contains("without an engine")));
}

#[test]
fn a_memory_cap_that_is_not_in_force_is_always_said() {
    for standing in Standing::ALL {
        let told = MemoryCap::read(&serde_json::json!({ "memory_cap": standing.word() }));
        assert_eq!(told, MemoryCap::Said(standing));
        let (line, good) = (told.line().unwrap(), matches!(standing, Standing::InForce | Standing::LittleRoom | Standing::NotMeasured));
        assert_eq!((line.to_lowercase().starts_with("not in force"), told.problem().is_some()), (!good, !good && standing != Standing::ByHand), "{line}");
    }
    let silent = MemoryCap::read(&serde_json::json!({ "walls": "files" }));
    assert_eq!(silent, MemoryCap::NotSaid);
    assert!(silent.line().is_some_and(|line| line.starts_with("not known")) && silent.problem().is_some_and(|why| why.starts_with("memory cap of the apps: not known")));
}

#[test]
fn walls_that_nobody_can_tell_are_never_good_ones() {
    assert_eq!(Walls::read(&serde_json::json!({ "version": "0.1.0" })), Walls::NotSaid);
    assert_eq!(Walls::read(&serde_json::json!({ "walls": "all" })), Walls::NotKnown("all".to_string()));
    for walls in [Walls::NotSaid, Walls::NotKnown("all".to_string())] {
        assert!(walls.problem().is_some_and(|why| why.contains("not known")), "{walls:?}");
    }
    assert!(Walls::NoAnswer("timed out".to_string()).line().is_some_and(|line| line.contains("not known") && line.contains("timed out")));
    assert_eq!(Walls::ask(TempDir::new("walls-no-runner").path()), Walls::NoRunner);
}

#[test]
fn the_apps_hold_a_part_of_their_memory_or_have_no_limit() {
    let state = |memory: serde_json::Value| serde_json::json!({ "memory": memory, "sites": { "a.test": { "versions": [{ "workers": [{}, {}] }, {}] }, "b.test": { "versions": [{ "workers": [{}] }] } } });
    assert_eq!(runner_memory(&state(serde_json::json!({ "held": 700, "most": 9581 }))), RunnerMemory::Holds { held_mib: 700, most_mib: 9581, more_processes: 3 });
    assert_eq!(runner_memory(&state(serde_json::Value::Null)), RunnerMemory::NoLimit);
    let dir = TempDir::new("no-runner");
    assert_eq!(memory_of_runner(dir.path()), RunnerMemory::NoRunner);
}

#[test]
fn the_memory_of_a_site_is_the_sum_of_all_its_processes() {
    let state = serde_json::json!({ "sites": {
        "shop.example.org": { "live": 3, "versions": [
            { "version": 2, "pid": null, "held_mib": 0, "site_memory_mb": 512, "ends_for_memory": 0 },
            { "version": 3, "pid": 11, "held_mib": 900, "site_memory_mb": 2048, "workers": [{ "pid": 12 }, { "pid": 13 }, { "pid": null }], "ends_for_memory": 0 },
            { "version": 4, "pid": 14, "held_mib": 300, "site_memory_mb": null, "ends_for_memory": 2 }] },
        "old.example.org": { "live": 1, "versions": [{ "version": 1, "pid": 15, "ends_for_memory": 0 }] },
        "older.example.org": { "live": 1, "versions": [{ "version": 1, "pid": null, "held_mib": 0 }] },
        "asleep.example.org": { "live": 1, "versions": [{ "version": 1, "pid": null, "held_mib": 0, "ends_for_memory": 5 }] } } });
    let of = |host: &str| memory_of_site(Some(&state), host);
    assert_eq!(of("shop.example.org"), AppMemory::Holds(Held { held_mib: 1200, limit_mib: Some(2048), processes: 4, ends_for_memory: 2 }));
    assert_eq!([of("old.example.org"), of("older.example.org"), of("asleep.example.org"), of("other.example.org")], [AppMemory::NotKnown, AppMemory::NotKnown, AppMemory::NoProcess { ends_for_memory: 5 }, AppMemory::NotAtRunner]);
    assert_eq!([memory_of_site(None, "shop.example.org"), memory_of_site(Some(&serde_json::json!({})), "shop.example.org")], [AppMemory::NoAnswer, AppMemory::NotKnown]);
    let open = AppMemory::Holds(Held { held_mib: 5, limit_mib: None, processes: 1, ends_for_memory: 0 });
    for memory in [of("shop.example.org"), open, AppMemory::NoProcess { ends_for_memory: 0 }, AppMemory::NotAtRunner, AppMemory::NoAnswer, AppMemory::NotKnown] {
        assert_eq!(AppMemory::from_json(&memory.to_json()), memory);
    }
    for strange in [serde_json::json!({ "is": "rests" }), serde_json::json!({}), serde_json::json!({ "is": "holds", "held_mib": 5 })] {
        assert_eq!(AppMemory::from_json(&strange), AppMemory::NotKnown, "{strange}");
    }
}
