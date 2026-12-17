//! The two scans that stand in for compiled regexes (`names_the_receiver`, `derefs_name`) answer what the regexes answer, for every
//! text that the tests build from a small set of pieces, and for text outside ASCII.

use super::*;

/// Every text of up to `longest` pieces.
fn texts(pieces: &[&str], longest: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut layer = vec![String::new()];
    for _ in 0..longest {
        let mut next = Vec::new();
        for text in &layer {
            for piece in pieces {
                next.push(format!("{text}{piece}"));
            }
        }
        all.extend(next.iter().cloned());
        layer = next;
    }
    all
}

#[test]
fn the_receiver_scan_answers_what_the_regex_answers() {
    for sv in ["self", "object", "a"] {
        let re = regex::Regex::new(&format!(r"(^|[^\w.:]){}($|[^\w:])", regex::escape(sv))).unwrap();
        let pieces = [sv, "x", ".", ":", " ", "_", "(", &sv[..1], "9"];
        for text in texts(&pieces, 5) {
            assert_eq!(names_the_receiver(&text, sv), re.is_match(&text), "{sv:?} in {text:?}");
        }
    }
}

#[test]
fn the_dereference_scan_answers_what_the_regex_answers() {
    for (head, name) in [("&", "dom"), ("&mut ", "dom"), ("&", "a")] {
        let re = regex::Regex::new(&format!(r"{}\*{}($|[^\w])", head, regex::escape(name))).unwrap();
        let pieces = ["&", "&mut ", "*", name, "_id", " ", "(", "9", "mut "];
        for text in texts(&pieces, 5) {
            assert_eq!(derefs_name(&text, head, name), re.is_match(&text), "{head:?} {name:?} in {text:?}");
        }
    }
}

#[test]
fn text_outside_ascii_goes_through_the_regex() {
    assert!(names_the_receiver("let \u{e9} = self;", "self"));
    assert!(!names_the_receiver("\u{e9}self", "self"), "a letter before the name makes it part of a longer word");
    assert!(!names_the_receiver("self \u{e9}", "self.x"), "no occurrence");
    assert!(derefs_name("f(&*dom) // \u{e9}", "&", "dom"));
    assert!(!derefs_name("f(&*dom\u{e9})", "&", "dom"), "a letter after the name makes it part of a longer word");
}

#[test]
fn an_empty_name_is_answered_by_the_regex() {
    let re = regex::Regex::new(r"(^|[^\w.:])($|[^\w:])").unwrap();
    for text in ["", "a", " ", "a b", ".."] {
        assert_eq!(names_the_receiver(text, ""), re.is_match(text), "{text:?}");
    }
}
