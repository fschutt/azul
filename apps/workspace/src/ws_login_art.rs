//! The art of the login screen: the figures of the calendar of the Tres Riches Heures (the Limbourg brothers,
//! about 1412 to 1416), cut from their miniatures with the outline as the alpha. The local date picks the figure:
//! the month names the miniature, the day takes turns among the figures of that month.
//!
//! `resources/LICENSE-art.txt` names the source of every miniature and the commands that made the files.

use azul::{
    error::ResultRawImageDecodeImageError,
    image::{ImageRef, RawImage},
    vec::U8VecRef,
};

/// A figure: the month of its miniature (1 to 12), the picture (WebP with alpha) and its size in px.
pub(crate) struct Cutout {
    pub(crate) month: u32,
    pub(crate) name: &'static str,
    pub(crate) bytes: &'static [u8],
    pub(crate) size: (f32, f32),
}

macro_rules! cutout {
    ($month:literal, $name:literal, $width:literal, $height:literal) => {
        Cutout { month: $month, name: $name, bytes: include_bytes!(concat!("../resources/login-art/", $name, ".webp")), size: ($width, $height) }
    };
}

/// Every figure, in the order of the months. Each month has at least one.
pub(crate) static CUTOUTS: [Cutout; 16] = [
    cutout!(1, "01-servant-blue", 308.0, 577.0),
    cutout!(1, "01-boy-bending", 147.0, 157.0),
    cutout!(2, "02-woman-blue", 240.0, 338.0),
    cutout!(2, "02-woman-muffled", 122.0, 246.0),
    cutout!(3, "03-ploughman", 179.0, 328.0),
    cutout!(4, "04-lord-blue-robe", 253.0, 677.0),
    cutout!(5, "05-lady-lilac", 129.0, 343.0),
    cutout!(6, "06-woman-left", 226.0, 454.0),
    cutout!(7, "07-shearer", 228.0, 293.0),
    cutout!(8, "08-lady-pink", 135.0, 457.0),
    cutout!(8, "08-falconer", 168.0, 268.0),
    cutout!(9, "09-pickers-left", 446.0, 281.0),
    cutout!(9, "09-oxen-right", 173.0, 255.0),
    cutout!(10, "10-sower", 228.0, 460.0),
    cutout!(11, "11-swineherd", 338.0, 555.0),
    cutout!(12, "12-hunter-right", 149.0, 463.0),
];

/// The keys of the names of the months (appkit's words), January first.
static MONTH_KEYS: [&str; 12] = [
    "kit-month-january",
    "kit-month-february",
    "kit-month-march",
    "kit-month-april",
    "kit-month-may",
    "kit-month-june",
    "kit-month-july",
    "kit-month-august",
    "kit-month-september",
    "kit-month-october",
    "kit-month-november",
    "kit-month-december",
];

/// A month as the table knows it: 1 to 12, anything else is January.
fn known(month: u32) -> u32 {
    if (1..=12).contains(&month) {
        month
    } else {
        1
    }
}

/// The figure of the day `day` of the month `month`: the figures of the month take turns by the day.
pub(crate) fn of(month: u32, day: u32) -> &'static Cutout {
    let month = known(month);
    let of_month = CUTOUTS.iter().filter(|cutout| cutout.month == month);
    let count = of_month.clone().count().max(1);
    let turn = usize::try_from(day.saturating_sub(1)).unwrap_or(0) % count;
    // every month has a figure (a test holds the table to it); January's first stands in
    of_month.clone().nth(turn).unwrap_or(&CUTOUTS[0])
}

/// The key of the name of the month `month`.
pub(crate) fn month_key(month: u32) -> &'static str {
    let index = usize::try_from(known(month) - 1).unwrap_or(0);
    MONTH_KEYS.get(index).copied().unwrap_or("kit-month-january")
}

/// The month and the day of the local date.
pub(crate) fn today() -> (u32, u32) {
    use chrono::Datelike;
    let now = chrono::Local::now();
    (now.month(), now.day())
}

/// The picture of `cutout`, decoded (`None` when the engine cannot read it: the panel shows no figure).
pub(crate) fn decode(cutout: &Cutout) -> Option<ImageRef> {
    let image = match RawImage::decode_image_bytes_any(U8VecRef::from(cutout.bytes)) {
        ResultRawImageDecodeImageError::Ok(image) => image,
        ResultRawImageDecodeImageError::Err(_) => return None,
    };
    ImageRef::create_rawimage(image).into_option()
}

/// The size of `cutout` inside a box of `max` px: scaled to fit, and made at most `grow` times larger than it is.
pub(crate) fn fit(cutout: &Cutout, max: (f32, f32), grow: f32) -> (f32, f32) {
    let (width, height) = cutout.size;
    let scale = (max.0 / width).min(max.1 / height).min(grow);
    ((width * scale).round(), (height * scale).round())
}

#[cfg(test)]
#[path = "ws_login_art_test.rs"]
mod ws_login_art_test;
