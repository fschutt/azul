//! The C functions the page calls. Every pointer and length is a place in the module's own memory. The page writes
//! what it hands over into a buffer of [`az_alloc`], and an answer that is more than a number goes into a block of
//! four 64-bit numbers ([`Out`]) that the page gave.
//!
//! | function | answers | in the block |
//! |---|---|---|
//! | [`az_link`] | 0, or 1 when it needs a password; [`NO_LINK`], [`NO_KEY`], [`BAD_LINK`] | the link; the address of its list, with its length; 1 when that is a server that says where the list is |
//! | [`az_open`] | 0; [`CLOSED`], [`NO_MEMORY`] | the opened list; its JSON, with its length |
//! | [`az_read`] | 0; [`CHANGED`] | the reading |
//! | [`az_step`] | [`NEEDS`], [`BYTES`], [`WHOLE`]; [`CHANGED`] | from and length of the bytes it needs, and the length of the whole object; or the plain bytes, with their length, until the next step |
//!
//! Handles are given back with `az_drop_*`.

use azlin_linkkit::{page::PageLink, UrlError};

use crate::{Opened, Reading, Step, Why};

/// The text has no address of a list.
pub const NO_LINK: i32 = -1;
/// The key of the link is missing: it was copied without its end.
pub const NO_KEY: i32 = -2;
/// The link is damaged.
pub const BAD_LINK: i32 = -3;
/// The list does not open.
pub const CLOSED: i32 = -4;
/// The browser gives no memory for the password.
pub const NO_MEMORY: i32 = -5;
/// The bytes are not those of the file.
pub const CHANGED: i32 = -6;
/// A pointer or a length cannot be.
pub const BAD_CALL: i32 = -7;

/// The file is whole.
pub const WHOLE: i32 = 0;
/// It needs bytes.
pub const NEEDS: i32 = 1;
/// It has bytes.
pub const BYTES: i32 = 2;

/// Where an answer goes.
pub type Out = [u64; 4];

/// A link, with the text that the page reads.
pub struct Link {
    link: PageLink,
}

/// An opened list, with its JSON.
pub struct List {
    opened: Opened,
    json: String,
}

/// A reading, with the bytes of its last step.
pub struct File {
    reading: Reading,
    last: Vec<u8>,
}

/// A buffer of `len` bytes for the page to write into. Give it back with [`az_free`] and the same `len`.
#[no_mangle]
pub extern "C" fn az_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len.max(1)].into_boxed_slice()).cast()
}

/// Gives a buffer of [`az_alloc`] back.
///
/// # Safety
///
/// `pointer` and `len` are those of one call of [`az_alloc`], and nobody uses the buffer afterwards.
#[no_mangle]
pub unsafe extern "C" fn az_free(pointer: *mut u8, len: usize) {
    if !pointer.is_null() {
        // SAFETY: the caller's contract: a box of `len.max(1)` bytes.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, len.max(1))) });
    }
}

/// # Safety
///
/// `pointer` points at `len` bytes that nobody writes meanwhile.
unsafe fn bytes<'a>(pointer: *const u8, len: usize) -> &'a [u8] {
    if pointer.is_null() || len == 0 {
        return &[];
    }
    // SAFETY: the caller's contract.
    unsafe { std::slice::from_raw_parts(pointer, len) }
}

/// # Safety
///
/// `out` is null or points at an [`Out`] of the caller, 8 bytes aligned.
unsafe fn put(out: *mut Out, numbers: Out) {
    // SAFETY: the caller's contract.
    if let Some(out) = unsafe { out.as_mut() } {
        *out = numbers;
    }
}

fn place<T>(value: *const T) -> u64 {
    value as usize as u64
}

/// Reads the part of a link behind its `#`.
///
/// # Safety
///
/// `text` points at `len` bytes, `out` at an [`Out`].
#[no_mangle]
pub unsafe extern "C" fn az_link(text: *const u8, len: usize, out: *mut Out) -> i32 {
    // SAFETY: the caller's contract.
    let text = std::str::from_utf8(unsafe { bytes(text, len) }).unwrap_or_default();
    let link = match PageLink::parse(text) {
        Ok(link) => Box::new(Link { link }),
        Err(UrlError::NoId) => return NO_LINK,
        Err(UrlError::NoKey) => return NO_KEY,
        Err(_) => return BAD_LINK,
    };
    let answer = i32::from(link.link.needs_password());
    let (list, size, served) = (link.link.list.as_ptr(), link.link.list.len(), u64::from(link.link.served));
    // SAFETY: the caller's contract. The text of the list lives as long as the link.
    unsafe { put(out, [place(Box::into_raw(link)), place(list), size as u64, served]) };
    answer
}

