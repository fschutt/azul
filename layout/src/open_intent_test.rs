//! What an intent asks of the app: which items are files, links, texts, and what the sender wants done.

use azul_core::open_files::{OpenAction, MAX_ITEMS as MAX_ITEMS_PER_REQUEST};

use super::*;

fn intent(action: &str) -> IntentInfo {
    IntentInfo {
        action: action.to_string(),
        ..IntentInfo::default()
    }
}

fn own() -> OwnPackage {
    OwnPackage::new("io.azlin.clock").expect("a name")
}

const VIEW: &str = "android.intent.action.VIEW";
const SEND: &str = "android.intent.action.SEND";
const SEND_MULTIPLE: &str = "android.intent.action.SEND_MULTIPLE";

#[test]
fn a_launch_from_the_launcher_asks_nothing() {
    for action in ["android.intent.action.MAIN", "", "android.intent.action.PICK", "com.example.CUSTOM"] {
        assert_eq!(classify(&intent(action), &own()), None, "{action:?}");
    }
    // not even with data: only the actions the manifest filters declare are requests
    let mut weird = intent("android.intent.action.MAIN");
    weird.data = Some("content://x/y".to_string());
    assert_eq!(classify(&weird, &own()), None);
}

#[test]
fn a_view_of_a_content_uri_is_a_file_to_view() {
    let mut info = intent(VIEW);
    info.data = Some("content://com.android.providers.downloads.documents/document/msf%3A42".to_string());
    info.mime = "text/markdown".to_string();
    let plan = classify(&info, &own()).unwrap();
    assert_eq!(plan.action, OpenAction::View);
    assert_eq!(plan.files, ["content://com.android.providers.downloads.documents/document/msf%3A42"]);
    assert!(plan.links.is_empty() && plan.texts.is_empty());
    assert!(!plan.write && !plan.persistable);
}

#[test]
fn an_edit_with_a_write_grant_is_writable() {
    let mut info = intent("android.intent.action.EDIT");
    info.data = Some("content://x/doc".to_string());
    info.flags = FLAG_GRANT_READ_URI_PERMISSION | FLAG_GRANT_WRITE_URI_PERMISSION | FLAG_GRANT_PERSISTABLE_URI_PERMISSION;
    let plan = classify(&info, &own()).unwrap();
    assert_eq!(plan.action, OpenAction::Edit);
    assert!(plan.write && plan.persistable);
}

#[test]
fn a_view_of_a_link_is_a_link_and_not_a_file() {
    for link in ["mailto:someone@example.org?subject=hi", "geo:48.52,8.67?q=Tuebingen", "https://example.org/a", "azmeet://join/abc"] {
        let mut info = intent(VIEW);
        info.data = Some(link.to_string());
        let plan = classify(&info, &own()).unwrap();
        assert_eq!(plan.links, [link]);
        assert!(plan.files.is_empty(), "{link}");
    }
}

#[test]
fn a_sendto_mailto_is_a_link() {
    let mut info = intent("android.intent.action.SENDTO");
    info.data = Some("mailto:a@b.c".to_string());
    let plan = classify(&info, &own()).unwrap();
    assert_eq!(plan.action, OpenAction::View);
    assert_eq!(plan.links, ["mailto:a@b.c"]);
}

#[test]
fn a_send_of_one_stream_is_a_shared_file() {
    let mut info = intent(SEND);
    info.mime = "image/png".to_string();
    info.streams = vec!["content://media/external/images/media/7".to_string()];
    let plan = classify(&info, &own()).unwrap();
    assert_eq!(plan.action, OpenAction::Send);
    assert_eq!(plan.files, ["content://media/external/images/media/7"]);
}

#[test]
fn a_send_multiple_keeps_the_order_and_drops_repeats_the_clip_data_adds() {
    let mut info = intent(SEND_MULTIPLE);
    info.streams = vec!["content://x/a".to_string(), "content://x/b".to_string(), "content://x/c".to_string()];
    // the framework copies the streams into the clip: the same URIs again, plus one more
    info.clip_uris = vec!["content://x/a".to_string(), "content://x/b".to_string(), "content://x/d".to_string()];
    let plan = classify(&info, &own()).unwrap();
    assert_eq!(plan.files, ["content://x/a", "content://x/b", "content://x/c", "content://x/d"]);
}

#[test]
fn a_shared_text_is_a_text_and_rides_with_its_files() {
    let mut info = intent(SEND);
    info.text = Some("  look at this \n".to_string());
    let plan = classify(&info, &own()).unwrap();
    assert_eq!(plan.texts, ["look at this"]);
    assert!(plan.files.is_empty());

    info.streams = vec!["content://x/photo".to_string()];
    let both = classify(&info, &own()).unwrap();
    assert_eq!((both.files.len(), both.texts.len()), (1, 1));
}

