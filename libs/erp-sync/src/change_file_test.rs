use super::*;

const DESIGN_TEXT: &str = r#"{"kind":"azerp-changes","version":1,"state":{"device":"d-7f3a","seq":41,"hlc":"2026-12-12T09:14:03.120Z-0007-d-7f3a","rows":[{"table":"journal_entries","pk":["je-1"],"op":"put","row":{"id":"je-1","status":"POSTED"}},{"table":"drafts","pk":["d-9"],"op":"del"}]}}"#;

fn sample() -> ChangeFile {
    ChangeFile {
        device: "d-7f3a".to_string(),
        seq: 41,
        hlc: Hlc::new(1_797_066_843_120, 7, "d-7f3a"),
        rows: vec![
            RowChange {
                table: "journal_entries".to_string(),
                pk: vec![Val::from("je-1")],
                op: Op::Put,
                row: Some(vec![
                    ("amount".to_string(), Val::Int(-1250)),
                    ("attachment".to_string(), Val::Blob(vec![0, 15, 255])),
                    ("id".to_string(), Val::from("je-1")),
                    ("memo".to_string(), Val::Null),
                    ("rate".to_string(), Val::Real(0.5)),
                ]),
            },
            RowChange { table: "drafts".to_string(), pk: vec![Val::from("d-9")], op: Op::Del, row: None },
        ],
    }
}

