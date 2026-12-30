//! The C functions the page calls. Every pointer and length is a place in the module's own memory. The page writes
//! what it hands over into a buffer of [`az_alloc`], and an answer that is more than a number goes into a block of
//! six 64-bit numbers ([`Out`]) that the page gave.
//!
//! A link to a bucket of one's own:
//!
//! | function | answers | in the block |
//! |---|---|---|
//! | [`az_link`] | 0, or 1 when it needs a password; [`NO_LINK`], [`NO_KEY`], [`BAD_LINK`] | the link; the address of its list, with its length |
//! | [`az_open`] | 0; [`CLOSED`], [`NO_MEMORY`], [`NEWER`] | the opened list; its JSON, with its length |
//! | [`az_read`] | 0; [`CHANGED`] | the file |
//!
//! A link of a storage:
//!
//! | function | answers | in the block |
//! |---|---|---|
//! | [`az_visit`] | 0; [`NO_LINK`], [`NO_KEY`], [`BAD_LINK`], [`OTHER_STORAGE`] | the visitor |
//! | [`az_next`] | [`ASK`], [`WORK`], [`DEVICE`], [`SHOW`] | the question with its length, and the number of its connection; or the JSON with its length |
//! | [`az_hello`] | 0; [`OVER`] | the first bytes of a connection, with their length |
//! | [`az_welcome`] | 1, or 0 when the storage refused the connection | |
//! | [`az_heard`], [`az_do`] | 0 | |
//! | [`az_visit_read`] | 0; [`CHANGED`] | the file |
//! | [`az_came`] | 0; [`OLD_CREDENTIAL`], [`STOPPED`] | the JSON of why it stopped, with its length |
//!
//! A file of either:
//!
//! | function | answers | in the block |
//! |---|---|---|
//! | [`az_step`] | [`FETCH`], [`ASK`], [`BYTES`], [`WHOLE`]; [`CHANGED`], [`NEWER`] | from and length of the bytes it needs, the most bytes of the whole object, and the address with its length; or the question as for [`az_next`]; or the plain bytes with their length, until the next step |
//!
//! Handles are given back with `az_drop_*`.

use azlin_linkkit::{list::Need, page::PageLink, visit::Question, LinkUrl, UrlError};
use azlin_wire::ids::DeviceToken;
use zeroize::Zeroizing;

use crate::{
    files::{self, Step},
    visitor::{is_welcome, Act, Came, Turn, Visitor},
    Why,
};

/// The text has no address of a list, or no id of a link.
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
/// A newer program made the list, or the file.
pub const NEWER: i32 = -8;
/// The link names a storage that the host of this page does not know. The apps can go there.
pub const OTHER_STORAGE: i32 = -9;
/// This connection is over.
pub const OVER: i32 = -10;

/// The file is whole.
pub const WHOLE: i32 = 0;
/// It needs bytes from an address.
pub const FETCH: i32 = 1;
/// It has bytes.
pub const BYTES: i32 = 2;
/// Ask the storage.
pub const ASK: i32 = 3;
/// Call [`az_do`] with [`DO_WORK`].
pub const WORK: i32 = 4;
/// Call [`az_do`] with [`DO_DEVICE`].
pub const DEVICE: i32 = 5;
/// Show the JSON.
pub const SHOW: i32 = 6;
/// The credential has run out: go on with [`az_next`].
pub const OLD_CREDENTIAL: i32 = 7;
/// Not now.
pub const STOPPED: i32 = 8;

/// For [`az_do`]: the button "Open".
pub const DO_OPEN: i32 = 1;
/// He goes on although he is seen.
pub const DO_AGREE: i32 = 2;
/// The password, as bytes.
pub const DO_PASSWORD: i32 = 3;
/// "Try again".
pub const DO_AGAIN: i32 = 4;
/// Work out the password.
pub const DO_WORK: i32 = 5;
/// The number of this browser for the link, 16 bytes.
pub const DO_DEVICE: i32 = 6;
/// Ten minutes are over.
pub const DO_GO_ON: i32 = 7;
/// The page shows the files of the last [`SHOW`].
pub const DO_TAKE: i32 = 8;

