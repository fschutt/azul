use super::*;

/// The colours of the terminal come from a file any program can write. The sixth byte after this
/// `#` is inside the `é`.
#[test]
fn a_colour_with_a_letter_of_two_bytes_is_no_colour() {
    let read =
        |value: &str| extract_json_color(&format!("{{\"background\": \"{value}\"}}"), "background");
    assert_eq!(read("#0c0c0é"), None);
    assert_eq!(read("#aé"), None);
    assert_eq!(read("#0c0d0e"), Some(ColorU::new_rgb(0x0c, 0x0d, 0x0e)));
}
