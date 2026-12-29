use super::*;

#[test]
fn a_picture_has_as_many_bytes_as_its_size_says() {
    assert!(Picture::new(2, 3, vec![0; 24]).is_some());
    assert_eq!(Picture::new(2, 3, vec![0; 23]), None);
    assert_eq!(Picture::new(u16::MAX, u16::MAX, Vec::new()), None);
    assert!(serde_json::from_str::<Picture>(r#"{"width":1,"height":1,"rgbx":"AQIDBA=="}"#).is_ok());
    assert!(serde_json::from_str::<Picture>(r#"{"width":9,"height":9,"rgbx":"AQIDBA=="}"#).is_err());
}

#[test]
fn a_picture_as_a_file() {
    let file = Picture::new(1, 2, vec![1, 2, 3, 0, 4, 5, 6, 0]).unwrap().bmp();
    assert_eq!((&file[..2], file.len()), (&b"BM"[..], 54 + 8));
    // the size of the file and where the points begin
    assert_eq!((&file[2..6], &file[10..14]), (&62u32.to_le_bytes()[..], &54u32.to_le_bytes()[..]));
    // blue, green, red
    assert_eq!(&file[54..], [3, 2, 1, 255, 6, 5, 4, 255]);
}
