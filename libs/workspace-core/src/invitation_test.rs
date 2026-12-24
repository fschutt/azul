use super::*;

const URL: &str = "https://s3.eu-central-1.example.com/weber-files/AzWorkspace/people/h/00112233445566778899aabbccddeeff.box?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20261224%2Feu-central-1%2Fs3%2Faws4_request&X-Amz-Date=20261224T010203Z&X-Amz-Expires=604800&X-Amz-SignedHeaders=host&X-Amz-Signature=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn invitation(meeting: Meeting) -> Invitation {
    let mut key = Zeroizing::new([0u8; KEY_BYTES]);
    for (at, byte) in key.iter_mut().enumerate() {
        *byte = u8::try_from(at * 5).unwrap();
    }
    Invitation { team: "Weber GmbH".to_string(), by: "Anna Weber".to_string(), name: "Jürgen Groß".to_string(), role: Role::Member, meeting, until: 1_800_000_000, key }
}

fn all() -> Vec<Invitation> {
    let bucket = Meeting::Bucket { name: "Team files".to_string(), box_url: URL.to_string() };
    vec![invitation(Meeting::Folder("/Volumes/Büro/Team".to_string())), invitation(bucket), invitation(Meeting::Drive { name: "Team files".to_string() })]
}

#[test]
fn a_link_says_what_was_put_into_it() {
    for one in all() {
        let link = one.link();
        assert!(link.starts_with(LINK) && link.ends_with(END) && link.is_ascii(), "{one:?}");
        assert_eq!(Invitation::find(&link).unwrap(), one);
        // on a phone the camera can take the scheme in capitals
        assert_eq!(Invitation::find(&link.replacen("azlin://join/", "AZLIN://JOIN/", 1)).unwrap(), one);
    }
}

/// A picture of version 20 has room for 666 signs.
#[test]
fn a_link_with_a_bucket_fits_into_a_picture() {
    let long: Vec<usize> = all().iter().map(|one| one.link().len()).collect();
    assert!(long.iter().all(|len| *len <= 666), "{long:?}");
}

#[test]
fn a_link_is_found_in_a_message_that_a_mail_program_broke() {
    let one = invitation(Meeting::Folder("/Volumes/Team".to_string()));
    let link = one.link();
    let message = format!("Anna Weber invites you.\n\nPaste this message under \"Join team\":\n{}\n\nIt works once.", link.as_str());
    assert_eq!(Invitation::find(&message).unwrap(), one);
    let mut broken = String::from("> Anna Weber invites you.\r\n> ");
    for (at, letter) in link.chars().enumerate() {
        broken.push(letter);
        if at % 60 == 59 {
            broken.push_str("\r\n> ");
        }
    }
    broken.push_str("\r\n> It works once.");
    assert_eq!(Invitation::find(&broken).unwrap(), one);
    // without the end sign, as long as it is in one piece
    assert_eq!(Invitation::find(&format!("{} It works once.", link.trim_end_matches(END))).unwrap(), one);
}

#[test]
fn a_text_without_a_whole_link_says_so() {
    let link = invitation(Meeting::Folder("/x".to_string())).link();
    for text in ["", "hello", "azlin://room/abc", "https://example.org/join/abc"] {
        assert_eq!(Invitation::find(text).unwrap_err(), NoInvitation::NoLink, "{text}");
    }
    for cut in [LINK.len(), LINK.len() + 9, link.len() / 2, link.len() - 3] {
        assert_eq!(Invitation::find(&link[..cut]).unwrap_err(), NoInvitation::Cut, "{cut}");
    }
    let of = |json: serde_json::Value| format!("{LINK}{}~", URL_SAFE_NO_PAD.encode(json.to_string()));
    let key = URL_SAFE_NO_PAD.encode([7u8; KEY_BYTES]);
    let good = serde_json::json!({"v": 1, "b": "a", "n": "b", "r": "Member", "u": 5, "k": key, "f": "/x"});
    assert!(Invitation::find(&of(good.clone())).is_ok());
    let but = |name: &str, value: serde_json::Value| {
        let mut json = good.clone();
        json[name] = value;
        Invitation::find(&of(json)).unwrap_err()
    };
    assert_eq!(but("v", 2.into()), NoInvitation::Newer);
    assert_eq!(but("k", "short".into()), NoInvitation::Cut);
    assert_eq!(but("d", "two places".into()), NoInvitation::Cut);
    assert_eq!(but("z", 1.into()), NoInvitation::Cut);
    for text in [NoInvitation::NoLink, NoInvitation::Cut, NoInvitation::Newer] {
        assert!(text.words().key.starts_with("azworkspace-invitation-"));
    }
}

/// Nobody signed the names: what is shown before the yes has no signs that hide or turn round, and the box is asked for at a web server only.
#[test]
fn a_link_that_somebody_forged_shows_plain_names_and_asks_no_strange_place() {
    let mut one = invitation(Meeting::Folder("/Volumes/Te\u{202e}am\n".to_string()));
    one.team = format!("Weber\u{202e} GmbH\u{0}\u{200b}{}", "x".repeat(500));
    let read = Invitation::find(&one.link()).unwrap();
    assert!(read.team.starts_with("Weber GmbHxx") && read.team.chars().count() <= 120, "{}", read.team);
    assert_eq!(read.meeting, Meeting::Folder("/Volumes/Team".to_string()));
    for url in ["http://example.org/x", "file:///etc/passwd", "https://example.org/a b", "", "\u{1f}"] {
        let forged = invitation(Meeting::Bucket { name: "x".to_string(), box_url: url.to_string() });
        assert_eq!(Invitation::find(&forged.link()).unwrap_err(), NoInvitation::Cut, "{url:?}");
    }
}

#[test]
fn an_invitation_ends_and_is_never_printed() {
    let one = invitation(Meeting::Drive { name: "Team".to_string() });
    assert_eq!([one.lasts(one.until), one.lasts(one.until + 1)], [Lasts::Yes, Lasts::Ended]);
    let printed = format!("{one:?}");
    assert!(!printed.contains(&URL_SAFE_NO_PAD.encode(one.key.as_slice())) && !printed.contains("250"), "{printed}");
}