/// Opens the sealed list of a link, with a password or without one (`password_len` 0).
///
/// # Safety
///
/// `link` is one of [`az_link`], the pointers point at as many bytes as their lengths say, `out` at an [`Out`].
#[no_mangle]
pub unsafe extern "C" fn az_open(
    link: *const Link,
    password: *const u8,
    password_len: usize,
    list: *const u8,
    list_len: usize,
    out: *mut Out,
) -> i32 {
    // SAFETY: the caller's contract.
    let (link, password, list) = unsafe { (link.as_ref(), bytes(password, password_len), bytes(list, list_len)) };
    let Some(link) = link else { return BAD_CALL };
    let password = std::str::from_utf8(password).ok().filter(|text| !text.is_empty());
    let opened = match Opened::new(&link.link, password, list) {
        Ok(opened) => opened,
        Err(Why::Memory) => return NO_MEMORY,
        Err(_) => return CLOSED,
    };
    let list = Box::new(List { json: opened.to_json(), opened });
    let (json, size) = (list.json.as_ptr(), list.json.len());
    // SAFETY: the caller's contract. The JSON lives as long as the list.
    unsafe { put(out, [place(Box::into_raw(list)), place(json), size as u64, 0]) };
    0
}

/// Begins to read the file with the number `index` of the list.
///
/// # Safety
///
/// `list` is one of [`az_open`], `out` points at an [`Out`].
#[no_mangle]
pub unsafe extern "C" fn az_read(list: *const List, index: usize, out: *mut Out) -> i32 {
    // SAFETY: the caller's contract.
    let Some(list) = (unsafe { list.as_ref() }) else { return BAD_CALL };
    let Some(reading) = list.opened.read(index) else { return CHANGED };
    let file = Box::new(File { reading, last: Vec::new() });
    // SAFETY: the caller's contract.
    unsafe { put(out, [place(Box::into_raw(file)), 0, 0, 0]) };
    0
}

/// The next step of a reading. The bytes it answers are good until the next call with this reading.
///
/// # Safety
///
/// `file` is one of [`az_read`] that no other call uses, `out` points at an [`Out`].
#[no_mangle]
pub unsafe extern "C" fn az_step(file: *mut File, out: *mut Out) -> i32 {
    // SAFETY: the caller's contract.
    let Some(file) = (unsafe { file.as_mut() }) else { return BAD_CALL };
    file.last = Vec::new();
    let (answer, numbers) = match file.reading.step() {
        Ok(Step::Needs { from, len, object }) => (NEEDS, [from, len, object, 0]),
        Ok(Step::Bytes(bytes)) => {
            file.last = bytes;
            (BYTES, [place(file.last.as_ptr()), file.last.len() as u64, 0, 0])
        }
        Ok(Step::Whole) => (WHOLE, [0; 4]),
        Err(_) => return CHANGED,
    };
    // SAFETY: the caller's contract.
    unsafe { put(out, numbers) };
    answer
}

/// Hands a buffer of [`az_alloc`] with bytes of the sealed object to a reading: from the byte `from` on. The buffer is
/// the reading's now, and is not given back.
///
/// # Safety
///
/// `file` is as for [`az_step`]; `pointer` and `len` are those of one call of [`az_alloc`] with `len` above 0.
#[no_mangle]
pub unsafe extern "C" fn az_feed(file: *mut File, from: f64, pointer: *mut u8, len: usize) -> i32 {
    // SAFETY: the caller's contract.
    let Some(file) = (unsafe { file.as_mut() }) else { return BAD_CALL };
    if pointer.is_null() || len == 0 || !(0.0..=9_007_199_254_740_991.0).contains(&from) {
        return BAD_CALL;
    }
    // SAFETY: the caller's contract: a box of `len` bytes.
    let bytes = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, len)) };
    file.reading.feed(from as u64, bytes.into_vec());
    0
}

/// The CRC-32 of some bytes, going on from the one before ([`crate::crc32`]).
///
/// # Safety
///
/// `pointer` points at `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn az_crc32(before: u32, pointer: *const u8, len: usize) -> u32 {
    // SAFETY: the caller's contract.
    crate::crc32(before, unsafe { bytes(pointer, len) })
}

/// Gives a link back.
///
/// # Safety
///
/// `link` is one of [`az_link`] that was not given back.
#[no_mangle]
pub unsafe extern "C" fn az_drop_link(link: *mut Link) {
    if !link.is_null() {
        // SAFETY: the caller's contract.
        drop(unsafe { Box::from_raw(link) });
    }
}

/// Gives an opened list back. Its readings go on.
///
/// # Safety
///
/// `list` is one of [`az_open`] that was not given back.
#[no_mangle]
pub unsafe extern "C" fn az_drop_list(list: *mut List) {
    if !list.is_null() {
        // SAFETY: the caller's contract.
        drop(unsafe { Box::from_raw(list) });
    }
}

/// Gives a reading back.
///
/// # Safety
///
/// `file` is one of [`az_read`] that was not given back.
#[no_mangle]
pub unsafe extern "C" fn az_drop_file(file: *mut File) {
    if !file.is_null() {
        // SAFETY: the caller's contract.
        drop(unsafe { Box::from_raw(file) });
    }
}

#[cfg(test)]
#[path = "abi_test.rs"]
mod abi_test;
