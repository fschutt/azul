use azworkspace_core::{
    access::model::Place,
    admin_model::Who,
    secret_stores::StoreError,
    secret_stores_fake::FakeStores,
};

use super::*;
use crate::ws_site_backend::SampleSite;

const NOW: u64 = 1_800_000_000;
const HOST: &str = "shop.example.net";

/// Ben made the first key, which went into the store; the second is of the owner.
fn world() -> (KeyWorld, Arc<FakeStores>, Take) {
    let site = Arc::new(SampleSite::new(NOW, false));
    let stores = Arc::new(FakeStores::sample());
    let first = site.deploy_keys("main", HOST).unwrap().keys[0].id.clone();
    site.deploy_key_rotate("main", HOST, &first, "ac-ben").unwrap();
    let key = site.deploy_keys("main", HOST).unwrap().keys[0].clone();
    let at = StoredKey { key: key.id.clone(), store: "local".to_string(), secret: "AZPAGES_KEY".to_string(), repository: "azlin/site".to_string(), was: String::new() };
    let accounts = [("ac-ben".to_string(), "person-2".to_string())].into();
    let take = Take { place: Place::DeployKeys { host: HOST.to_string(), network: "main".to_string() }, person: Who { id: "person-2".to_string(), address: None }, items: vec![Ref::new(RefKind::DeployKey, key.id, "")], whole: true };
    (KeyWorld { site, stores: stores.clone(), accounts, stored: vec![at], needed: Vec::new(), by: "ac-anna".to_string() }, stores, take)
}

fn keys(world: &KeyWorld) -> Vec<Key> {
    world.site.deploy_keys("main", HOST).unwrap().keys
}

#[test]
fn the_look_names_who_made_a_key_and_leaves_ended_ones_out() {
    let _words = crate::l10n::in_english();
    let (world, _, _) = world();
    let seen = look(&world, HOST, "main", NOW).unwrap();
    assert_eq!(seen.entries.iter().map(|e| e.person.as_deref()).collect::<Vec<_>>(), [Some("person-2"), None], "the third has ended");
    assert!(seen.entries[0].item.label.starts_with("GitHub previews, last used "), "{}", seen.entries[0].item.label);
}

#[test]
fn a_yes_puts_a_new_key_where_the_old_one_was() {
    let (world, stores, take_it) = world();
    let before = keys(&world)[0].clone();
    let taken = take(&world, HOST, "main", &take_it).unwrap();
    let after = keys(&world)[0].clone();
    assert_eq!((taken.gone.len(), taken.left.len(), after.name.as_str(), after.until, after.by.as_str()), (1, 0, before.name.as_str(), before.until, "ac-anna"));
    assert_ne!(after.id, before.id);
    assert_eq!(keys(&world).len(), 3, "the keys of others stay, whatever `whole` says");
    let mut book = Book { stored_keys: world.stored.clone(), ..Book::default() };
    taken.marks.iter().for_each(|(old, mark)| note(&mut book, old, mark));
    assert_eq!(book.stored_keys, [StoredKey { key: after.id, was: before.id, ..world.stored[0].clone() }]);
    assert!(secrets_flow::overview(stores.as_ref()).secrets.iter().any(|secret| secret.name == "AZPAGES_KEY" && secret.scope.target == "azlin/site"));
    // Again is the same as once.
    let world = KeyWorld { stored: book.stored_keys.clone(), ..world };
    let again = take(&world, HOST, "main", &take_it).unwrap();
    assert!(again.gone.len() == 1 && again.marks.is_empty() && keys(&world).len() == 3);
}

#[test]
fn a_key_of_which_nobody_knows_the_place_is_stopped_and_asked_for() {
    for known in [false, true] {
        let (mut world, stores, take_it) = world();
        if known {
            // the store is known and takes nothing now
            stores.fail_once("put", StoreError::Unreachable);
        } else {
            world.stored.clear();
        }
        let name = keys(&world)[0].name.clone();
        let taken = take(&world, HOST, "main", &take_it).unwrap();
        assert!(keys(&world).iter().all(|key| key.name != name), "no key is left that nobody has");
        let mut book = Book { stored_keys: world.stored.clone(), ..Book::default() };
        taken.marks.iter().for_each(|(old, mark)| note(&mut book, old, mark));
        assert_eq!((book.needed_keys.len(), book.needed_keys[0].name.as_str(), book.needed_keys[0].may.as_str(), book.stored_keys.len()), (1, name.as_str(), "preview", 0));
        book.key_is_there(HOST, &name);
        assert!(book.needed_keys.is_empty());
    }
}

#[test]
fn a_try_whose_answer_was_lost_leaves_no_ci_without_a_word() {
    let (world, _, mut take_it) = world();
    let old = keys(&world)[0].clone();
    take_it.items = vec![Ref::new(RefKind::DeployKey, old.id.as_str(), format!("{}, never used", old.name))];
    // The servers took the new list, and the program ended before it noted anything.
    let new = world.site.deploy_key_rotate("main", HOST, &old.id, "ac-anna").unwrap().id;
    let taken = take(&world, HOST, "main", &take_it).unwrap();
    let mut book = Book { stored_keys: world.stored.clone(), ..Book::default() };
    taken.marks.iter().for_each(|(id, mark)| note(&mut book, id, mark));
    assert_eq!((book.needed_keys.len(), book.needed_keys[0].name.as_str()), (1, old.name.as_str()));
    // The sample keeps the last use with the row, so the new one is only stopped when it was never used.
    assert_eq!(keys(&world).iter().any(|key| key.id == new), old.last.is_some());
    // It is said once.
    let world = KeyWorld { needed: book.needed_keys.clone(), stored: book.stored_keys, ..world };
    assert!(take(&world, HOST, "main", &take_it).unwrap().marks.is_empty());
}

#[test]
fn a_place_that_answers_after_the_person_left_still_knows_what_they_made() {
    let _words = crate::l10n::in_english();
    let (mut world, _, _) = world();
    world.accounts = BTreeMap::new();
    assert!(look(&world, HOST, "main", NOW).unwrap().entries.iter().all(|entry| entry.person.is_none()));
    world.accounts = [("ac-ben".to_string(), "person-2".to_string())].into();
    assert!(look(&world, HOST, "main", NOW).unwrap().entries.iter().any(|entry| entry.person.as_deref() == Some("person-2")));
}
