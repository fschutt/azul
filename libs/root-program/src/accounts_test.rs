use azlin_orders::testing::HOSTILE;

use super::*;

#[test]
fn a_name_of_an_account_stays_in_its_folder() {
    let login = |text: &str| Login::try_from(text.to_string());
    for good in ["deploy", "clara.b", "CORP\\clara", "_apt", "bot$", "$(reboot)", "`id`", "a'b\"c", "; rm x", &"a".repeat(256)] {
        assert_eq!(login(good).unwrap().as_str(), good);
    }
    for bad in ["", ".", "..", "../../etc/passwd", "a/b", "a:b", "two\nlines", "\u{0}", "-rf", &"a".repeat(257)] {
        assert_eq!(login(bad), Err(NoLogin), "{bad:?}");
        assert!(serde_json::from_value::<Order>(serde_json::json!({ "end": { "account": bad } })).is_err(), "{bad:?}");
    }
}

#[test]
fn a_fingerprint_has_one_form() {
    let digits = "a+/9".repeat(10) + "abc";
    let print = |text: &str| KeyPrint::try_from(text.to_string());
    assert!(print(&format!("SHA256:{digits}")).is_ok());
    for bad in HOSTILE.iter().map(|bad| (*bad).to_string()).chain([
        digits.clone(),
        format!("SHA256:{digits}="),
        format!("SHA256:{}", &digits[1..]),
        format!("sha256:{digits}"),
        format!("SHA256:{}\n", &digits[1..]),
        format!("SHA256: {}", &digits[1..]),
    ]) {
        assert_eq!(print(&bad), Err(NoKeyPrint), "{bad:?}");
    }
}

#[test]
fn an_order_with_a_word_too_many_is_none() {
    for bad in [r#"{"end":{"account":"clara","command":"reboot"}}"#, r#"{"take-keys":{"keys":[]}}"#, r#"{"run":{"command":"reboot"}}"#] {
        assert!(serde_json::from_str::<Order>(bad).is_err(), "{bad}");
    }
    assert_eq!(serde_json::from_str::<Order>("\"look\"").unwrap(), Order::Look);
}
