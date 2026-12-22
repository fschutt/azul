use std::sync::{Arc, Mutex};

use azul_appkit_config::operators::{sign_card, CardBody};
use azul_crypto::{registry::SUITE_STRONG_1024, rng::OsRng, sig::sig_keygen};
use azul_storage::{operator::OperatorTrust, testing::TempDir, HttpCall, HttpReply, Transport};

use super::*;
use crate::cloud::run_verb;

fn card(name: &str, serial: u64) -> Operator {
    let (_, keys) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap();
    let body = CardBody {
        name: name.into(),
        token_server: "https://token.nord.example".into(),
        hosts: vec![".s3.nord.example".into()],
        contact: "help@nord.example".into(),
        serial,
        test: false,
        price_keys: Vec::new(),
    };
    Operator::read(&sign_card(&keys, &body, &mut OsRng).unwrap()).unwrap()
}

/// The network of a test: every request is written down, the ones to an operator's server answer its card.
#[derive(Clone, Default)]
struct Wire {
    asked: Arc<Mutex<Vec<String>>>,
    card: Arc<Mutex<String>>,
}

struct Line(Wire, Option<OperatorTrust>);

impl Transport for Line {
    fn send(&self, call: &HttpCall) -> std::result::Result<HttpReply, String> {
        if let Some(operator) = &self.1 {
            operator.admits(&call.url)?;
        }
        self.0.asked.lock().unwrap().push(call.url.clone());
        let body = self.0.card.lock().unwrap().clone().into_bytes();
        Ok(HttpReply {
            status: if body.is_empty() { 404 } else { 200 },
            headers: Vec::new(),
            body,
        })
    }

    fn operator(&self) -> Option<&OperatorTrust> {
        self.1.as_ref()
    }
}

impl Wire {
    fn net(&self) -> Net {
        let (plain, of, others) = (self.clone(), self.clone(), self.clone());
        Net {
            of_others: Arc::new(move || Box::new(Line(others.clone(), None)) as Box<dyn Transport>),
            transports: Arc::new(move || Box::new(Line(plain.clone(), None)) as Box<dyn Transport>),
            dialer: None,
            of_operator: Box::new(move |operator| {
                let (wire, operator) = (of.clone(), operator.clone());
                Arc::new(move || {
                    Box::new(Line(wire.clone(), Some(operator.clone()))) as Box<dyn Transport>
                })
            }),
        }
    }

    fn run(&self, dir: &TempDir, words: &[&str]) -> Result<Output> {
        let state = dir.path().join("state").display().to_string();
        let argv: Vec<String> = ["--state-dir", state.as_str(), "--config", "/does/not/exist"]
            .iter()
            .chain(words)
            .map(|word| (*word).to_string())
            .collect();
        run_verb(&Args::parse(&argv).unwrap(), &self.net())
    }
}

#[test]
fn a_card_is_shown_first_and_added_with_yes_only() {
    let dir = TempDir::new("operator-add");
    let wire = Wire::default();
    let nord = card("Nordlicht", 1);
    let file = dir.path().join("card.json");
    std::fs::write(&file, nord.text()).unwrap();
    let file = file.display().to_string();

    let (value, text) = wire.run(&dir, &["operator", "add", &file]).unwrap();
    assert_eq!(
        (value["ok"].clone(), value["added"].clone()),
        (json!(false), json!(false))
    );
    assert!(
        text.contains(&nord.fingerprint()) && text.contains("https://token.nord.example"),
        "{text}"
    );
    assert_eq!(
        wire.run(&dir, &["operator", "list"]).unwrap().1,
        "Azlin (built in)\n"
    );

    assert_eq!(
        wire.run(&dir, &["operator", "add", &file, "--yes"])
            .unwrap()
            .0["added"],
        json!(true)
    );
    let (value, text) = wire.run(&dir, &["operator"]).unwrap();
    assert!(text.contains("Nordlicht"), "{text}");
    assert_eq!(value["operators"][1]["id"], json!(nord.id()));

    // Another operator with that name takes no place, with or without --yes.
    std::fs::write(&file, card("Nord-Licht", 9).text()).unwrap();
    assert!(wire
        .run(&dir, &["operator", "add", &file, "--yes"])
        .is_err());

    assert!(wire.run(&dir, &["operator", "remove", "Westwind"]).is_err());
    wire.run(&dir, &["operator", "remove", "nordlicht"])
        .unwrap();
    assert_eq!(
        wire.run(&dir, &["operator", "list"]).unwrap().1,
        "Azlin (built in)\n"
    );
    assert!(
        wire.asked.lock().unwrap().is_empty(),
        "a card from a file asks nobody"
    );
}

