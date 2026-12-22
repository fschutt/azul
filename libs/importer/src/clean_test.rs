use super::*;

#[test]
fn a_path_that_leaves_the_archive_is_no_path() {
    for bad in ["../x", "a/../../x", "/etc/passwd", "C:\\x", "C:/x", "..\\..\\x", "a\0b", "", "/", ".", "a/..", "\\\\server\\x"] {
        assert_eq!(entry_path(bad), None, "{bad:?}");
    }
    assert_eq!(entry_path("a//b/./c.txt").as_deref(), Some("a/b/c.txt"));
    assert_eq!(entry_path("a\\b.txt").as_deref(), Some("a/b.txt"));
    assert_eq!(entry_path(&"a/".repeat(41)), None, "too deep");
    assert_eq!(entry_path(&"a".repeat(1025)), None, "too long");
}

#[test]
fn a_file_name_works_on_every_system() {
    assert_eq!(file_name("Plan: A/B?.txt"), "Plan_ A_B_.txt");
    assert_eq!(file_name(".bashrc"), "_bashrc");
    assert_eq!(file_name("..."), "_");
    assert_eq!(file_name("CON.txt"), "_CON.txt");
    assert_eq!(file_name("com1"), "_com1");
    assert_eq!(file_name("invoice\u{202e}fdp.exe"), "invoicefdp.exe");
    assert_eq!(file_name("x. "), "x");
    let long = file_name(&format!("{}.jpeg", "ä".repeat(400)));
    assert!(long.ends_with(".jpeg") && long.len() <= 240, "{}", long.len());
}

#[test]
fn an_id_is_the_same_for_the_same_item_and_another_for_another() {
    let a = stable_id("note", Service::GoogleKeep, "1");
    assert_eq!(a, stable_id("note", Service::GoogleKeep, "1"));
    assert_ne!(a, stable_id("note", Service::GoogleKeep, "2"));
    assert_ne!(a, stable_id("task", Service::GoogleKeep, "1"));
    assert_ne!(a, stable_id("note", Service::Notion, "1"));
    assert!(azul_storage::ids::is_uuid(&a) && azcal_core::event::is_event_id(&a));
}

/// The ids of what the first release imported: a change here makes every later import double what is there.
#[test]
fn the_ids_do_not_change_between_versions() {
    assert_eq!(stable_id("note", Service::GoogleKeep, "1700000000000000"), "397eb986-438e-4f0c-83b4-e4a1f5926527");
}

#[test]
fn a_line_has_no_breaks_and_a_length() {
    assert_eq!(line(" a\n b\t\u{1}c ", 10), "a b c");
    assert_eq!(line("abcdef", 4), "abc\u{2026}");
}

#[test]
fn dates_out_of_range_are_no_dates() {
    assert_eq!(plausible(0), None);
    assert_eq!(plausible(u64::MAX), None);
    assert_eq!(rfc3339("2026-12-19T03:16:00.000Z"), Some(1_797_650_160));
    assert_eq!(rfc3339("yesterday"), None);
}
