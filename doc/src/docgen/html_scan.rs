//! Reading the attributes of a tag of an HTML text.

/// The value of the attribute `name` among the attributes of a tag, which a scanner has read as pairs of a name and a
/// value, in the order of the tag.
pub fn attribute<'a>(attributes: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

#[cfg(test)]
#[path = "html_scan_test.rs"]
mod html_scan_test;
