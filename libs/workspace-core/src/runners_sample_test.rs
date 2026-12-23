use super::*;

#[test]
fn the_sample_has_three_runners_and_four_secret_names_and_no_value() {
    let ws = sample_with_runners();
    assert_eq!(ws.runner_servers().len(), 3);
    assert_eq!(ws.runners.secrets.len(), 4);
    assert!(ws.runners.secrets.iter().all(|s| !crate::runners::looks_like_value(&s.name)));
}

#[test]
fn the_sample_survives_a_save_and_a_load() {
    let ws = sample_with_runners();
    let text = serde_json::to_string(&ws).expect("the file");
    let back: Workspace = serde_json::from_str(&text).expect("the file read");
    assert_eq!(back.runners, ws.runners);
}

#[test]
fn the_saved_text_of_the_sample_has_no_word_that_stands_for_a_secret() {
    let text = serde_json::to_string(&sample_with_runners()).expect("the file");
    assert!(!text.contains("secret") && !text.contains("password"), "the same check as the tests of the other models");
}
