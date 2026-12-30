use super::*;

fn key(byte: u8, whom: For) -> SharedKey {
    SharedKey::parse(&b64(&[byte; 32]), whom).unwrap()
}

/// `pay.settle` holds the key for papers, and the one that knows an ask. With neither can somebody who took it over make an
/// invitation, and a text sealed for one step opens no other one, even when the operator gave two steps the same key.
#[test]
fn a_seal_is_for_one_key_and_one_step() {
    let text = "1767100000 AAECAw==";
    let seal = key(1, For::Invite).seal(text);
    assert!(key(1, For::Invite).fits(text, &seal));
    for whom in [For::Settle, For::Owed] {
        assert!(!key(1, whom).fits(text, &seal), "{whom:?}");
    }
    assert!(!key(2, For::Invite).fits(text, &seal), "another key");
    assert!(!key(1, For::Invite).fits("1767100001 AAECAw==", &seal));
    for bad in ["", "AAAA", "no base64!", &seal[..seal.len() - 4]] {
        assert!(!key(1, For::Invite).fits(text, bad), "{bad:?}");
    }
}

fn ask_of(work: Work) -> Ask {
    Ask {
        at: UnixSecs::new(7),
        work,
    }
}

#[test]
fn a_key_is_32_bytes() {
    assert!(SharedKey::parse(&format!(" {}\n", b64(&[7; 32])), For::Owed).is_ok());
    for bad in ["", "secret", &b64(&[7; 31]), &b64(&[7; 33])] {
        assert!(SharedKey::parse(bad, For::Owed).is_err(), "{bad:?}");
    }
}

#[test]
fn an_ask_of_yesterday_is_none() {
    let now = UnixSecs::new(1_767_100_000);
    for (at, good) in [(0, true), (299, true), (301, false), (86_400, false)] {
        assert_eq!(
            is_now(UnixSecs::new(now.get() - at), now),
            good,
            "{at} s ago"
        );
        assert_eq!(
            is_now(UnixSecs::new(now.get() + at), now),
            good,
            "in {at} s"
        );
    }
    assert!(!is_now(UnixSecs::new(i64::MIN), now));
}

/// Both programs are of one release, and still a timer may run the old one for a minute: the words are fixed here.
#[test]
fn the_words_of_the_asks_and_answers() {
    let ask = Ask {
        at: UnixSecs::new(7),
        work: Work::Owed {
            told: vec![
                Told {
                    account: "0a".into(),
                    said: Delivered::Has { version: 3 },
                },
                Told {
                    account: "0b".into(),
                    said: Delivered::HasAnother { newest: 9 },
                },
            ],
            after: None,
        },
    };
    let text = r#"{"at":7,"do":"owed","told":[{"account":"0a","storage":"has","version":3},{"account":"0b","storage":"has_another","newest":9}]}"#;
    assert_eq!(serde_json::to_string(&ask).unwrap(), text);
    assert_eq!(serde_json::from_str::<Ask>(text).unwrap(), ask);
    for (work, word) in [(Work::Heard, "heard"), (Work::Tick, "tick")] {
        let text = format!(r#"{{"at":7,"do":"{word}"}}"#);
        assert_eq!(serde_json::from_str::<Ask>(&text).unwrap(), ask_of(work));
    }
    assert!(serde_json::from_str::<Ask>(r#"{"at":7,"do":"everything"}"#).is_err());
}

#[test]
fn an_invitation_is_sealed_with_its_time() {
    let key = key(1, For::Invite);
    let made = Invitation::new(UnixSecs::new(7), b"claims", &key);
    assert!(key.fits(&Invitation::text(made.at, &made.claims), &made.seal));
    assert!(!key.fits(
        &Invitation::text(UnixSecs::new(8), &made.claims),
        &made.seal
    ));
}
