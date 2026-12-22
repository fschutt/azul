//! A CSV file as the engine pastes it: the delimiter, the quoting, the byte order mark, the caps.

use std::path::Path;

use super::*;

#[test]
fn a_file_is_a_table_by_its_name() {
    assert!(is_csv(Path::new("budget.csv")));
    assert!(is_csv(Path::new("BUDGET.CSV")));
    assert!(is_csv(Path::new("/data/exports/a.tsv")));
    assert!(!is_csv(Path::new("budget.xlsx")));
    assert!(!is_csv(Path::new("csv")));
    assert!(!is_csv(Path::new("")));
}

#[test]
fn the_delimiter_is_the_one_the_first_line_has_most_of() {
    assert_eq!(delimiter_of("a,b,c\n1,2,3"), b',');
    assert_eq!(delimiter_of("a;b;c\n1,5;2,5;3"), b';');
    assert_eq!(delimiter_of("a\tb\tc"), b'\t');
    assert_eq!(delimiter_of("a|b|c"), b'|');
    assert_eq!(delimiter_of("one column"), b',', "no delimiter at all: a comma");
    assert_eq!(delimiter_of(""), b',');
    assert_eq!(delimiter_of("a;b,c;d"), b';', "two semicolons beat one comma");
}

#[test]
fn a_table_becomes_tab_separated_lines() {
    let parsed = to_tsv("name,qty\nTea,3\nCoffee,12\n").expect("a table");
    assert_eq!(parsed.tsv, "name\tqty\nTea\t3\nCoffee\t12\n");
    assert_eq!((parsed.rows, parsed.columns), (3, 2));
    assert_eq!((parsed.cut_rows, parsed.cut_columns), (0, 0));
}

#[test]
fn a_semicolon_file_and_windows_line_ends_read_the_same() {
    let parsed = to_tsv("a;b\r\n1,5;2\r\n").expect("a table");
    assert_eq!(parsed.tsv, "a\tb\n1,5\t2\n");
    assert_eq!(parsed.rows, 2);
}

#[test]
fn a_field_with_a_tab_a_quote_or_a_line_break_stays_one_cell() {
    let parsed = to_tsv("\"a\tb\",\"say \"\"hi\"\"\"\n\"two\nlines\",x\n").expect("a table");
    assert_eq!(parsed.rows, 2, "the line break inside the quotes is no new row");
    // read back with the engine's own reader: tab-separated, two rows of two cells
    let mut reader = csv::ReaderBuilder::new().delimiter(b'\t').has_headers(false).from_reader(parsed.tsv.as_bytes());
    let rows: Vec<Vec<String>> = reader.records().map(|r| r.expect("a record").iter().map(str::to_string).collect()).collect();
    assert_eq!(rows[0], vec!["a\tb".to_string(), "say \"hi\"".to_string()]);
    assert_eq!(rows[1], vec!["two\nlines".to_string(), "x".to_string()]);
}

#[test]
fn a_comma_inside_a_quoted_field_is_part_of_the_text() {
    let parsed = to_tsv("\"Smith, Ann\",7\n").expect("a table");
    assert_eq!(parsed.tsv, "Smith, Ann\t7\n");
}

#[test]
fn the_byte_order_mark_is_not_part_of_the_first_cell() {
    let parsed = to_tsv("\u{feff}a,b\n1,2\n").expect("a table");
    assert_eq!(parsed.tsv, "a\tb\n1\t2\n");
}

#[test]
fn rows_of_different_lengths_are_taken_and_the_widest_counts() {
    let parsed = to_tsv("a,b,c\n1\n2,3\n").expect("a ragged table");
    assert_eq!(parsed.rows, 3);
    assert_eq!(parsed.columns, 3);
}

#[test]
fn an_empty_text_is_a_table_of_no_rows() {
    let parsed = to_tsv("").expect("no rows");
    assert_eq!(parsed, Parsed::default());
}

#[test]
fn more_rows_than_the_cap_are_counted_and_left_out() {
    let mut text = String::new();
    for i in 0..MAX_ROWS + 5 {
        text.push_str(&format!("{i},x\n"));
    }
    let parsed = to_tsv(&text).expect("a long table");
    assert_eq!(parsed.rows, MAX_ROWS);
    assert_eq!(parsed.cut_rows, 5);
    assert_eq!(parsed.tsv.lines().count(), MAX_ROWS);
}

#[test]
fn more_columns_than_the_cap_are_counted_and_left_out() {
    let wide: Vec<String> = (0..MAX_COLUMNS + 3).map(|i| i.to_string()).collect();
    let parsed = to_tsv(&wide.join(",")).expect("a wide table");
    assert_eq!(parsed.columns, MAX_COLUMNS);
    assert_eq!(parsed.cut_columns, 3);
    assert_eq!(parsed.tsv.trim_end().split('\t').count(), MAX_COLUMNS);
}

#[test]
fn a_title_above_the_table_does_not_hide_the_delimiter() {
    assert_eq!(delimiter_of("Sales 2026\n\na;b;c\n1;2;3"), b';');
}

