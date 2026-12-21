use super::*;

#[test]
fn a_badge_holds_up_to_99_and_says_more_beyond() {
    assert_eq!((badge(1).as_str(), badge(99).as_str(), badge(100).as_str()), ("1", "99", "99+"));
}

fn sample(direct: bool, rtt_ms: f64) -> PathSample {
    PathSample { direct, rtt_ms }
}

#[test]
fn a_direct_short_connection_is_whole_and_a_relayed_slow_one_is_worth_little() {
    assert_eq!(path_score(sample(true, 20.0)), 100);
    assert_eq!(path_score(sample(true, 150.0)), 85);
    assert_eq!(path_score(sample(true, 900.0)), 60);
    assert_eq!(path_score(sample(false, 100.0)), 60);
    assert_eq!(path_score(sample(false, 250.0)), 45);
    assert_eq!(path_score(sample(false, 2_000.0)), 25);
    // a number that is no round trip counts as a very slow one
    assert_eq!(path_score(sample(true, f64::NAN)), 60);
    assert_eq!(path_score(sample(false, -1.0)), 25);
}

#[test]
fn in_a_call_the_link_is_the_mean_of_its_connections_else_the_servers_answer() {
    let call = link_strength(&[sample(true, 20.0), sample(false, 100.0)], ServerState::Silent);
    assert_eq!((call.percent, call.tone), (80, Tone::Good), "100 and 60");
    let weak = link_strength(&[sample(false, 500.0)], ServerState::Answering);
    assert_eq!((weak.percent, weak.tone), (25, Tone::Danger));
    let middling = link_strength(&[sample(false, 250.0)], ServerState::Answering);
    assert_eq!((middling.percent, middling.tone), (45, Tone::Warning));
    assert_eq!(link_strength(&[], ServerState::Answering), Strength { percent: 100, tone: Tone::Good });
    assert_eq!(link_strength(&[], ServerState::Asking).tone, Tone::Busy);
    assert_eq!(link_strength(&[], ServerState::Silent), Strength { percent: 0, tone: Tone::Danger });
    assert_eq!(link_strength(&[], ServerState::Unset).tone, Tone::Warning);
}
