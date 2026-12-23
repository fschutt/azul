use super::*;
use crate::templates::{find, next_lines};

#[test]
fn a_site_gets_what_its_language_and_its_database_need() {
    let what = |language: &str, small: bool| of("wordpress", language, small).unwrap().iter().map(|part| part.into).collect::<Vec<_>>();
    assert_eq!(what("en_US", true), ["app", "app/wp-content/plugins"]);
    assert_eq!(what("de_DE_formal", true), ["app", "app/wp-content/plugins", "app/wp-content/languages"]);
    assert_eq!(what("de_DE_formal", false), ["app", "app/wp-content/languages"]);
    assert!(of("static", "en_US", true).is_none());
}

#[test]
fn code_has_a_checksum_and_a_language_brings_no_code() {
    for part in &WORDPRESS {
        match part.sha256 {
            Some(sum) => assert!(sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()), "{}", part.what),
            None => assert!(!part.only.is_empty() && part.only.iter().all(|end| !end.contains("php")), "{}", part.what),
        }
        assert!(part.url.starts_with("https://downloads.wordpress.org/"));
    }
}

#[test]
fn the_steps_that_the_template_names_are_the_same_downloads() {
    let steps = next_lines(find("wordpress").unwrap(), "blog", false, false).join("\n");
    for part in WORDPRESS.iter().filter(|part| part.sha256.is_some()) {
        assert!(steps.contains(part.url) && steps.contains(part.sha256.unwrap()), "{}", part.url);
    }
    let rest = next_lines(find("wordpress").unwrap(), "blog", true, true);
    assert_eq!(rest.len(), 1, "{rest:?}");
    assert!(rest[0].contains("azproxy deploy blog --setup blog/setup.json --generate-password"));
}

#[test]
fn a_language_is_a_word_that_goes_into_an_address() {
    for good in ["en_US", "de_DE_formal", "fr_FR", "ckb", "pt_PT_ao90"] {
        assert!(valid_language(good), "{good}");
    }
    for bad in ["", "d", "DE", "de-DE", "de_DE/..", "de_D%", "de__DE", "de_DE_a_b"] {
        assert!(!valid_language(bad), "{bad}");
    }
}
