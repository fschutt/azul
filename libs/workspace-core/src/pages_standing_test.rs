use super::*;

#[test]
fn a_publisher_stands_where_its_next_version_goes_live_by_itself() {
    let key = "ab".repeat(32);
    let site = |approval: Option<&str>, follows: bool| StandingSite { approval: approval.map(|rule| format!("{key} {} {rule}", "cd".repeat(32))), publisher: Some(key.clone()), follows, ..StandingSite::default() };
    assert_eq!(site(Some("later"), false).stands(), Some(key.as_str()));
    assert_eq!(site(Some("single"), true).stands(), None, "a link brings nothing that is not approved");
    assert_eq!(site(None, true).stands(), Some(key.as_str()));
    assert_eq!(site(None, false).stands(), None);
    assert_eq!(StandingSite { approval: Some("damaged".to_string()), follows: true, publisher: Some(key.clone()), ..StandingSite::default() }.stands(), None, "a damaged one takes nothing");
    // nobody knows whose the next version is
    let unsaid = StandingSite { follows: true, ..StandingSite::default() };
    assert!(unsaid.is_unsaid() && unsaid.stands().is_none() && !site(None, true).is_unsaid() && !site(Some("single"), true).is_unsaid());
    // what may be signed again without a person
    assert!(site(Some("later"), false).allows(&key) && site(None, false).allows(&key));
    assert!(!site(Some("single"), false).allows(&key) && !site(Some("later"), false).allows(&"ef".repeat(32)));
    let plan = AskAgainPlan { network: "main".to_string(), host: "shop.example.org".to_string(), publisher: key.clone() };
    assert_eq!(plan.command(), format!("azproxy site ask-again shop.example.org {key} --network main"));
    assert_eq!(plan.args()[..3], ["site", "ask-again", "shop.example.org"]);
}
