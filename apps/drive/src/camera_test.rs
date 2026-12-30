//! What the camera of a page takes, and what it never takes. The squares are drawn here as the screen of the other computer draws them.

use azcloud_kit::devices::{words, Joining, SeenCode, Shown};
use azul::{image::RawImageFormat, vec::U8Vec};
use azul_appkit::qr::QrCode;

use super::*;

const PARCEL: &str = "https://example.com/parcel/4711";

/// A new computer, with its code and its six words.
fn new_computer() -> Shown {
    Joining::begin().and_then(|joining| joining.shown()).expect("a new computer")
}

/// What the camera gives while it is held in front of the square of `text`.
fn frame_with(text: &str) -> VideoFrame {
    let (width, height, module) = (1280_usize, 720_usize, 8_usize);
    let symbol = QrCode::encode(text.as_bytes()).expect("the line fits into a square");
    let side = symbol.size() * module;
    let (left, top) = ((width - side) / 2, (height - side) / 2);
    let mut bytes = vec![225_u8; width * height * 4];
    for (y, x) in (0..side).flat_map(|y| (0..side).map(move |x| (y, x))) {
        if symbol.is_dark(x / module, y / module) {
            let at = ((top + y) * width + left + x) * 4;
            bytes[at..at + 3].fill(30);
        }
    }
    VideoFrame { width: 1280, height: 720, bytes: U8Vec::from_vec(bytes), format: RawImageFormat::RGBA8 }
}

/// What is read out of the square of `text`.
fn seen(text: &str) -> Vec<String> {
    azlin_qr_read::frame::read(&Luma::of_video(&frame_with(text)).expect("a frame of a camera"))
}

/// The numbers from 0 to `of`, mixed.
fn mixed(of: usize) -> Vec<usize> {
    (0..of).rev().step_by(2).chain((0..of).rev().skip(1).step_by(2)).collect()
}

fn on(lens: &mut Lens) -> &mut Camera {
    match lens {
        Lens::On(camera) => camera,
        Lens::Off | Lens::Refused => panic!("the camera is on"),
    }
}

/// Example: Anna holds her phone in front of the new laptop. The phone misses some squares and sees others twice, and once it sees the one on a parcel
/// beside the laptop. In the end it shows the six words that stand on the laptop.
#[test]
fn a_new_computer_is_read_from_its_squares_in_any_order() {
    let laptop = new_computer();
    let lines: Vec<&str> = laptop.code.lines().collect();
    let of = lines.len();
    assert!(of > 1, "the keys of a computer are longer than one square");
    let mut camera = Camera::new(For::NewComputer);
    let order = mixed(of);
    let (last, first) = order.split_last().expect("more than one");
    for (have, at) in first.iter().enumerate() {
        let texts = seen(lines[*at]);
        assert_eq!(texts, [lines[*at]], "square {at}");
        assert_eq!(camera.reads(&texts), Saw::More);
        assert_eq!(camera.says(), Says::Squares { have: have + 1, of });
        assert_eq!(camera.reads(&texts), Saw::Nothing, "the same one a second time");
        assert_eq!(camera.reads(&seen(PARCEL)), Saw::Nothing);
        assert_eq!(camera.says(), Says::Squares { have: have + 1, of });
    }
    let Saw::Text(text) = camera.reads(&seen(lines[*last])) else {
        panic!("all squares were seen");
    };
    assert_eq!(text, laptop.code, "the same text that the person would have copied");
    let code = SeenCode::from_text(&text).expect("a code");
    assert_eq!(words(code.code()), laptop.words);
}

/// She turns the camera to another computer in the middle. What was read of the first one does not get into the code of the second one.
#[test]
fn the_squares_of_two_computers_are_not_mixed() {
    let (first, second) = (new_computer(), new_computer());
    let mut camera = Camera::new(For::NewComputer);
    let lines = |computer: &Shown| computer.code.lines().map(str::to_string).collect::<Vec<_>>();
    let of = lines(&first).len();
    assert_eq!(camera.reads(&lines(&first)[1..]), Saw::More);
    assert_eq!(camera.says(), Says::Squares { have: of - 1, of });
    assert_eq!(camera.reads(&lines(&second)[..1]), Saw::More);
    assert_eq!(camera.says(), Says::Squares { have: 1, of });
    let Saw::Text(text) = camera.reads(&lines(&second)[1..]) else {
        panic!("the second computer was read");
    };
    assert_eq!(text, second.code);
    assert_eq!(words(SeenCode::from_text(&text).expect("a code").code()), second.words);
}

/// Somebody shows a square with another letter in it. The hash over all of them is wrong then, so nothing goes into the field.
#[test]
fn changed_squares_give_no_code() {
    let laptop = new_computer();
    let mut lines: Vec<String> = laptop.code.lines().map(str::to_string).collect();
    let end = lines[0].pop().expect("a letter");
    lines[0].push(if end == 'A' { 'B' } else { 'A' });
    let mut camera = Camera::new(For::NewComputer);
    assert_ne!(camera.reads(&lines[..1]), Saw::Nothing);
    assert!(!matches!(camera.reads(&lines[1..]), Saw::Text(_)));
    assert_eq!(camera.says(), Says::PointIt, "the reading begins again");
}

