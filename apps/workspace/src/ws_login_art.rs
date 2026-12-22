//! The pictures of the login screen: the twelve calendar miniatures of the Tres Riches Heures (the Limbourg
//! brothers, about 1412 to 1416), one for each month. The local date picks the miniature.
//!
//! `resources/LICENSE-art.txt` names the source of every miniature and the commands that made the files.

use azul::{
    error::ResultRawImageDecodeImageError,
    image::{ImageRef, RawImage},
    vec::U8VecRef,
};

/// A miniature: the picture (WebP) and the point of it, in percent from its left and from its top, that stays in
/// view when the window is too narrow or too wide for the whole of it.
pub(crate) struct Miniature {
    pub(crate) bytes: &'static [u8],
    pub(crate) anchor: (u8, u8),
    /// The key of the name of the month (appkit's words).
    pub(crate) month_key: &'static str,
}

macro_rules! miniature {
    ($file:literal, $month_key:literal, $x:literal, $y:literal) => {
        Miniature { bytes: include_bytes!(concat!("../resources/login-art/", $file, ".webp")), anchor: ($x, $y), month_key: $month_key }
    };
}

/// The miniatures, January first.
pub(crate) static MINIATURES: [Miniature; 12] = [
    // the duke at his table
    miniature!("01", "kit-month-january", 60, 60),
    // the farmhouse with the fire
    miniature!("02", "kit-month-february", 10, 70),
    // the ploughman
    miniature!("03", "kit-month-march", 90, 90),
    // the couple with the rings
    miniature!("04", "kit-month-april", 15, 80),
    // the riders in green
    miniature!("05", "kit-month-may", 50, 75),
    // the two women with the hay
    miniature!("06", "kit-month-june", 5, 90),
    // the shearers
    miniature!("07", "kit-month-july", 90, 90),
    // the riders with the falcons
    miniature!("08", "kit-month-august", 45, 70),
    // the castle over the vines
    miniature!("09", "kit-month-september", 80, 60),
    // the sower
    miniature!("10", "kit-month-october", 95, 90),
    // the swineherd
    miniature!("11", "kit-month-november", 20, 85),
    // the hounds and the boar
    miniature!("12", "kit-month-december", 50, 85),
];

/// The miniature of the month `month` (1 to 12); anything else is January.
pub(crate) fn of(month: u32) -> &'static Miniature {
    let index = usize::try_from(month.saturating_sub(1)).unwrap_or(0);
    MINIATURES.get(index).unwrap_or(&MINIATURES[0])
}

/// The month of the local date.
pub(crate) fn this_month() -> u32 {
    use chrono::Datelike;
    chrono::Local::now().month()
}

/// The picture of `miniature`, decoded (`None` when the engine cannot read it: the form has the window alone).
pub(crate) fn decode(miniature: &Miniature) -> Option<ImageRef> {
    let image = match RawImage::decode_image_bytes_any(U8VecRef::from(miniature.bytes)) {
        ResultRawImageDecodeImageError::Ok(image) => image,
        ResultRawImageDecodeImageError::Err(_) => return None,
    };
    ImageRef::create_rawimage(image).into_option()
}

#[cfg(test)]
#[path = "ws_login_art_test.rs"]
mod ws_login_art_test;