#[test]
fn a_view_never_makes_a_text_of_a_stray_extra() {
    let mut info = intent(VIEW);
    info.data = Some("content://x/y".to_string());
    info.text = Some("not shared".to_string());
    assert!(classify(&info, &own()).unwrap().texts.is_empty());
}

#[test]
fn an_intent_with_nothing_in_it_asks_nothing() {
    assert_eq!(classify(&intent(VIEW), &own()), None);
    assert_eq!(classify(&intent(SEND), &own()), None);
    let mut blank = intent(SEND);
    blank.text = Some("   ".to_string());
    blank.streams = vec![String::new(), "  ".to_string()];
    assert_eq!(classify(&blank, &own()), None);
    // a data string that is no URI at all
    let mut junk = intent(VIEW);
    junk.data = Some("just words".to_string());
    assert_eq!(classify(&junk, &own()), None);
}

#[test]
fn a_stream_that_is_a_link_is_not_copied_as_a_file() {
    let mut info = intent(SEND);
    info.streams = vec!["geo:1,2".to_string(), "content://x/f".to_string()];
    let plan = classify(&info, &own()).unwrap();
    assert_eq!(plan.files, ["content://x/f"]);
    assert_eq!(plan.links, ["geo:1,2"]);
}

#[test]
fn a_flood_of_items_is_cut_at_the_limit_files_last() {
    let mut info = intent(SEND_MULTIPLE);
    info.streams = (0..(MAX_ITEMS_PER_REQUEST + 10)).map(|i| format!("content://x/{i}")).collect();
    info.text = Some("t".to_string());
    let plan = classify(&info, &own()).unwrap();
    assert_eq!(plan.files.len() + plan.links.len() + plan.texts.len(), MAX_ITEMS_PER_REQUEST);
    assert_eq!(plan.truncated, 11);
    assert!(plan.texts.is_empty(), "the text goes first when something has to");
    assert_eq!(plan.files.first().map(String::as_str), Some("content://x/0"));
}

#[test]
fn the_scheme_of_a_string() {
    assert_eq!(scheme_of("content://a/b").as_deref(), Some("content"));
    assert_eq!(scheme_of("MAILTO:a@b").as_deref(), Some("mailto"));
    assert_eq!(scheme_of("az-app+x.y://q").as_deref(), Some("az-app+x.y"));
    for bad in ["", "no scheme", ":x", "1http://a", "http:", "ht tp://a", "/path/only"] {
        assert_eq!(scheme_of(bad), None, "{bad:?}");
    }
}

// ---- the result of a picker ----

fn picked(data: Option<&str>, clip: &[&str], flags: i32) -> IntentInfo {
    IntentInfo {
        data: data.map(str::to_string),
        clip_uris: clip.iter().map(|u| (*u).to_string()).collect(),
        flags,
        ..IntentInfo::default()
    }
}

fn pick(info: &IntentInfo) -> Option<OpenPlan> {
    classify_pick(info, &own())
}

#[test]
fn one_picked_file_is_the_data_of_the_result_and_its_grant_persists_when_the_picker_offers_it() {
    let plan = pick(&picked(
        Some("content://com.android.providers.downloads.documents/document/msf%3A12"),
        &[],
        FLAG_GRANT_READ_URI_PERMISSION | FLAG_GRANT_PERSISTABLE_URI_PERMISSION,
    ))
    .unwrap();
    assert_eq!(plan.files, ["content://com.android.providers.downloads.documents/document/msf%3A12"]);
    assert!(plan.persistable && !plan.write && plan.links.is_empty() && plan.texts.is_empty());
    assert_eq!(plan.truncated, 0);
    let plain = pick(&picked(Some("content://x/document/1"), &[], FLAG_GRANT_READ_URI_PERMISSION)).unwrap();
    assert!(!plain.persistable, "a grant the picker did not offer to persist is not asked for");
}

#[test]
fn several_picked_files_are_the_clip_in_order_without_the_one_the_data_repeats() {
    let plan = pick(&picked(
        Some("content://x/document/1"),
        &["content://x/document/1", "content://x/document/2", " content://x/document/3 ", "content://x/document/2"],
        0,
    ))
    .unwrap();
    assert_eq!(plan.files, ["content://x/document/1", "content://x/document/2", "content://x/document/3"]);
}

