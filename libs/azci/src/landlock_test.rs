use super::*;

fn folder(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-landlock-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path.canonicalize().unwrap()
}

#[test]
fn a_node_without_a_mode_refuses_third_party_jobs_with_one_line_that_names_what_is_missing() {
    let key = Path::new("/nonexistent-folder/sign/cache-sign.key");
    let line = require_isolation_with(key, None, None, None).unwrap_err();
    assert!(line.starts_with("AzCI: third-party jobs are refused: "), "{line}");
    assert!(line.contains("Landlock in the kernel") && line.contains("Yama (ptrace_scope)"), "{line}");
    assert!(!line.contains('\n'));
    let line = require_isolation_with(key, Some(4), Some(0), None).unwrap_err();
    assert!(line.contains("ptrace_scope 1 or more (it is 0)") && !line.contains("Landlock in the kernel"), "{line}");
    assert_eq!(require_isolation_with(key, Some(4), Some(1), None), Ok(Isolation::Landlock(4)));
    assert_eq!(require_isolation_with(key, Some(1), Some(3), None), Ok(Isolation::Landlock(1)));
}

#[cfg(unix)]
#[test]
fn a_key_folder_of_another_user_is_a_mode_of_its_own() {
    let key = Path::new("/nonexistent-folder/sign/cache-sign.key");
    // an owner that is not this user: no Landlock and no Yama are needed
    let other = my_uid().wrapping_add(1);
    assert_eq!(require_isolation_with(key, None, None, Some(other)), Ok(Isolation::SeparateUser));
    assert!(require_isolation_with(key, None, None, Some(my_uid())).is_err());
}

#[test]
fn the_jobs_of_the_owner_run_as_before_and_a_third_party_job_needs_the_file_of_the_node() {
    let none = |_: &str| None;
    assert!(jail_for_job(JobOwner::Own, false, &none).unwrap().is_none());
    assert!(jail_for_job(JobOwner::Own, true, &none).unwrap().is_none());
    // the variables of the environment change nothing: only the file of the node says third parties are taken
    let said = |name: &str| (name == "AZCI_THIRD_PARTY_JOBS").then(|| "1".to_string());
    let line = jail_for_job(JobOwner::ThirdParty, false, &said).unwrap_err();
    assert!(line.starts_with("AzCI: third-party job refused: ") && line.contains("[jobs] third_party = true"), "{line}");
    assert!(!line.contains('\n'));
}

#[cfg(target_os = "linux")]
#[test]
fn a_job_under_the_jail_reads_its_work_folder_and_not_the_key_folder() {
    if abi_version().is_none() {
        eprintln!("skipped: this kernel has no Landlock");
        return;
    }
    let base = folder("jail");
    std::fs::create_dir_all(base.join("sign")).unwrap();
    std::fs::create_dir_all(base.join("work")).unwrap();
    std::fs::write(base.join("sign/cache-sign.key"), "secret").unwrap();
    std::fs::write(base.join("work/file.txt"), "visible").unwrap();
    let jail = Jail::new(&[base.join("sign")]).unwrap();
    let read = |path: PathBuf| {
        let mut command = std::process::Command::new("/bin/cat");
        command.arg(path);
        jail.apply(&mut command);
        command.output().unwrap()
    };
    let seen = read(base.join("work/file.txt"));
    assert!(seen.status.success(), "{}", String::from_utf8_lossy(&seen.stderr));
    assert_eq!(seen.stdout, b"visible");
    let hidden = read(base.join("sign/cache-sign.key"));
    assert!(!hidden.status.success());
    assert!(hidden.stdout.is_empty());
    // the process that made the jail is not under it
    assert_eq!(std::fs::read(base.join("sign/cache-sign.key")).unwrap(), b"secret");
}

