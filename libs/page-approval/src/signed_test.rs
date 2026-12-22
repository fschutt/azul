use azul_crypto::rng::OsRng;

use super::*;
use crate::fixtures::{control, owner, NOW};

const HEADER: &str = "azlin-page-test 1";

fn value() -> Json {
    object(vec![("a", words("x")), ("n", Json::Int(3))])
}

#[test]
fn a_text_reads_back_and_any_change_breaks_it() {
    let owner = owner();
    let text = by_publisher(HEADER, &value(), &owner, &mut OsRng).unwrap();
    assert_eq!(open_publisher(HEADER, &text).unwrap(), (value(), owner.publisher()));
    let admin = control();
    let signed = by_admin(HEADER, &value(), &admin, NOW, &mut OsRng).unwrap();
    assert_eq!(open_admin(HEADER, &signed, NOW).unwrap().1.to_bytes(), admin.verify_keys().to_bytes());
    assert!(text.len() < MAX_TEXT_BYTES && signed.len() < MAX_TEXT_BYTES, "{} {}", text.len(), signed.len());
    for bad in [text.replace("\"n\":3", "\"n\":4"), text.replace("\"a\":", "\"a\": "), format!("{text}\n"), text.trim_end().to_string(), text.replace("suite 3", "suite 1"), text.replace("signature ", "signature 0")] {
        assert!(open_publisher(HEADER, &bad).is_err());
    }
    assert!(open_admin(HEADER, &signed.replace("\"n\":3", "\"n\":4"), NOW).is_err());
    // the header is part of what is signed
    let other = "azlin-page-other 1";
    assert_eq!(open_publisher(other, &text.replace(HEADER, other)).unwrap_err().code, "signature");
    assert_eq!(open_admin(other, &signed.replace(HEADER, other), NOW).unwrap_err().code, "signature");
    // one signer's text is not the other's
    assert!(open_admin(HEADER, &text, NOW).is_err() && open_publisher(HEADER, &signed).is_err());
}

#[test]
fn fields_are_read_strictly() {
    let value = value();
    assert!(Fields::of(&value, &["a", "n"]).is_ok());
    assert!(Fields::of(&value, &["n", "a"]).is_err() && Fields::of(&value, &["a"]).is_err());
    let fields = Fields::of(&value, &["a", "n"]).unwrap();
    assert!(fields.text("a", 0).is_err() && fields.number("a").is_err() && fields.flag("n").is_err() && fields.digits::<1>("a").is_err());
    let hidden = object(vec![("a", words("x\u{202e}y"))]);
    assert!(Fields::of(&hidden, &["a"]).unwrap().words("a", 80).is_err());
}
