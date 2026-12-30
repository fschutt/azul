//! A wallpaper of any size, or a device in its place, does not fill the memory of every app that starts.

use super::read_picture;

#[test]
fn a_file_over_the_limit_is_not_read() {
    let path = std::env::temp_dir().join(format!("azul-wallpaper-{}.bin", std::process::id()));
    std::fs::write(&path, [7; 10]).expect("written");
    let (fits, too_large) = (read_picture(&path, 10), read_picture(&path, 9));
    std::fs::remove_file(&path).expect("removed");
    assert_eq!(fits, Some(vec![7; 10]));
    assert_eq!(too_large, None);
}

#[test]
fn only_a_file_is_a_picture() {
    assert_eq!(read_picture(&std::env::temp_dir(), 10), None);
    #[cfg(target_os = "linux")]
    assert_eq!(read_picture(std::path::Path::new("/dev/zero"), 10), None);
}