#[test]
fn a_link_asks_its_own_server_and_takes_that_operators_card_only() {
    let dir = TempDir::new("operator-link");
    let wire = Wire::default();
    let nord = card("Nordlicht", 1);
    *wire.card.lock().unwrap() = nord.text().to_string();
    wire.run(&dir, &["operator", "add", &nord.link(), "--yes"])
        .unwrap();
    assert_eq!(
        *wire.asked.lock().unwrap(),
        ["https://token.nord.example/v1/operator"]
    );

    *wire.card.lock().unwrap() = card("Westwind", 1).text().to_string();
    let other = card("Ostwind", 1);
    assert!(wire
        .run(&dir, &["operator", "add", &other.link(), "--yes"])
        .is_err());
    for bad in ["azlin-operator:token.azlin.io#x", "/does/not/exist", ""] {
        assert!(
            wire.run(&dir, &["operator", "add", bad]).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn a_join_code_of_an_unknown_operator_stops_with_the_command_that_adds_it() {
    let dir = TempDir::new("operator-join");
    let wire = Wire::default();
    let nord = card("Nordlicht", 1);
    let code = JoinCode {
        drive_id: "d_1".into(),
        drive_token: azcloud_kit::operators::bind(Some(nord.id()), "dt_m.0.joins"),
        member: "m_1".into(),
        name: "Photos".into(),
        token_url: "https://token.nord.example".into(),
        key_seal: None,
        key_id: None,
    };
    let file = dir.path().join("code");
    std::fs::write(&file, code.encode()).unwrap();
    let why = wire
        .run(&dir, &["join", "--code-file", &file.display().to_string()])
        .unwrap_err()
        .to_string();
    assert!(
        why.contains(&format!("azdrive operator add '{}'", nord.link())),
        "{why}"
    );
    assert!(!why.contains("dt_m"), "the code's token is not said");
    assert!(wire.asked.lock().unwrap().is_empty());
}

#[test]
fn the_test_cluster_is_one_command_and_goes_with_one() {
    let dir = TempDir::new("operator-test");
    let wire = Wire::default();
    let (value, text) = wire.run(&dir, &["operator", "test"]).unwrap();
    assert_eq!(
        value["operator"]["token_server"],
        json!("http://127.0.0.1:8081")
    );
    assert!(text.starts_with("TEST Test cluster"), "{text}");
    assert_eq!(
        wire.run(&dir, &["operator", "test"]).unwrap().0["added"],
        json!(false)
    );
    // Another port takes the place of the first.
    wire.run(&dir, &["operator", "test", "http://127.0.0.1:18081"])
        .unwrap();
    assert_eq!(
        wire.run(&dir, &["operator"]).unwrap().0["operators"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(wire
        .run(&dir, &["operator", "test", "https://token.nord.example"])
        .is_err());
    wire.run(&dir, &["operator", "remove", "test"]).unwrap();
    assert!(
        wire.run(&dir, &["signup", "--operator", "Test cluster"])
            .is_err(),
        "gone when it is off"
    );
    assert!(wire.asked.lock().unwrap().is_empty());
}

#[test]
fn an_amount_has_the_decimals_of_its_currency() {
    let say = |cents: u64, code: &str| {
        amount(&Cents {
            amount: cents,
            currency: azcloud_kit::azlin_contract::Currency::parse(code).unwrap(),
        })
    };
    assert_eq!(say(199, "EUR"), "1.99 EUR");
    assert_eq!(say(5, "EUR"), "0.05 EUR");
    assert_eq!(say(980, "JPY"), "980 JPY");
    assert_eq!(say(1005, "KWD"), "1.005 KWD");
}
