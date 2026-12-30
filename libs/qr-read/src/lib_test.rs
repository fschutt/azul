//! Codes drawn by the kit's own encoder, through what a camera does to them, and pictures that somebody prepared to freeze or
//! to end the app that looks at them.

use std::time::{Duration, Instant};

use super::{read, SIDE_MAX, SIDE_MIN};

/// The encoder AzReview draws the pairing code with.
#[allow(dead_code)]
#[path = "../../appkit/src/qr.rs"]
pub(crate) mod qr;

/// A pseudo random number: the same pictures in every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.roll() % n as u64) as usize
    }
}

struct Sheet {
    width: usize,
    height: usize,
    luma: Vec<u8>,
}

impl Sheet {
    fn new(width: usize, height: usize) -> Self {
        Self { width, height, luma: vec![230; width * height] }
    }

    /// A rectangle; what is beside the sheet is left out.
    fn block(&mut self, x: i32, y: i32, w: i32, h: i32, shade: u8) {
        for y in y.max(0)..(y + h).min(self.height as i32) {
            for x in x.max(0)..(x + w).min(self.width as i32) {
                self.luma[y as usize * self.width + x as usize] = shade;
            }
        }
    }

    /// A corner mark whose modules are `m` px.
    fn mark(&mut self, x: i32, y: i32, m: i32) {
        self.block(x, y, 7 * m, 7 * m, 20);
        self.block(x + m, y + m, 5 * m, 5 * m, 230);
        self.block(x + 2 * m, y + 2 * m, 3 * m, 3 * m, 20);
    }

    /// The code of `text`; `place` says for a pixel where in the code it lies, in modules.
    fn code(&mut self, text: &str, place: impl Fn(f32, f32) -> (f32, f32)) {
        let code = qr::QrCode::encode(text.as_bytes()).expect("the text fits");
        let size = code.size();
        for y in 0..self.height {
            for x in 0..self.width {
                let (u, v) = place(x as f32, y as f32);
                if u >= 0.0 && v >= 0.0 && (u as usize) < size && (v as usize) < size && code.is_dark(u as usize, v as usize) {
                    self.luma[y * self.width + x] = 20;
                }
            }
        }
    }

    /// Half the size, each pixel the mean of four: what AzCompanion makes of a frame of the camera.
    fn halved(&self) -> Self {
        let (width, height) = (self.width / 2, self.height / 2);
        let at = |x: usize, y: usize| u32::from(self.luma[y * self.width + x]);
        let mean = |x: usize, y: usize| ((at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1)) / 4) as u8;
        let luma = (0..width * height).map(|i| mean(i % width * 2, i / width * 2)).collect();
        Self { width, height, luma }
    }

    fn read(&self) -> Vec<String> {
        read(self.width, self.height, &self.luma)
    }
}

fn modules(text: &str) -> f32 {
    qr::QrCode::encode(text.as_bytes()).expect("the text fits").size() as f32
}

#[test]
fn every_length_the_encoder_makes_is_read() {
    // versions 1 to 20: no small mark, one, six, and thirteen
    for length in [1, 14, 15, 26, 27, 42, 43, 62, 84, 106, 122, 152, 180, 213, 251, 412, 666] {
        let text: String = ('a'..='z').cycle().take(length).collect();
        let size = modules(&text) as usize;
        let mut sheet = Sheet::new((size + 8) * 4, (size + 8) * 4);
        sheet.code(&text, |x, y| (x / 4.0 - 4.0, y / 4.0 - 4.0));
        assert_eq!(sheet.read(), [text], "{length} bytes");
    }
}

