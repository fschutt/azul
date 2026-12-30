use azlin_keys::SeededEntropy;
use azlin_linkkit::testing::{elsewhere, Connection, Storage, DEVICE};

use super::*;
use crate::lib_test::{noise, Lab};

/// Hands `data` over as the page does: in a buffer of the module.
fn over(data: &[u8]) -> (*mut u8, usize) {
    let pointer = az_alloc(data.len());
    // SAFETY: the buffer has as many bytes.
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), pointer, data.len()) };
    (pointer, data.len())
}

/// SAFETY of the calls in this file: every pointer is one the module gave, with the length it was given for.
fn at<'a>(out: &Out, place: usize) -> &'a [u8] {
    unsafe { std::slice::from_raw_parts(out[place] as usize as *const u8, out[place + 1] as usize) }
}

#[test]
fn the_page_reads_a_file_through_the_c_functions() {
    let bytes = noise(9_000_000);
    let lab = Lab::new(&[("a.bin", &bytes)]);
    let text = lab.link("a.bin", Some("apfel baum"));
    let mut out: Out = [0; 6];
    unsafe {
        let (link_text, len) = over(text.as_bytes());
        assert_eq!(az_link(link_text, len, &mut out), 1, "it needs a password");
        az_free(link_text, len);
        let link = out[0] as usize as *mut Link;
        let sealed = lab.bucket.get(std::str::from_utf8(at(&out, 1)).unwrap()).unwrap();
        let (list, list_len) = over(&sealed);
        let (wrong, wrong_len) = over(b"birne baum");
        assert_eq!(az_open(link, wrong, wrong_len, list, list_len, &mut out), CLOSED);
        assert_eq!(az_open(link, std::ptr::null(), 0, list, list_len, &mut out), CLOSED);
        let (right, right_len) = over(b"apfel baum");
        assert_eq!(az_open(link, right, right_len, list, list_len, &mut out), 0);
        for (pointer, len) in [(wrong, wrong_len), (right, right_len), (list, list_len)] {
            az_free(pointer, len);
        }
        az_drop_link(link);
        let opened = out[0] as usize as *mut List;
        let json: serde_json::Value = serde_json::from_slice(at(&out, 1)).unwrap();
        assert_eq!(json["files"][0]["name"], "a.bin");

        assert_eq!(az_read(opened, 1, &mut out), CHANGED);
        assert_eq!(az_read(opened, 0, &mut out), 0);
        az_drop_list(opened);
        let file = out[0] as usize as *mut File;
        let (mut plain, mut sum) = (Vec::new(), 0);
        loop {
            match az_step(file, std::ptr::null_mut(), &mut out) {
                FETCH => {
                    let object = lab.bucket.get(std::str::from_utf8(at(&out, 3)).unwrap()).unwrap();
                    let (from, len) = (out[0] as usize, out[1] as usize);
                    let (part, len) = over(&object[from..from + len]);
                    assert_eq!(az_feed(file, from as f64, part, len), 0);
                }
                BYTES => {
                    let bytes = at(&out, 0);
                    sum = az_crc32(sum, bytes.as_ptr(), bytes.len());
                    plain.extend_from_slice(bytes);
                }
                other => break assert_eq!(other, WHOLE),
            }
        }
        assert!(plain == bytes);
        assert_eq!(sum, crate::crc32(0, &bytes));
        assert_eq!(az_feed(file, -1.0, std::ptr::null_mut(), 0), BAD_CALL);
        az_drop_file(file);
    }
}

#[test]
fn a_text_that_is_no_link_says_what_is_missing() {
    let mut out: Out = [0; 6];
    let served = format!("l=https%3A%2F%2Fa.example&k={}", "0".repeat(64));
    for (text, answer) in [(served.as_str(), BAD_LINK), ("", NO_LINK), ("m=x", NO_KEY), ("m=x&k=zz", BAD_LINK), ("\u{0}", NO_LINK)] {
        assert_eq!(unsafe { az_link(text.as_ptr(), text.len(), &mut out) }, answer, "{text:?}");
    }
    unsafe {
        assert_eq!(az_link([0xffu8, 0xfe].as_ptr(), 2, &mut out), NO_LINK);
        assert_eq!(az_open(std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), 0, &mut out), BAD_CALL);
        assert_eq!(az_read(std::ptr::null(), 0, &mut out), BAD_CALL);
        assert_eq!(az_step(std::ptr::null_mut(), std::ptr::null_mut(), &mut out), BAD_CALL);
        assert_eq!(az_next(std::ptr::null_mut(), &mut out), BAD_CALL);
        assert_eq!(az_hello(std::ptr::null_mut(), 0, &mut out), BAD_CALL);
        assert_eq!(az_heard(std::ptr::null_mut(), std::ptr::null(), 0), BAD_CALL);
        assert_eq!(az_do(std::ptr::null_mut(), DO_OPEN, std::ptr::null(), 0), BAD_CALL);
        assert_eq!(az_visit_read(std::ptr::null(), 0, &mut out), BAD_CALL);
        assert_eq!(az_welcome(std::ptr::null(), 0), 0);
        az_drop_link(std::ptr::null_mut());
        az_drop_list(std::ptr::null_mut());
        az_drop_file(std::ptr::null_mut());
        az_drop_visit(std::ptr::null_mut());
    }
}

/// The page's side of a visit, with a storage that sees only the bytes.
struct Page {
    guest: *mut Guest,
    storage: Storage,
    connections: Vec<(u32, Connection)>,
}

