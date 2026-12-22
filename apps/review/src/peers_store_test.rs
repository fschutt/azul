//! What a session keeps, and the names it goes by.

use super::*;

fn known() -> Vec<TrustRecord> {
    vec![record("key1", "Linux PC", true), record("key2", "Ben", false)]
}

#[test]
fn what_is_kept_comes_back_and_the_key_is_never_said() {
    let mut stored = Stored { enabled: true, name: "Desk".to_string(), ..Stored::default() };
    stored.set_key([0xab; KEY_BYTES]);
    stored.set_known(&known());
    let (back, problems) = Stored::parse(&stored.to_json());
    assert_eq!((back, problems), (stored.clone(), Vec::new()));
    assert!(!format!("{stored:?}").contains("abab"), "{stored:?}");
    assert_eq!(Stored::parse(""), (Stored::default(), Vec::new()));
    assert!(!Stored::default().enabled, "off until the user turns it on");
}

#[test]
fn a_damaged_file_is_told_and_gives_nobody_a_right() {
    assert_eq!(Stored::parse("{nonsense").0, Stored::default());
    let text = |key: &str| format!(r#"{{"version":1,"enabled":true,"key":"{key}","known":[{{"id":"key1","name":"a\nb","mine":true}},{{"id":"key1"}},{{"id":"../x"}},{{"id":"key3"}}]}}"#);
    let (stored, problems) = Stored::parse(&text(&"ab".repeat(32)));
    assert_eq!(stored.known, vec![record("key1", "ab", true), record("key3", "", false)], "what does not say that it is an own computer is none");
    assert_eq!(problems.len(), 1, "{problems:?}");
    let (stored, problems) = Stored::parse(&text("not a key"));
    assert!(stored.known.is_empty() && stored.key().is_none() && stored.enabled, "with another key this is another computer to them");
    assert_eq!(problems.len(), 2, "{problems:?}");
    // as many as there may be
    let many: Vec<TrustRecord> = (0..MAX_KNOWN + 5).map(|i| record(&format!("k{i}"), "x", true)).collect();
    let mut stored = Stored::default();
    stored.set_known(&many);
    assert_eq!(stored.known.len(), MAX_KNOWN);
}

#[test]
fn two_copies_of_one_repository_are_one_project_and_their_place_on_the_disk_is_not_said() {
    let facts = |url: &str, prefix: &str| RepoFacts { web_url: Some(url.to_string()), prefix: prefix.to_string(), ..RepoFacts::default() };
    let here = identity_of(Path::new("/home/anna/secret-client/azul"), Some(&facts("https://github.com/fschutt/azul", "")));
    let there = identity_of(Path::new("/Users/ben/src/copy"), Some(&facts("https://github.com/Fschutt/azul.git/", "")));
    assert_eq!(here, there);
    let inner = identity_of(Path::new("/x/azul/dll"), Some(&facts("https://github.com/fschutt/azul", "dll")));
    assert_ne!(here, inner, "a file is called otherwise there");
    let folder = identity_of(Path::new("/home/anna/notes"), None);
    assert_eq!(folder, identity_of(Path::new("/mnt/notes"), Some(&RepoFacts::default())));
    assert_ne!(folder, identity_of(Path::new("/mnt/other"), None));
    assert_eq!(identity_of(Path::new(""), None), None);
    let text = advertised(&here.expect("a project"), "Desk", "Anna");
    assert!(text.contains("Desk") && text.contains("Anna"), "{text}");
    assert!(!text.contains("github") && !text.contains("secret-client") && !text.contains("azul"), "{text}");
}

#[test]
fn a_computer_has_the_name_its_system_gives_it() {
    let nothing = |_: &str| None;
    let mac = "<dict><key>ComputerName</key>\n<string>Anna&apos;s Mac</string><key>HostName</key><string>x</string></dict>";
    assert_eq!(computer_name(&nothing, &|path| path.ends_with(".plist").then(|| mac.to_string())), "Anna's Mac");
    assert_eq!(computer_name(&nothing, &|path| (path == "/etc/hostname").then(|| "desk\n".to_string())), "desk");
    assert_eq!(computer_name(&|name| (name == "COMPUTERNAME").then(|| "DESK-7".to_string()), &nothing), "DESK-7");
    let nameless = computer_name(&|_| Some("localhost".to_string()), &|_| Some("bplist00".to_string()));
    assert!(!nameless.is_empty() && nameless != "localhost", "{nameless}");
}

#[test]
fn the_file_lies_beside_the_companions() {
    let path = store_path(Path::new("/data"), "review");
    assert_eq!(path.parent(), companion_store::store_path(Path::new("/data"), "review").parent());
    assert_ne!(path, companion_store::store_path(Path::new("/data"), "review"));
}
