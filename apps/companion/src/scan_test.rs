//! The reader of the camera's picture against codes drawn by the kit's own encoder (what AzReview shows), through what a camera does to
//! them: a larger frame, a turn, a shear, a shadow, noise. And pictures that are no code: nothing may come out, and nothing may panic.

use azul_appkit::qr::QrCode;

use super::*;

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
        usize::try_from(self.roll() % (n as u64)).unwrap_or(0)
    }
}

/// A frame with the code of `text` in it. `place` says for a point of the frame where in the code it lies, in modules.
fn frame(text: &str, width: usize, height: usize, place: impl Fn(f32, f32) -> (f32, f32)) -> Vec<u8> {
    let code = QrCode::encode(text.as_bytes()).expect("the text fits into a code");
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let (column, row) = place(x as f32, y as f32);
            let dark = column >= 0.0 && row >= 0.0 && (column as usize) < code.size() && (row as usize) < code.size() && code.is_dark(column as usize, row as usize);
            let shade = if dark { 30 } else { 225 };
            out.extend_from_slice(&[shade, shade, shade, 255]);
        }
    }
    out
}

/// An offer as long as AzReview's are.
fn offer(ticket: usize) -> String {
    azul_review_link::pairing::PairingOffer { ticket: "t".repeat(ticket), secret: [7; azul_review_link::limits::PAIRING_SECRET_BYTES] }.to_text()
}

fn read_frame(bytes: &[u8], width: usize, height: usize) -> Vec<String> {
    read(&Luma::of(bytes, width, height, Order::Rgba).expect("a frame of a camera"))
}

#[test]
fn the_code_azreview_shows_is_read_upright_turned_and_at_an_angle() {
    let text = offer(60);
    let modules = QrCode::encode(text.as_bytes()).unwrap().size() as f32;
    let (width, height) = (720.0_f32, 1280.0_f32);
    // a module is `scale` pixels, the middle of the code is the middle of the frame, turned by `angle` and pushed over by `shear`
    for (scale, angle, shear) in [(8.0_f32, 0.0_f32, 0.0_f32), (6.0, 0.0, 0.0), (8.0, 90.0, 0.0), (8.0, 180.0, 0.0), (7.0, 20.0, 0.0), (7.0, -33.0, 0.0), (8.0, 5.0, 0.15)] {
        let (sin, cos) = angle.to_radians().sin_cos();
        let bytes = frame(&text, width as usize, height as usize, |x, y| {
            let (dx, dy) = (x - width / 2.0, y - height / 2.0);
            let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
            ((u + v * shear) / scale + modules / 2.0, v / scale + modules / 2.0)
        });
        assert_eq!(read_frame(&bytes, 720, 1280), std::slice::from_ref(&text), "scale {scale}, {angle} degrees, shear {shear}");
    }
}

#[test]
fn a_shadow_and_noise_do_not_hide_it() {
    let text = offer(40);
    let modules = QrCode::encode(text.as_bytes()).unwrap().size() as f32;
    let mut bytes = frame(&text, 1280, 720, |x, y| ((x - 640.0) / 10.0 + modules / 2.0, (y - 360.0) / 10.0 + modules / 2.0));
    let mut dice = Dice(0x5EED);
    for (at, pixel) in bytes.chunks_exact_mut(4).enumerate() {
        // darker toward the right, to six tenths, and a grain of up to 20 either way
        let light = 1.0 - 0.4 * ((at % 1280) as f32 / 1280.0);
        for channel in pixel.iter_mut().take(3) {
            let grain = dice.below(41) as f32 - 20.0;
            *channel = (f32::from(*channel) * light + grain).clamp(0.0, 255.0) as u8;
        }
    }
    assert_eq!(read_frame(&bytes, 1280, 720), [text]);
}

#[test]
fn every_order_of_the_bytes_gives_the_same_picture_of_a_grey_frame_and_the_right_one_of_a_coloured_one() {
    let grey: Vec<u8> = (0..64 * 48).map(|i| (i % 251) as u8).collect();
    let four: Vec<u8> = grey.iter().flat_map(|g| [*g, *g, *g, 9]).collect();
    let of = |bytes: &[u8], order| Luma::of(bytes, 64, 48, order).unwrap();
    assert!(of(&grey, Order::Grey) == of(&four, Order::Rgba) && of(&four, Order::Rgba) == of(&four, Order::Bgra));
    // pure red is darker than pure green, whichever end of the pixel it stands at
    let red = [255, 0, 0, 255].repeat(64 * 48);
    assert_eq!(of(&red, Order::Rgba).at(5, 5), 76);
    assert_eq!(of(&red, Order::Bgra).at(5, 5), 28);
}