fn envelope(state: &str) -> String {
    format!(r#"{{"kind":"azerp-changes","version":1,"state":{state}}}"#)
}

fn state_with_row(row: &str) -> String {
    envelope(&format!(
        r#"{{"device":"d-1","seq":1,"hlc":"2026-12-12T09:14:03.120Z-0001-d-1","rows":[{row}]}}"#
    ))
}

#[test]
fn the_text_of_the_design_is_read_and_written_the_same() {
    let file = ChangeFile::from_text(DESIGN_TEXT).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(file.device, "d-7f3a");
    assert_eq!(file.seq, 41);
    assert_eq!(file.hlc, Hlc::new(1_797_066_843_120, 7, "d-7f3a"));
    assert_eq!(file.rows.len(), 2);
    assert_eq!(file.rows[0].op, Op::Put);
    assert_eq!(file.rows[1].op, Op::Del);
    assert_eq!(file.rows[1].row, None);
    let written = file.to_text().unwrap_or_else(|error| panic!("{error}"));
    let written: serde_json::Value = serde_json::from_str(&written).unwrap_or_else(|error| panic!("{error}"));
    let design: serde_json::Value = serde_json::from_str(DESIGN_TEXT).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(written, design);
}

#[test]
fn a_file_is_the_same_after_it_is_written_and_read() {
    let file = sample();
    let text = file.to_text().unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(ChangeFile::from_text(&text), Ok(file));
}

#[test]
fn the_format_numbers_are_the_numbers_of_the_design() {
    assert_eq!(<ChangeFile as SceneState>::KIND, "azerp-changes");
    assert_eq!(<ChangeFile as SceneState>::VERSION, 1);
    assert_eq!(CHANGE_KIND, "azerp-changes");
    assert_eq!(CHANGE_VERSION, 1);
    assert_eq!(app_state::check_state_type(&sample()), Ok(()));
}

#[test]
fn a_blob_and_a_real_survive_the_text() {
    let text = sample().to_text().unwrap_or_else(|error| panic!("{error}"));
    assert!(text.contains(r#""attachment":{"blob":"000fff"}"#));
    let back = ChangeFile::from_text(&text).unwrap_or_else(|error| panic!("{error}"));
    let columns = back.rows[0].row.clone().unwrap_or_default();
    assert!(columns.contains(&("rate".to_string(), Val::Real(0.5))));
    assert!(columns.contains(&("memo".to_string(), Val::Null)));
}

#[test]
fn a_text_that_is_not_a_change_file_is_refused_with_a_reason() {
    for (text, reason) in [
        ("not json at all", "not JSON"),
        ("[1, 2]", "not an envelope"),
        (r#"{"kind":"azerp","version":1,"state":{}}"#, "kind \"azerp\""),
        (r#"{"kind":"azerp-changes","version":2,"state":{}}"#, "newer build"),
        (r#"{"kind":"azerp-changes","version":0,"state":{}}"#, "older than this build"),
        (r#"{"kind":"azerp-changes","version":1}"#, "`state` is missing"),
        (r#"{"kind":"azerp-changes","version":1,"state":{},"extra":1}"#, "unknown field `extra`"),
    ] {
        match ChangeFile::from_text(text) {
            Err(SyncError::Format(why)) => assert!(why.contains(reason), "{text}: {why}"),
            other => panic!("{text}: {other:?}"),
        }
    }
}

#[test]
fn an_unknown_field_is_refused_with_its_name() {
    let top = envelope(r#"{"device":"d-1","seq":1,"hlc":"2026-12-12T09:14:03.120Z-0001-d-1","rows":[],"extra":1}"#);
    let row = state_with_row(r#"{"table":"t","pk":[1],"op":"del","extra":true}"#);
    for text in [top, row] {
        match ChangeFile::from_text(&text) {
            Err(SyncError::Format(why)) => assert!(why.contains("unknown field `extra`"), "{why}"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_text_over_the_cap_is_refused_before_it_is_parsed() {
    let text = " ".repeat(MAX_CHANGE_FILE_BYTES + 1);
    assert_eq!(
        ChangeFile::from_text(&text),
        Err(SyncError::TooLarge { bytes: MAX_CHANGE_FILE_BYTES + 1, cap: MAX_CHANGE_FILE_BYTES })
    );
}

#[test]
fn a_file_over_the_cap_is_not_written() {
    let mut file = sample();
    file.rows.push(RowChange {
        table: "notes".to_string(),
        pk: vec![Val::Int(1)],
        op: Op::Put,
        row: Some(vec![("body".to_string(), Val::Text("x".repeat(MAX_CHANGE_FILE_BYTES)))]),
    });
    match file.to_text() {
        Err(SyncError::TooLarge { bytes, cap }) => {
            assert!(bytes > MAX_CHANGE_FILE_BYTES);
            assert_eq!(cap, MAX_CHANGE_FILE_BYTES);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_just_under_the_cap_is_written_and_read() {
    let mut file = sample();
    file.rows.clear();
    let bare = file.to_text().unwrap_or_else(|error| panic!("{error}")).len();
    file.rows.push(RowChange {
        table: "notes".to_string(),
        pk: vec![Val::Int(1)],
        op: Op::Put,
        row: Some(vec![("body".to_string(), Val::Text("x".repeat(MAX_CHANGE_FILE_BYTES - bare - 200)))]),
    });
    let text = file.to_text().unwrap_or_else(|error| panic!("{error}"));
    assert!(text.len() < MAX_CHANGE_FILE_BYTES);
    assert_eq!(ChangeFile::from_text(&text), Ok(file));
}

#[test]
fn a_clock_that_is_not_a_clock_is_refused() {
    let text = envelope(r#"{"device":"d-1","seq":1,"hlc":"yesterday","rows":[]}"#);
    match ChangeFile::from_text(&text) {
        Err(SyncError::Format(why)) => assert!(why.contains("is not a clock"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_clock_of_another_device_is_refused() {
    let text = envelope(r#"{"device":"d-1","seq":1,"hlc":"2026-12-12T09:14:03.120Z-0001-d-2","rows":[]}"#);
    match ChangeFile::from_text(&text) {
        Err(SyncError::Format(why)) => assert!(why.contains("another device"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_device_id_that_would_leave_the_folder_is_refused() {
    for device in ["../x", "a/b", "", "a b", "a.b"] {
        let text = envelope(&format!(
            r#"{{"device":"{device}","seq":1,"hlc":"2026-12-12T09:14:03.120Z-0001-d-1","rows":[]}}"#
        ));
        match ChangeFile::from_text(&text) {
            Err(SyncError::Format(why)) => assert!(why.contains("device id"), "{device}: {why}"),
            other => panic!("{device}: {other:?}"),
        }
    }
}

#[test]
fn a_row_that_does_not_make_sense_is_refused_with_its_number() {
    for (row, reason) in [
        (r#"{"table":"","pk":[1],"op":"del"}"#, "row 0: the table is empty"),
        (r#"{"table":"t","pk":[],"op":"del"}"#, "row 0: the primary key is empty"),
        (r#"{"table":"t","pk":[true],"op":"del"}"#, "row 0: the primary key: a flag is written as 0 or 1"),
        (r#"{"table":"t","pk":[1],"op":"put"}"#, "row 0: a put needs the row"),
        (r#"{"table":"t","pk":[1],"op":"del","row":{"a":1}}"#, "row 0: a delete carries no row"),
        (r#"{"table":"t","pk":[1],"op":"put","row":{"a":[1]}}"#, "row 0: column a: a list is no value"),
        (r#"{"table":"t","pk":[1],"op":"update"}"#, "unknown variant `update`"),
    ] {
        match ChangeFile::from_text(&state_with_row(row)) {
            Err(SyncError::Format(why)) => assert!(why.contains(reason), "{row}: {why}"),
            other => panic!("{row}: {other:?}"),
        }
    }
}

#[test]
fn the_second_row_is_numbered_one() {
    let two = state_with_row(r#"{"table":"t","pk":[1],"op":"del"},{"table":"","pk":[1],"op":"del"}"#);
    match ChangeFile::from_text(&two) {
        Err(SyncError::Format(why)) => assert!(why.contains("row 1: the table is empty"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_empty_transaction_is_a_file() {
    let file = ChangeFile {
        device: "d-1".to_string(),
        seq: 1,
        hlc: Hlc::new(0, 0, "d-1"),
        rows: Vec::new(),
    };
    let text = file.to_text().unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(ChangeFile::from_text(&text), Ok(file));
}

#[test]
fn the_ops_are_written_in_lower_case() {
    assert_eq!(serde_json::to_string(&Op::Put).as_deref().ok(), Some("\"put\""));
    assert_eq!(serde_json::to_string(&Op::Del).as_deref().ok(), Some("\"del\""));
}
