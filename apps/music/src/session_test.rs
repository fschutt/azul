use super::*;

#[test]
fn a_session_reads_back_as_it_was() {
    let session = Session {
        queue: PlayQueue::new(vec!["a".into(), "b".into()], 1),
        position_s: 61.5,
        volume: Some(0.4),
    };
    assert_eq!(Session::from_json(&session.to_json()), session);
}

#[test]
fn a_damaged_session_starts_over_and_never_plays_at_a_mad_volume() {
    assert_eq!(Session::from_json("not json"), Session::default());
    let odd = Session::from_json(r#"{"queue":{"items":[],"order":[3],"pos":9},"position_s":-4,"volume":7.5}"#);
    assert_eq!(odd, Session { volume: Some(1.0), ..Session::default() });
}
