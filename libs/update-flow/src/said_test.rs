use super::*;
use crate::check::MOST_WHY;

#[test]
fn a_key_has_its_values_and_a_text_stays_a_text() {
    let port = Said::key("mail-port-open").with("port", 25).with("from", "outside");
    assert_eq!(port.to_string(), "mail-port-open, port: 25, from: outside");
    assert_eq!(serde_json::from_str::<Said>(&serde_json::to_string(&port).unwrap()).unwrap(), port);
    assert_eq!(Said::from("no room").with("port", 25), Said::Text("no room".into()));
}

#[test]
fn it_has_an_end_and_no_control_characters() {
    assert_eq!(Said::from("x".repeat(5_000)).to_string().len(), MOST_WHY);
    assert_eq!(Said::from("a\nb").to_string(), "a b");
    assert_eq!(Said::key("k").with("v", "a\u{1b}[2J").to_string(), "k, v: a [2J");
}
