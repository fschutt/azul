//! A direct call on this side: which safety words the prompt shows for a caller of version 1 and
//! for one of version 2 (CRYPTO-43d).

use super::*;

const BEN: &str = "a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7";

/// A window with no endpoint and no room, and a connection that says hello with `safety`.
fn prompt_after_hello(safety: u8) -> Incoming {
    let mut s = MeetState::new("Ada", make_kit());
    s.direct.knocks.push(Knock { handle: 7, id: BEN.to_string(), since_ms: 0 });
    let msg = DirectMsg::Hello { name: "Ben".into(), ticket: "endpointben".into(), safety };
    assert!(on_message(&mut s, 7, msg), "a prompt: the window changes");
    s.direct.incoming.take().expect("the prompt of the call")
}

#[test]
fn a_caller_of_version_2_gets_sixteen_words_and_no_note_about_an_old_peer() {
    let call = prompt_after_hello(direct::SAFETY_V2);
    assert!(!call.old);
    assert_eq!(call.words.split(' ').count(), 16, "{}", call.words);
    assert_eq!(call.words, direct::words_for("", BEN, direct::SAFETY_V2));
}

#[test]
fn a_caller_of_version_1_gets_the_four_words_it_shows_itself() {
    for safety in [0, direct::SAFETY_V1] {
        let call = prompt_after_hello(safety);
        assert!(call.old);
        assert_eq!(call.words.split(' ').count(), 4, "{}", call.words);
        assert_eq!(call.words, direct::words_for("", BEN, direct::SAFETY_V1));
    }
}

#[test]
fn the_view_of_the_prompt_breaks_between_blocks_of_four_words_only() {
    let mut s = MeetState::new("Ada", make_kit());
    s.direct.knocks.push(Knock { handle: 7, id: BEN.to_string(), since_ms: 0 });
    let msg = DirectMsg::Hello { name: "Ben".into(), ticket: "endpointben".into(), safety: direct::SAFETY_V2 };
    assert!(on_message(&mut s, 7, msg));
    let view = incoming_view(&s).expect("the prompt");
    assert!(!view.old);
    assert_eq!(view.words.split(' ').count(), 4, "four blocks: {}", view.words);
    assert_eq!(view.words.replace(code_blocks::NO_BREAK, " "), s.direct.incoming.as_ref().expect("a prompt").words);
}

#[test]
fn while_a_call_rings_the_words_of_version_1_stand_beside_the_others() {
    let _words = crate::l10n::in_english();
    let out = Outgoing {
        address: String::new(),
        handle: Some(3),
        id: Some(BEN.into()),
        words: direct::words_for("", BEN, direct::SAFETY_V2),
        words_v1: direct::words_for("", BEN, direct::SAFETY_V1),
        since_ms: 0,
    };
    let text = ringing_text(&out);
    assert!(text.starts_with("Ringing. Safety words: "), "{text}");
    assert!(text.contains(&out.words_v1), "the four words of an older AzMeet: {text}");
    assert!(text.contains("older"), "{text}");
}
