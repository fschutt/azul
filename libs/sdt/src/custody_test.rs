use std::cell::{Cell, RefCell};

use azul_crypto::rng::testing::SeqRng;

use super::*;

fn rng() -> SeqRng {
    SeqRng::counting(1, 256)
}

/// A shelf in memory that counts what is asked of it.
#[derive(Default)]
struct Memory {
    text: RefCell<Option<String>>,
    reads: Cell<usize>,
    writes: Cell<usize>,
    holds: Cell<usize>,
    /// What the shelf answers instead of working.
    refuse: RefCell<Option<ShelfError>>,
    /// A shelf that takes the text and gives back something else.
    forgetful: bool,
}

impl Memory {
    fn holding(text: &str) -> Memory {
        Memory { text: RefCell::new(Some(text.to_string())), ..Memory::default() }
    }

    fn refusing(error: ShelfError) -> Memory {
        Memory { refuse: RefCell::new(Some(error)), ..Memory::default() }
    }
}

impl KeyShelf for Memory {
    fn get(&self) -> Result<Option<Zeroizing<String>>, ShelfError> {
        self.reads.set(self.reads.get() + 1);
        if let Some(error) = self.refuse.borrow().clone() {
            return Err(error);
        }
        Ok(self.text.borrow().clone().map(Zeroizing::new))
    }

    fn put(&self, text: &str) -> Result<(), ShelfError> {
        self.writes.set(self.writes.get() + 1);
        if let Some(error) = self.refuse.borrow().clone() {
            return Err(error);
        }
        *self.text.borrow_mut() = Some(if self.forgetful { "something else".to_string() } else { text.to_string() });
        Ok(())
    }

    fn hold(&self) -> Result<Box<dyn Any>, ShelfError> {
        self.holds.set(self.holds.get() + 1);
        Ok(Box::new(()))
    }
}

#[test]
fn keys_on_the_shelf_are_read_and_nothing_is_written() {
    let keys = OwnerKeys::generate(Suite::V1, &mut rng()).unwrap();
    let shelf = Memory::holding(&keys.to_text());
    let found = owner_keys(&shelf, true, &mut rng()).unwrap();
    assert_eq!(found.publisher(), keys.publisher());
    assert_eq!((shelf.reads.get(), shelf.writes.get(), shelf.holds.get()), (1, 0, 0));
}

#[test]
fn without_keys_and_without_create_the_answer_is_missing_and_nothing_is_written() {
    let shelf = Memory::default();
    assert_eq!(owner_keys(&shelf, false, &mut rng()).unwrap_err(), Custody::Missing);
    assert_eq!((shelf.writes.get(), shelf.holds.get()), (0, 0));
    assert!(shelf.text.borrow().is_none());
}

#[test]
fn keys_are_made_once_under_a_hold_and_read_back() {
    let shelf = Memory::default();
    let made = owner_keys(&shelf, true, &mut rng()).unwrap();
    assert_eq!(shelf.holds.get(), 1);
    assert_eq!(shelf.writes.get(), 1);
    let text = shelf.text.borrow().clone().unwrap();
    assert!(text.starts_with("azproxy-owner-key 1\nsuite 3\n"), "the text is versioned, and the keys are made under the newest suite");
    // the second call finds them: no hold, no write
    let again = owner_keys(&shelf, true, &mut SeqRng::counting(9, 256)).unwrap();
    assert_eq!(again.publisher(), made.publisher());
    assert_eq!((shelf.holds.get(), shelf.writes.get()), (1, 1));
}

#[test]
fn a_shelf_that_does_not_give_the_keys_back_is_an_error_not_a_lost_key() {
    let shelf = Memory { forgetful: true, ..Memory::default() };
    // what the forgetful shelf returns is no key file, so reading it back says it is damaged or not kept
    let error = owner_keys(&shelf, true, &mut rng()).unwrap_err();
    assert_eq!(error, Custody::NotKept, "{error}");
}

#[test]
fn a_shelf_that_refuses_says_why_and_the_words_name_no_value() {
    for error in [ShelfError::Deferred, ShelfError::Denied, ShelfError::Unavailable, ShelfError::Failed("locked".to_string())] {
        let shelf = Memory::refusing(error.clone());
        let got = owner_keys(&shelf, true, &mut rng()).unwrap_err();
        assert_eq!(got, Custody::Shelf(error.clone()));
        assert!(!got.to_string().is_empty());
        assert_eq!(shelf.writes.get(), 0, "nothing is written to a shelf that refuses");
    }
}

#[test]
fn a_damaged_text_on_the_shelf_is_named_and_never_replaced() {
    let shelf = Memory::holding("azproxy-owner-key 1\nsuite 1\nroot nothex\n");
    let error = owner_keys(&shelf, true, &mut rng()).unwrap_err();
    assert!(matches!(error, Custody::Damaged(_)), "{error:?}");
    assert_eq!(shelf.writes.get(), 0, "a damaged key is not overwritten by a new one");
    assert!(shelf.text.borrow().as_deref().unwrap().contains("nothex"));
    let unknown = Memory::holding("something else entirely");
    assert!(matches!(owner_keys(&unknown, true, &mut rng()).unwrap_err(), Custody::Damaged(_)));
}

#[test]
fn keep_puts_the_keys_and_reads_them_back() {
    let keys = OwnerKeys::generate(Suite::V1, &mut rng()).unwrap();
    let shelf = Memory::default();
    keep(&shelf, &keys).unwrap();
    let text = keys.to_text();
    assert_eq!(shelf.text.borrow().as_deref(), Some(text.as_str()));
    assert_eq!((shelf.writes.get(), shelf.reads.get()), (1, 1));
}

#[test]
fn the_service_and_the_item_are_the_ones_every_program_uses() {
    assert_eq!(OWNER_SERVICE, "io.azlin.azproxy");
    assert_eq!(OWNER_ITEM, "owner-key");
}
