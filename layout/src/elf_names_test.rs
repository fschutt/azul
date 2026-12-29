use std::io::Cursor;

use super::{function_at, HEADER, SECTION, SYMBOL};

/// A file with one table of symbols: `(name, kind, start, size)`.
fn file(symbols: &[(&str, u8, u64, u64)]) -> Vec<u8> {
    let (mut names, mut table) = (vec![0_u8], Vec::new());
    for (name, kind, start, size) in symbols {
        table.extend(u32::try_from(names.len()).expect("short names").to_le_bytes());
        table.extend([*kind, 0, 1, 0]);
        table.extend(start.to_le_bytes());
        table.extend(size.to_le_bytes());
        names.extend(name.as_bytes());
        names.push(0);
    }
    assert_eq!(table.len(), symbols.len() * SYMBOL);
    let section = |kind: u32, at: usize, len: usize, link: u32| {
        let mut section = [0_u8; SECTION];
        section[0x4..0x8].copy_from_slice(&kind.to_le_bytes());
        section[0x18..0x20].copy_from_slice(&(at as u64).to_le_bytes());
        section[0x20..0x28].copy_from_slice(&(len as u64).to_le_bytes());
        section[0x28..0x2c].copy_from_slice(&link.to_le_bytes());
        section
    };
    let (table_at, names_at) = (HEADER, HEADER + table.len());
    let sections_at = names_at + names.len();
    let mut header = [0_u8; HEADER];
    header[..6].copy_from_slice(b"\x7fELF\x02\x01");
    header[0x28..0x30].copy_from_slice(&(sections_at as u64).to_le_bytes());
    header[0x3a..0x3c].copy_from_slice(&(SECTION as u16).to_le_bytes());
    header[0x3c] = 3;
    let mut bytes = header.to_vec();
    bytes.extend(&table);
    bytes.extend(&names);
    bytes.extend(section(0, 0, 0, 0));
    bytes.extend(section(2, table_at, table.len(), 2));
    bytes.extend(section(3, names_at, names.len(), 0));
    bytes
}

fn name(bytes: &[u8], address: u64) -> Option<String> {
    function_at(&mut Cursor::new(bytes), address)
}

#[test]
fn an_address_inside_a_function_has_its_name() {
    let bytes = file(&[
        ("a_number", 1, 0x100, 0x20),
        ("on_open", 2, 0x100, 0x10),
        ("on_save", 0x12, 0x110, 0x10),
    ]);
    assert_eq!(name(&bytes, 0x100).as_deref(), Some("on_open"));
    assert_eq!(name(&bytes, 0x11f).as_deref(), Some("on_save"));
    assert_eq!(name(&bytes, 0x120), None);
    assert_eq!(name(&bytes, 0xff), None);
}

#[test]
fn a_rust_name_is_written_as_in_the_source() {
    let bytes = file(&[("_ZN5paint7on_save17h0123456789abcdefE", 2, 0x100, 0x10)]);
    assert_eq!(name(&bytes, 0x104).as_deref(), Some("paint::on_save"));
}

#[test]
fn a_cut_or_changed_file_has_no_names() {
    let whole = file(&[("on_open", 2, 0x100, 0x10)]);
    for len in 0..whole.len() {
        assert_eq!(name(&whole[..len], 0x100), None, "cut at {len}");
    }
    for at in 0..whole.len() {
        let mut changed = whole.clone();
        changed[at] = 0xff;
        // any answer is fine, as long as there is one
        let _answer = name(&changed, 0x100);
    }
}
