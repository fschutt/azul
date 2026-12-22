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
    let mut out: Out = [0; 4];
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
        let object = lab.bucket.get(json["files"][0]["url"].as_str().unwrap()).unwrap();

        assert_eq!(az_read(opened, 1, &mut out), CHANGED);
        assert_eq!(az_read(opened, 0, &mut out), 0);
        az_drop_list(opened);
        let file = out[0] as usize as *mut File;
        let (mut plain, mut sum) = (Vec::new(), 0);
        loop {
            match az_step(file, &mut out) {
                NEEDS => {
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
    let mut out: Out = [0; 4];
    for (text, answer) in [("", NO_LINK), ("m=x", NO_KEY), ("m=x&k=zz", BAD_LINK), ("\u{0}", NO_LINK)] {
        assert_eq!(unsafe { az_link(text.as_ptr(), text.len(), &mut out) }, answer, "{text:?}");
    }
    unsafe {
        assert_eq!(az_link([0xffu8, 0xfe].as_ptr(), 2, &mut out), NO_LINK);
        assert_eq!(az_open(std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), 0, &mut out), BAD_CALL);
        assert_eq!(az_read(std::ptr::null(), 0, &mut out), BAD_CALL);
        assert_eq!(az_step(std::ptr::null_mut(), &mut out), BAD_CALL);
        az_drop_link(std::ptr::null_mut());
        az_drop_list(std::ptr::null_mut());
        az_drop_file(std::ptr::null_mut());
    }
}
