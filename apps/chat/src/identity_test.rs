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
