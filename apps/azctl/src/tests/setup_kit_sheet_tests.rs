//! The sheet of the recovery kit without a window: its rows are read again, and its codes fit on the paper.

use super::*;

/// A sheet with stand-in keys, the same one that the tests of the kit pin.
pub(in crate::setup) const PRINTED: &str = "\
azlin-recovery-kit-1
cluster: eu1 =d797af
made: 2026-12-30 =5736af
root: 0410-6105-0R3G-G28A-1C60-T3GF-208H-44RM-2MB1-E60S-38DH-R78Y-3WG0 =02b8c8
next-map-key: 44H2-6915-4RKJ-GA9A-5CP2-TBHF-60RK-4CSM-6MV3-EE1S-78XK-RF9Y-7X00 =f78e68
approver: 8514-6H25-8S3M-GJAA-9D64-TKJF-A18N-4MTM-ANB5-EP2S-B9DN-RQAY-BXG0 =85ca44
copy-url: https://dav.example.org/azlin/ =2df137
copy-user: reader =518f21
copy-password: only%20reads:%20100%25 =1af459
copy-key: C5H6-6S35-CSKP-GTBA-DDP6-TVKF-E1RQ-4WVM-ENV7-EY3S-F9XQ-RZBY-FY00 =26c6d8
databases: G618-7145-GT3R-H2CA-HE68-V3MF-J28S-54WM-JPB9-F64S-KADS-S7CY-KYG0 =b4caf7
all: =e1140c271978d3dc41484b57
";

pub(in crate::setup) fn printed() -> KitSheet {
    KitSheet::read(PRINTED).unwrap()
}

/// A person reads the rows from the paper and types them as they stand there.
#[test]
fn the_rows_of_the_paper_are_read_again() {
    let sheet = printed();
    assert_eq!(sheet.cluster, "eu1");
    let rows = rows(sheet.text());
    assert!(rows.iter().all(|row| row.len() <= ROW_CHARS), "{} rows", rows.len());
    assert_eq!(KitSheet::read(&rows.join("\n")), Ok(sheet));
}

/// The certificates of a provider make a line of thousands of letters.
#[test]
fn a_long_line_goes_on_in_the_next_row() {
    let value = "MIIB".repeat(500);
    let text = format!("cluster: eu1 =d797af\ncopy-certificates: {value} =2df137\nall: =e1140c\n");
    let rows = rows(&text);
    assert!(rows.iter().all(|row| row.len() <= ROW_CHARS), "a row is wider than the paper");
    assert_eq!(rows.first(), Some(&"cluster: eu1 =d797af"));
    let typed: String = rows.concat().split_whitespace().collect();
    assert_eq!(typed, text.split_whitespace().collect::<String>());
}

/// The largest code that the window can draw, twice in a row with its white edge of four modules.
#[test]
fn two_codes_stand_side_by_side_on_the_paper() {
    let largest = QrCode::encode(&[b'a'; 666]).unwrap();
    let width = (largest.size() + 8) * MODULE_PX;
    // 794 dots of paper, 56 of them empty on each side
    assert!(2 * width <= 794 - 2 * 56, "{width}");
    for code in printed().codes() {
        assert!(QrCode::encode(code.as_bytes()).unwrap().size() <= largest.size());
    }
}

#[test]
fn the_file_has_the_name_of_the_cluster() {
    assert_eq!(file_name(&printed()), "azlin-recovery-kit-eu1.pdf");
}
