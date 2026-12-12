//! A contact's photo as the window shows it: which pictures are decoded and the key they are kept by.

use super::*;

#[test]
fn only_a_decodable_picture_in_the_card_is_shown() {
    assert_eq!(
        image_bytes("data:image/png;base64,iVBORw=="),
        Some(b"\x89PNG".to_vec())
    );
    assert_eq!(image_bytes("data:image/jpeg;base64,Zm9v"), Some(b"foo".to_vec()));
    // The sample's SVG, a link, text, broken base64, nothing.
    assert_eq!(image_bytes("data:image/svg+xml;base64,PHN2Zy8+"), None);
    assert_eq!(image_bytes("https://example.org/ana.jpg"), None);
    assert_eq!(image_bytes("data:text/plain,hello"), None);
    assert_eq!(image_bytes("data:image/png;base64,!!"), None);
    assert_eq!(image_bytes(""), None);
}

#[test]
fn the_same_photo_has_the_same_key() {
    let a = "data:image/png;base64,iVBORw==";
    let copy = String::from(a);
    assert_eq!(key(a), key(&copy));
    assert_ne!(key(a), key("data:image/png;base64,iVBORx=="));
}
