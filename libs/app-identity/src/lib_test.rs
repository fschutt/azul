use std::path::Path;

use super::*;

static NOTES: &str = "schema = 1\n\n[app]\nslug = \"notes\"   # x\nbundle_id = \"io.azlin.notes\"   # one scheme\n\n[name]\nen = \"Azlin Notes\"\nde = \"Azlin Notizen\"\n\n[subtitle]\nen = \"no\"\nfr = \"non\"\n";

#[test]
fn the_id_and_the_names_come_from_their_own_tables() {
    let app = AppIdentity::new(NOTES, &[]);
    assert_eq!(app.id(), "io.azlin.notes");
    assert_eq!((app.name("en"), app.name("de"), app.name("fr")), ("Azlin Notes", "Azlin Notizen", "Azlin Notes"));
    assert_eq!(AppIdentity::new("[name]\nbundle_id = \"x\"\n", &[]).id(), "");
}

#[test]
fn every_app_of_the_repository_reads_with_this_reader() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps");
    let mut seen = 0;
    for dir in std::fs::read_dir(root).expect("apps/").flatten() {
        let Ok(text) = std::fs::read_to_string(dir.path().join("app.toml")) else {
            continue;
        };
        let text: &'static str = text.leak();
        let app = AppIdentity::new(text, &[]);
        assert!(app.id().starts_with("io.azlin."), "{:?}", dir.path());
        assert!(app.name("en").starts_with("Azlin ") && app.name("de").starts_with("Azlin "), "{:?}", dir.path());
        let icon = std::fs::read(dir.path().join("icon.png")).expect("the icon of a bare program");
        assert_eq!(icon[..8], *b"\x89PNG\r\n\x1a\n", "{:?}", dir.path());
        seen += 1;
    }
    assert!(seen > 30, "{seen}");
}

#[test]
fn a_program_inside_an_app_folder_leaves_the_icon_to_it() {
    assert!(is_in_macos_app(Path::new("/Applications/Azlin Notes.app/Contents/MacOS/AzNotes")));
    assert!(!is_in_macos_app(Path::new("/Users/a/Downloads/AzNotes-macos")));
    assert!(!is_in_macos_app(Path::new("/opt/x/Contents/MacOS/AzNotes")));
    assert!(!is_in_macos_app(Path::new("AzNotes")));
}

#[test]
fn the_picture_of_an_app_is_read_and_registered_and_a_broken_one_is_left_out() {
    let mut config = AppConfig::create();
    assert!(!AppIdentity::new(NOTES, b"no picture").register_icon(&mut config));
    assert!(!config.icon_provider.has_icon(ICON));
    let png = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/notes/icon.png")).expect("icon.png").leak();
    assert!(AppIdentity::new(NOTES, png).register_icon(&mut config));
    assert!(config.icon_provider.has_icon(ICON));
}

/// The certificates a config trusts; none when it trusts nothing.
fn trusted(config: &AppConfig) -> Vec<String> {
    match config.trust_roots.get_certificates_pem() {
        azul::error::ResultStringVecString::Ok(pems) => pems.as_ref().iter().map(|pem| pem.as_str().trim().to_string()).collect(),
        azul::error::ResultStringVecString::Err(_) => Vec::new(),
    }
}

#[test]
fn a_config_trusts_what_the_shared_config_says() {
    let dir = azul_storage::testing::TempDir::new("app-trust");
    let file = dir.path().join("config.json");
    let var = file.display().to_string();
    let with = |config: AppConfig| trusted(&trusting(config, Some(&var), None));
    let public = trusted(&AppConfig::create());
    assert!(public.len() > 50, "{}", public.len());
    assert_eq!(trusted(&trusting(AppConfig::create(), None, None)), public, "no home, no file: the public roots");
    assert_eq!(with(AppConfig::create()), public, "none written yet");
    // a public one is taken out: no app trusts it, whatever the app itself put into its config
    std::fs::write(dir.path().join("blocked.pem"), &public[0]).unwrap();
    std::fs::write(&file, r#"{"trust":{"distrusted_roots":["blocked.pem"]}}"#).unwrap();
    for config in [AppConfig::create(), AppConfig::create().with_trust_roots(TrustRoots::public_roots())] {
        let left = with(config);
        assert!(left.len() == public.len() - 1 && !left.contains(&public[0]), "{} of {}", left.len(), public.len());
    }
    // only a company's own
    std::fs::write(&file, r#"{"trust":{"pinned_roots":["blocked.pem"]}}"#).unwrap();
    assert_eq!(with(AppConfig::create()), [public[0].clone()]);
    // what cannot be read trusts nothing
    for broken in ["{ no config", r#"{"trust":{"pinned_roots":["gone.pem"]}}"#, r#"{"trust":"all"}"#] {
        std::fs::write(&file, broken).unwrap();
        assert!(with(AppConfig::create()).is_empty(), "{broken}");
    }
}

/// An app says nothing about it, and its interface is a frame.
#[test]
fn the_interface_of_an_app_cannot_be_selected() {
    assert_eq!(AppConfig::create().user_select, StyleUserSelect::Auto, "azul's default is a browser's");
    assert_eq!(with_a_frame(AppConfig::create()).user_select, StyleUserSelect::None);
}
