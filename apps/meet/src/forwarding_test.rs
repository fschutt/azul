//! Media that somebody passes on for somebody else: only the peer that the plan names for it is
//! believed.

use super::*;

/// This side's key and the others': connection 1 is Bob, 2 Mallory, 3 Cleo.
const BOB: u64 = 1;
const MALLORY: u64 = 2;
const CLEO: u64 = 3;

fn key(handle: u64) -> u64 {
    routes::peer_key(&format!("node-{handle}"))
}

/// Ada in a call with Bob, Mallory and Cleo, everybody connected to everybody.
fn call() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.me = routes::peer_key("node-ada");
    for handle in [BOB, MALLORY, CLEO] {
        let mut remote = Remote::new(handle, format!("node-{handle}"));
        remote.sync = Some(routes::Sync::default());
        s.remotes.push(remote);
    }
    replan(&mut s);
    assert!(s.plan.is_mesh(), "four people send everything directly");
    s
}

/// An endpoint that is not bound (it has no protocol name): what is sent on it goes nowhere.
fn no_network() -> IrohEndpoint {
    let endpoint = IrohEndpoint::bind(IrohConfig::create(AzString::from_const_str("")));
    assert!(!endpoint.is_bound());
    endpoint
}

/// Connection `conn` sends a sound and a picture in an envelope that says they are `origin`'s.
/// What of it counted: a sound that was read, a picture that was read.
fn passes(s: &mut MeetState, conn: u64, origin: u64) -> (bool, bool) {
    let endpoint = no_network();
    let mut pictures = BTreeMap::new();
    s.audio_codec_in.clear();
    s.remotes.iter_mut().for_each(|r| r.received.clear());
    let sound = audio::encode_frame(48_000, &[audio::Packet { sequence: 1, samples: vec![1000; 480] }]);
    let header = video_wire::Header {
        codec: video_wire::Codec::H264,
        keyframe: true,
        track: CAMERA_TRACK,
        seq: 1,
        frame_no: 1,
        height: 180,
    };
    let picture = video_wire::encode_packet(&header, &[0, 0, 0, 1, 0x65]);
    for (track, inner) in [(AUDIO_TRACK, sound), (CAMERA_TRACK, picture)] {
        let envelope = routes::encode_relay(track, origin, origin, &inner);
        let relayed = routes::decode_relay(&envelope).expect("an envelope");
        receive_relayed(s, &endpoint, conn, relayed, &envelope, &mut pictures);
    }
    let read = s.remotes.iter().find(|r| r.key == origin).is_some_and(|r| !r.received.is_empty());
    (s.audio_codec_in.contains_key(&origin), read)
}

#[test]
fn mallory_cannot_speak_as_bob_in_a_call_where_nobody_passes_anything_on() {
    let mut s = call();
    assert_eq!(passes(&mut s, MALLORY, key(BOB)), (false, false));
    assert_eq!(s.relay.refused.len(), 1, "said once, not for each frame");
}

#[test]
fn in_a_larger_call_only_the_peer_that_the_plan_names_is_believed() {
    let mut s = call();
    let everybody = [s.me, key(BOB), key(MALLORY), key(CLEO)];
    // Bob passes everything on; Ada, Mallory and Cleo have him between them.
    s.plan = routes::Plan::new(&everybody, &[key(BOB)]);
    s.plan_before = routes::Plan::default();
    assert_eq!(passes(&mut s, BOB, key(CLEO)), (true, true));
    assert_eq!(passes(&mut s, MALLORY, key(CLEO)), (false, false));
    assert_eq!(passes(&mut s, MALLORY, key(BOB)), (false, false));
}

#[test]
fn the_plan_before_counts_for_a_moment_only() {
    let mut s = call();
    let everybody = [s.me, key(BOB), key(MALLORY), key(CLEO)];
    s.plan_before = routes::Plan::new(&everybody, &[key(BOB)]);
    s.plan_since = now_ms(&s);
    assert_eq!(passes(&mut s, BOB, key(CLEO)), (true, true), "Bob has not heard of the new plan yet");
    s.clock = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(60)).unwrap_or(s.clock);
    assert_eq!(passes(&mut s, BOB, key(CLEO)), (false, false));
}
