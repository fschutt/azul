use super::*;

#[test]
fn a_text_is_cut_between_two_letters_at_every_length() {
    // letters of one, two, three and four bytes
    let text = "aü€😀bö";
    for most in 0..8 {
        let short = shortened(text, most);
        let letters = text.chars().count();
        if most >= letters {
            assert_eq!(short, text);
        } else {
            assert_eq!(short.chars().count(), most + 1);
            assert!(text.starts_with(short.trim_end_matches('…')), "{short}");
        }
    }
}
