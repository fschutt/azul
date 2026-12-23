//! The bytes of a session's frames: every frame comes back as it was, and no bytes panic or pass for one.

use super::*;
use crate::access::ScreenId;

fn card(id: u32) -> ScreenCard {
    ScreenCard { id: ScreenId(id), role: Role::Review, file: "src/lib.rs".to_string(), page: 3, pages: 12, hold: Hold::You, origin: 0x0102_0304_0506_0708 }
}

fn all() -> Vec<Talk> {
    let mut out = vec![
        Talk::Greeting(Greeting { protocol: 1, min_protocol: 1, app_version: "0.1.0".to_string(), computer: "Linux box".to_string(), user: "Anna \u{e4}".to_string(), project: "00ff".to_string(), run: u64::MAX - 1 }),
        Talk::Ask { promise: [7; 32] },
        Talk::Number { number: [1; 32] },
        Talk::Reveal { number: [2; 32] },
        Talk::Yes { own: true },
        Talk::Yes { own: false },
        Talk::Screens(Vec::new()),
        Talk::Screens((0..MAX_SCREENS as u32).map(card).collect()),
        Talk::Claim { screen: ScreenId(4) },
        Talk::Claimed { screen: ScreenId(4), granted: true },
        Talk::Release { screen: ScreenId(0) },
        Talk::TakenBack { screen: ScreenId(u32::MAX) },
        Talk::Show { screen: ScreenId(0), file: "a/b c.rs".to_string(), page: 0 },
        Talk::Offer { gift: 3, name: "Parser \u{fc}bersicht".to_string(), size: 70_000, hash: [5; 32] },
        Talk::Want { gift: 3, from: 48 },
        Talk::Part { gift: 3, from: 48, bytes: vec![1, 2, 3] },
        Talk::Got { gift: 3 },
        Talk::NoGift { gift: u32::MAX },
        Talk::Ping,
        Talk::Pong,
        Talk::Leave,
    ];
    out.extend([Refused::Declined, Refused::NoAnswer, Refused::Busy, Refused::OtherProject, Refused::Version, Refused::Tampered].map(Talk::No));
    out
}

#[test]
fn every_frame_comes_back_as_it_was() {
    for talk in all() {
        let bytes = encode(&talk).unwrap_or_else(|e| panic!("{talk:?}: {e}"));
        assert_eq!(decode(&bytes), Ok(talk));
    }
}

#[test]
fn a_frame_that_is_cut_or_has_more_behind_it_is_none() {
    for talk in all() {
        let bytes = encode(&talk).expect("bytes");
        for cut in 0..bytes.len() {
            assert!(decode(&bytes[..cut]).is_err(), "{talk:?} cut at {cut}");
        }
        let mut more = bytes.clone();
        more.push(0);
        assert_eq!(decode(&more), Err(DecodeError::Trailing { extra: 1 }), "{talk:?}");
    }
}

#[test]
fn a_byte_that_is_changed_never_panics() {
    for talk in all() {
        let bytes = encode(&talk).expect("bytes");
        for at in 0..bytes.len().min(200) {
            for value in [0, 1, 2, 127, 255] {
                let mut wrong = bytes.clone();
                wrong[at] = value;
                let _ = decode(&wrong);
            }
        }
    }
}

#[test]
fn a_frame_of_the_phone_is_none_of_a_session_and_the_other_way_round() {
    let phone = crate::wire::encode(&crate::frame::Frame::Ping { nonce: 1 }).expect("bytes");
    assert_eq!(decode(&phone), Err(DecodeError::BadMagic));
    assert!(crate::wire::decode(&encode(&Talk::Ping).expect("bytes")).is_err());
}

#[test]
fn a_path_that_leaves_the_project_is_refused_on_both_ends() {
    for file in ["../secret", "/etc/passwd", "a/../../b", "C:/x", "a\\b", "a\0b"] {
        assert!(encode(&Talk::Show { screen: ScreenId(0), file: file.to_string(), page: 0 }).is_err(), "{file}");
        // written by somebody who does not check
        let mut w = Writer { buf: vec![SESSION_MAGIC, SESSION_WIRE_VERSION, tag::SHOW] };
        w.u32(0);
        w.string(file, "file", MAX_PATH_BYTES).expect("short");
        w.u32(0);
        assert_eq!(decode(&w.buf), Err(DecodeError::BadValue { field: "file" }), "{file}");
    }
    assert!(encode(&Talk::Show { screen: ScreenId(0), file: String::new(), page: 0 }).is_err(), "no file is no page to show");
}

#[test]
fn lists_and_numbers_are_held_to_their_caps() {
    assert!(encode(&Talk::Screens((0..=MAX_SCREENS as u32).map(card).collect())).is_err());
    let mut w = Writer { buf: vec![SESSION_MAGIC, SESSION_WIRE_VERSION, tag::SCREENS] };
    w.u16(u16::MAX);
    assert_eq!(decode(&w.buf), Err(DecodeError::TooLong { field: "screens", len: usize::from(u16::MAX), max: MAX_SCREENS }));
    let twice = encode(&Talk::Screens(vec![card(1), card(2)])).map(|mut bytes| {
        let at = bytes.len() / 2 + 2;
        // the second screen gets the number of the first
        let second = bytes.windows(4).rposition(|w| w == [2, 0, 0, 0]).unwrap_or(at);
        bytes[second] = 1;
        bytes
    });
    assert_eq!(decode(&twice.expect("bytes")), Err(DecodeError::BadValue { field: "screen" }));
    assert!(encode(&Talk::Show { screen: ScreenId(0), file: "a".to_string(), page: MAX_PAGE_COUNT + 1 }).is_err());
    assert!(encode(&Talk::Part { gift: 1, from: 0, bytes: vec![0; GIFT_PART_BYTES] }).is_ok(), "the largest part fits a frame");
    assert!(encode(&Talk::Part { gift: 1, from: 0, bytes: vec![0; GIFT_PART_BYTES + 1] }).is_err());
    assert_eq!(decode(&vec![SESSION_MAGIC; MAX_SESSION_FRAME_BYTES + 1]), Err(DecodeError::TooLarge { len: MAX_SESSION_FRAME_BYTES + 1, max: MAX_SESSION_FRAME_BYTES }));
}
