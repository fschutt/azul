use std::sync::Arc;

use azul_storage::{keyring::MemoryKeyring, testing::TempDir, HttpCall, HttpReply};

use super::*;

const TEST: &str = "http://127.0.0.1:8081";

/// A server that answers `card` to whoever its host rules let through.
struct Serves(String, OperatorTrust);

impl Transport for Serves {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.1.admits(&call.url)?;
        Ok(HttpReply { status: 200, headers: Vec::new(), body: self.0.clone().into_bytes() })
    }
}

fn store(dir: &TempDir) -> OperatorStore {
    OperatorStore::new(Arc::new(MemoryKeyring::new()), dir.path().join("operators.json"))
}

fn step(page: &mut OperatorsPage, store: &OperatorStore, served: &str, event: OperatorEvent) {
    if let Some(work) = page.on(event) {
        assert!(page.busy);
        let served = served.to_string();
        page.done(work.run(store, &move |trust| Box::new(Serves(served.clone(), trust.clone()))));
    }
    assert!(!page.busy);
}

#[test]
fn a_link_shows_the_operator_first_and_adds_it_on_the_press() {
    let dir = TempDir::new("azdrive-operators");
    let store = store(&dir);
    let card = test_cluster(TEST).unwrap();
    let mut page = OperatorsPage::default();
    step(&mut page, &store, "", OperatorEvent::Open);
    step(&mut page, &store, "", OperatorEvent::Typed("https://token.example.com".into()));
    step(&mut page, &store, "", OperatorEvent::Look);
    assert!(page.error != Text::default() && page.offered.is_none());

    step(&mut page, &store, "", OperatorEvent::Typed(card.link()));
    step(&mut page, &store, card.text(), OperatorEvent::Look);
    assert!(matches!(&page.offered, Some((offered, Adding::New)) if *offered == card), "{:?}", page.error);
    assert!(store.list().unwrap().is_empty(), "shown, not added");
    step(&mut page, &store, "", OperatorEvent::Back);
    assert!(page.offered.is_none() && store.list().unwrap().is_empty());
    step(&mut page, &store, card.text(), OperatorEvent::Look);
    step(&mut page, &store, "", OperatorEvent::Add);
    assert_eq!(page.rows.len(), 1);
    assert_eq!((page.rows[0].address.as_str(), page.rows[0].test), (TEST, true));
    // Another operator's card under this link is refused.
    step(&mut page, &store, "", OperatorEvent::Typed(card.link()));
    step(&mut page, &store, test_cluster(TEST).unwrap().text(), OperatorEvent::Look);
    assert!(page.offered.is_none() && page.error != Text::default());
}

#[test]
fn the_test_cluster_is_one_press_on_and_a_question_off() {
    let dir = TempDir::new("azdrive-operators-test");
    let store = store(&dir);
    let mut page = OperatorsPage::default();
    step(&mut page, &store, "", OperatorEvent::UseTest(TEST.into()));
    step(&mut page, &store, "", OperatorEvent::UseTest(TEST.into()));
    assert_eq!(page.rows.len(), 1);
    let first = page.rows[0].id.clone();
    step(&mut page, &store, "", OperatorEvent::UseTest("http://127.0.0.1:18081".into()));
    assert_eq!(page.rows.len(), 1, "another address takes the place of the first");
    assert_ne!(page.rows[0].id, first);
    step(&mut page, &store, "", OperatorEvent::UseTest("https://token.example.com".into()));
    assert!(page.error != Text::default() && page.rows.len() == 1);

    let id = page.rows[0].id.clone();
    step(&mut page, &store, "", OperatorEvent::Remove(id, vec!["Photos".into()]));
    assert!(page.leaving.is_some() && store.list().unwrap().len() == 1);
    step(&mut page, &store, "", OperatorEvent::RemoveNow);
    assert!(page.rows.is_empty() && store.list().unwrap().is_empty());
}

#[test]
fn a_drives_way_is_its_operators_or_a_question() {
    use azul_storage::config::{DriveAuth, DriveLocation};

    let dir = TempDir::new("azdrive-operators-way");
    let store = store(&dir);
    let card = test_cluster(TEST).unwrap();
    let mut entry = DriveEntry {
        id: "d_1".into(),
        name: "Photos".into(),
        location: DriveLocation::S3 {
            endpoint: "http://127.0.0.1:9000".into(),
            region: "eu".into(),
            bucket: "d-1".into(),
            path_style: true,
            auth: DriveAuth::Azlin {
                drive_id: "d_1".into(),
                account_url: String::new(),
                encrypted: false,
                key_id: None,
            },
        },
    };
    let azlins = way_of(&entry, "https://token.azlin.io", &store).unwrap();
    assert!(azlins.operator.is_none() && azlins.token_url == "https://token.azlin.io");
    entry.set_operator(card.id());
    let problem = way_of(&entry, "https://token.azlin.io", &store).err().unwrap();
    assert!(matches!(problem, OperatorProblem::NotAdded { .. }));
    assert_ne!(problem_text(&problem), Text::default());
    store.add(&card).unwrap();
    let way = way_of(&entry, "https://token.azlin.io", &store).unwrap();
    assert!(way.operator == Some(card) && way.token_url == TEST);
}
