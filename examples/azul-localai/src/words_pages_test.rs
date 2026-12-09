//! The sources of the pages that draw this crate's model name every key they speak; each is a key of the crate.

use crate::words::keys;

static PAGES: [(&str, &str); 1] = [("azul-appkit ai_page.rs", include_str!("../../azul-appkit/src/ai_page.rs"))];

#[test]
fn every_key_a_page_names_is_a_key_of_the_crate() {
    let all = keys();
    for (file, source) in PAGES {
        let mut rest = source;
        while let Some(at) = rest.find("\"ai-") {
            let tail = &rest[at + 1..];
            let end = tail.find('"').unwrap_or(tail.len());
            let key = &tail[..end];
            if key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
                assert!(all.iter().any(|k| *k == key), "{file} names {key}, which words::keys() lacks");
            }
            rest = &tail[end..];
        }
    }
}
