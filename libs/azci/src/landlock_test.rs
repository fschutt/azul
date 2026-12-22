use super::*;

fn folder(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-landlock-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path.canonicalize().unwrap()
}

#[test]
fn the_jail_alone_never_lets_a_third_party_job_in() {
    let key = Path::new("/nonexistent-folder/sign/cache-sign.key");
    for owner in [None, Some(my_uid())] {
        let line = require_isolation_with(key, owner).unwrap_err();
        assert!(line.starts_with("AzCI: third-party jobs are refused: ") && line.contains("cache-sign.key"), "{line}");
        assert!(!line.contains('\n'));
    }
    assert_eq!(require_isolation_with(key, Some(my_uid().wrapping_add(1))), Ok(Isolation::SeparateUser));
}

#[test]
fn the_jobs_of_the_owner_run_as_before_and_a_third_party_job_is_refused_whatever_the_node_says() {
    let none = |_: &str| None;
    assert!(jail_for_job(JobOwner::Own, false, &none).unwrap().is_none());
    assert!(jail_for_job(JobOwner::Own, true, &none).unwrap().is_none());
    let home = |name: &str| (name == "AZCI_HOME").then(|| "/nonexistent-folder".to_string());
    type Get<'a> = &'a dyn Fn(&str) -> Option<String>;
    for (accepts, get) in [(false, &none as Get<'_>), (true, &none as Get<'_>), (true, &home as Get<'_>)] {
        let line = jail_for_job(JobOwner::ThirdParty, accepts, get).err().expect("a refusal");
        assert!(line.starts_with("AzCI: third-party job") && line.contains("refused: ") && !line.contains('\n'), "{line}");
    }
}

#[test]
fn a_node_whose_file_still_takes_third_party_jobs_is_told_that_it_does_not() {
    let settings = |text: &str| crate::mesh::settings::parse(text, "ci.toml");
    assert!(third_party_notice(&settings("[jobs]\nthird_party = true\n")).is_some_and(|line| line.contains("has no effect")));
    assert_eq!(third_party_notice(&settings("[jobs]\nthird_party = false\n")), None);
    assert_eq!(third_party_notice(&settings("")), None);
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