#[test]
fn a_code_is_read_turned_from_the_side_and_in_a_mirror() {
    let text = "azreview:pair?t=0123456789abcdef0123456789abcdef&s=ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuv";
    let half = modules(text) / 2.0;
    let (width, height) = (720.0_f32, 1280.0_f32);
    for (scale, angle, shear, far, mirror) in [
        (8.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 1.0_f32),
        (4.0, 0.0, 0.0, 0.0, 1.0),
        (5.0, 11.0, 0.0, 0.0, 1.0),
        (8.0, 90.0, 0.0, 0.0, 1.0),
        (8.0, 180.0, 0.0, 0.0, 1.0),
        (7.0, -33.0, 0.0, 0.0, 1.0),
        (8.0, 5.0, 0.15, 0.0, 1.0),
        (8.0, 0.0, 0.0, 0.0004, 1.0),
        (7.0, 20.0, 0.0, 0.0, -1.0),
    ] {
        let (sin, cos) = angle.to_radians().sin_cos();
        let mut sheet = Sheet::new(720, 1280);
        sheet.code(text, |x, y| {
            let (x, y) = ((x - width / 2.0) * mirror, y - height / 2.0);
            // further away at the top
            let depth = 1.0 + far * y;
            let (x, y) = (x / depth, y / depth);
            let (u, v) = (x * cos + y * sin, y * cos - x * sin);
            ((u + v * shear) / scale + half, v / scale + half)
        });
        assert_eq!(sheet.read(), [text], "scale {scale}, {angle} degrees, shear {shear}, depth {far}, mirror {mirror}");
    }
}

/// The pairing code of AzReview, held so far away that a module is three pixels wide. The edges between black and white are grey there and a
/// corner of a mark is seen one pixel off. From that one pixel the sides of the code seemed uneven, a line of modules was counted in the row
/// beside it, and the small mark in the fourth corner was taken for something else: each alone left the code unread.
#[test]
fn a_code_whose_modules_are_three_pixels_wide_is_read() {
    let text = format!("azrv2:{}:e9e64acf:{}", "07".repeat(32), "t".repeat(60));
    let half = modules(&text) / 2.0;
    for (width, height, scale, angle, shear) in
        [(720_usize, 1280_usize, 6.0_f32, 0.0_f32, 0.0_f32), (460, 460, 6.5, -5.0, 0.05), (460, 460, 6.5, 0.0, 0.05), (460, 460, 6.5, 8.0, 0.12)]
    {
        let (sin, cos) = angle.to_radians().sin_cos();
        let mut sheet = Sheet::new(width, height);
        sheet.code(&text, |x, y| {
            let (x, y) = (x - width as f32 / 2.0, y - height as f32 / 2.0);
            let (u, v) = (x * cos + y * sin, y * cos - x * sin);
            ((u + v * shear) / scale + half, v / scale + half)
        });
        assert_eq!(sheet.halved().read(), [text.as_str()], "scale {scale}, {angle} degrees, shear {shear}");
    }
}

#[test]
fn a_code_with_a_shadow_grain_and_a_stain_is_read() {
    let text = "a stain takes a few modules, the error correction gives them back";
    let half = modules(text) / 2.0;
    let mut sheet = Sheet::new(640, 480);
    sheet.code(text, |x, y| ((x - 320.0) / 9.0 + half, (y - 240.0) / 9.0 + half));
    sheet.block(330, 250, 24, 24, 230);
    let mut dice = Dice(0x5EED);
    for (i, pixel) in sheet.luma.iter_mut().enumerate() {
        let light = 1.0 - 0.4 * (i % 640) as f32 / 640.0;
        *pixel = (f32::from(*pixel) * light + dice.below(31) as f32 - 15.0).clamp(0.0, 255.0) as u8;
    }
    assert_eq!(sheet.read(), [text]);
}

#[test]
fn two_codes_beside_each_other_are_both_read_once() {
    let mut sheet = Sheet::new(700, 320);
    for (left, text) in [(30.0, "the first"), (360.0, "the second")] {
        sheet.code(text, |x, y| ((x - left) / 10.0, (y - 40.0) / 10.0));
    }
    let mut texts = sheet.read();
    texts.sort();
    assert_eq!(texts, ["the first", "the second"]);
}

