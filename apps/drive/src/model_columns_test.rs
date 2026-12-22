//! The columns of the Details layout: a new window shows Name, Date modified and Size - the Type
//! column is off and one toggle ("Add columns") brings it back -, a settings file that only ever
//! held the earlier default gets today's, and the Date modified cell says the short date.

use super::*;
use crate::browse::{Column, Entry};

fn file(name: &str, size: u64, modified: u64) -> Entry {
    Entry {
        key: format!("f/{name}"),
        name: name.to_string(),
        is_folder: false,
        size: Some(size),
        modified: Some(modified),
        etag: None,
        known: true,
    }
}

fn layout(columns: &[(Column, f32)]) -> ColumnLayout {
    ColumnLayout {
        columns: columns
            .iter()
            .map(|&(column, width)| ColumnWidth { column, width })
            .collect(),
    }
}

/// The settings file text of a layout.
fn settings_text(columns: &ColumnLayout) -> String {
    format!(
        r#"{{"columns":{}}}"#,
        serde_json::to_string(columns).expect("a layout is JSON")
    )
}

/// A window nobody has changed shows Name, Date modified and Size: the icon says the kind, the name
/// keeps its extension, Properties says the kind in words.
#[test]
fn a_new_window_shows_name_date_modified_and_size_and_not_type() {
    let columns = ColumnLayout::default();
    assert_eq!(
        columns.visible(),
        vec![Column::Name, Column::Modified, Column::Size]
    );
    assert!(!columns.is_visible(Column::Type));
    assert_eq!(Settings::default().columns, columns);
    assert_eq!(columns.width(Column::Name), default_width(Column::Name));
}

/// "Add columns" brings the Type column back at the end, with its default width, and takes it off
/// again; Name never goes.
#[test]
fn the_type_column_is_one_toggle_away() {
    let mut columns = ColumnLayout::default();
    columns.toggle(Column::Type);
    assert_eq!(
        columns.visible(),
        vec![Column::Name, Column::Modified, Column::Size, Column::Type]
    );
    assert_eq!(columns.width(Column::Type), default_width(Column::Type));
    columns.toggle(Column::Type);
    assert_eq!(columns, ColumnLayout::default());
    columns.toggle(Column::Name);
    assert!(columns.is_visible(Column::Name), "Name never goes");
}

/// The columns can be added, resized and sized to fit: the title and the longest text decide the
/// width (a short date is narrower than the full stamp was).
#[test]
fn columns_can_be_added_resized_and_sized_to_fit() {
    // The titles are measured as the window says them: in English here.
    let _words = crate::l10n::in_english();
    let mut columns = ColumnLayout::default();
    columns.toggle(Column::Path);
    assert!(columns.visible().contains(&Column::Path));
    columns.toggle(Column::Path);
    assert!(!columns.visible().contains(&Column::Path));
    columns.resize(Column::Size, 10.0);
    assert_eq!(columns.width(Column::Size), ColumnLayout::MIN_WIDTH);
    columns.resize(Column::Size, 150.0);
    assert_eq!(columns.width(Column::Size), 150.0);
    let long = file("a-very-long-file-name-that-needs-room.txt", 1, 0);
    columns.fit(&[&long], true, 0);
    assert!(
        columns.width(Column::Name) > 250.0,
        "{}",
        columns.width(Column::Name)
    );
    assert!(columns.width(Column::Size) < 150.0, "fits the short sizes");
    assert!(
        columns.width(Column::Modified) < default_width(Column::Modified),
        "the short date and the title need less than the default {}",
        columns.width(Column::Modified)
    );
}

/// A settings file written while the Type column was part of the default holds exactly that
/// default: it is today's default when it is read.
#[test]
fn a_file_that_holds_the_earlier_default_gets_todays() {
    let earlier = layout(&[
        (Column::Name, 280.0),
        (Column::Modified, 150.0),
        (Column::Type, 150.0),
        (Column::Size, 90.0),
    ]);
    assert!(earlier.is_earlier_default());
    let read = Settings::from_json(&settings_text(&earlier));
    assert_eq!(read.columns, ColumnLayout::default());
    assert!(!read.columns.is_visible(Column::Type));
    // The file as the settings merge reads it (a typed document, not the lenient reader).
    let parsed = Settings::parse(&settings_text(&earlier)).expect("a settings file");
    assert_eq!(parsed.columns, ColumnLayout::default());
}

