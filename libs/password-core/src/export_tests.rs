//! The CSV export: KeePassXC's columns, quoted cells, dates, and what a CSV has no column for.

use crate::export::{date_text, export_csv, CSV_HEADER};
use crate::model::{Field, Item, Kind, Vault};

#[test]
fn the_header_is_keepassxcs_and_every_cell_is_quoted() {
    let mut v = Vault::new("P", 1);
    let mut i = Item::new(Kind::Login, "Say \"hi\", ok", 1_790_000_000);
    i.username = "me".to_string();
    i.password = "p,w\"d".to_string();
    i.notes = "line one\nline two".to_string();
    i.urls = vec!["https://example.org".to_string(), "https://second.example".to_string()];
    i.folder = "Work/Servers".to_string();
    i.fields.push(Field { name: "PIN".into(), value: "1234".into(), hidden: true });
    v.items.push(i);
    let csv = export_csv(&v);
    let mut lines = csv.split("\r\n");
    assert_eq!(
        lines.next().expect("header"),
        CSV_HEADER.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",")
    );
    let row = lines.next().expect("one row");
    assert!(row.starts_with("\"Work/Servers\",\"Say \"\"hi\"\", ok\",\"me\",\"p,w\"\"d\",\"https://example.org\","), "{row}");
    assert!(csv.contains("line one\nline two\nPIN: 1234"), "{}", csv.as_str());
    assert!(csv.contains("2026-09-21 14:13:20"), "the modified date");
}

#[test]
fn dates_are_utc_from_seconds_since_1970() {
    assert_eq!(date_text(0), "1970-01-01 00:00:00");
    assert_eq!(date_text(951_782_400), "2000-02-29 00:00:00");
    assert_eq!(date_text(1_790_000_000), "2026-09-21 14:13:20");
    assert_eq!(date_text(86_399), "1970-01-01 23:59:59");
}
