use crate::{
    catalog::{CATALOG, KEV_0_6B, KEV_0_6B_GGUF, QWEN3_0_6B},
    page::{intro_key, keys, language_key_of, pressed, rows, size_text, Active, Button, RowState, Settings, MAX_IDLE_MINUTES},
    store::ModelStore,
    testdir::TestDir,
};

#[test]
fn sizes_are_read_in_powers_of_ten_with_the_unit_as_a_key() {
    let t = |b| {
        let s = size_text(b);
        (s.number, s.unit_key)
    };
    assert_eq!(t(999), ("999".to_string(), "ai-unit-b"));
    assert_eq!(t(2_267), ("2".to_string(), "ai-unit-kb"));
    assert_eq!(t(375_072_151), ("375".to_string(), "ai-unit-mb"));
    assert_eq!(t(1_107_409_472), ("1.1".to_string(), "ai-unit-gb"));
    assert_eq!(t(2_497_280_256), ("2.5".to_string(), "ai-unit-gb"));
    assert_eq!(t(0), ("0".to_string(), "ai-unit-b"));
}

#[test]
fn an_empty_store_lists_every_model_with_a_download_button_only() {
    let dir = TestDir::new("page-empty");
    let store = ModelStore::at(dir.path());
    let list = rows(&store, &[], None);
    assert_eq!(list.len(), CATALOG.len());
    for row in &list {
        assert_eq!(row.state, RowState::NotInstalled);
        assert_eq!(row.buttons, vec![Button::Download]);
        assert!(row.download_bytes > 0 && row.ram_mb > 0);
        assert!(row.too_big.is_none(), "no memory figure given, no note");
    }
    assert_eq!(list[0].model_id, CATALOG[0].id, "the order of the catalog");
}

#[test]
fn a_running_download_shows_pause_or_resume_and_cancel() {
    let dir = TestDir::new("page-running");
    let store = ModelStore::at(dir.path());
    let running = Active { model_id: QWEN3_0_6B.id, done: 100, total: 1000, paused: false };
    let list = rows(&store, &[running], None);
    let row = list.iter().find(|r| r.model_id == QWEN3_0_6B.id).expect("the row");
    assert_eq!(row.state.key(), "ai-state-downloading");
    assert_eq!(row.buttons, vec![Button::Pause, Button::Cancel]);
    let paused = rows(&store, &[Active { paused: true, ..running }], None);
    let row = paused.iter().find(|r| r.model_id == QWEN3_0_6B.id).expect("the row");
    assert_eq!(row.state.key(), "ai-state-paused");
    assert_eq!(row.buttons, vec![Button::Resume, Button::Cancel]);
    assert!(matches!(row.state, RowState::Downloading { total, .. } if total >= QWEN3_0_6B.total_bytes()), "the catalog's size when the app knows less");
}

#[test]
fn a_partial_model_offers_resume_and_delete_and_an_installed_one_check_and_delete() {
    let dir = TestDir::new("page-partial");
    let store = ModelStore::at(dir.path());
    let model_dir = store.dir(&QWEN3_0_6B);
    std::fs::create_dir_all(&model_dir).expect("mkdir");
    std::fs::write(model_dir.join("tokenizer.json.partial"), vec![0u8; 100]).expect("write");
    let list = rows(&store, &[], None);
    let row = list.iter().find(|r| r.model_id == QWEN3_0_6B.id).expect("the row");
    assert!(matches!(row.state, RowState::Partial { done: 100, .. }), "{:?}", row.state);
    assert_eq!(row.buttons, vec![Button::Resume, Button::Delete]);
    assert_eq!(row.state.key(), "ai-state-partial");
}

#[test]
fn a_model_that_does_not_fit_the_free_memory_carries_a_note() {
    let dir = TestDir::new("page-ram");
    let store = ModelStore::at(dir.path());
    let list = rows(&store, &[], Some(500));
    assert!(list.iter().any(|r| r.too_big.is_some_and(|n| n.key == "ai-limit-ram")));
    let big = rows(&store, &[], Some(64_000));
    assert!(big.iter().all(|r| r.too_big.is_none()));
}

#[test]
fn the_two_settings_have_a_computer_and_a_phone_default_and_a_read_file_is_capped_not_refused() {
    assert_eq!(Settings::DESKTOP, Settings { idle_minutes: 10, only_charging: false });
    assert_eq!(Settings::PHONE, Settings { idle_minutes: 2, only_charging: true });
    assert_eq!(Settings::DESKTOP.capped().1, None);
    let (low, note) = Settings { idle_minutes: 0, only_charging: false }.capped();
    assert_eq!(low.idle_minutes, 1);
    assert_eq!(note.map(|n| (n.key, n.asked, n.used)), Some(("ai-limit-idle", 0, 1)));
    let (high, note) = Settings { idle_minutes: 100_000, only_charging: true }.capped();
    assert_eq!((high.idle_minutes, high.only_charging), (MAX_IDLE_MINUTES, true));
    assert_eq!(note.map(|n| n.used), Some(u64::from(MAX_IDLE_MINUTES)));
}

