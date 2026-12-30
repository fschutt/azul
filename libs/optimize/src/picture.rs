//! The other forms of a picture: AVIF, and WebP without loss, beside the file that the site has.
//!
//! A form is made when the file is a JPEG, a PNG or a WebP that stands still, and kept when it is clearly smaller ([`GAIN_PERCENT`]). AVIF has
//! loss and has to reach [`LOOKS_THE_SAME`] on a measure of what people see. Its strength is found on a sample of the picture, then the whole
//! picture is made and measured. There is no WebP with loss: the encoder of the tree reached 66 on that measure with files of a third of the
//! JPEG.

use azlin_contain::Fault;

pub use crate::read::Left;
use crate::{
    avif::{self, How},
    look::alike,
    read::{read, Pixels, Profile},
};

/// The part of the work that a change of the code changes: who keeps forms between two runs keeps them under this number.
pub const MAKER: u32 = 2;
/// A form is kept when it is at least this many percent smaller than the file.
pub const GAIN_PERCENT: usize = 10;
/// The least that a form with loss scores against the picture (SSIMULACRA 2: 90 is "nobody finds it when switching between the two", 80 is
/// "nobody finds it side by side").
pub const LOOKS_THE_SAME: f64 = 85.0;
/// What the worst part of a large picture may lose against [`LOOKS_THE_SAME`].
const WORST_BELOW: f64 = 8.0;
/// A smaller file saves nothing that a visitor notices.
pub const LEAST_BYTES: usize = 1024;
/// The strengths of AVIF that are looked at, weak to strong.
const WEAKEST: usize = 12;
const STRONGEST: usize = 180;
/// The side of one square of the sample, and how many stand beside and below each other.
const SQUARE: usize = 256;
const SQUARES: usize = 2;
/// AV1's `speed` for the sample and for a picture, and for one of more than [`LARGE`] pixels.
const SPEED: u8 = 8;
const SPEED_LARGE: u8 = 10;
const LARGE: usize = 2_000_000;

/// What may be done to a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wish {
    /// Whether a picture that is stored without loss may get forms with loss (a page shows it, and no script reads it).
    pub loss: bool,
    /// The processors for this one picture.
    pub threads: usize,
}

/// What came of one form of a picture.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Form {
    Made(Vec<u8>),
    /// It is not clearly smaller than the file.
    NotSmaller,
    /// Somebody would see the difference.
    LooksDifferent,
    NotTried(NotTried),
    /// The encoder has no answer for it.
    Refused,
}

/// Why a form was not tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotTried {
    /// The form has loss, and each pixel of the picture counts.
    EachPixelCounts,
    /// The form has no loss, and the picture has lost something already: it would be larger.
    HasLoss,
    /// The form cannot carry the colours of the picture.
    Colours,
}

/// The forms of one picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forms {
    pub avif: Form,
    pub webp: Form,
}

/// The forms of a picture. The work runs behind the wall of azlin-contain: a decoder that stops gives [`Left::Stopped`].
///
/// # Errors
///
/// [`Left`]: why the picture stays the only one.
pub fn forms(bytes: Vec<u8>, wish: Wish) -> Result<Forms, Left> {
    if bytes.len() < LEAST_BYTES {
        return Err(Left::TooSmall);
    }
    match azlin_contain::run(move |_: &azlin_contain::Parts<'_, ()>| made(&bytes, wish), |()| true) {
        Ok(result) => result,
        Err(Fault::Panicked(_) | Fault::Declined) => Err(Left::Stopped),
        Err(Fault::Full | Fault::NoThread) => Err(Left::Memory),
    }
}

/// The numbers held for one pixel at the highest point: the picture, its planes, the encoder's copies.
const HELD_FOR_A_PIXEL: u64 = 48;

fn made(bytes: &[u8], wish: Wish) -> Result<Forms, Left> {
    let picture = read(bytes)?;
    if !azlin_contain::will_hold((picture.width * picture.height) as u64 * HELD_FOR_A_PIXEL) {
        return Err(Left::Memory);
    }
    let most = bytes.len() * (100 - GAIN_PERCENT) / 100;
    let avif = if !wish.loss && picture.exact {
        Form::NotTried(NotTried::EachPixelCounts)
    } else if matches!(picture.profile, Profile::Other(_)) {
        Form::NotTried(NotTried::Colours)
    } else {
        avif(&picture, wish.threads, most)?
    };
    let webp = if !picture.exact {
        Form::NotTried(NotTried::HasLoss)
    } else {
        match webp(&picture) {
            None => Form::Refused,
            Some(file) if file.len() > most => Form::NotSmaller,
            Some(file) => Form::Made(file),
        }
    };
    Ok(Forms { avif, webp })
}

/// Whether the file of a form shows the same picture.
fn same(picture: &Pixels, shown: &[u8]) -> bool {
    alike(&picture.rgba, shown, picture.width, picture.height, picture.alpha).is_some_and(|(mean, worst)| mean >= LOOKS_THE_SAME && worst >= LOOKS_THE_SAME - WORST_BELOW)
}

