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