#[test]
fn a_newer_version_is_told() {
    let laptop = new_computer();
    let line = laptop.code.lines().next().expect("a line");
    let (word, rest) = line.split_once(':').expect("a word");
    let (form, rest) = rest.split_once(':').expect("a form");
    let mut camera = Camera::new(For::NewComputer);
    assert_eq!(camera.reads(&[format!("{word}:{form}9:{rest}")]), Saw::More);
    assert_eq!(camera.says(), Says::Newer);
}

fn storage() -> String {
    format!("azlin://203.0.113.7:12611/{}?map={}", "3".repeat(96), "5".repeat(96))
}

/// On the way back there is one square. Only the address of an account ends the search: the code of the page itself and the address of a storage go by.
#[test]
fn the_line_with_the_account_is_read_and_no_other() {
    let laptop = new_computer();
    let its_square = laptop.code.lines().next().expect("a line").to_string();
    let line = format!("{}&account={}", storage(), "7".repeat(32));
    let mut camera = Camera::new(For::Line);
    for other in [its_square, storage(), String::from(PARCEL)] {
        assert_eq!(camera.reads(&seen(&other)), Saw::Nothing, "{other}");
    }
    assert_eq!(camera.reads(&seen(&line)), Saw::Text(line.clone()));
    assert_eq!(Camera::new(For::NewComputer).reads(&[line]), Saw::Nothing, "the old computer waits for a code");
}

/// The frames of a real camera: the thread reads one of them, and a later one brings the text.
#[test]
fn a_frame_is_read_beside_the_page() {
    let line = format!("{}&account={}", storage(), "7".repeat(32));
    let frame = frame_with(&line);
    let mut camera = Camera::new(For::Line);
    let until = Instant::now() + StdDuration::from_secs(60);
    let text = loop {
        match camera.frame(&frame) {
            Saw::Text(text) => break text,
            Saw::Nothing | Saw::More => assert!(Instant::now() < until, "nothing was read"),
        }
        std::thread::sleep(StdDuration::from_millis(20));
    };
    assert_eq!(text, line);
}

/// She says no, or her company has a rule against it: the button goes, and the page is the one with the field.
#[test]
fn a_refused_camera_is_not_offered_again() {
    for state in [PermissionState::Denied, PermissionState::Restricted] {
        let mut lens = Lens::default();
        assert_eq!(lens.button(), Some("azdrive-camera-use"));
        lens.turn(For::NewComputer);
        assert_eq!(lens.button(), Some("azdrive-camera-stop"));
        assert!(lens.looks_after(state, Instant::now()));
        assert_eq!(lens.button(), None);
        lens.turn(For::NewComputer);
        lens.close();
        assert!(matches!(lens, Lens::Refused));
        assert!(!lens.looks_after(state, Instant::now()));
    }
}

/// A computer without a camera gives no picture. After ten seconds the page has its button again, but not while the question of the system is open.
#[test]
fn a_camera_without_a_picture_is_turned_off() {
    let later = |at: Instant| at + NO_PICTURE + StdDuration::from_secs(1);
    let mut lens = Lens::default();
    lens.turn(For::Line);
    let began = on(&mut lens).began;
    assert!(!lens.looks_after(PermissionState::NotDetermined, began));
    assert!(!lens.looks_after(PermissionState::Requested, later(began)));
    assert!(!lens.looks_after(PermissionState::NotDetermined, later(began)), "the ten seconds begin after the answer");
    assert!(lens.looks_after(PermissionState::NotDetermined, later(later(began))));
    assert!(matches!(lens, Lens::Off));

    lens.turn(For::Line);
    let camera = on(&mut lens);
    let began = camera.began;
    camera.works = true;
    assert!(!lens.looks_after(PermissionState::NotDetermined, later(began)));
    assert!(matches!(lens, Lens::On(_)));
}

/// Some systems give frames before they ask the person, black ones for example. The frames after her answer are read at once and not only when a clock
/// that was set back has come to its old place again.
#[test]
fn the_question_of_the_system_does_not_set_the_clock_of_the_reader_back() {
    let mut lens = Lens::default();
    lens.turn(For::NewComputer);
    let opened = on(&mut lens).opened;
    let after = |seconds| opened + StdDuration::from_secs(seconds);
    assert!(!lens.looks_after(PermissionState::Requested, after(20)));
    let camera = on(&mut lens);
    let before = camera.clock(after(20));
    assert!(camera.scan.looks_at(before));
    let next = camera.clock(after(21));
    assert!(next > before && camera.scan.looks_at(next));
    assert_eq!(next, 21_000);
}

#[test]
fn what_was_read_is_not_printed() {
    let laptop = new_computer();
    let mut camera = Camera::new(For::NewComputer);
    let lines: Vec<String> = laptop.code.lines().map(str::to_string).collect();
    camera.reads(&lines[1..]);
    let printed = format!("{:?} {:?}", Lens::On(Box::new(camera)), Saw::Text(laptop.code.clone()));
    for line in &lines {
        let part = line.rsplit(':').next().expect("a part");
        assert!(!printed.contains(part.get(..20).unwrap_or(line)), "{printed}");
    }
}
