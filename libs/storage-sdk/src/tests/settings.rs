//! The settings of the host: they come in as one value, and the library asks the environment for none.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};

use crate::{HostSettings, Seams, SyncClient};

/// The settings of a program whose variables are `set`.
fn settings(set: &[(&str, &str)]) -> HostSettings {
    let variable = |name: &str| set.iter().find(|(known, _)| *known == name).map(|(_, value)| OsString::from(value));
    HostSettings::of(variable, Some(PathBuf::from("/home/ada/.local/share")))
}

#[test]
fn a_variable_that_is_blank_counts_as_not_set() {
    let none = settings(&[]);
    assert_eq!((&none.data, &none.key_file), (&None, &None));
    assert_eq!(settings(&[(HostSettings::DATA, "  "), (HostSettings::KEY_FILE, "")]), none);
    let named = settings(&[(HostSettings::DATA, " /srv/azlin "), (HostSettings::KEY_FILE, "/srv/keys.json")]);
    assert_eq!((named.data, named.key_file), (Some("/srv/azlin".into()), Some("/srv/keys.json".into())));
}

#[test]
fn the_state_lies_where_the_settings_say() {
    let root = |set: &[(&str, &str)]| Seams::host(settings(set), MemoryKeyring::new()).state_root;
    assert_eq!(root(&[(HostSettings::DATA, "/srv/azlin")]), Path::new("/srv/azlin/sync"));
    assert_eq!(root(&[]), Path::new("/home/ada/.local/share/Azlin/sync"));
}

/// Two hosts in one process, as a server that works for two customers has them: each has its own keys and its own state. With
/// settings that come from the environment both had the same.
#[test]
fn two_hosts_in_one_process_have_their_own_places() {
    let root = TempDir::new("sdk-settings");
    let service = format!("folder:{}", root.path().join("service").display());
    let host = |name: &str| {
        let own = root.path().join(name);
        let settings = HostSettings { data: Some(own.clone()), os_data_dir: None, key_file: Some(own.join("keys.json")) };
        Seams::host(settings, MemoryKeyring::new()).with_device(name)
    };
    let ada = SyncClient::connect_with(host("ada"), &service, "ada").unwrap();
    let ben = SyncClient::join_with(host("ben"), &service, ada.invite_member("ben".into()).unwrap().as_str()).unwrap();
    assert_eq!((ada.info().unwrap().member.as_str(), ben.info().unwrap().member.as_str()), ("ada", "ben"));
    for name in ["ada", "ben"] {
        assert!(root.path().join(name).join("keys.json").is_file(), "the keys of {name}");
        assert!(root.path().join(name).join("sync").is_dir(), "the state of {name}");
    }
}

/// The rule for every library: a setting comes in as a parameter. Example of what it finds: a second variable, read where it is
/// used, that a program with two accounts cannot set for one of them.
#[test]
fn no_file_of_this_library_reads_the_environment() {
    fn files(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "tests") {
                    files(&path, found);
                }
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
    assert!(found.len() > 5, "{found:?}");
    for file in found {
        for (number, line) in fs::read_to_string(&file).unwrap().lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            assert!(!code.contains("env::var"), "{}:{}: {line}", file.display(), number + 1);
        }
    }
}
