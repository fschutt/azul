use super::*;
use crate::{sitefile, sitekeys, sitemeta::SiteMeta};

fn site(access: &str) -> Result<SiteMeta> {
    let text = format!("{{ \"format\": 3, \"site\": {{ \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"static\" }}, \"package\": {{ \"root\": \"dist\" }}{access} }}");
    sitefile::parse(&text, "0.3.2").map(|site| site.meta)
}

#[test]
fn the_file_takes_the_words_of_the_command_and_not_the_one_that_closes_nothing() {
    let signing: Vec<&str> = MODES.iter().filter(|(mode, _)| *mode != Mode::Anonymous).map(|(_, word)| *word).collect();
    assert_eq!(signing, SIGN_IN_WORDS);
    for (mode, word) in MODES {
        assert_eq!((mode.word(), Mode::from_word(word)), (word, Some(mode)));
        let read = site(&format!(", \"access\": {{ \"mode\": \"{word}\" }}"));
        assert_eq!(read.ok().and_then(|meta| meta.access).map(|access| access.mode), (mode != Mode::Anonymous).then_some(mode), "{word}");
    }
    assert!(site(", \"access\": { \"mode\": \"everybody\" }").is_err());
    assert!(site(", \"access\": { \"require\": [\"/a/*\"] }").is_err(), "paths without a mode: nobody knows how a visitor gets in");
}

#[test]
fn a_mode_without_a_path_is_for_the_whole_site() {
    for text in ["{ \"mode\": \"passkeys\" }", "{ \"mode\": \"passkeys\", \"require\": [] }"] {
        assert_eq!(site(&format!(", \"access\": {text}")).unwrap().access, Some(Access { mode: Mode::Passkeys, require: vec!["/*".to_string()] }), "{text}");
    }
    let some = site(", \"access\": { \"mode\": \"team\", \"require\": [\"/kasse/*\", \"/report.php\"] }").unwrap();
    assert_eq!(some.access, Some(Access { mode: Mode::Team, require: vec!["/kasse/*".to_string(), "/report.php".to_string()] }));
    assert_eq!(some.min_azproxy.as_deref(), Some("0.3.2"), "an older proxy would not close them");
    assert_eq!(site("").unwrap().access, None);
    assert!(site(", \"access\": { \"mode\": \"team\", \"require\": [\"kasse\"] }").is_err());
    for (pattern, closes) in [("/_azl/sql", true), ("/_azl/*", true), ("/*", true), ("/_azl/fn/*", false), ("/_AZL/azl.js", false)] {
        assert_eq!(site(&format!(", \"access\": {{ \"mode\": \"team\", \"require\": [\"{pattern}\"] }}")).is_ok(), closes, "{pattern}");
    }
}

#[test]
fn the_help_of_an_editor_has_the_same_words() {
    let key = sitekeys::ROOT.iter().find(|key| key.name == "access").and_then(|key| key.shape.table()).and_then(|keys| keys.iter().find(|key| key.name == "mode")).unwrap();
    assert!(matches!(key.shape, sitekeys::Shape::Word(words) if words == SIGN_IN_WORDS));
}
