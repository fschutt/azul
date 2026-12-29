use azci::workflows_view::Holds;

use super::*;

/// Nothing was allowed before.
fn first(repository: &str, main: &str, commit: &str, text: Option<&str>) -> Result<Proposal, String> {
    Proposal::first(repository, Holds::Network, main, commit, text)
}

fn shop() -> Repository {
    Repository::read("https://github.com/acme/shop").unwrap()
}

#[test]
fn what_the_server_says_is_the_key_or_the_repository() {
    assert_eq!(fetched(&shop(), "AZ-KEY=ssh-ed25519 AAAA azci\n", first).unwrap(), Fetched::NeedsKey("ssh-ed25519 AAAA azci".to_string()));
    let commit = "4f1c2b7a9d0e6f3582c1b4a7d9e0f3c6a5b8d7e2";
    let said = format!("AZ-MAIN=main\nAZ-COMMIT={commit}\nAZ-WORKFLOWS=2\nAZ-FILE\n{{\"version\": 1, \"network\": {{\"jobs\": {{\"ci.yml\": {{\"build\": [\"crates.io\"]}}}}}}}}\n");
    let Fetched::Here(found) = fetched(&shop(), &said, first).unwrap() else { panic!("a key") };
    assert_eq!((found.workflows, found.proposal.main.as_str(), found.proposal.commit(), found.proposal.new.len()), (2, "main", commit, 1));
    for wrong in ["", "AZ-MAIN=main\nAZ-WORKFLOWS=1\n", "AZ-COMMIT=none\n"] {
        assert!(fetched(&shop(), wrong, first).is_err(), "{wrong}");
    }
}

#[test]
fn native_jobs_are_asked_for_only_with_their_line() {
    assert!(!start_script(&shop(), false).contains("--native"));
    assert_eq!(start_script(&shop(), true).matches(" --native").count(), 2);
}
