use super::*;

#[test]
fn a_text_field_keeps_its_own_command_keys_and_the_image_the_others() {
    for key in [VirtualKeyCode::A, VirtualKeyCode::C, VirtualKeyCode::V, VirtualKeyCode::X, VirtualKeyCode::Z] {
        assert!(is_field_key(key), "{key:?} selects, copies or undoes in the field");
    }
    for key in [VirtualKeyCode::S, VirtualKeyCode::O, VirtualKeyCode::E, VirtualKeyCode::Key0] {
        assert!(!is_field_key(key), "{key:?} is the window's");
    }
}
