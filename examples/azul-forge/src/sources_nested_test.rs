use super::*;

fn key(owner: &str, repo: &str) -> SourceKey {
    SourceKey {
        host: String::from("gitlab.example"),
        owner: owner.to_string(),
        repo: repo.to_string(),
    }
}

#[test]
fn a_group_inside_a_group_is_one_component() {
    assert_eq!(
        key("group/sub", "x").ref_name().unwrap(),
        "refs/azlin/sources/gitlab.example/group+sub/x"
    );
    assert_eq!(
        key("a/b/c", "x").ref_name().unwrap(),
        "refs/azlin/sources/gitlab.example/a+b+c/x"
    );
}

#[test]
fn a_project_and_a_group_of_one_name_do_not_meet_in_a_folder() {
    // `group/sub` as a project and `group/sub` as a group hold different projects: as refs they
    // may not be a file and a folder of one name.
    let project = key("group", "sub").ref_name().unwrap();
    let nested = key("group/sub", "x").ref_name().unwrap();
    assert!(
        !nested.starts_with(&format!("{project}/")),
        "{project} {nested}"
    );
}

#[test]
fn a_nested_owner_with_a_bad_segment_or_too_many_is_refused() {
    for owner in [
        "group//sub",
        "/group",
        "group/",
        "group/..",
        "group/a b",
        "group/.x",
    ] {
        assert!(
            matches!(key(owner, "x").ref_name(), Err(StoreError::Limit(_))),
            "{owner:?}"
        );
    }
    let deep = vec!["g"; MAX_PATH_SEGMENTS + 1].join("/");
    assert!(matches!(
        key(&deep, "x").ref_name(),
        Err(StoreError::Limit(_))
    ));
    let deepest_ok = vec!["g"; MAX_PATH_SEGMENTS].join("/");
    assert!(key(&deepest_ok, "x").ref_name().is_ok());
}
