use super::*;

fn at(full: &str) -> RunRef {
    RunRef::parse(full).unwrap()
}

#[test]
fn only_a_commit_of_the_main_branch_stands_as_main() {
    let main = at("refs/heads/main");
    // whatever the run calls itself: the commits say what it is
    let others = [Stands::Named("main".to_string()), Stands::Side(vec!["main".to_string()]), Stands::Pull, Stands::Files, Stands::Shut(crate::approval::Shut::NoRecord), Stands::NotKnown(crate::branches::Unseen::NoAddress)];
    for stands in &others {
        assert!(!KeptFor::of(stands, Some(&main), Some("c")).is_main(), "{stands:?}");
    }
    assert!(KeptFor::of(&Stands::Main, None, None).is_main());
    assert!(!KeptFor::Unsaid.or_side(Some("refs/heads/main")).is_main());
}

#[test]
fn no_ref_gets_the_folder_of_another_one() {
    let side = KeptFor::Side("refs/heads/a".to_string());
    let pull = KeptFor::Pull("refs/heads/a".to_string());
    let all = [KeptFor::Main, KeptFor::Unsaid, side, pull, KeptFor::Side("refs/heads/b".to_string()), KeptFor::Side("main".to_string()), KeptFor::Side("../main".to_string())];
    let folders: std::collections::BTreeSet<PathBuf> = all.iter().map(KeptFor::folder).collect();
    assert_eq!(folders.len(), all.len());
    assert!(folders.iter().all(|folder| folder.components().count() == 1), "{folders:?}");
    // two pull requests are two strangers
    assert_ne!(KeptFor::of(&Stands::Pull, Some(&at("refs/pull/7/merge")), None).folder(), KeptFor::of(&Stands::Pull, Some(&at("refs/pull/8/merge")), None).folder());
    assert_eq!(KeptFor::Unsaid.or_side(Some("refs/pull/7/merge")), KeptFor::Pull("refs/pull/7/merge".to_string()));
    assert_eq!(KeptFor::Main.or_side(Some("refs/pull/7/merge")), KeptFor::Main, "what the run worked out stays");
}