impl Page {
    fn new(password: Option<&str>) -> Page {
        let files: [(&str, &[u8]); 2] = [("in/a.txt", b"first"), ("in/b.txt", b"second file")];
        let storage = Storage::new(&files, password, None, 4, &mut SeededEntropy::from_u64(1));
        let text = Storage::link("https://open.example.org").to_text();
        let mut out: Out = [0; 6];
        assert_eq!(unsafe { az_visit(text.as_ptr(), text.len(), &mut out) }, 0);
        Page { guest: out[0] as usize as *mut Guest, storage, connections: Vec::new() }
    }

    /// Sends a question over its connection, which begins with a hello.
    fn talk(&mut self, out: &Out) -> Vec<u8> {
        let (frame, number) = (at(out, 0).to_vec(), u32::try_from(out[2]).unwrap());
        if !self.connections.iter().any(|(known, _)| *known == number) {
            let (mut connection, mut hello): (_, Out) = (Connection::default(), [0; 6]);
            assert_eq!(unsafe { az_hello(self.guest, number, &mut hello) }, 0);
            let answer = self.storage.answer_on(&mut connection, at(&hello, 0));
            if unsafe { az_welcome(answer.as_ptr(), answer.len()) } == 0 {
                return answer;
            }
            self.connections.push((number, connection));
        }
        let (_, connection) = self.connections.iter_mut().find(|(known, _)| *known == number).unwrap();
        self.storage.answer_on(connection, &frame)
    }

    /// Goes on until there is something to show.
    fn forward(&mut self) -> serde_json::Value {
        let mut out: Out = [0; 6];
        for _ in 0..50 {
            match unsafe { az_next(self.guest, &mut out) } {
                ASK => {
                    let answer = self.talk(&out);
                    assert_eq!(unsafe { az_heard(self.guest, answer.as_ptr(), answer.len()) }, 0);
                }
                WORK => self.act(DO_WORK, &[]),
                DEVICE => self.act(DO_DEVICE, DEVICE.as_bytes()),
                other => {
                    assert_eq!(other, SHOW);
                    return serde_json::from_slice(at(&out, 0)).unwrap();
                }
            }
        }
        panic!("it never shows anything")
    }

    fn act(&mut self, what: i32, data: &[u8]) {
        assert_eq!(unsafe { az_do(self.guest, what, data.as_ptr(), data.len()) }, 0);
    }

    fn read(&mut self, index: usize) -> Vec<u8> {
        let mut out: Out = [0; 6];
        assert_eq!(unsafe { az_visit_read(self.guest, index, &mut out) }, 0);
        let file = out[0] as usize as *mut File;
        let mut plain = Vec::new();
        loop {
            match unsafe { az_step(file, self.guest, &mut out) } {
                ASK => {
                    let answer = self.talk(&out);
                    match unsafe { az_came(file, self.guest, answer.as_ptr(), answer.len(), &mut out) } {
                        0 => {}
                        OLD_CREDENTIAL => assert_eq!(self.forward()["show"], "files"),
                        other => panic!("{other}: {}", String::from_utf8_lossy(at(&out, 0))),
                    }
                }
                BYTES => plain.extend_from_slice(at(&out, 0)),
                other => {
                    assert_eq!(other, WHOLE);
                    unsafe { az_drop_file(file) };
                    return plain;
                }
            }
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        unsafe { az_drop_visit(self.guest) };
    }
}

#[test]
fn the_page_visits_a_link_through_the_c_functions() {
    let mut page = Page::new(Some("apfel baum"));
    page.storage.counts_devices = true;
    assert_eq!(page.forward()["show"], "front");
    page.act(DO_OPEN, &[]);
    assert_eq!(page.forward()["show"], "password");
    page.act(DO_PASSWORD, b"birne baum");
    assert_eq!(page.forward()["left"], 4);
    page.act(DO_PASSWORD, b"apfel baum");
    let files = page.forward();
    assert_eq!(files["files"][1]["name"], "in/b.txt");
    page.act(DO_TAKE, &[]);
    assert_eq!((page.read(0), page.read(1)), (b"first".to_vec(), b"second file".to_vec()));

    // The computer slept: the credential is over, and the storage has closed the connections.
    page.storage.credentials += 1;
    page.connections.clear();
    assert_eq!(page.read(1), b"second file");

    page.act(DO_GO_ON, &[]);
    assert_eq!(page.forward(), files);
    let mut out: Out = [0; 6];
    assert_eq!(unsafe { az_hello(page.guest, 1, &mut out) }, OVER, "the first credential is over");
    assert_eq!(unsafe { az_visit_read(page.guest, 2, &mut out) }, CHANGED);
    assert_eq!(unsafe { az_do(page.guest, 99, std::ptr::null(), 0) }, BAD_CALL);
    assert_eq!(unsafe { az_do(page.guest, DO_DEVICE, [1u8; 3].as_ptr(), 3) }, BAD_CALL);
}

#[test]
fn a_link_that_this_page_cannot_open_says_why() {
    let whole = Storage::link("https://open.example.org").to_text();
    let elsewhere = Storage::link("https://open.example.org").at_storage(elsewhere()).to_text();
    let without_key = whole.split_once('#').unwrap().0.to_string();
    let mut out: Out = [0; 6];
    for (text, answer) in [
        ("https://open.example.org/", NO_LINK),
        (&without_key, NO_KEY),
        (&whole[..whole.len() - 3], BAD_LINK),
        (&elsewhere, OTHER_STORAGE),
    ] {
        assert_eq!(unsafe { az_visit(text.as_ptr(), text.len(), &mut out) }, answer, "{text}");
    }
}