#[test]
fn the_keys_of_the_page_are_unique_ai_keys_and_include_every_model_name() {
    let all = keys();
    let mut sorted = all.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), all.len(), "a key twice");
    assert!(all.iter().all(|k| k.starts_with("ai-")));
    for spec in CATALOG {
        assert!(all.contains(&spec.name_key), "{}", spec.name_key);
    }
    for button in [Button::Download, Button::Pause, Button::Resume, Button::Cancel, Button::Check, Button::Delete] {
        assert!(all.contains(&button.key()), "{}", button.key());
    }
    for state in [RowState::NotInstalled, RowState::Installed, RowState::Damaged, RowState::Partial { done: 0, total: 1 }] {
        assert!(all.contains(&state.key()), "{}", state.key());
    }
}

#[test]
fn an_installed_model_offers_check_and_delete_and_a_damaged_one_only_delete() {
    let dir = TestDir::new("page-installed");
    let store = ModelStore::at(dir.path());
    let model_dir = store.dir(&QWEN3_0_6B);
    for f in QWEN3_0_6B.files {
        let path = model_dir.join(f.name);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        // sparse files of the catalog's sizes: the store's status looks at sizes, it hashes nothing
        std::fs::File::create(&path).expect("create").set_len(f.bytes).expect("size");
    }
    std::fs::write(model_dir.join("MANIFEST.json"), "{}").expect("manifest");
    let list = rows(&store, &[], None);
    let row = list.iter().find(|r| r.model_id == QWEN3_0_6B.id).expect("the row");
    assert_eq!(row.state, RowState::Installed);
    assert_eq!(row.buttons, vec![Button::Check, Button::Delete]);
    std::fs::File::create(model_dir.join(QWEN3_0_6B.files[0].name)).expect("truncate");
    let list = rows(&store, &[], None);
    let row = list.iter().find(|r| r.model_id == QWEN3_0_6B.id).expect("the row");
    assert_eq!(row.state, RowState::Damaged);
    assert_eq!(row.buttons, vec![Button::Delete]);
}

/// The ONNX file of Kev was offered once and no runtime reads it. A device that has it can delete it, and is offered nothing else of it.
#[test]
fn a_model_that_is_offered_no_more_can_only_be_deleted() {
    let dir = TestDir::new("page-leftover");
    let store = ModelStore::at(dir.path());
    assert!(rows(&store, &[], None).iter().all(|r| r.model_id != KEV_0_6B.id), "it is not offered");
    let folder = store.dir(&KEV_0_6B);
    std::fs::create_dir_all(&folder).expect("mkdir");
    std::fs::write(folder.join("config.json"), vec![0u8; 100]).expect("write");
    let list = rows(&store, &[], Some(1));
    let left = list.iter().find(|r| r.model_id == KEV_0_6B.id).expect("the files are there");
    assert_eq!(left.buttons, vec![Button::Delete]);
    assert!(left.too_big.is_none() && left.quality_key == Some("ai-model-unused"));
    assert!(keys().contains(&left.name_key), "the page can say its name");
}

#[test]
fn a_model_for_one_language_says_so_and_one_for_many_says_nothing() {
    assert_eq!(language_key_of(&KEV_0_6B_GGUF), Some("ai-language-english"));
    assert!(CATALOG.iter().filter(|m| m.languages.len() > 1).all(|m| language_key_of(m).is_none()));
    assert!(keys().contains(&"ai-language-english"));
}

/// The page's handler looks a press up with `pressed`. The row of a model that is offered no more had a Delete that found nothing.
#[test]
fn every_button_of_every_row_finds_its_model_and_the_old_one_can_only_go() {
    let dir = TestDir::new("page-pressed");
    let store = ModelStore::at(dir.path());
    crate::sample::write_installed(&store, &KEV_0_6B).expect("the old files");
    for row in rows(&store, &[], None) {
        for button in &row.buttons {
            assert_eq!(pressed(row.model_id, *button).map(|spec| spec.id), Some(row.model_id), "{} {button:?}", row.model_id);
        }
    }
    for button in [Button::Download, Button::Resume, Button::Pause, Button::Cancel, Button::Check] {
        assert!(pressed(KEV_0_6B.id, button).is_none(), "{button:?} of a model nobody offers");
    }
    assert!(pressed("no-such-model", Button::Delete).is_none());
    let old = pressed(KEV_0_6B.id, Button::Delete).expect("the old model");
    store.delete(old).expect("deleted");
    assert!(store.leftovers().is_empty() && rows(&store, &[], None).iter().all(|r| r.model_id != KEV_0_6B.id));
}

#[test]
fn the_first_line_promises_what_the_catalog_has() {
    let sorts = CATALOG.iter().any(|spec| spec.role == crate::catalog::Role::Classifier);
    assert_eq!(intro_key() == "ai-page-intro", sorts);
    assert!(keys().contains(&intro_key()) && keys().contains(&"ai-model-unused"));
}
