//! What an input method composes, for each keyboard of a window: how a composition begins, goes on and ends, and
//! what the app hears of it.

use super::{Composition, CompositionPhase, TextEditManager};

const FIRST: u64 = azul_core::window::PRIMARY_POINTER_SEAT;
const SECOND: u64 = 5;

/// The one step the app has not heard of, with its text; it has heard of it now.
fn told(m: &mut TextEditManager, seat: u64) -> Option<(CompositionPhase, String)> {
    let mut steps = m.take_composition_steps();
    let step = steps.remove(&seat).map(|step| (step.phase, step.composition.text));
    assert!(steps.is_empty(), "nobody else composes: {steps:?}");
    step
}

/// The first text begins it, each other one goes on; the commit ends it with the text that was committed, and
/// one that is called off, or emptied, ends without a text.
#[test]
fn a_composition_begins_goes_on_and_ends_for_every_keyboard() {
    use CompositionPhase::{End, Start, Update};
    for seat in [FIRST, SECOND] {
        let mut m = TextEditManager::new();
        m.set_preedit_for_seat(seat, "\u{306b}".into(), 0, 3);
        assert_eq!(told(&mut m, seat), Some((Start, "\u{306b}".into())));
        m.set_preedit_for_seat(seat, "\u{306b}\u{307b}".into(), 3, 6);
        assert_eq!(told(&mut m, seat), Some((Update, "\u{306b}\u{307b}".into())));
        assert_eq!(m.seat_preedit(seat).and_then(Composition::cursor), Some((3, 6)));
        m.commit_composition_for_seat(seat, "\u{65e5}\u{672c}".into());
        assert_eq!(told(&mut m, seat), Some((End, "\u{65e5}\u{672c}".into())));
        assert!(m.seat_preedit(seat).is_none());

        for is_emptied in [false, true] {
            m.set_preedit_for_seat(seat, "x".into(), 0, 1);
            let _ = m.take_composition_steps();
            if is_emptied {
                m.set_preedit_for_seat(seat, String::new(), 0, 0);
            } else {
                assert!(m.clear_preedit_for_seat(seat));
            }
            assert_eq!(told(&mut m, seat), Some((End, String::new())));
        }
        // A focus that moves clears what is not there: no end of a composition that never was, and no repaint.
        m.display_list_dirty = false;
        assert!(!m.clear_preedit_for_seat(seat));
        assert_eq!((told(&mut m, seat), m.display_list_dirty), (None, false));
    }
}

#[test]
fn two_keyboards_compose_beside_each_other() {
    let mut m = TextEditManager::new();
    m.set_preedit("a".into(), 0, 1);
    m.set_preedit_for_seat(SECOND, "b".into(), 0, 1);
    m.clear_preedit();
    assert_eq!((m.preedit_text(), m.seat_preedit(SECOND).map(|c| c.text.as_str())), (None, Some("b")));
    assert_eq!(m.take_composition_steps().len(), 2);
}

/// An input method that names no caret says -1, and some name ends in the wrong order.
#[test]
fn a_caret_nobody_named_is_none() {
    let at = |cursor_begin, cursor_end| Composition { text: "ab".into(), cursor_begin, cursor_end }.cursor();
    assert_eq!((at(-1, -1), at(1, -1), at(0, 0), at(i32::MIN, 2)), (None, Some((1, 1)), Some((0, 0)), None));
}

/// The end of a composition clears its text before the app hears of the end; the callback that hears reads what was
/// committed, and nobody after that pass.
#[test]
fn the_callback_of_an_end_reads_what_was_committed() {
    let mut m = TextEditManager::new();
    let read = |m: &TextEditManager| m.composition_text_of_the_pass().map(String::from);
    m.set_preedit("ni".into(), 0, 2);
    m.tell_composition_steps();
    assert_eq!(read(&m), Some("ni".into()));
    m.commit_composition("\u{4f60}".into());
    m.tell_composition_steps();
    assert_eq!(read(&m), Some("\u{4f60}".into()));
    m.forget_told_composition_steps();
    assert_eq!(read(&m), None);

    // One that was called off, and one of another keyboard, have nothing to read here.
    m.set_preedit("x".into(), 0, 1);
    m.clear_preedit();
    m.commit_composition_for_seat(SECOND, "y".into());
    m.tell_composition_steps();
    assert_eq!(read(&m), None);
}

/// Two steps before a pass tells the app: it hears of the beginning, with the newest text.
#[test]
fn a_beginning_nobody_heard_of_stays_one() {
    let mut m = TextEditManager::new();
    m.set_preedit("a".into(), 0, 1);
    m.set_preedit("ab".into(), 0, 2);
    assert_eq!(told(&mut m, FIRST), Some((CompositionPhase::Start, "ab".into())));
    m.set_preedit("abc".into(), 0, 3);
    assert_eq!(told(&mut m, FIRST), Some((CompositionPhase::Update, "abc".into())));
}
