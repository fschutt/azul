use super::*;
use crate::model::{InkPoint, Semantic, VoiceClip};

fn stroke(id: u64, ms: u64) -> Stroke {
    let point = |x: f32| InkPoint { x, y: 40.0, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: 0 };
    Stroke { page: 0, semantic: Semantic::Issue, points: vec![point(40.0), point(90.0)], id, epoch: 0, started_unix_ms: ms }
}

fn note(id: u64, x: f32, text: &str) -> Note {
    Note { text: text.to_string(), state: NoteState::Done, ..Note::listening(id, 0, x, 10.0, "en") }
}

fn clip(samples: usize) -> VoiceClip {
    VoiceClip { samples: vec![0.25; samples], sample_rate: 48_000, stroke_ids: Vec::new() }
}

fn ids(set: &BTreeSet<u64>) -> Vec<u64> {
    set.iter().copied().collect()
}

#[test]
fn a_stroke_is_known_by_what_it_is_and_not_by_its_number() {
    let base = Loaded { strokes: vec![stroke(1, 10), stroke(2, 20)], ..Loaded::default() };
    // the other window took the second one away and drew one of its own; the first has another number there
    let now = Loaded { strokes: vec![stroke(2, 30), stroke(5, 10)], ..Loaded::default() };
    let ours = Loaded { strokes: vec![stroke(1, 10), stroke(2, 20), stroke(3, 40)], ..Loaded::default() };
    let theirs = between(&base, now, &ours);
    assert_eq!(ids(&theirs.gone_strokes), vec![2]);
    assert_eq!(theirs.came.strokes, vec![stroke(2, 30)]);
}

#[test]
fn a_note_only_the_other_window_wrote_in_is_its_and_one_both_wrote_in_stays_twice() {
    let base = Loaded { notes: vec![note(1, 10.0, "one"), note(2, 20.0, "two"), note(3, 30.0, "three"), note(4, 40.0, "four")], ..Loaded::default() };
    // there: the first written in, the second too, the third and the fourth taken away
    let now = Loaded { notes: vec![note(1, 10.0, "one, there"), note(2, 20.0, "two, there")], ..Loaded::default() };
    // here: the second written in, and the fourth
    let ours = Loaded { notes: vec![note(7, 10.0, "one"), note(8, 20.0, "two, here"), note(9, 30.0, "three"), note(10, 40.0, "four, here")], ..Loaded::default() };
    let theirs = between(&base, now, &ours);
    assert_eq!(theirs.changed, vec![note(7, 10.0, "one, there")]);
    assert_eq!(theirs.came.notes, vec![note(2, 20.0, "two, there")]);
    assert_eq!(ids(&theirs.gone_notes), vec![9], "the fourth was written in here");
}

#[test]
fn a_note_taken_away_here_comes_back_only_when_the_other_window_wrote_in_it() {
    let base = Loaded { notes: vec![note(1, 10.0, "one"), note(2, 20.0, "two")], ..Loaded::default() };
    let now = Loaded { notes: vec![note(1, 10.0, "one"), note(2, 20.0, "two, there")], ..Loaded::default() };
    let theirs = between(&base, now, &Loaded::default());
    assert_eq!(theirs.came.notes, vec![note(2, 20.0, "two, there")]);
}

#[test]
fn a_clip_comes_once_and_the_same_archive_is_nothing() {
    let base = Loaded { clips: vec![clip(4)], ..Loaded::default() };
    let longer = Loaded { clips: vec![clip(8)], ..Loaded::default() };
    assert_eq!(between(&base, longer.clone(), &base).came.clips, vec![clip(8)], "it went on there");
    assert!(between(&base, longer.clone(), &longer).is_nothing());
    assert!(between(&base, base.clone(), &Loaded::default()).is_nothing(), "what was taken away here stays away");
}
