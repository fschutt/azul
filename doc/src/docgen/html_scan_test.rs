use super::*;

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(n, v)| ((*n).to_string(), (*v).to_string())).collect()
}

#[test]
fn the_first_attribute_of_the_name_is_the_one_found() {
    let attributes = pairs(&[("src", "a.png"), ("alt", ""), ("src", "b.png")]);
    assert_eq!(attribute(&attributes, "src"), Some("a.png"));
    assert_eq!(attribute(&attributes, "alt"), Some(""));
    assert_eq!(attribute(&attributes, "width"), None);
}

#[test]
fn the_name_is_matched_as_written() {
    assert_eq!(attribute(&pairs(&[("data-src", "x")]), "src"), None);
}
