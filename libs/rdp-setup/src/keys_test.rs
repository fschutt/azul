use ironrdp_pdu::input::fast_path::FastPathInput;

use super::*;

/// The characters that go out as themselves.
fn typed(all: &[Press]) -> String {
    let units: Vec<u16> = all
        .iter()
        .flat_map(|press| &press.keys)
        .filter_map(|key| match key {
            FastPathInputEvent::UnicodeKeyboardEvent(flags, unit) if !flags.contains(KeyboardFlags::RELEASE) => Some(*unit),
            _ => None,
        })
        .collect();
    String::from_utf16(&units).unwrap()
}

#[test]
fn run_gets_the_line_and_enter() {
    let line = "powershell -Command \"x \\ {1} € 😀\"";
    let all = run_box(line);
    assert_eq!(typed(&all), line);
    assert!(all.iter().any(|press| press.keys == [Key::Windows.down(), Key::R.down(), Key::R.up(), Key::Windows.up()]));
    assert_eq!(all.last().unwrap().keys, Key::Enter.press());
}

#[test]
fn a_console_gets_out_of_the_menu_first() {
    let all = console("the line");
    assert_eq!(typed(&all), "15the line");
    assert_eq!(all.iter().filter(|press| press.keys == Key::Enter.press()).count(), 3);
}

#[test]
fn each_part_is_one_message_and_no_key_stays_down() {
    for all in [run_box(&"x\u{1f600}".repeat(300)), console("y"), consent()] {
        for press in &all {
            assert!((1..=FastPathInput::MAX_EVENTS).contains(&press.keys.len()));
        }
        let (mut down, mut up) = (0, 0);
        for key in all.iter().flat_map(|press| &press.keys) {
            match key {
                FastPathInputEvent::KeyboardEvent(flags, _) | FastPathInputEvent::UnicodeKeyboardEvent(flags, _) => *if flags.contains(KeyboardFlags::RELEASE) { &mut up } else { &mut down } += 1,
                _ => {}
            }
        }
        assert_eq!(down, up);
    }
}

#[test]
fn yes_is_pressed_twice() {
    let keys: Vec<_> = consent().into_iter().flat_map(|press| press.keys).collect();
    let once: Vec<_> = Key::Left.press().into_iter().chain(Key::Enter.press()).collect();
    assert_eq!(keys, [once.clone(), once].concat());
}