/// Where an answer goes.
pub type Out = [u64; 6];

/// A link to a bucket, with the text that the page reads.
pub struct Link {
    link: PageLink,
}

/// An opened list, with its JSON.
pub struct List {
    opened: files::List,
    json: String,
}

/// A visitor, with the last bytes that were handed out for him.
pub struct Guest {
    visitor: Visitor,
    last: Zeroizing<Vec<u8>>,
}

/// A file, with the bytes of its last step.
pub struct File {
    file: files::File,
    last: Vec<u8>,
    /// The question that is out for it.
    asked: Option<(Need, Question)>,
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

const fn no_link(why: UrlError) -> i32 {
    match why {
        UrlError::NoId => NO_LINK,
        UrlError::NoKey => NO_KEY,
        UrlError::TooLong | UrlError::BadKey | UrlError::BadBase | UrlError::BadEnd => BAD_LINK,
    }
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
        // The address of a server that signs new addresses. No page asks it any more: such a link is one of a storage now.
        Ok(link) if link.served => return BAD_LINK,
        Ok(link) => Box::new(Link { link }),
        Err(why) => return no_link(why),
    };
    let answer = i32::from(link.link.needs_password());
    let (list, size) = (link.link.list.as_ptr(), link.link.list.len());
    // SAFETY: the caller's contract. The text of the list lives as long as the link.
    unsafe { put(out, [place(Box::into_raw(link)), place(list), size as u64, 0, 0, 0]) };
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
    let opened = match files::List::open(&link.link, password, list) {
        Ok(opened) => opened,
        Err(Why::Memory) => return NO_MEMORY,
        Err(Why::Newer) => return NEWER,
        Err(Why::Closed | Why::Changed) => return CLOSED,
    };
    let list = Box::new(List { json: opened.to_json(), opened });
    let (json, size) = (list.json.as_ptr(), list.json.len());
    // SAFETY: the caller's contract. The JSON lives as long as the list.
    unsafe { put(out, [place(Box::into_raw(list)), place(json), size as u64, 0, 0, 0]) };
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
    let Some(file) = list.opened.read(index) else { return CHANGED };
    // SAFETY: the caller's contract.
    unsafe { put(out, begun(file)) };
    0
}

fn begun(file: files::File) -> Out {
    let file = Box::new(File { file, last: Vec::new(), asked: None });
    [place(Box::into_raw(file)), 0, 0, 0, 0, 0]
}

/// The next step of a file. The bytes it answers are good until the next call with this file, and a question until the
/// next call with this visitor. `guest` is null for a file of a bucket.
///
/// # Safety
///
/// `file` is one of [`az_read`] or [`az_visit_read`], `guest` is null or one of [`az_visit`], no other call uses them, and
/// `out` points at an [`Out`].
#[no_mangle]
pub unsafe extern "C" fn az_step(file: *mut File, guest: *mut Guest, out: *mut Out) -> i32 {
    // SAFETY: the caller's contract.
    let (Some(file), guest) = (unsafe { (file.as_mut(), guest.as_mut()) }) else { return BAD_CALL };
    file.last = Vec::new();
    let (answer, numbers) = match file.file.step() {
        Ok(Step::Fetch { address, from, len, object }) => {
            file.last = address.into_bytes();
            (FETCH, [from, len, object, place(file.last.as_ptr()), file.last.len() as u64, 0])
        }
        Ok(Step::Ask(need)) => {
            let Some(guest) = guest else { return BAD_CALL };
            let Some((question, connection, frame)) = guest.visitor.part(&need) else { return CHANGED };
            file.asked = Some((need, question));
            (ASK, guest.hand_out(frame, connection))
        }
        Ok(Step::Bytes(bytes)) => {
            file.last = bytes;
            (BYTES, [place(file.last.as_ptr()), file.last.len() as u64, 0, 0, 0, 0])
        }
        Ok(Step::Whole) => (WHOLE, [0; 6]),
        Err(Why::Newer) => return NEWER,
        Err(Why::Changed | Why::Closed | Why::Memory) => return CHANGED,
    };
    // SAFETY: the caller's contract.
    unsafe { put(out, numbers) };
    answer
}

