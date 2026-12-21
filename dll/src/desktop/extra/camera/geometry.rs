//! What a phone's camera needs decided before its picture stands upright: which camera, which of
//! its sizes, how far to turn, and the frame's colours. No platform call, so a host tests it.

use azul_core::camera::CameraFacing;

/// Quarter turns clockwise that put a frame upright on the screen.
///
/// `sensor` is the turn the camera names for the screen in its natural position (Android's
/// `ACAMERA_SENSOR_ORIENTATION`, degrees clockwise), `display` how far the screen's content is
/// turned from that position (`Display.getRotation()`, in degrees). A front camera looks the other
/// way, so turning the phone turns its picture the other way too.
pub(super) fn upright_quarters(sensor: i32, display: i32, front: bool) -> u8 {
    let display = display.rem_euclid(360);
    let sensor = sensor.rem_euclid(360);
    azul_core::image_turn::quarter_turns(if front { sensor + display } else { sensor - display })
}

/// The camera to open: the `index`th of the side `wanted`, else the last of that side, else (a
/// device without one) the camera at `index`. `sides` in the system's order; `None` without a camera.
pub(super) fn choose_camera(sides: &[Option<CameraFacing>], wanted: CameraFacing, index: usize) -> Option<usize> {
    let last = sides.len().checked_sub(1)?;
    let of_side: Vec<usize> = (0..sides.len()).filter(|i| sides[*i] == Some(wanted)).collect();
    match of_side.len().checked_sub(1) {
        Some(end) => Some(of_side[index.min(end)]),
        None => Some(index.min(last)),
    }
}

/// No more is captured than this, whatever the tile's size: a phone's screen has more pixels than
/// a moving picture needs. (The sensor lies: the long side is the width.)
const MOST: (u32, u32) = (1920, 1080);

/// The size to capture at, of the ones the camera has: the smallest that covers `wanted` (held to
/// [`MOST`]) on both axes, else the largest. The wanted size itself when the camera names none.
pub(super) fn capture_size(sizes: &[(u32, u32)], wanted: (u32, u32)) -> (u32, u32) {
    let wanted = (wanted.0.min(MOST.0), wanted.1.min(MOST.1));
    let area = |s: &(u32, u32)| u64::from(s.0) * u64::from(s.1);
    let usable = || sizes.iter().copied().filter(|s| s.0 > 0 && s.1 > 0);
    usable()
        .filter(|s| s.0 >= wanted.0 && s.1 >= wanted.1)
        .min_by_key(area)
        .or_else(|| usable().max_by_key(area))
        .unwrap_or(wanted)
}

/// One plane of a `YUV_420_888` image: its bytes, and how far apart rows and samples are.
#[derive(Clone, Copy)]
pub(super) struct YuvPlane<'a> {
    pub bytes: &'a [u8],
    pub row: usize,
    pub sample: usize,
}

impl YuvPlane<'_> {
    fn at(&self, x: usize, y: usize) -> Option<f32> {
        self.bytes.get(y * self.row + x * self.sample).map(|v| f32::from(*v))
    }
}

/// `width` x `height` RGBA8 rows of the three planes in `out`; `false` when a plane is too short.
pub(super) fn yuv_to_rgba(planes: [YuvPlane<'_>; 3], width: usize, height: usize, out: &mut Vec<u8>) -> bool {
    let [luma, blue, red] = planes;
    out.clear();
    out.reserve(width.saturating_mul(height).saturating_mul(4));
    for y in 0..height {
        for x in 0..width {
            let (Some(l), Some(b), Some(r)) = (luma.at(x, y), blue.at(x / 2, y / 2), red.at(x / 2, y / 2)) else {
                return false;
            };
            let (b, r) = (b - 128.0, r - 128.0);
            // `as` saturates: 0..=255.
            out.extend_from_slice(&[
                (l + 1.402 * r) as u8,
                (l - 0.344 * b - 0.714 * r) as u8,
                (l + 1.772 * b) as u8,
                255,
            ]);
        }
    }
    true
}

#[cfg(test)]
#[path = "geometry_test.rs"]
mod geometry_test;
