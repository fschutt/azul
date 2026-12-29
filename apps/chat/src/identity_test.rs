use super::*;
use azul_appkit::args::AppArgs;
use azul_chat_core::space::{Space, SpaceKind};

fn folder(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("azchat-{name}-{}", azul_room_core::crypto::new_message_id().expect("random")))
}

fn key(of: &str) -> SealKey {
    SealKey::derive(of.as_bytes(), STORE_PURPOSE).expect("a key")
}

fn app_at(root: &std::path::Path) -> ChatApp {
    let mut app = ChatApp::new(RefAny::new(()), &AppArgs::default());
    app.data_root = root.to_path_buf();
    app
}

/// A list of conversations sealed under the device's key.
fn with_a_list(root: &std::path::Path) -> Vec<u8> {
    let store = Store::open(root, key("the device's"), "dev-a").expect("a store");
    let mut index = azul_chat_core::space::Index::default();
    index.put(Space::new(&azul_chat_core::sample::room_id(1), SpaceKind::Channel, "general"));
    store.write_index(&index).expect("written");
    std::fs::read(root.join("chat").join("spaces.sealed")).expect("the file")
}

/// The keyring said no, a key was made for this run, the person made a team: the list of every conversation was written over.
#[test]
fn a_key_for_one_run_writes_nothing() {
    let _words = crate::l10n::in_english();
    let root = folder("session");
    let kept = with_a_list(&root);
    let mut app = app_at(&root);
    ready(&mut app, Identity::generate().expect("a key"), Source::Session(azul_appkit::phrase::Text::plain(String::from("refused"))));
    assert!(app.store.is_none());
    crate::actions::save_index(&mut app);
    assert_eq!(std::fs::read(root.join("chat").join("spaces.sealed")).expect("still there"), kept);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_list_that_does_not_read_is_put_aside_and_never_written_over() {
    let _words = crate::l10n::in_english();
    let root = folder("aside");
    let kept = with_a_list(&root);
    let mut app = app_at(&root);
    app.store = Store::open(&root, key("another"), "dev-b").ok();
    read_store(&mut app);
    assert!(app.store.is_some() && !app.notice.is_empty(), "it is said, and the window works");
    crate::actions::save_index(&mut app);
    assert_eq!(std::fs::read(root.join("chat").join("spaces-1.unread")).expect("put aside"), kept);
    let _ = std::fs::remove_dir_all(&root);
}

/// A message is one file: the list of the conversations is not written for it, and the next start puts them in the same order.
#[test]
fn a_message_writes_no_list_and_the_next_start_knows_when_it_was() {
    let _words = crate::l10n::in_english();
    let root = folder("one-file");
    let kept = with_a_list(&root);
    let started = || {
        let mut app = app_at(&root);
        app.store = Store::open(&root, key("the device's"), "dev-a").ok();
        read_store(&mut app);
        app
    };
    let room = azul_chat_core::sample::room_id(1);
    let mut app = started();
    assert!(app.write_in(&room, azul_room_core::entry::Entry::message("Hello", None, 0)).is_some());
    let active = app.index.find(&room).expect("the conversation").active;
    assert!(active > 0);
    assert_eq!(std::fs::read(root.join("chat").join("spaces.sealed")).expect("the list"), kept);
    assert_eq!(started().index.find(&room).expect("the conversation").active, active);
    let _ = std::fs::remove_dir_all(&root);
}

/// The app that people install takes no key from a file that a variable names: the variable could stand in a shell profile, and the
/// chat would sign as somebody else without the keyring being asked.
#[test]
fn a_shipped_build_does_not_read_the_name_of_a_key_file() {
    let asked = std::cell::RefCell::new(Vec::new());
    let var = |name: &str| {
        asked.borrow_mut().push(name.to_string());
        Some(String::from("/tmp/somebody.identity"))
    };
    assert_eq!(identity_file_in(false, &var), None);
    assert!(asked.borrow().is_empty(), "read: {:?}", asked.borrow());
}

#[test]
fn a_test_build_takes_the_key_file_and_an_empty_name_is_none() {
    assert_eq!(identity_file_in(true, &|_| Some(String::from("/tmp/ada.identity"))).as_deref(), Some("/tmp/ada.identity"));
    assert_eq!(identity_file_in(true, &|_| Some(String::new())), None);
    assert_eq!(identity_file_in(true, &|_| None), None);
}

/// The same with the variable really set in this process: what the function that the app calls answers in this build.
#[test]
fn this_process_answers_as_its_build_does() {
    std::env::set_var("AZCHAT_IDENTITY_FILE", "/tmp/ada.identity");
    let file = identity_file();
    std::env::remove_var("AZCHAT_IDENTITY_FILE");
    assert_eq!(file.is_some(), cfg!(feature = "test-hooks"));
}