/// Hands a buffer of [`az_alloc`] with bytes of the sealed object to a file: from the byte `from` on. The buffer is
/// the file's now, and is not given back.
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
    file.file.feed(from as u64, bytes.into_vec());
    0
}

impl Guest {
    /// Keeps `bytes` for the page until the next ones.
    fn hand_out(&mut self, bytes: Zeroizing<Vec<u8>>, connection: u32) -> Out {
        self.last = bytes;
        [place(self.last.as_ptr()), self.last.len() as u64, connection.into(), 0, 0, 0]
    }
}

/// Begins a visit to the link of a storage: the whole address in the browser, `https://<page>/l/<id>#<key>`.
///
/// # Safety
///
/// `text` points at `len` bytes, `out` at an [`Out`].
#[no_mangle]
pub unsafe extern "C" fn az_visit(text: *const u8, len: usize, out: *mut Out) -> i32 {
    // SAFETY: the caller's contract.
    let text = std::str::from_utf8(unsafe { bytes(text, len) }).unwrap_or_default();
    let link = match LinkUrl::parse(text) {
        Ok(link) => link,
        Err(why) => return no_link(why),
    };
    if link.storage().is_some() {
        return OTHER_STORAGE;
    }
    let guest = Box::new(Guest { visitor: Visitor::new(link), last: Zeroizing::default() });
    // SAFETY: the caller's contract.
    unsafe { put(out, [place(Box::into_raw(guest)), 0, 0, 0, 0, 0]) };
    0
}

/// What to do now. The bytes in the block are good until the next call with this visitor.
///
/// # Safety
///
/// `guest` is one of [`az_visit`] that no other call uses, `out` points at an [`Out`].
#[no_mangle]
pub unsafe extern "C" fn az_next(guest: *mut Guest, out: *mut Out) -> i32 {
    // SAFETY: the caller's contract.
    let Some(guest) = (unsafe { guest.as_mut() }) else { return BAD_CALL };
    let (answer, numbers) = match guest.visitor.next() {
        Turn::Ask { connection, frame } => (ASK, guest.hand_out(frame, connection)),
        Turn::Work => (WORK, [0; 6]),
        Turn::Device => (DEVICE, [0; 6]),
        Turn::Show(json) => (SHOW, guest.hand_out(Zeroizing::new(json.into_bytes()), 0)),
    };
    // SAFETY: the caller's contract.
    unsafe { put(out, numbers) };
    answer
}

/// The first bytes of the connection with this number.
///
/// # Safety
///
/// As for [`az_next`].
#[no_mangle]
pub unsafe extern "C" fn az_hello(guest: *mut Guest, connection: u32, out: *mut Out) -> i32 {
    // SAFETY: the caller's contract.
    let Some(guest) = (unsafe { guest.as_mut() }) else { return BAD_CALL };
    let Some(frame) = guest.visitor.hello(connection) else { return OVER };
    let numbers = guest.hand_out(frame, connection);
    // SAFETY: the caller's contract.
    unsafe { put(out, numbers) };
    0
}

/// Whether the answer to the first bytes of a connection lets us in ([`is_welcome`]).
///
/// # Safety
///
/// `answer` points at `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn az_welcome(answer: *const u8, len: usize) -> i32 {
    // SAFETY: the caller's contract.
    i32::from(is_welcome(unsafe { bytes(answer, len) }))
}

