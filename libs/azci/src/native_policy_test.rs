use super::*;
use crate::lock_cases::{Held, CASES, LANES};

fn owners(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn a_repository_of_an_owner_runs_native_steps() {
    assert_eq!(check(Some("octocat/hello"), &owners(&["octocat"]), Lane::LinuxListed), Ok(()));
    assert_eq!(check(Some("OctoCat/hello"), &owners(&["octocat"]), Lane::LinuxListed), Ok(()));
    assert_eq!(check(Some("lab/tool"), &owners(&["octocat", "lab"]), Lane::LinuxListed), Ok(()));
}

#[test]
fn a_foreign_or_unknown_repository_gets_the_one_line() {
    let line = check(Some("mallory/fork"), &owners(&["octocat"]), Lane::LinuxListed).unwrap_err();
    assert_eq!(
        line,
        "native steps run for the repositories of the owners of this node (octocat); mallory/fork runs in the WASM lane until a locked lane exists. Owners are set in ci.toml [native] owners."
    );
    let line = check(None, &owners(&["octocat"]), Lane::LinuxListed).unwrap_err();
    assert!(line.contains("a job of an unknown repository"), "{line}");
    let line = check(Some("octocat-evil/x"), &owners(&["octocat"]), Lane::LinuxListed).unwrap_err();
    assert!(line.contains("octocat-evil/x runs in the WASM lane"), "{line}");
    let line = check(Some("octocat/hello"), &[], Lane::LinuxListed).unwrap_err();
    assert!(line.contains("none are set"), "{line}");
}

#[test]
fn a_native_job_of_a_third_party_starts_only_in_a_lane_whose_box_holds_every_case() {
    for lane in LANES {
        assert_eq!(may_start_natively(JobOwner::Own, lane), Ok(()));
        // a lane takes jobs of other people only when it has an answer for each case
        let open = CASES.into_iter().find(|case| matches!(lane.held(*case), Held::NotHeld { .. }));
        match (may_start_natively(JobOwner::ThirdParty, lane), open) {
            (Ok(()), None) => {}
            (Err(line), Some(case)) => assert!(line.starts_with("AzCI: native jobs of a third party are refused, because they could ") && line.contains(case.words()) && line.ends_with("WASM jobs run as before") && !line.contains('\n'), "{line}"),
            (result, open) => panic!("{lane:?}: {result:?}, open: {open:?}"),
        }
    }
    assert_eq!(may_start_natively(JobOwner::ThirdParty, Lane::LinuxBox), Ok(()));
    assert!(may_start_natively(JobOwner::ThirdParty, Lane::LinuxListed).unwrap_err().contains("read keys and files of the person"));
    // the option says the same reason, and names itself
    let option = third_party_option_line("ci.toml");
    assert!(option.contains("[jobs] third_party = true has no effect") && option.ends_with(&takes_others(lane_without_a_box()).unwrap_err()) && !option.contains('\n'), "{option}");
}

#[test]
fn a_locked_lane_admits_any_repository() {
    assert_eq!(check(Some("mallory/fork"), &owners(&["octocat"]), Lane::LinuxBox), Ok(()));
    assert_eq!(check(None, &[], Lane::LinuxBox), Ok(()));
}

#[test]
fn the_owner_list_of_ci_toml_is_read_with_a_cap_and_a_diagnostic() {
    let (list, told) = owners_in("[native]\nowners = [\"Octocat\", \"lab\"]\n");
    assert_eq!(list, Some(owners(&["octocat", "lab"])));
    assert!(told.is_empty());
    let (list, told) = owners_in("[native]\nowners = [\"ok\", \"bad name\", \"-x\", 5]\n");
    assert_eq!(list, Some(owners(&["ok"])));
    assert_eq!(told.len(), 3, "{told:?}");
    let many: Vec<String> = (0..20).map(|n| format!("\"user{n}\"")).collect();
    let (list, told) = owners_in(&format!("[native]\nowners = [{}]\n", many.join(", ")));
    assert_eq!(list.unwrap().len(), MOST_OWNERS);
    assert_eq!(told.len(), 4, "{told:?}");
    assert_eq!(owners_in("[sched]\non = true\n").0, None);
    assert_eq!(owners_in("[native]\n").0, None);
    assert!(owners_in("= nonsense").1[0].contains("no TOML"));
}

#[test]
fn a_node_takes_the_list_of_ci_toml_else_the_login_of_its_user() {
    let root = crate::scratch::Scratch::new(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-native-policy-{}", std::process::id())));
    std::fs::create_dir_all(&*root).unwrap();
    let login = || Some("Octocat".to_string());
    let nobody = || None;
    assert_eq!(owners_of(&root, &login), owners(&["octocat"]));
    assert!(owners_of(&root, &nobody).is_empty());
    std::fs::write(root.join("ci.toml"), "[native]\nowners = [\"lab\"]\n").unwrap();
    assert_eq!(owners_of(&root, &login), owners(&["lab"]));
    std::fs::write(root.join("ci.toml"), "[sched]\non = false\n").unwrap();
    assert_eq!(owners_of(&root, &login), owners(&["octocat"]));
    // a list that cannot be read is not the login
    std::fs::write(root.join("ci.toml"), b"[native]\nowners = [\"lab\"] # \xfc\n").unwrap();
    assert!(owners_of(&root, &login).is_empty());
}

#[test]
fn the_repository_of_a_job_is_the_one_its_checkout_names_and_a_file_of_the_node_holds_it() {
    let root = crate::scratch::Scratch::new(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-native-repo-{}", std::process::id())));
    let work = root.join("checkout");
    std::fs::create_dir_all(&work).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&work).args(args).status().unwrap().success());
    git(&["init", "-q"]);
    assert_eq!(repo_of_remote(&work), None);
    git(&["remote", "add", "origin", "https://github.com/octocat/hello.git"]);
    assert_eq!(repo_of_remote(&work).as_deref(), Some("octocat/hello"));
    std::fs::write(root.join(REPO_FILE), "octocat/hello\n").unwrap();
    assert_eq!(repo_of_job(&root).as_deref(), Some("octocat/hello"));
    std::fs::write(root.join(REPO_FILE), "  \n").unwrap();
    assert_eq!(repo_of_job(&root), None);
    assert_eq!(repo_of_job(&work), None);
}
