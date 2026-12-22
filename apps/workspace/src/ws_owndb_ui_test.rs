use super::*;

#[test]
fn the_names_of_backups_and_versions_are_shown_for_people() {
    assert_eq!(time_of("2026-12-22T023000Z.sql.gz"), "2026-12-22 02:30 UTC");
    assert_eq!(time_of("x"), "x");
    for (have, shown) in [("mariadb-server 1:10.11.14-0ubuntu0.24.04.1", "10.11.14"), ("mariadb-server 10.5.29-2.el9_7", "10.5.29"), ("1:11.8.3+maria~deb13", "11.8.3")] {
        assert_eq!(version(have), shown);
    }
    assert_eq!((size(0), size(1), size(195_584), size(11_534_336), size(3_221_225_472)), ("0 KB".to_string(), "1 KB".to_string(), "191 KB".to_string(), "11.0 MB".to_string(), "3.0 GB".to_string()));
}

/// Every sheet and the part of the page are drawn, and no text is a key (that both languages have each key is a test of its own).
#[test]
fn every_picture_has_its_words() {
    let _words = crate::l10n::in_english();
    for name in ["owndb-empty", "owndb-choose", "owndb-plan", "owndb-done", "owndb-failed", "owndb-list", "owndb-restore", "owndb-remove", "owndb-remove-sure"] {
        let mut ws = crate::ws_e2e_owndb::fresh();
        crate::ws_e2e_owndb::scene(&mut ws, name);
        let app = RefAny::new(0u8);
        let mut drawn = format!("{:?}", crate::ws_host_owndb::part(&ws, &app).expect("the part of the page"));
        if let crate::ws::Sheet::OwnDb(open) = ws.sheet.clone() {
            let (title, dom) = crate::ws_host_owndb::sheet(&ws, &app, &open);
            drawn.push_str(&t(title));
            drawn.push_str(&format!("{dom:?}"));
        } else {
            assert!(matches!(name, "owndb-empty" | "owndb-list"), "{name} opens no sheet");
        }
        assert!(!drawn.contains("azworkspace-owndb"), "{name}: a key is shown");
    }
}
