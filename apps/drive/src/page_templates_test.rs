//! The table of templates: one row for each template of the shared table that a proxy can take, within its caps, with plain paths.

use super::*;

#[test]
fn the_table_is_within_its_caps_and_every_row_passes_the_check() {
    assert!(!OFFERS.is_empty() && OFFERS.len() <= MAX_TEMPLATES);
    for (index, row) in OFFERS.iter().enumerate() {
        let chosen = template(index).unwrap_or_else(|why| panic!("template {index}: {why:?}"));
        assert!(!chosen.template.files.is_empty() && chosen.template.files.len() <= MAX_FILES, "template {index}");
        assert!(row.name_key.starts_with("azdrive-template-") && row.folder_key == format!("{}-folder", row.name_key), "template {index}");
        assert!(files(&chosen, "My page").is_ok(), "template {index}");
    }
}

#[test]
fn the_rows_are_the_templates_of_the_shared_table_that_need_no_app_runner_in_its_order() {
    let offered: Vec<&str> = OFFERS.iter().map(|row| row.template).collect();
    let shared: Vec<&str> = templates::TEMPLATES.iter().filter(|template| !template.needs_runner).map(|template| template.name).collect();
    assert_eq!(offered, shared, "a template that is added to azlin-sdt is a row here, with its words in en.ftl and de.ftl");
}

#[test]
fn the_first_template_is_a_static_site_with_a_front_page_and_the_azproxy_json_that_names_its_host() {
    let chosen = template(0).unwrap();
    assert_eq!(chosen.offer.name_key, "azdrive-template-static");
    let made = files(&chosen, "My page").unwrap();
    let paths: Vec<&str> = made.iter().map(|(path, _)| path.as_str()).collect();
    assert!(paths.contains(&"azproxy.json") && paths.contains(&"index.html"), "{paths:?}");
    let text = &made.iter().find(|(path, _)| path == "azproxy.json").unwrap().1;
    assert!(text.contains("\"name\": \"My page\"") && text.contains("\"hosts\": [\"my-page.example.org\"]"), "{text}");
    assert!(!text.contains('@'), "every placeholder is filled in: {text}");
    assert!(made.iter().all(|(_, text)| !text.is_empty() && text.ends_with('\n')));
}

#[test]
fn a_folder_made_from_the_static_row_is_a_folder_that_the_packager_takes_and_names_the_example_host() {
    use azlin_sdt::{
        keys::OwnerKeys,
        pack::{pack, FixedLedger, Request, AZPROXY_VERSION},
        rng::OsRng,
        suite::Suite,
        Limits,
    };
    let owner = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let dir = azul_storage::testing::TempDir::new("azdrive-template");
    let folder = dir.path().join("site");
    for (path, text) in files(&template(0).unwrap(), "site").unwrap() {
        let target = folder.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, text).unwrap();
    }
    let out = dir.path().join("site.sdt");
    let request = Request { folder: &folder, out: &out, version: None, allow: &[], now: 1_800_000_000, until: None, generator: "azdrive test", program_version: AZPROXY_VERSION, browser: None };
    let made = pack(&request, &mut FixedLedger { site_id: [3; 16], highest: None }, &owner, &Limits::default(), &mut OsRng).unwrap();
    assert_eq!((made.hosts.as_slice(), made.version), (["site.example.org".to_string()].as_slice(), 1));
    assert!(made.warnings.iter().any(|line| line.contains("site.example.org is the example host of the templates")), "{:?}", made.warnings);
}

#[test]
fn a_number_that_is_no_template_is_refused_with_the_number() {
    assert_eq!(template(OFFERS.len()).err(), Some(Refused::Unknown(OFFERS.len())));
    assert_eq!(template(usize::MAX).err(), Some(Refused::Unknown(usize::MAX)));
}

#[test]
fn a_row_over_a_cap_or_with_a_path_a_page_cannot_hold_is_refused() {
    assert!(check(&[("a.txt", 0)]).is_ok());
    assert!(check(&[("docs/a.txt", 1)]).is_ok());
    for bad in ["", "/a", "a/", "a//b", "../a", "a/./b", ".env", "a/.git"] {
        assert!(matches!(check(&[(bad, 1)]), Err(Refused::Malformed(_))), "{bad:?}");
    }
    assert!(check_file("a.txt", MAX_FILE_BYTES).is_ok());
    assert!(matches!(check_file("a.txt", MAX_FILE_BYTES + 1), Err(Refused::Malformed(_))));
    let many: Vec<(&str, usize)> = (0..=MAX_FILES).map(|_| ("a.txt", 1)).collect();
    assert!(matches!(check(&many), Err(Refused::Malformed(_))));
    let at_the_cap: Vec<(&str, usize)> = (0..MAX_FILES).map(|_| ("a.txt", 1)).collect();
    assert!(check(&at_the_cap).is_ok());
}
