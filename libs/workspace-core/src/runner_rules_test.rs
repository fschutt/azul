use super::*;

fn some(names: &[&str]) -> Option<BTreeSet<String>> {
    Some(names.iter().map(ToString::to_string).collect())
}

#[test]
fn the_defaults_count_as_nothing_and_each_setting_once() {
    let d = Rules::default();
    assert_eq!(d.changed(), 0);
    assert!(d.builds && d.tests && d.heavy.is_none() && !d.compute && d.names.is_none() && d.senders.is_none());
    for one in [
        Rules { builds: false, ..d.clone() },
        Rules { tests: false, ..d.clone() },
        Rules { heavy: Some(true), ..d.clone() },
        Rules { compute: true, ..d.clone() },
        Rules { compute: true, compute_idle: false, ..d.clone() },
        Rules { native: true, ..d.clone() },
        Rules { names: some(&[]), ..d.clone() },
        Rules { senders: some(&["a"]), ..d.clone() },
    ] {
        assert_eq!(one.changed(), 1, "{one:?}");
    }
    let all = Rules { builds: false, tests: false, heavy: Some(false), compute: true, compute_idle: false, native: true, names: some(&["A"]), senders: some(&[]) };
    assert_eq!(all.changed(), 7);
}

#[test]
fn a_secret_is_found_at_the_runners_whose_settings_name_it() {
    let runner = |id: &str, names| Runner {
        id: id.to_string(),
        name: id.to_uppercase(),
        this: false,
        keeper: false,
        agent: false,
        rules: Rules { names, ..Rules::default() },
        follows: Follows::Silent,
        heavy: Heavy::NotSaid,
        compute: Hardware::NotSaid,
        native: Native::NotSaid,
    };
    let list = RunnerList { version: 3, may_sign: true, list: vec![runner("a", some(&["NPM_TOKEN"])), runner("b", None), runner("c", some(&["npm_token"]))] };
    assert_eq!(list.naming("NPM_TOKEN"), vec!["A".to_string()], "azci compares the exact name");
    assert!(list.get("b").is_some() && list.get("B").is_none());
}