/// The answer to the question of [`az_next`]. `len` 0: the connection broke.
///
/// # Safety
///
/// `guest` is as for [`az_next`], `answer` points at `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn az_heard(guest: *mut Guest, answer: *const u8, len: usize) -> i32 {
    // SAFETY: the caller's contract.
    let (Some(guest), answer) = (unsafe { (guest.as_mut(), bytes(answer, len)) }) else { return BAD_CALL };
    guest.visitor.heard((!answer.is_empty()).then_some(answer));
    0
}

/// Something was done: one of the `DO_` numbers. The password and the number of the browser are in `data`.
///
/// # Safety
///
/// `guest` is as for [`az_next`], `data` points at `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn az_do(guest: *mut Guest, what: i32, data: *const u8, len: usize) -> i32 {
    // SAFETY: the caller's contract.
    let (Some(guest), data) = (unsafe { (guest.as_mut(), bytes(data, len)) }) else { return BAD_CALL };
    let act = match what {
        DO_OPEN => Act::Open,
        DO_AGREE => Act::Agree,
        DO_PASSWORD => Act::Password(std::str::from_utf8(data).unwrap_or_default()),
        DO_AGAIN => Act::Again,
        DO_WORK => Act::Work,
        DO_DEVICE => match data.try_into() {
            Ok(number) => Act::Device(DeviceToken::from_bytes(number)),
            Err(_) => return BAD_CALL,
        },
        DO_GO_ON => Act::GoOn,
        DO_TAKE => Act::Take,
        _ => return BAD_CALL,
    };
    guest.visitor.act(act);
    0
}

/// Begins to read the file with the number `index` of the list that the page has taken with [`DO_TAKE`].
///
/// # Safety
///
/// `guest` is one of [`az_visit`], `out` points at an [`Out`].
#[no_mangle]
pub unsafe extern "C" fn az_visit_read(guest: *const Guest, index: usize, out: *mut Out) -> i32 {
    // SAFETY: the caller's contract.
    let Some(guest) = (unsafe { guest.as_ref() }) else { return BAD_CALL };
    let Some(file) = guest.visitor.read(index) else { return CHANGED };
    // SAFETY: the caller's contract.
    unsafe { put(out, begun(file)) };
    0
}

/// The answer to the question that [`az_step`] gave for this file. `len` 0: the connection broke.
///
/// # Safety
///
/// `file` and `guest` are as for [`az_step`], `answer` points at `len` bytes, `out` at an [`Out`].
#[no_mangle]
pub unsafe extern "C" fn az_came(file: *mut File, guest: *mut Guest, answer: *const u8, len: usize, out: *mut Out) -> i32 {
    // SAFETY: the caller's contract.
    let (Some(file), Some(guest), answer) = (unsafe { (file.as_mut(), guest.as_mut(), bytes(answer, len)) }) else {
        return BAD_CALL;
    };
    let Some((need, question)) = file.asked.take() else { return BAD_CALL };
    match guest.visitor.part_came(&mut file.file, &need, &question, (!answer.is_empty()).then_some(answer)) {
        Came::Fed => 0,
        Came::OldCredential => OLD_CREDENTIAL,
        Came::Stopped(json) => {
            let numbers = guest.hand_out(Zeroizing::new(json.into_bytes()), 0);
            // SAFETY: the caller's contract.
            unsafe { put(out, numbers) };
            STOPPED
        }
    }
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

/// Gives an opened list back. Its files go on.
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

/// Gives a visitor back. His files go on.
///
/// # Safety
///
/// `guest` is one of [`az_visit`] that was not given back.
#[no_mangle]
pub unsafe extern "C" fn az_drop_visit(guest: *mut Guest) {
    if !guest.is_null() {
        // SAFETY: the caller's contract.
        drop(unsafe { Box::from_raw(guest) });
    }
}

/// Gives a file back.
///
/// # Safety
///
/// `file` is one of [`az_read`] or [`az_visit_read`] that was not given back.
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
