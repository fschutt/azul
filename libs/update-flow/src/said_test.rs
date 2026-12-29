use super::*;
use crate::check::MOST_WHY;

#[test]
fn a_key_has_its_values_and_prints_its_sentence() {
    let port = Said::key("mail-port-open", "port 25 is open").with("port", 25);
    assert_eq!(port.to_string(), "port 25 is open");
    assert_eq!(port, Said::Key { key: "mail-port-open".into(), args: vec![("port".into(), "25".into())], text: "port 25 is open".into() });
    assert_eq!(serde_json::from_str::<Said>(&serde_json::to_string(&port).unwrap()).unwrap(), port);
    assert_eq!(Said::from("no room").with("port", 25), Said::Text("no room".into()));
}

#[test]
fn it_has_an_end_and_no_control_characters() {
    assert_eq!(Said::from("x".repeat(5_000)).to_string().len(), MOST_WHY);
    assert_eq!(Said::from("a\nb").to_string(), "a b");
    let key = Said::key("k", "t\u{7}").with("v", "a\u{1b}[2J");
    assert_eq!(key, Said::Key { key: "k".into(), args: vec![("v".into(), "a [2J".into())], text: "t ".into() });
}
