//! The menu of the boot loader keeps its length and its other words.

use super::{super::bed::esp::LIMINE, *};

fn serial(port: Port) -> Console {
    Console::Serial {
        port,
        speed: Speed::Baud115200,
    }
}

/// As the build of the image makes the file.
fn padded(text: &str) -> String {
    format!("{text}{}", "\n".repeat(4096 - text.len()))
}

#[test]
fn the_consoles_come_into_both_lines_of_the_menu_of_our_image() {
    let words = arguments(&[Console::Screen, serial(Port::Pc(1))]).unwrap();
    assert_eq!(words, "console=tty0 console=ttyS1,115200");
    let text = padded(LIMINE);
    let new = String::from_utf8(menu(&text, &words).unwrap()).unwrap();
    assert_eq!(new.len(), text.len());
    let old = "console=ttyS0,115200";
    assert_eq!(text.matches(old).count(), LINES);
    assert_eq!(new.trim_end(), text.replace(old, &words).trim_end());
    // a second order changes them again
    let again = menu(&new, "console=ttyAMA0,9600").unwrap();
    assert_eq!(
        String::from_utf8(again).unwrap().trim_end(),
        text.replace(old, "console=ttyAMA0,9600").trim_end()
    );
}

#[test]
fn a_menu_that_is_not_ours_is_refused() {
    let words = "console=tty0";
    assert_eq!(menu(&padded("timeout: 2\n"), words), None);
    assert_eq!(menu(&padded("cmdline: a\n"), words), None);
    assert_eq!(
        menu(&padded("cmdline: a\ncmdline: b\ncmdline: c\n"), words),
        None
    );
    // the image was built without room behind the text
    assert_eq!(menu("cmdline: a\ncmdline: b\n", words), None);
    assert!(menu(&padded("cmdline: a\ncmdline: b\n"), words).is_some());
}

#[test]
fn consoles_that_no_server_has_are_refused() {
    let no = Err(SettingsNo::Consoles);
    assert_eq!(arguments(&[]), no);
    assert_eq!(arguments(&[Console::Screen, Console::Screen]), no);
    assert_eq!(arguments(&[serial(Port::Pc(8))]), no);
    assert_eq!(arguments(&[serial(Port::Arm(200))]), no);
    let five: Vec<_> = (0..5).map(|port| serial(Port::Pc(port))).collect();
    assert_eq!(arguments(&five), no);
    assert!(arguments(&five[..4]).is_ok());
}

#[test]
fn a_file_is_cut_as_it_lies_on_the_disk() {
    let cut = cut(&[(512, 3), (9, 2)], b"abcde");
    let cut: Vec<(u64, &[u8])> = cut.iter().map(|(at, bytes)| (*at, &bytes[..])).collect();
    assert_eq!(cut, [(512, &b"abc"[..]), (9, &b"de"[..])]);
}