#[test]
fn a_size_that_is_none_and_a_picture_without_a_code_give_nothing() {
    assert!(read(0, 0, &[]).is_empty());
    assert!(read(SIDE_MIN - 1, 100, &[0; 2000]).is_empty());
    assert!(read(SIDE_MAX + 1, 100, &[0; 100]).is_empty());
    assert!(read(usize::MAX, usize::MAX, &[]).is_empty());
    assert!(read(100, 100, &[0; 9_999]).is_empty(), "a pixel is missing");
    for shade in [0, 128, 255] {
        assert!(read(100, 100, &[shade; 10_000]).is_empty());
    }
}

/// rqrr tries every pair of neighbours of every mark on a copy of the picture. With lines between the marks every try fails
/// late: some 400,000 copies of this picture, minutes on a computer, and the app stands still.
#[test]
fn a_sheet_full_of_corner_marks_takes_no_longer_than_its_size_allows() {
    let mut sheet = Sheet::new(1280, 720);
    for y in (4..700).step_by(28) {
        for x in (4..1260).step_by(28) {
            sheet.mark(x, y, 2);
            for line in 0..4 {
                sheet.block(x + 15 + 3 * line, y + 2, 1, 10, 20);
                sheet.block(x + 2, y + 15 + 3 * line, 10, 1, 20);
            }
        }
    }
    let start = Instant::now();
    assert!(sheet.read().is_empty());
    assert!(start.elapsed() < Duration::from_secs(20), "{:?} without optimisation", start.elapsed());
}

/// Three corners of a mark's ring on one line: with two ordinary marks beside it rqrr's `expect("rotated perspective can't
/// fail")` ended the program.
#[test]
fn a_mark_with_tails_ends_nothing() {
    let mut sheet = Sheet::new(160, 160);
    let (x, y) = (90, 40);
    sheet.mark(x, y, 1);
    sheet.block(x + 6, y - 5, 1, 26, 20);
    sheet.block(x - 3, y, 10, 1, 20);
    sheet.mark(x - 40, y, 1);
    sheet.mark(x, y + 40, 1);
    assert!(sheet.read().is_empty());
}

/// Marks of all sizes with tails, lines and stains, and real codes that are painted over: nothing ends the program, and no text
/// comes out that nobody wrote. The numbers are checked for overflow in this build.
#[test]
fn no_picture_ends_the_program_or_makes_up_a_text() {
    let mut dice = Dice(0xC0DE);
    let text = "a real code, half painted over";
    for round in 0..1500 {
        let (width, height) = (SIDE_MIN + dice.below(260), SIDE_MIN + dice.below(260));
        let mut sheet = Sheet::new(width, height);
        let at = |dice: &mut Dice| (dice.below(width) as i32 - 8, dice.below(height) as i32 - 8);
        if round % 3 == 0 {
            let scale = width.min(height) as f32 / (modules(text) + 8.0);
            sheet.code(text, |x, y| (x / scale - 4.0, y / scale - 4.0));
        }
        for _ in 0..dice.below(24) {
            let (x, y) = at(&mut dice);
            sheet.mark(x, y, 1 + dice.below(5) as i32);
        }
        for _ in 0..dice.below(40) {
            let (x, y) = at(&mut dice);
            let (long, wide) = (dice.below(120) as i32, 1 + dice.below(3) as i32);
            let shade = if dice.below(3) == 0 { 230 } else { 20 };
            if dice.below(2) == 0 {
                sheet.block(x, y, long, wide, shade);
            } else {
                sheet.block(x, y, wide, long, shade);
            }
        }
        if round % 5 == 0 {
            for pixel in &mut sheet.luma {
                if dice.below(20) == 0 {
                    *pixel = dice.below(256) as u8;
                }
            }
        }
        for found in sheet.read() {
            assert_eq!(found, text, "round {round}");
        }
    }
}
