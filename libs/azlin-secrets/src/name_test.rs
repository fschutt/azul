use super::*;

#[test]
fn names_work_as_variables_and_never_look_like_values() {
    for good in ["TOKEN", "_x", "Deploy_Key_2", "A"] {
        assert_eq!(check_name(good), Ok(()), "{good}");
    }
    let long = "A".repeat(81);
    for bad in [
        "",
        "2FA",
        "Pages deploy key",
        "A-B",
        "a=b",
        "ghp_abcdefgh",
        "AKIAABCDEFGHIJKL",
        "aB3aB3aB3aB3aB3aB3aB3aB3",
        long.as_str(),
    ] {
        assert_eq!(check_name(bad), Err(SecretsError::BadName), "{bad}");
    }
}

#[test]
fn a_job_looks_in_the_narrowest_scope_first() {
    let job = JobScope {
        runner: "local".into(),
        environment: Some("prod".into()),
        repository: Some("me/app".into()),
    };
    assert_eq!(
        job.scopes(),
        [
            Scope::Runner("local".into()),
            Scope::Env("prod".into()),
            Scope::Repo("me/app".into()),
            Scope::Org,
        ]
    );
    assert_eq!(JobScope::default().scopes(), [Scope::Org]);
}

#[test]
fn targets() {
    let caps = Caps::default();
    assert_eq!(Scope::Repo("owner/name".into()).check(&caps), Ok(()));
    assert_eq!(Scope::Env("prod.eu-1".into()).check(&caps), Ok(()));
    for bad in [
        Scope::Env("a/b".into()),
        Scope::Repo("..".into()),
        Scope::Repo("/x".into()),
        Scope::Runner(String::new()),
        Scope::Env("-x".into()),
        Scope::Env("a b".into()),
        Scope::Env("a".repeat(101)),
    ] {
        assert_eq!(bad.check(&caps), Err(SecretsError::BadName), "{bad:?}");
    }
}