/// Squares from all over a large picture as one small picture; a small one as it is.
fn sample(picture: &Pixels) -> Pixels {
    let side = SQUARE * SQUARES;
    if picture.width * picture.height <= side * side * 3 / 2 || picture.width < side || picture.height < side {
        return picture.clone();
    }
    let place = |length: usize, n: usize| (n * (length - SQUARE) / (SQUARES - 1)) & !1;
    let mut rgba = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        let from_y = place(picture.height, y / SQUARE) + y % SQUARE;
        for square in 0..SQUARES {
            let at = (from_y * picture.width + place(picture.width, square)) * 4;
            rgba.extend_from_slice(&picture.rgba[at..at + SQUARE * 4]);
        }
    }
    Pixels { width: side, height: side, rgba, ..picture.clone_head() }
}

/// What [`strongest`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strongest {
    At(usize),
    /// Not even the weakest one is good enough.
    None,
    /// The picture could not be made or not be compared.
    NoAnswer,
}

/// The strongest of `low..=high` at which `score` is still at least `least`, looked for in a few steps: the score falls nearly in a line.
fn strongest(low: usize, high: usize, least: f64, mut score: impl FnMut(usize) -> Option<f64>) -> Strongest {
    let (mut good, mut bad): (Option<(usize, f64)>, Option<(usize, f64)>) = (None, None);
    let mut at = low + (high - low) * 2 / 5;
    for _ in 0..5 {
        let Some(value) = score(at) else { return Strongest::NoAnswer };
        if value >= least {
            good = Some((at, value));
        } else {
            bad = Some((at, value));
        }
        at = match (good, bad) {
            (Some((from, above)), Some((to, below))) => {
                if to - from <= 4 || above - least < 0.4 {
                    break;
                }
                // Where the line between the two crosses, a little to the safe side.
                let part = (above - least) / (above - below).max(0.01);
                from + (((to - from) as f64 * part * 0.95) as usize).clamp(1, to - from - 1)
            }
            (Some((from, _)), None) if from >= high => break,
            (Some((from, above)), None) => (from + ((above - least) * 7.0) as usize + 4).min(high),
            (None, Some((to, _))) if to <= low => return Strongest::None,
            (None, Some((to, below))) => to.saturating_sub(((least - below) * 7.0) as usize + 4).max(low),
            (None, None) => return Strongest::NoAnswer,
        };
    }
    good.map_or(Strongest::None, |(at, _)| Strongest::At(at))
}

/// The picture as AVIF.
///
/// # Errors
///
/// [`Left::Memory`]: this computer has no thread left just now. It says nothing about the picture, so it is not kept.
fn avif(picture: &Pixels, threads: usize, most: usize) -> Result<Form, Left> {
    let speed = if picture.width * picture.height > LARGE { SPEED_LARGE } else { SPEED };
    let how = |quantizer: usize| How { quantizer, speed, halved: picture.halved, display_p3: matches!(picture.profile, Profile::DisplayP3(_)), threads };
    let Some(pool) = avif::threads(threads) else { return Err(Left::Memory) };
    let part = sample(picture);
    let quantizer = match strongest(WEAKEST, STRONGEST, LOOKS_THE_SAME + 0.5, |quantizer| {
        let made = avif::write(&part.rgba, part.width, part.height, part.alpha, how(quantizer), &pool)?;
        alike(&part.rgba, &made.rgba, part.width, part.height, part.alpha).map(|(mean, _)| mean)
    }) {
        Strongest::At(quantizer) => quantizer,
        Strongest::None => return Ok(Form::LooksDifferent),
        Strongest::NoAnswer => return Ok(Form::Refused),
    };
    // The sample says it for most pictures; one whose rest is harder gets a second try.
    for quantizer in [quantizer, quantizer * 3 / 4, quantizer / 2] {
        let Some(made) = avif::write(&picture.rgba, picture.width, picture.height, picture.alpha, how(quantizer), &pool) else { return Ok(Form::Refused) };
        if made.file.len() > most {
            return Ok(Form::NotSmaller);
        }
        if same(picture, &made.rgba) {
            return Ok(Form::Made(made.file));
        }
    }
    Ok(Form::LooksDifferent)
}

/// The picture as WebP without loss.
fn webp(picture: &Pixels) -> Option<Vec<u8>> {
    let (width, height) = (u32::try_from(picture.width).ok()?, u32::try_from(picture.height).ok()?);
    let mut out = Vec::new();
    let mut encoder = image_webp::WebPEncoder::new(&mut out);
    if let Profile::DisplayP3(icc) | Profile::Other(icc) = &picture.profile {
        encoder.set_icc_profile(icc.clone());
    }
    if picture.alpha {
        encoder.encode(&picture.rgba, width, height, image_webp::ColorType::Rgba8).ok()?;
    } else {
        let rgb: Vec<u8> = picture.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        encoder.encode(&rgb, width, height, image_webp::ColorType::Rgb8).ok()?;
    }
    Some(out)
}

#[cfg(test)]
#[path = "picture_test.rs"]
mod tests;
