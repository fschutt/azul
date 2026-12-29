//! The name of a function in a program file of Linux, for the profiler.
//!
//! `dladdr` knows only the functions that a file offers to others. Example: the callback `on_save` of a program is not among them. The
//! table of symbols in the same file has them all, unless it was stripped. This module reads that table and leaves the line numbers,
//! which are hundreds of megabytes in a debug build, on the disk.

use std::io::{Read, Seek, SeekFrom};

/// Sizes of the records of a 64-bit ELF file.
const HEADER: usize = 64;
const SECTION: usize = 64;
const SYMBOL: usize = 24;
/// The largest tables that are read. A `libazul` with every symbol has 10 MB of them.
const MAX_SECTIONS: u64 = 1 << 22;
const MAX_SYMBOLS: u64 = 1 << 28;
const MAX_NAME: u64 = 1 << 14;

/// The number of `N` bytes at `at`, lowest byte first.
fn number<const N: usize>(bytes: &[u8], at: usize) -> Option<u64> {
    let mut wide = [0_u8; 8];
    wide.get_mut(..N)?.copy_from_slice(bytes.get(at..at.checked_add(N)?)?);
    Some(u64::from_le_bytes(wide))
}

fn read_at(file: &mut (impl Read + Seek), at: u64, len: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = Vec::new();
    file.take(len).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == len).then_some(bytes)
}

/// The name of the function that has the instruction at `address`, or `None` if the file has no such symbol.
pub(crate) fn function_at(file: &mut (impl Read + Seek), address: u64) -> Option<String> {
    let header = read_at(file, 0, HEADER as u64)?;
    // 64 bit, lowest byte first: every Linux that azul runs on
    if !header.starts_with(b"\x7fELF\x02\x01") || number::<2>(&header, 0x3a)? != SECTION as u64 {
        return None;
    }
    let (sections_at, count) = (number::<8>(&header, 0x28)?, number::<2>(&header, 0x3c)?);
    let sections = read_at(file, sections_at, (count * SECTION as u64).min(MAX_SECTIONS))?;
    let sections: Vec<&[u8]> = sections.chunks_exact(SECTION).collect();

    let table = sections.iter().find(|section| number::<4>(section, 0x4) == Some(2))?;
    let names = sections.get(usize::try_from(number::<4>(table, 0x28)?).ok()?)?;
    let place = |section: &[u8]| Some((number::<8>(section, 0x18)?, number::<8>(section, 0x20)?));
    let (table_at, table_len) = place(table)?;
    let (names_at, names_len) = place(names)?;

    let symbols = read_at(file, table_at, table_len.min(MAX_SYMBOLS))?;
    let name = symbols.chunks_exact(SYMBOL).find_map(|symbol| {
        let is_function = symbol[4] & 0xf == 2;
        let (start, size) = (number::<8>(symbol, 0x8)?, number::<8>(symbol, 0x10)?);
        let inside = address >= start && address - start < size;
        if is_function && inside {
            number::<4>(symbol, 0)
        } else {
            None
        }
    })?;
    let len = names_len.checked_sub(name)?.min(MAX_NAME);
    let text = read_at(file, names_at.checked_add(name)?, len)?;
    let text = std::str::from_utf8(text.split(|byte| *byte == 0).next()?).ok()?;
    (!text.is_empty()).then(|| format!("{:#}", rustc_demangle::demangle(text)))
}

#[cfg(test)]
#[path = "elf_names_test.rs"]
mod tests;
