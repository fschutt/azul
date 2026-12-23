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
        accepted_meanwhile: Vec::new(),
    };
    let text = ringing_text(&out);
    assert!(text.starts_with("Ringing. Safety words: "), "{text}");
    assert!(text.contains(&out.words_v1), "the four words of an older AzMeet: {text}");
    assert!(text.contains("older"), "{text}");
}

/// Ada calls Ben and accepted Ben's own call meanwhile, on connection 2.
fn who_called_each_other(rings_on: Option<u64>) -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.direct.in_call = true;
    s.direct.people.push((2, RosterPeer { id: BEN.to_string(), name: "Ben".into(), ticket: String::new() }));
    s.remotes.push(Remote::new(2, BEN.to_string()));
    s.direct.outgoing = Some(Outgoing {
        address: String::new(),
        handle: rings_on,
        id: rings_on.map(|_| BEN.to_string()),
        words: String::new(),
        words_v1: String::new(),
        since_ms: 0,
        accepted_meanwhile: vec![BEN.to_string()],
    });
    s
}

#[test]
fn two_who_call_each_other_and_both_accept_keep_the_same_connection() {
    let _words = crate::l10n::in_english();
    for (one, other) in [("a0", "b1"), ("A0", "b1"), ("b1", "a0")] {
        assert_ne!(direct::Stays::of(one, other), direct::Stays::of(other, one), "what is mine here is theirs over there");
    }
    // (without an endpoint the own id is empty, which is the smaller one)
    let mut s = who_called_each_other(Some(1));
    assert!(on_message(&mut s, 1, DirectMsg::Accept { name: "Ben".into(), ticket: String::new(), safety: direct::SAFETY_V2 }));
    assert!(s.direct.in_call && s.direct.outgoing.is_none());
    assert_eq!(s.direct.people.iter().map(|(handle, _)| *handle).collect::<Vec<_>>(), [1]);
    assert_eq!(s.remotes.iter().map(|r| r.handle).collect::<Vec<_>>(), [1]);
}

#[test]
fn a_call_to_somebody_who_called_too_and_is_in_the_call_ends_without_a_word() {
    let _words = crate::l10n::in_english();
    // it comes up only now
    let mut s = who_called_each_other(None);
    assert_eq!(on_connected(&mut s, 1, BEN), Some(true));
    assert!(s.direct.outgoing.is_none() && s.direct.in_call_with(2));
    // their prompt went away with it
    let mut s = who_called_each_other(Some(1));
    assert!(on_disconnected(&mut s, 1));
    assert!(s.direct.outgoing.is_none() && s.direct.note.is_empty() && s.direct.in_call_with(2));
}

/// Ben dialed while Ada's call was on its way to him: her connection came up first on both sides, rings here and asks here.
#[test]
fn two_calls_on_one_connection_are_one_call_whoever_accepts() {
    let _words = crate::l10n::in_english();
    let on_one_connection = || {
        let mut s = who_called_each_other(Some(1));
        (s.direct.people, s.remotes) = (Vec::new(), Vec::new());
        s.direct.knocks.push(Knock { handle: 1, id: BEN.to_string(), since_ms: 0 });
        s.direct.outgoing.as_mut().expect("it rings").accepted_meanwhile.clear();
        assert!(on_message(&mut s, 1, DirectMsg::Hello { name: "Ben".into(), ticket: String::new(), safety: direct::SAFETY_V2 }));
        assert_eq!(s.direct.incoming.as_ref().map(|call| call.handle), Some(1), "it asks");
        s
    };
    let in_the_call_on_1 = |s: &MeetState| s.direct.in_call_with(1) && s.remotes.len() == 1 && s.direct.outgoing.is_none() && s.direct.incoming.is_none();
    // Ben accepts: his answer comes on the connection that asks here
    let mut s = on_one_connection();
    let accept = || DirectMsg::Accept { name: "Ben".into(), ticket: String::new(), safety: direct::SAFETY_V2 };
    assert!(on_message(&mut s, 1, accept()));
    assert!(in_the_call_on_1(&s));
    // Ada accepts, and Ben's own answer comes after it
    let mut s = on_one_connection();
    let call = s.direct.incoming.take().expect("the prompt");
    s.direct.accepted_here(call.handle, &call.id);
    assert!(s.direct.outgoing.is_none(), "nothing rings that could end the call later");
    start_call(&mut s, 1, RosterPeer { id: call.id, name: call.name, ticket: call.ticket }, call.words);
    assert!(!on_message(&mut s, 1, accept()));
    assert!(in_the_call_on_1(&s));
}