#[test]
fn a_job_belongs_to_the_owner_when_the_owner_part_of_its_repository_is_listed() {
    let owners = vec!["fschutt".to_string(), "acme".to_string()];
    assert_eq!(owner_of_repo(Some("fschutt/azul"), &owners), JobOwner::Own);
    assert_eq!(owner_of_repo(Some("FSchutt/azul"), &owners), JobOwner::Own);
    assert_eq!(owner_of_repo(Some("acme/widgets"), &owners), JobOwner::Own);
    assert_eq!(owner_of_repo(Some("mallory/azul"), &owners), JobOwner::ThirdParty);
    assert_eq!(owner_of_repo(Some("fschutt-evil/azul"), &owners), JobOwner::ThirdParty);
    // a job without a repository file, a repository without an owner part, and a node without owners
    assert_eq!(owner_of_repo(None, &owners), JobOwner::ThirdParty);
    assert_eq!(owner_of_repo(Some("azul"), &owners), JobOwner::ThirdParty);
    assert_eq!(owner_of_repo(Some("fschutt/azul"), &[]), JobOwner::ThirdParty);
}

#[test]
fn a_job_the_user_starts_here_is_the_owners_and_a_job_from_elsewhere_follows_its_verified_repository() {
    let owners = vec!["fschutt".to_string()];
    // local command line, in a folder without a git remote: no repository is known and the job is still the owner's
    assert_eq!(owner_of_job(Arrival::Local, None, &owners), JobOwner::Own);
    assert_eq!(owner_of_job(Arrival::Local, None, &[]), JobOwner::Own);
    assert_eq!(owner_of_job(Arrival::Local, Some("mallory/azul"), &owners), JobOwner::Own);
    // a job from the mesh or ssh without a repository file is a third party's
    assert_eq!(owner_of_job(Arrival::Remote, None, &owners), JobOwner::ThirdParty);
    // a job from elsewhere whose verified repository belongs to an owner of the node is the owner's
    assert_eq!(owner_of_job(Arrival::Remote, Some("fschutt/azul"), &owners), JobOwner::Own);
    assert_eq!(owner_of_job(Arrival::Remote, Some("mallory/azul"), &owners), JobOwner::ThirdParty);
}

/// The keyring answers every program of the user, so a machine whose keys are there takes no third-party job. Keys in files are hidden by the
/// jail, and the jobs of the owner run either way.
#[test]
fn a_machine_whose_keys_are_in_the_keyring_refuses_third_party_jobs() {
    let base = folder("keyring");
    let get = |name: &str| match name {
        "AZCI_MESH_HOME" => Some(base.display().to_string()),
        "AZCI_CACHE_SIGN_KEY" => Some(base.join("sign/cache-sign.key").display().to_string()),
        _ => None,
    };
    let refused = |line: &str| line.starts_with("AzCI: third-party job refused: ") && line.contains("is in the keyring") && !line.contains('\n');
    std::fs::write(base.join("node.key"), "azci-node-key 1\n").unwrap();
    if let Err(line) = jail_for_job(JobOwner::ThirdParty, true, &get) {
        assert!(!refused(&line), "a key in its file: {line}");
    }
    for name in ["node.key", "owner-home-ab12.key"] {
        let before = std::fs::read(base.join(name)).unwrap_or_default();
        std::fs::write(base.join(name), "azlin-key-ref 1\nstore=keyring\nitem=mesh/node/ab12\nid=ab12\n").unwrap();
        let line = jail_for_job(JobOwner::ThirdParty, true, &get).unwrap_err();
        assert!(refused(&line) && line.contains(name), "{line}");
        assert!(jail_for_job(JobOwner::Own, true, &get).unwrap().is_none());
        std::fs::write(base.join(name), before).unwrap();
    }
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(feature = "mesh")]
#[test]
fn the_jail_knows_the_first_bytes_of_a_reference() {
    assert!(azul_storage::key_file::REFERENCE_HEADER.as_bytes().starts_with(REFERENCE));
}

#[test]
fn the_keys_of_the_mesh_are_found_beside_the_key_of_the_machine() {
    let base = std::env::temp_dir().join(format!("azci-landlock-keys-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    for name in ["node.key", "owner.key", "owner-home-ab12.key", "members.json", "ownership"] {
        std::fs::write(base.join(name), "x").unwrap();
    }
    let names: Vec<String> = machine_keys_beside(&base.join("node.key")).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["node.key", "owner-home-ab12.key", "owner.key"]);
    assert!(machine_keys_beside(&base.join("missing/node.key")).is_empty());
    std::fs::remove_dir_all(&base).unwrap();
}
