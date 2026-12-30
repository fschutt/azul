//! Reading a QR code from a picture of the camera: a frame becomes a small grey picture, and the texts of the codes in it come out.
//!
//! Every app that has a camera on one of its pages reads with this: AzCompanion the pairing code of AzReview, AzDrive the squares of a new
//! computer. There are no azul types in here, so it runs in a test without a camera. What a text means is not known here either: the page
//! decides.
//!
//! The picture is whatever stands before the camera, so everything about it is capped: the size of a frame, the size of the picture the
//! decoder works on, the decoder's work ([`read`](crate::read)), how many codes of one picture are read and how long a text may be. It is
//! read on a thread of its own, one picture at a time, so the screen never waits for it. A text can be a pairing code, which is a secret:
//! it is never logged.

use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// The longest side of the picture the decoder works on, px. The largest code that an app of ours draws for a camera has 73 modules: when
/// it fills half of this side, a module is five pixels wide.
pub const READ_SIDE: usize = 720;
/// A frame with a side longer than this is no picture of a phone's preview.
pub const FRAME_SIDE_MAX: usize = 8192;
/// The smallest code has 21 modules, and a module needs a pixel.
pub const FRAME_SIDE_MIN: usize = 21;
/// How often a frame is read, ms: the decoder takes a part of this, the screen stays smooth in between.
pub const EVERY_MS: u64 = 250;
/// The most codes of one picture that are read.
pub const CODES_MAX: usize = 4;
/// The longest text a code may hold here, bytes (the largest QR code there is holds 2,953).
pub const TEXT_MAX: usize = 3_000;

/// How the bytes of a frame lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Four bytes a pixel, red first.
    Rgba,
    /// Four bytes a pixel, blue first.
    Bgra,
    /// One byte a pixel, its brightness (the first plane of an NV12 frame).
    Grey,
}

impl Order {
    const fn bytes(self) -> usize {
        match self {
            Order::Rgba | Order::Bgra => 4,
            Order::Grey => 1,
        }
    }

    /// The brightness of one pixel.
    fn grey(self, pixel: &[u8]) -> u32 {
        let (red, green, blue) = match (self, pixel) {
            (Order::Rgba, [r, g, b, ..]) | (Order::Bgra, [b, g, r, ..]) => (u32::from(*r), u32::from(*g), u32::from(*b)),
            _ => return pixel.first().copied().map_or(255, u32::from),
        };
        (red * 77 + green * 150 + blue * 29) >> 8
    }
}

/// A grey picture, one byte a pixel, no side longer than [`READ_SIDE`].
#[derive(Clone, PartialEq, Eq)]
pub struct Luma {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Luma {
    /// The grey picture of a frame of `width` x `height` with tightly packed rows. A larger frame is made smaller by a whole number, each
    /// pixel the mean of a square of the frame: a camera that looks at a screen sees stripes, and the mean takes most of them out. `None`
    /// for a frame that is too small, too large, or shorter than its size says.
    #[must_use]
    pub fn of(bytes: &[u8], width: usize, height: usize, order: Order) -> Option<Luma> {
        let sides = FRAME_SIDE_MIN..=FRAME_SIDE_MAX;
        if !sides.contains(&width) || !sides.contains(&height) {
            return None;
        }
        let per = order.bytes();
        let row = width * per;
        let bytes = bytes.get(..row * height)?;
        let step = width.max(height).div_ceil(READ_SIDE);
        let (small_width, small_height) = (width / step, height / step);
        if small_width < FRAME_SIDE_MIN || small_height < FRAME_SIDE_MIN {
            return None;
        }
        let area = u32::try_from(step * step).ok()?;
        let mut pixels = Vec::with_capacity(small_width * small_height);
        let mut sums = vec![0_u32; small_width];
        for rows in bytes.chunks_exact(row * step) {
            sums.fill(0);
            for line in rows.chunks_exact(row) {
                for (sum, square) in sums.iter_mut().zip(line.chunks_exact(per * step)) {
                    *sum += square.chunks_exact(per).map(|pixel| order.grey(pixel)).sum::<u32>();
                }
            }
            pixels.extend(sums.iter().map(|sum| u8::try_from(sum / area).unwrap_or(u8::MAX)));
        }
        Some(Luma { width: small_width, height: small_height, pixels })
    }

    /// Its size.
    #[must_use]
    pub const fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    #[cfg(test)]
    fn at(&self, x: usize, y: usize) -> u8 {
        self.pixels[y * self.width + x]
    }
}

/// The texts of the QR codes in the picture; empty when there is none that can be read.
#[must_use]
pub fn read(picture: &Luma) -> Vec<String> {
    let mut texts = crate::read(picture.width, picture.height, &picture.pixels);
    texts.retain(|text| text.len() <= TEXT_MAX);
    texts.truncate(CODES_MAX);
    texts
}

/// Reads pictures on a thread of its own, one at a time.
#[derive(Debug, Default)]
pub struct Reader {
    under_way: Option<Receiver<Vec<String>>>,
}

impl Reader {
    /// A picture is being read.
    #[must_use]
    pub const fn is_busy(&self) -> bool {
        self.under_way.is_some()
    }

    /// Starts to read `picture`; nothing while another one is being read.
    pub fn start(&mut self, picture: Luma) {
        if self.is_busy() {
            return;
        }
        let (done, under_way) = channel();
        // Nobody may wait for it any more when it is done: then the answer goes nowhere.
        let thread = std::thread::Builder::new().name("read-qr".to_string()).spawn(move || {
            let _ = done.send(read(&picture));
        });
        // A phone without room for a thread reads the next picture.
        self.under_way = thread.is_ok().then_some(under_way);
    }

    /// The texts in the picture that was read, once.
    pub fn take(&mut self) -> Option<Vec<String>> {
        let answer = self.under_way.as_ref()?.try_recv();
        if answer != Err(TryRecvError::Empty) {
            self.under_way = None;
        }
        answer.ok()
    }
}

/// The page that scans: when the next frame is read, and whether the system refuses the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scan {
    next_look: u64,
    /// The person or a policy refused the camera: the page says so instead of showing a black box.
    pub refused: bool,
}

impl Scan {
    /// Whether the frame that arrived at `now` is read; the next one is then [`EVERY_MS`] away.
    pub fn looks_at(&mut self, now: u64) -> bool {
        if now < self.next_look {
            return false;
        }
        self.next_look = now.saturating_add(EVERY_MS);
        true
    }
}

#[cfg(test)]
#[path = "frame_test.rs"]
mod frame_test;
