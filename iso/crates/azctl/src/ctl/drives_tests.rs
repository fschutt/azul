//! `azctl drives`' rules, in memory (no Turso, no network).

use super::*;

fn s(items: &[&str]) -> Vec<String> {
    items.iter().map(|i| (*i).to_string()).collect()
}

#[test]
fn a_grace_is_whole_hours_from_none_to_thirty_days() {
    assert_eq!(grace_ok(48), Ok(48));
    assert_eq!(grace_ok(0), Ok(0), "it locks at once");
    assert_eq!(grace_ok(720), Ok(720));
    assert!(grace_ok(721).is_err());
    assert!(grace_ok(-1).is_err());
}

#[test]
fn a_bucket_s_share_manifests_are_its_azs_files_under_the_shares_folder() {
    let keys = s(&[
        "data/ab/ab12",
        ".azlin/shares/00ff.azs",
        ".azlin/shares/notes.txt",
        ".azlin/index.db",
        "photos/.azlin/shares/x.azs",
    ]);
    assert_eq!(manifests_in(&keys), s(&[".azlin/shares/00ff.azs"]));
}

#[test]
fn a_reported_share_link_names_the_drive_s_manifest_or_is_refused() {
    let key = [5u8; 32];
    let id = hex::encode(share::share_id(&key));
    let k = hex::encode(key);
    let url = format!("https://b1.s3.azlin.io/d-x/.azlin/shares/{id}.azs?X-Amz-Signature=ab");
    let encoded: String = url
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    let link = format!("https://view.azlin.io/#m={encoded}&k={k}");
    let t = share_target(&link, "d-x").expect("the drive's share");
    assert_eq!(t.manifest_key, format!(".azlin/shares/{id}.azs"));
    assert!(share_target(&link, "d-y").is_err(), "another drive's link");
    let bare = format!("https://dl.azlin.io/s/{id}");
    let why = share_target(&bare, "d-x").expect_err("no share key");
    assert!(why.contains("share key"), "{why}");
    let served = format!("https://dl.azlin.io/s/{id}#k={k}");
    assert!(
        share_target(&served, "d-x").is_ok(),
        "the server's form names no bucket"
    );
}

#[test]
fn keys_to_delete_are_trimmed_counted_once_and_limited() {
    assert_eq!(
        keys_ok(&s(&[" data/ab/x ", "data/ab/x", "b"])),
        Ok(s(&["data/ab/x", "b"]))
    );
    assert!(keys_ok(&[]).is_err());
    assert!(keys_ok(&s(&["  "])).is_err());
    let many: Vec<String> = (0..=MAX_KEYS).map(|i| format!("k{i}")).collect();
    assert!(keys_ok(&many).is_err());
}

#[test]
fn the_drive_s_log_names_the_operator() {
    let who = operator();
    assert!(who.starts_with("ctl:"), "{who}");
    assert!(who.len() > 4, "{who}");
    assert!(!who.contains(' '), "{who}");
}
