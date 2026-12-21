use super::*;

#[test]
fn the_first_page_among_dropped_files_is_opened() {
    assert_eq!(dropped_page(["/a/x.png", "/a/Site.SDT", "/a/b.sdt"]), Some("/a/Site.SDT".to_string()));
    assert_eq!(dropped_page(["/a/x.png"]), None);
}