#[test]
fn a_result_without_a_file_is_a_cancel_and_a_link_is_not_a_file() {
    assert_eq!(pick(&picked(None, &[], 0)), None);
    assert_eq!(pick(&picked(Some(""), &["  "], 0)), None);
    assert_eq!(pick(&picked(Some("https://example.org/x"), &["mailto:a@b.c"], 0)), None);
    let plan = pick(&picked(Some("https://example.org/x"), &["content://x/document/9"], 0)).unwrap();
    assert_eq!(plan.files, ["content://x/document/9"]);
}

#[test]
fn a_flood_of_picked_files_is_cut_at_the_limit_and_says_how_many() {
    let clip: Vec<String> = (0..MAX_ITEMS_PER_REQUEST + 5).map(|n| format!("content://x/document/{n}")).collect();
    let refs: Vec<&str> = clip.iter().map(String::as_str).collect();
    let plan = pick(&picked(None, &refs, 0)).unwrap();
    assert_eq!(plan.files.len(), MAX_ITEMS_PER_REQUEST);
    assert_eq!(plan.truncated, 5);
    assert_eq!(plan.files[0], "content://x/document/0");
}

// ---- files that only this app may read ----

/// Addresses of our own files, in the forms the system opens, and the reason each one gets.
const OURS: [(&str, RefusedWhy); 9] = [
    ("file:///data/data/io.azlin.clock/files/keys", RefusedWhy::Path),
    ("FILE:///data/user/0/io.azlin.clock/files/keys", RefusedWhy::Path),
    ("file:/data/data/io.azlin.clock/files/keys", RefusedWhy::Path),
    ("content://io.azlin.clock.azul.share/0123/letter.pdf", RefusedWhy::OwnProvider),
    ("content://0@io.azlin.clock.azul.share/0123/letter.pdf", RefusedWhy::OwnProvider),
    ("content://io.azlin%2Eclock.azul.share/0123/letter.pdf", RefusedWhy::OwnProvider),
    ("content://0%40io.azlin.clock.azul.share?x", RefusedWhy::OwnProvider),
    ("content:///0123/letter.pdf", RefusedWhy::NoProvider),
    ("content:io.azlin.clock.azul.share/0123/letter.pdf", RefusedWhy::NoProvider),
];

#[test]
fn another_app_cannot_hand_us_a_file_of_our_own_folder() {
    for (uri, why) in OURS {
        let refused = vec![RefusedFile { uri: uri.to_string(), why }];

        let mut view = intent(VIEW);
        view.data = Some(uri.to_string());
        view.flags = FLAG_GRANT_WRITE_URI_PERMISSION;
        let plan = classify(&view, &own()).expect("the app says that it was refused");
        assert!(plan.files.is_empty(), "{uri} would be copied");
        assert_eq!(plan.refused, refused);

        let mut send = intent(SEND);
        send.streams = vec![format!(" {uri} "), "content://x/photo".to_string()];
        send.clip_uris = vec![uri.to_string()];
        let plan = classify(&send, &own()).expect("the photo is taken");
        assert_eq!(plan.files, ["content://x/photo"], "{uri}");
        assert_eq!(plan.refused, refused);

        let plan = pick(&picked(Some(uri), &["content://x/document/1"], 0)).expect("one file was picked");
        assert_eq!(plan.files, ["content://x/document/1"], "{uri}");
        assert_eq!(plan.refused, refused);
    }
}

#[test]
fn a_provider_whose_name_only_looks_like_ours_is_another_app() {
    for uri in ["content://io.azlin.clock2.files/a", "content://io.azlin/a", "content://org.example/io.azlin.clock.azul.share/a"] {
        let mut info = intent(VIEW);
        info.data = Some(uri.to_string());
        let plan = classify(&info, &own()).expect("a file");
        assert_eq!((plan.files.len(), plan.refused.len()), (1, 0), "{uri}");
    }
    assert_eq!(OwnPackage::new(""), None, "without a name nothing could be told apart");
}

#[test]
fn a_flood_of_refused_files_pushes_out_no_real_one() {
    let mut info = intent(SEND_MULTIPLE);
    info.streams = (0..MAX_ITEMS_PER_REQUEST * 2).map(|i| format!("file:///data/{i}")).collect();
    info.streams.push("content://x/photo".to_string());
    let plan = classify(&info, &own()).expect("a plan");
    assert_eq!(plan.files, ["content://x/photo"]);
    assert_eq!(plan.files.len() + plan.refused.len(), MAX_ITEMS_PER_REQUEST);
    assert_eq!(plan.truncated, MAX_ITEMS_PER_REQUEST + 1);
}
