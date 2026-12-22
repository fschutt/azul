use super::*;

const NOW: u64 = 1_797_944_700;

fn entry(at: u64, what: &str, name: &str) -> Entry {
    Entry { seq: at, at: NOW + at, who: "login ada".to_string(), what: what.to_string(), site: "a.example".to_string(), name: name.to_string(), more: String::new(), hash: String::new() }
}

fn log(server: &str, entries: Vec<Entry>) -> Log {
    Log { server: server.to_string(), broken: None, entries }
}

#[test]
fn the_same_change_on_two_servers_is_one_row_and_a_later_one_is_another() {
    let logs = [log("web1", vec![entry(9_000, what::SECRET, "KEY"), entry(10, what::SECRET, "KEY"), entry(5, what::SECRET, "OTHER")]), log("web2", vec![entry(12, what::SECRET, "KEY")])];
    let rows = rows(&logs);
    assert_eq!(rows.iter().map(|row| (row.at - NOW, row.servers.join(" "), row.text.args[0].1.clone())).collect::<Vec<_>>(), [
        (9_000, "web1".to_string(), "KEY".to_string()),
        (10, "web1 web2".to_string(), "KEY".to_string()),
        (5, "web1".to_string(), "OTHER".to_string()),
    ]);
}

#[test]
fn twice_on_one_server_is_two_rows() {
    let logs = [log("web1", vec![entry(20, what::STATEMENT_ON, "s"), entry(10, what::STATEMENT_ON, "s")])];
    assert_eq!(rows(&logs).len(), 2);
}

#[test]
fn a_change_this_program_does_not_know_is_shown_as_it_is() {
    let said = text(&Entry { more: "x=1; signed".to_string(), ..entry(1, "teleport", "moon") });
    assert_eq!((said.key.as_str(), said.args[0].1.as_str()), ("azworkspace-changes-other", "teleport moon x=1"));
    assert_eq!(who("control key 00ff").args[0].1, "00ff");
    assert_eq!(who("azproxy").key, "azworkspace-changes-who-itself");
    assert_eq!(who("somebody").args[0].1, "somebody");
}

#[test]
fn every_change_has_words_in_both_languages() {
    let seen = sample(NOW, None);
    for language in ["../resources/en.ftl", "../resources/de.ftl"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(language);
        let words = std::fs::read_to_string(path).unwrap();
        for row in rows(&seen.logs) {
            for key in [&row.text.key, &row.who.key] {
                assert!(words.contains(&format!("\n{key} =")), "{language}: {key}");
            }
        }
    }
}

/// The second line of a name is never shown, and a word list with one is reported as broken.
#[test]
fn no_message_is_there_twice() {
    for (language, text) in [("en", include_str!("../resources/en.ftl")), ("de", include_str!("../resources/de.ftl"))] {
        let mut seen = std::collections::BTreeSet::new();
        let names = text.lines().filter(|line| line.starts_with(|c: char| c.is_ascii_alphabetic())).filter_map(|line| line.split_once(" =").map(|(name, _)| name));
        let twice: Vec<&str> = names.filter(|name| !seen.insert(*name)).collect();
        assert!(twice.is_empty(), "{language}: {twice:?}");
    }
}

#[test]
fn a_site_and_everything_are_two_questions() {
    let mut st = ChangesUi::default();
    let scope = st.scope(&["main".to_string()], "a.example");
    assert!(st.is_due(&scope, NOW));
    st.ask(&scope, NOW);
    assert!(!st.is_due(&scope, NOW + 30));
    st.take(scope.clone(), Ok(sample(NOW, Some("a.example"))));
    st.more();
    st.choose(true);
    assert_eq!(st.rows, PAGE);
    let all = st.scope(&["main".to_string()], "a.example");
    assert!(st.is_due(&all, NOW) && st.shown(&all).is_none() && st.shown(&scope).is_some());
    st.take(scope.clone(), Err(Words::new("azworkspace-pages-backend-unreachable")));
    assert!(st.shown(&scope).is_some() && st.problem.contains_key(&scope), "a failure leaves the last answer");
    assert!(st.export(&all).is_none());
    let file = st.export(&scope).unwrap();
    assert_eq!(file.file, "a.example-changes.csv");
    assert!(file.text.starts_with("at_utc,server,site,what,"));
}
