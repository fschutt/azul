//! The first page's storage question: what the two fields take, what goes into the shared config
//! and what stays out, and that the welcome page has the fields. No window.

use azul::prelude::*;
use azul_appkit::azlin_config::AzlinConfig;

use crate::{
    model::{self, StorageAnswer},
    storage::{self, Field},
    wizard, Manager,
};

fn answer(server: Option<&str>, drive: Option<&str>) -> StorageAnswer {
    StorageAnswer {
        server: server.map(str::to_string),
        team_drive: drive.map(str::to_string),
    }
}

#[test]
fn an_empty_storage_server_is_azlin_storage_and_a_bare_host_gets_https() {
    assert_eq!(model::server_from_text(""), Ok(None));
    assert_eq!(model::server_from_text("   "), Ok(None));
    assert_eq!(
        model::server_from_text("storage.example.com"),
        Ok(Some("https://storage.example.com".to_string()))
    );
    assert_eq!(
        model::server_from_text(" https://storage.example.com/ "),
        Ok(Some("https://storage.example.com".to_string()))
    );
}

#[test]
fn a_storage_server_that_is_no_web_address_is_not_kept_and_says_why() {
    for text in ["two words", "ftp://storage.example.com", "https://a b.example.com"] {
        assert_eq!(
            model::server_from_text(text),
            Err("azworkspace-storage-server-invalid"),
            "{text}"
        );
    }
}

#[test]
fn a_team_drive_id_has_letters_digits_hyphens_and_underscores_up_to_64() {
    assert_eq!(model::team_drive_from_text(""), Ok(None));
    assert_eq!(
        model::team_drive_from_text(" team_7-a "),
        Ok(Some("team_7-a".to_string()))
    );
    for text in ["has space", "slash/drive", "ümlaut"] {
        assert_eq!(
            model::team_drive_from_text(text),
            Err("azworkspace-storage-drive-invalid"),
            "{text}"
        );
    }
    assert!(model::team_drive_from_text(&"a".repeat(64)).is_ok());
    assert!(model::team_drive_from_text(&"a".repeat(65)).is_err());
}

#[test]
fn the_answer_goes_into_the_config_and_comes_back_and_the_other_keys_stay() {
    let (mut config, problem) = AzlinConfig::parse(r#"{"currentTheme": "flora", "other": {"a": 1}}"#);
    assert_eq!(problem, None);
    let given = answer(Some("https://storage.example.com"), Some("team-1"));
    model::write_storage(&mut config, &given);
    let text = config.to_json();
    let (again, _) = AzlinConfig::parse(&text);
    assert_eq!(model::read_storage(&again), given);
    assert!(text.contains("\"other\""), "{text}");
    assert!(text.contains("flora"), "{text}");
}

#[test]
fn a_skipped_question_leaves_no_trace_and_an_undone_answer_removes_its_key() {
    let (mut config, _) = AzlinConfig::parse("{}");
    model::write_storage(&mut config, &StorageAnswer::default());
    assert!(!config.to_json().contains("workspace"));
    model::write_storage(&mut config, &answer(None, Some("team-1")));
    assert!(config.to_json().contains("team_drive"));
    model::write_storage(&mut config, &StorageAnswer::default());
    assert!(!config.to_json().contains("workspace"));
    assert_eq!(model::read_storage(&config), StorageAnswer::default());
}

#[test]
fn a_record_that_is_not_text_is_not_an_answer() {
    let (config, _) = AzlinConfig::parse(r#"{"workspace": {"storage": 5, "team_drive": ""}}"#);
    assert_eq!(model::read_storage(&config), StorageAnswer::default());
    let (config, _) = AzlinConfig::parse(r#"{"workspace": "x"}"#);
    assert_eq!(model::read_storage(&config), StorageAnswer::default());
}

#[test]
fn a_field_changes_only_its_own_part_of_the_answer() {
    let kept = answer(Some("https://storage.example.com"), None);
    let with_drive = storage::changed(&kept, Field::Drive, "team-2").unwrap();
    assert_eq!(with_drive, answer(Some("https://storage.example.com"), Some("team-2")));
    let without_server = storage::changed(&with_drive, Field::Server, "").unwrap();
    assert_eq!(without_server, answer(None, Some("team-2")));
    assert_eq!(
        storage::changed(&kept, Field::Drive, "no good"),
        Err("azworkspace-storage-drive-invalid")
    );
}

#[test]
fn the_answer_is_one_line_for_scripts() {
    assert_eq!(
        storage::describe(&answer(None, Some("team-1"))),
        "AZWORKSPACE_STORAGE server=- drive=team-1"
    );
}

#[test]
fn the_welcome_page_asks_where_the_storage_is_and_a_failed_write_is_told_under_the_fields() {
    let _words = crate::l10n::in_english();
    let (config, _) = AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true}}"#);
    let mut m = Manager::for_test(
        std::path::PathBuf::from("/tmp/azlin-test/config.json"),
        config.updates,
    );
    let app = RefAny::new(0u8);
    let dom = crate::ws_flow::frame(&app, false, wizard::flow_page(&m, &app));
    assert!(crate::has_id(&dom, "workspace-storage-server"));
    assert!(crate::has_id(&dom, "workspace-storage-drive"));
    assert!(crate::has_id(&dom, "workspace-storage-help"));
    storage::saved(&mut m, Err("could not write".to_string()));
    assert_eq!(m.storage_save, storage::Save::Failed("could not write".to_string()));
}

/// The disk was full; there is room again, and Enter in the same field took the error away and wrote nothing.
#[test]
fn an_answer_that_could_not_be_written_is_written_with_the_next_enter() {
    use storage::{taken, Save, Taken};
    let (kept, other) = (answer(None, Some("team-1")), answer(None, Some("team-2")));
    assert_eq!(taken(&kept, &Save::Failed("no room".to_string()), &kept), Taken::Write);
    for save in [Save::Nothing, Save::Runs, Save::Done] {
        assert_eq!(taken(&kept, &save, &kept), Taken::Same, "{save:?}");
        assert_eq!(taken(&kept, &save, &other), Taken::Write, "{save:?}");
    }
}
