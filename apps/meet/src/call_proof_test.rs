use super::*;

fn state() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(room_at_start(String::new(), rooms::Relay::Default, "a test"));
    s
}

fn with_ben(s: &mut MeetState) -> u64 {
    s.remotes.push(Remote::new(1, String::from("node-ben")));
    s.remotes[0].key
}

#[test]
fn a_report_of_a_start_has_no_peers_and_says_it_is_not_in_a_call() {
    let s = state();
    let report = report(&s);
    assert_eq!(report["name"], "Ada");
    assert_eq!(report["in_call"], false);
    assert_eq!(report["peers"].as_array().map(Vec::len), Some(0));
    assert!(report["sending"].as_array().unwrap().is_empty());
}

#[test]
fn what_arrived_of_a_peer_is_counted_under_its_key() {
    let mut s = state();
    let key = with_ben(&mut s);
    s.remotes[0].received.insert((CAMERA_TRACK, 180), VideoIn::new());
    s.proof.connected(key);
    s.proof.audio(key);
    s.proof.audio(key);
    // two packets of frame 7 and one of frame 8
    s.proof.video_packet(key, CAMERA_TRACK, 180, 7, 1_000);
    s.proof.video_packet(key, CAMERA_TRACK, 180, 7, 500);
    s.proof.video_packet(key, CAMERA_TRACK, 180, 8, 900);
    s.proof.pictures(key, CAMERA_TRACK, 180, 2, 320, 180);
    let report = report(&s);
    let ben = &report["peers"][0];
    assert_eq!(ben["audio_frames"], 2);
    assert!(ben["connected_ms"].is_u64());
    assert!(ben["first_audio_ms"].is_u64() && ben["last_audio_ms"].is_u64());
    let video = &ben["video"][0];
    assert_eq!(video["track"], "camera");
    assert_eq!(video["rendition"], 180);
    assert_eq!(video["wire_packets"], 3);
    assert_eq!(video["bytes"], 2_400);
    assert_eq!(video["frames"], 2, "a frame cut into two packets is one frame");
    assert_eq!(video["last_frame_no"], 8);
    assert_eq!(video["pictures"], 2);
    assert_eq!((video["width"].as_u64(), video["rows"].as_u64()), (Some(320), Some(180)));
    assert!(video["first_picture_ms"].is_u64());
}

#[test]
fn a_peer_that_left_is_forgotten_and_the_others_stay() {
    let mut s = state();
    let ben = with_ben(&mut s);
    s.proof.audio(ben);
    s.proof.audio(ben + 1);
    s.proof.forget(Some(ben));
    assert!(!s.proof.peers.contains_key(&ben));
    assert!(s.proof.peers.contains_key(&(ben + 1)));
    s.proof.forget(None);
    assert!(s.proof.peers.is_empty());
    assert!(report(&s)["peers"][0]["audio_frames"].is_null());
}

#[test]
fn mute_and_camera_state_are_what_the_peer_said() {
    let mut s = state();
    with_ben(&mut s);
    let none = report(&s);
    assert!(none["peers"][0]["muted"].is_null(), "nothing said yet");
    assert!(none["peers"][0]["sends_camera"].is_null());
    s.remotes[0].state = Some(audio::PeerState { muted: true, deafened: false, hand: false });
    s.remotes[0].sync = Some(routes::Sync { sends_camera: false, sends_audio: true, ..routes::Sync::default() });
    let said = report(&s);
    assert_eq!(said["peers"][0]["muted"], true);
    assert_eq!(said["peers"][0]["deafened"], false);
    assert_eq!(said["peers"][0]["sends_camera"], false);
    assert_eq!(said["peers"][0]["sends_audio"], true);
}

#[test]
fn the_pitch_and_the_level_are_those_of_the_audio_the_playout_took() {
    let mut s = state();
    let key = with_ben(&mut s);
    let mut playout = Playout {
        peers: BTreeMap::new(),
        play: false,
        echo: None,
        check: std::collections::VecDeque::new(),
        check_rate: MIC_RATE,
        probes: BTreeMap::new(),
        speaker: None,
        tape: None,
        unheard: false,
    };
    playout
        .peers
        .insert(key, audio::JitterBuffer::new(audio::TARGET_PACKETS, audio::MAX_PACKETS));
    let probe = playout.probes.entry(key).or_default();
    for packet in 0..50_usize {
        let samples: Vec<i16> = (0..960_usize)
            .map(|i| {
                let n = (packet * 960 + i) as f64;
                ((n * 523.0 / 48_000.0 * std::f64::consts::TAU).sin() * 0.2 * 32767.0) as i16
            })
            .collect();
        probe.feed(MIC_RATE, &samples, 1_000 + 20 * packet as u64);
    }
    s.playout = Some(Arc::new(Mutex::new(playout)));
    let report = report(&s);
    let audio = &report["peers"][0]["audio"];
    let hz = audio["tone_hz"].as_f64().expect("a pitch");
    assert!((hz - 523.0).abs() < 3.0, "{hz} Hz");
    let level = audio["level_db"].as_f64().expect("a level");
    assert!((level + 17.0).abs() < 0.6, "{level} dB");
    assert_eq!(audio["onsets_wall_ms"].as_array().map(Vec::len), Some(1));
}