#[test]
fn a_file_of_an_old_spreadsheet_keeps_its_umlauts() {
    assert_eq!(text_of(b"Gr\xF6\xDFe;5 \x80"), "Größe;5 \u{20ac}");
    assert_eq!(text_of("Größe".as_bytes()), "Größe");
    assert_eq!(text_of(b"\xFF\xFEa\x00\t\x00"), "a\t");
}

#[test]
fn numbers_change_their_marks_and_nothing_else_does() {
    assert_eq!(swapped("1.234,50", ',').as_deref(), Some("1,234.50"));
    assert_eq!(swapped("-2.5", '.').as_deref(), Some("-2,5"));
    assert_eq!(swapped("1,234", '.').as_deref(), Some("1.234"));
    for text in ["31.12.2026", "12", "1.2.3", "a,b", "", ",", "1,2,3", "12,34.5x"] {
        assert_eq!(swapped(text, ','), None, "{text:?}");
    }
}

#[test]
fn a_table_is_read_with_the_marks_of_the_engine() {
    let german = "Ware;Preis;Tag\nTee;2,50;31.12.2026\nReis;1.234,00;1.1.2027\n";
    assert_eq!(to_tsv_for(german, false).expect("a table").tsv, "Ware\tPreis\tTag\nTee\t2.50\t31.12.2026\nReis\t1,234.00\t1.1.2027\n");
    assert!(to_tsv_for(german, true).expect("a table").tsv.contains("1.234,00"), "a German engine reads it as it is");
    let english = "item,price\ntea,2.50\nrice,1.125\n";
    assert_eq!(to_tsv_for(english, true).expect("a table").tsv, "item\tprice\ntea\t2,50\nrice\t1,125\n");
    // no number says which mark it has: a comma between the fields does, a semicolon does not
    assert_eq!(to_tsv_for("a,b\n1,1.234\n", true).expect("a table").tsv, "a\tb\n1\t1,234\n");
    assert!(to_tsv_for("a;b\n1;1.234\n", true).expect("a table").tsv.contains("1.234"));
    assert!(to_tsv_for("a;b\n1;1.234\n", false).expect("a table").tsv.contains("1.234"));
}

/// Weights and coordinates of an English file in a German window: the point was taken for a grouping mark, and 0.125 became 125.
#[test]
fn a_number_with_many_decimals_says_which_mark_it_has() {
    for (field, mark) in [("0.125", '.'), ("49.123456", '.'), ("-0,125", ','), ("1234.567", '.'), ("1.234.567", ','), ("1,234.567", '.'), ("12.5 %", '.'), ("$2.50", '.'), (".5", '.'), ("1.5e-3", '.')] {
        assert_eq!(mark_said_by(field), Some(mark), "{field}");
    }
    for field in ["1.234", "1,234", "31.12.2026", "1.2.3", "12", "a.b", "", "2026-04-03", "."] {
        assert_eq!(mark_said_by(field), None, "{field:?}");
    }
    let places = "name;lat;kg\nHalle;51.482778;0.125\nUlm;48.401082;1.500\n";
    assert_eq!(to_tsv_for(places, true).expect("a table").tsv, "name\tlat\tkg\nHalle\t51,482778\t0,125\nUlm\t48,401082\t1,500\n");
    assert_eq!(to_tsv_for(places, false).expect("a table").tsv, "name\tlat\tkg\nHalle\t51.482778\t0.125\nUlm\t48.401082\t1.500\n");
}

#[test]
fn a_number_keeps_what_stands_around_it_when_its_marks_change() {
    assert_eq!(swapped("$1,234.50", '.').as_deref(), Some("$1.234,50"));
    assert_eq!(swapped("-2,5 \u{20ac}", ',').as_deref(), Some("-2.5 \u{20ac}"));
    assert_eq!(swapped("12.5%", '.').as_deref(), Some("12,5%"));
    assert_eq!(swapped("1.5e-3", '.').as_deref(), Some("1,5e-3"));
    assert_eq!(swapped("1.5 kg", '.'), None, "a text");
}

/// Three digits in every group: the address counted as a number with grouping marks and became 192168178100.
#[test]
fn the_address_of_a_computer_is_no_number() {
    assert_eq!(mark_said_by("192.168.178.100"), None);
    assert_eq!(swapped("192.168.178.100", ','), None);
    assert_eq!(mark_said_by("1.234.567.890"), Some(','), "a number: no group of an address is over 255");
    let hosts = "name,ip\nprinter,192.168.178.100\nnas,192.168.1.5\n";
    assert_eq!(to_tsv_for(hosts, false).expect("a table").tsv, "name\tip\nprinter\t192.168.178.100\nnas\t192.168.1.5\n");
    assert_eq!(to_tsv_for(hosts, true).expect("a table").tsv, "name\tip\nprinter\t'192.168.178.100\nnas\t'192.168.1.5\n");
}