#[test]
fn a_large_frame_is_made_smaller_and_a_wrong_one_is_none() {
    let size = |w: usize, h: usize| Luma::of(&vec![200; w * h], w, h, Order::Grey).map(|l| l.size());
    assert_eq!(size(720, 480), Some((720, 480)));
    assert_eq!(size(1280, 720), Some((640, 360)));
    assert_eq!(size(1441, 100), Some((480, 33)), "the rest that fills no square is left out");
    assert_eq!(size(FRAME_SIDE_MIN - 1, 100), None);
    assert_eq!(size(FRAME_SIDE_MAX, 21), None, "nothing is left of its height");
    assert_eq!(Luma::of(&[0; 100], FRAME_SIDE_MAX + 1, 100, Order::Grey).map(|l| l.size()), None);
    assert_eq!(Luma::of(&[0; 100], usize::MAX, usize::MAX, Order::Rgba).map(|l| l.size()), None);
    assert_eq!(Luma::of(&vec![0; 100 * 100 * 4 - 1], 100, 100, Order::Rgba).map(|l| l.size()), None, "a byte is missing");
    let mean = Luma::of(&[0, 255].repeat(1440 / 2 * 1440), 1440, 1440, Order::Grey).unwrap();
    assert!((0..720).all(|x| mean.at(x, 7) == 127), "stripes of a screen become a grey");
}

#[test]
fn a_picture_that_is_no_code_gives_nothing_and_never_panics() {
    let mut dice = Dice(0xC0DE);
    let text = offer(60);
    let modules = QrCode::encode(text.as_bytes()).unwrap().size();
    for round in 0..160 {
        let (width, height) = (FRAME_SIDE_MIN + dice.below(300), FRAME_SIDE_MIN + dice.below(300));
        let bytes: Vec<u8> = match round % 4 {
            // plain, noise, blocks, and a real code with squares of it painted over
            0 => vec![dice.below(256) as u8; width * height * 4],
            1 => (0..width * height * 4).map(|_| dice.below(256) as u8).collect(),
            2 => {
                let side = 1 + dice.below(9);
                let seed = dice.roll();
                (0..width * height).flat_map(|i| [if Dice(seed ^ ((i % width / side) * 7919 + i / width / side + 1) as u64).roll() & 1 == 0 { 0 } else { 255 }; 4]).collect()
            }
            _ => {
                let scale = width.min(height) as f32 / (modules as f32 + 8.0);
                let mut code = frame(&text, width, height, |x, y| (x / scale - 4.0, y / scale - 4.0));
                for _ in 0..12 {
                    let (left, top, side, shade) = (dice.below(width), dice.below(height), 1 + dice.below(40), dice.below(256) as u8);
                    for y in top..(top + side).min(height) {
                        for x in left..(left + side).min(width) {
                            code[(y * width + x) * 4..(y * width + x) * 4 + 3].fill(shade);
                        }
                    }
                }
                code
            }
        };
        for found in read_frame(&bytes, width, height) {
            assert_eq!(found, text, "round {round}: a text that nobody wrote");
        }
    }
}

#[test]
fn a_frame_is_read_four_times_a_second() {
    let mut scan = Scan::default();
    let looks: Vec<u64> = (0..1_000).step_by(33).filter(|now| scan.looks_at(*now)).collect();
    assert_eq!(looks, [0, 264, 528, 792]);
}

#[test]
fn a_picture_is_read_beside_the_screens_work_and_answered_once() {
    let text = offer(40);
    let modules = QrCode::encode(text.as_bytes()).unwrap().size() as f32;
    let picture = || {
        let bytes = frame(&text, 640, 480, |x, y| ((x - 320.0) / 6.0 + modules / 2.0, (y - 240.0) / 6.0 + modules / 2.0));
        Luma::of(&bytes, 640, 480, Order::Rgba).unwrap()
    };
    let mut reader = Reader::default();
    assert!(!reader.is_busy() && reader.take().is_none());
    reader.start(picture());
    assert!(reader.is_busy());
    let start = std::time::Instant::now();
    let texts = loop {
        if let Some(texts) = reader.take() {
            break texts;
        }
        assert!(start.elapsed().as_secs() < 60, "no answer");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(texts, [text]);
    assert!(!reader.is_busy() && reader.take().is_none());
}