/// A layout somebody chose stays as it is: a Type column brought back (at the end), a resized
/// column, another order, a column more.
#[test]
fn a_layout_somebody_chose_is_kept() {
    for chosen in [
        layout(&[
            (Column::Name, 280.0),
            (Column::Modified, 150.0),
            (Column::Size, 90.0),
            (Column::Type, 150.0),
        ]),
        layout(&[
            (Column::Name, 320.0),
            (Column::Modified, 150.0),
            (Column::Type, 150.0),
            (Column::Size, 90.0),
        ]),
        layout(&[
            (Column::Name, 280.0),
            (Column::Type, 150.0),
            (Column::Modified, 150.0),
            (Column::Size, 90.0),
        ]),
        layout(&[
            (Column::Name, 280.0),
            (Column::Modified, 150.0),
            (Column::Type, 150.0),
            (Column::Size, 90.0),
            (Column::Path, 220.0),
        ]),
        layout(&[(Column::Name, 280.0), (Column::Type, 150.0)]),
    ] {
        assert!(!chosen.is_earlier_default(), "{chosen:?}");
        assert_eq!(Settings::from_json(&settings_text(&chosen)).columns, chosen);
    }
}

/// Today's default and a toggled one go through the settings file and come back as they are.
#[test]
fn the_columns_round_trip_through_the_settings_file() {
    let mut settings = Settings::default();
    assert_eq!(Settings::from_json(&settings.to_json()), settings);
    settings.columns.toggle(Column::Type);
    assert_eq!(Settings::from_json(&settings.to_json()), settings);
    assert!(Settings::from_json(&settings.to_json())
        .columns
        .is_visible(Column::Type));
    // A file with no columns at all keeps the default.
    assert_eq!(
        Settings::from_json(r#"{"layout":"tiles"}"#).columns,
        ColumnLayout::default()
    );
}

/// The Date modified cell is the short date, not the full stamp; the Type cell still says the
/// kind (the column is only off, the text is there for Sort by Type and the panes).
#[test]
fn the_cells_say_the_short_date_and_the_kind() {
    let _words = crate::l10n::in_english();
    // 12 October 2009, 17:50 UTC: the 12th or the 13th in a zone, whichever this computer is in.
    let old = file("lake-house.png", 1_600, 1_255_369_830);
    let now = Local::now().timestamp();
    let date = cell_text(&old, Column::Modified, true, now);
    assert!(date.ends_with(" Oct 2009"), "{date}");
    assert!(!date.contains("2009-10"), "{date}");
    assert_eq!(cell_text(&old, Column::Type, true, now), old.kind());
    assert_eq!(cell_text(&old, Column::Name, true, now), "lake-house.png");
    let unknown = Entry {
        modified: None,
        ..old
    };
    assert_eq!(cell_text(&unknown, Column::Modified, true, now), "");
}

/// The column Size stood behind the preview in a window of 1100 px, and off the screen of a phone.
#[test]
fn columns_that_nobody_resized_fit_the_list() {
    let shown = ColumnLayout::default().columns;
    let all = |widths: &[f32]| widths.iter().map(|width| width + 8.0).sum::<f32>();
    assert_eq!(fitted(&shown, 900.0, false), shown.iter().map(|c| c.width).collect::<Vec<_>>(), "with room nothing changes");
    for (room, phone) in [(500.0, false), (364.0, true)] {
        let widths = fitted(&shown, room, phone);
        assert!(all(&widths) <= room && widths[0] >= 140.0, "{room}: {widths:?}");
    }
    let mut wide = shown.clone();
    wide[0].width = 600.0;
    assert_eq!(fitted(&wide, 500.0, false)[0], 600.0, "a width that a person gave stays");
}
