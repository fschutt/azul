use std::sync::Arc;

use azcloud_kit::operators::test_cluster;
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
    if let Some(work) = page.on(event, &[]) {
        assert!(page.busy);
        let served = served.to_string();
        let known = KnownOperators::default();
        page.done(work.run(store, &known, &move |trust| Box::new(Serves(served.clone(), trust.clone()))));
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
fn an_operator_goes_after_a_question_that_names_its_drives() {
    let dir = TempDir::new("azdrive-operators-gone");
    let store = store(&dir);
    let known = KnownOperators::default();
    let no_network = |_: &OperatorTrust| -> Box<dyn Transport> { panic!("nothing is asked of the network") };
    let card = test_cluster(TEST).unwrap();
    let id = card.id().to_string();
    let added = OperatorWork::Add(Box::new(card)).run(&store, &known, &no_network);
    assert!(matches!(&added, OperatorDone::Added { id: of, rows: Ok(rows) } if *of == id && rows.len() == 1), "{added:?}");
    assert!(known.get(&id).is_some());

    let mut page = OperatorsPage::default();
    page.done(added);
    let drives = [(id.clone(), String::from("Photos")), (String::from("another"), String::from("Letters"))];
    assert!(page.on(OperatorEvent::Remove(id.clone()), &drives).is_none());
    assert_eq!(page.leaving.as_ref().map(|(_, drives)| drives.clone()), Some(vec![String::from("Photos")]));
    assert_eq!(store.list().unwrap().len(), 1, "asked, not removed");
    let work = page.on(OperatorEvent::RemoveNow, &drives).expect("the press starts the work");
    page.done(work.run(&store, &known, &no_network));
    assert!(page.rows.is_empty() && store.list().unwrap().is_empty() && known.get(&id).is_none());
}

#[test]
fn while_work_is_under_way_no_other_press_counts() {
    let mut page = OperatorsPage::default();
    assert!(page.on(OperatorEvent::Open, &[]).is_some());
    assert!(page.on(OperatorEvent::Open, &[]).is_none() && page.busy);
    assert!(page.on(OperatorEvent::Typed(String::from("a")), &[]).is_none());
    assert_eq!(page.typed, "a");
}
