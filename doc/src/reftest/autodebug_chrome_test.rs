//! Which page of a Chrome that we started we speak to.

use super::cdp::page_of;

#[test]
fn the_page_is_taken_and_no_other_target() {
    let targets = serde_json::json!({ "targetInfos": [
        { "targetId": "W", "type": "service_worker" },
        { "targetId": "P", "type": "page" },
        { "targetId": "Q", "type": "page" },
    ]});
    assert_eq!(page_of(&targets).as_deref(), Some("P"));
}

#[test]
fn a_chrome_without_a_page_yet_has_none() {
    assert_eq!(page_of(&serde_json::json!({ "targetInfos": [] })), None);
    assert_eq!(page_of(&serde_json::json!({})), None);
}
