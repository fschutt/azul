use super::*;
use crate::{
    relay::{backend::BackendKind, store},
    sqlgate::settings::private,
};

pub static WORDPRESS: &str = include_str!("../../fixtures/reads/wordpress.json");

pub fn words() -> BTreeMap<String, String> {
    [("prefix", "wp_"), ("theme", "ipsum"), ("patterns", "5985820ea76d9f493353520450017597")].map(|(name, word)| (name.to_string(), word.to_string())).into()
}

fn of(text: &str) -> Result<Vec<Entry>, String> {
    entries(text, &words(), Dialect::default(), &[7; 32])
}

#[test]
fn the_reads_of_an_app_are_statements_of_the_one_list_and_are_kept_as_they_are() {
    let all = of(WORDPRESS).unwrap();
    assert!(all.iter().all(|entry| entry.kind == Kind::Read && entry.gives.is_some()));
    let (manifest, text) = store::halves_of(&all, BackendKind::MySql);
    assert_eq!(store::parse_entries(&manifest, &text, Some(BackendKind::MySql)).unwrap(), all);
    assert!(!manifest.contains("option_name") && !manifest.contains("payment"), "what goes into the package says nothing of the rules");

    let settings = all.iter().find(|entry| entry.name == "settings").unwrap();
    assert!(private(&settings.template).is_some(), "without its rules no visitor may run it");
    // The rules taken out of the file on the server: the statement does not run.
    let without: String = text.lines().filter(|line| !line.starts_with("gives = ")).map(|line| format!("{line}\n")).collect();
    let sorted = store::sort_entries(&manifest, &without, Some(BackendKind::MySql)).unwrap();
    assert!(sorted.0.iter().all(|entry| entry.name != "settings" && entry.name != "setting"), "{:?}", sorted.1);
}

#[test]
fn a_file_that_would_let_out_more_is_refused_whole() {
    let small = r#"{ "format": "azproxy-reads-1", "tables": { "posts": { "columns": ["id"] } }, "statements": [ { "name": "a", "sql": "SELECT id FROM posts WHERE id = ?" } ] }"#;
    assert_eq!(of(small).unwrap().len(), 1);
    for (from, to, why) in [
        ("SELECT id FROM posts WHERE id = ?", "SELECT id FROM users", "a table without a rule"),
        ("SELECT id FROM posts WHERE id = ?", "SELECT id FROM posts WHERE user_pass = ?", "a password"),
        ("SELECT id FROM posts WHERE id = ?", "DELETE FROM posts WHERE id = ?", "a write"),
        ("SELECT id FROM posts WHERE id = ?", "SELECT id FROM posts FOR UPDATE", "a lock"),
        ("SELECT id FROM posts WHERE id = ?", "SELECT SLEEP(9) FROM posts", "a function that no visitor may run"),
        ("\"name\": \"a\"", "\"name\": \"a\", \"free\": true", "a word that nobody knows"),
        ("\"name\": \"a\"", "\"name\": \"a\", \"values\": { \"2\": [1] }", "a value that is not there"),
        ("\"name\": \"a\"", "\"name\": \"a\", \"values\": { \"1\": [] }", "a value that can be nothing"),
        ("posts", "{shop}posts", "a word that the site has not given"),
        ("azproxy-reads-1", "azproxy-reads-2", "another format"),
    ] {
        assert!(of(&small.replace(from, to)).is_err(), "{why}");
    }
    let bad = BTreeMap::from([("prefix".to_string(), "x\" ".to_string())]);
    assert!(entries(small, &bad, Dialect::default(), &[7; 32]).is_err());
}

#[test]
fn a_database_can_prepare_what_a_read_runs() {
    for entry in of(WORDPRESS).unwrap() {
        let gives = entry.gives.as_ref().unwrap();
        let runs = entry.runs();
        assert_eq!(runs.len(), 1 + gives.held().len() + usize::from(gives.pages().is_some()), "{}", entry.name);
        assert!(runs.iter().all(|sql| !sql.contains("?+") && sql.contains("(SELECT ")), "{}: {runs:?}", entry.name);
    }
}
