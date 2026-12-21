//! Made-up pictures for the scenarios: a person at a desk as a camera shows one, and a shared screen with a sheet of figures. Drawn
//! here, so that no real face and no file is in the app.

use azul::image::{ImageRef, RawImage, RawImageData, RawImageFormat};

/// The size of a made-up camera picture.
pub(crate) const CAMERA: (usize, usize) = (640, 360);
/// The size of the made-up screen.
pub(crate) const SCREEN: (usize, usize) = (1280, 800);

type Rgb = [f32; 3];

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// How much of the pixel at the distance `d` outside an edge is inside: 1 inside, 0 outside, soft over `soft`.
fn inside(d: f32, soft: f32) -> f32 {
    (0.5 - d / soft).clamp(0.0, 1.0)
}

/// How far (`x`, `y`) is outside the ellipse, in about the units of the picture.
fn ellipse(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let (dx, dy) = ((x - cx) / rx, (y - cy) / ry);
    ((dx * dx + dy * dy).sqrt() - 1.0) * rx.min(ry)
}

/// The wall, the lamp's light, the hair, the skin and the clothes of a person.
static PEOPLE: [[Rgb; 5]; 4] = [
    [[0.42, 0.47, 0.50], [0.98, 0.86, 0.66], [0.20, 0.13, 0.09], [0.86, 0.66, 0.54], [0.20, 0.36, 0.42]],
    [[0.52, 0.45, 0.38], [0.80, 0.90, 0.98], [0.10, 0.09, 0.09], [0.58, 0.40, 0.29], [0.74, 0.69, 0.60]],
    [[0.30, 0.38, 0.34], [0.99, 0.90, 0.72], [0.55, 0.30, 0.14], [0.93, 0.75, 0.65], [0.55, 0.25, 0.28]],
    [[0.40, 0.38, 0.48], [0.90, 0.88, 0.99], [0.42, 0.40, 0.40], [0.78, 0.58, 0.46], [0.22, 0.24, 0.32]],
];

/// The person number `who` at a desk: a wall in the light of a window, shoulders, a head. 640 x 360, soft as a small camera is.
fn camera_rgba(who: usize) -> Vec<u8> {
    let [wall, light, hair, skin, clothes] = PEOPLE[who % PEOPLE.len()];
    let side = if who % 2 == 0 { 0.18 } else { 0.84 };
    let lean = (who as f32 * 1.7).sin() * 0.05;
    let (w, h) = CAMERA;
    let aspect = w as f32 / h as f32;
    let mut out = Vec::with_capacity(w * h * 4);
    for row in 0..h {
        for col in 0..w {
            let (x, y) = (col as f32 / h as f32, row as f32 / h as f32);
            let glow = 1.0 - ((x - side * aspect).powi(2) + (y - 0.25).powi(2)).sqrt() / 1.2;
            let mut c = mix(mix(wall, [0.08, 0.09, 0.1], y * 0.5), light, glow.max(0.0) * 0.55);
            // a shelf behind, out of focus
            let shelf = inside((y - 0.40).abs() - 0.012, 0.03) * inside((x - (1.0 - side) * aspect).abs() - 0.34, 0.06);
            c = mix(c, mix(wall, [0.1, 0.08, 0.06], 0.7), shelf * 0.8);
            let cx = aspect * 0.5 + lean;
            let toward = ((x - cx) * if side < 0.5 { -1.0 } else { 1.0 } * 1.6 + 0.5).clamp(0.0, 1.0);
            let lit = |c: Rgb| mix(mix(c, [0.03, 0.03, 0.05], 0.45), c, 0.35 + toward * 0.65);
            c = mix(c, lit(hair), inside(ellipse(x, y, cx, 0.40, 0.165, 0.215), 0.02));
            c = mix(c, lit(clothes), inside(ellipse(x, y, cx, 1.06, 0.42, 0.40), 0.015));
            c = mix(c, lit(mix(skin, [0.3, 0.15, 0.1], 0.25)), inside(ellipse(x, y, cx, 0.66, 0.065, 0.13), 0.015));
            c = mix(c, lit(skin), inside(ellipse(x, y, cx, 0.445, 0.122, 0.165), 0.014));
            c = mix(c, lit(hair), inside(ellipse(x, y, cx - 0.01, 0.295, 0.135, 0.075), 0.02));
            for eye in [-0.047_f32, 0.047] {
                c = mix(c, [0.1, 0.07, 0.06], inside(ellipse(x, y, cx + eye, 0.43, 0.013, 0.010), 0.008) * 0.85);
                c = mix(c, lit(hair), inside(ellipse(x, y, cx + eye, 0.398, 0.026, 0.005), 0.008) * 0.7);
            }
            c = mix(c, mix(skin, [0.55, 0.15, 0.15], 0.55), inside(ellipse(x, y, cx, 0.525, 0.036, 0.008), 0.010) * 0.8);
            for v in c {
                out.push((v.clamp(0.0, 1.0) * 255.0) as u8);
            }
            out.push(255);
        }
    }
    out
}

/// A sheet of figures with a chart, as someone shares their screen.
fn screen_rgba() -> Vec<u8> {
    let (w, h) = SCREEN;
    let mut out = vec![255_u8; w * h * 4];
    let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 3]| {
        for y in y0..y1.min(h) {
            for x in x0..x1.min(w) {
                let i = (y * w + x) * 4;
                out[i..i + 3].copy_from_slice(&c);
            }
        }
    };
    fill(0, 0, w, h, [246, 247, 249]);
    fill(0, 0, w, 54, [44, 92, 140]);
    fill(24, 19, 220, 35, [214, 228, 242]);
    fill(40, 96, 480, 122, [60, 66, 74]);
    for line in 0..9 {
        let y = 170 + line * 56;
        fill(40, y, 560, y + 1, [214, 218, 224]);
        fill(40, y + 20, 150 + (line * 53) % 120, y + 32, [120, 128, 138]);
        fill(330, y + 20, 390 + (line * 29) % 40, y + 32, [120, 128, 138]);
        fill(470, y + 20, 530, y + 32, if line % 3 == 1 { [196, 98, 72] } else { [84, 150, 108] });
    }
    fill(640, 96, 1230, 700, [255, 255, 255]);
    for bar in 0..7_usize {
        let height = 120 + (bar * bar * 37 + bar * 61) % 330;
        let x = 690 + bar * 76;
        fill(x, 650 - height, x + 46, 650, if bar == 5 { [226, 146, 62] } else { [74, 130, 190] });
    }
    fill(670, 650, 1210, 652, [150, 156, 164]);
    out
}

fn image((w, h): (usize, usize), rgba: Vec<u8>) -> Option<ImageRef> {
    ImageRef::create_rawimage(RawImage {
        pixels: RawImageData::U8(rgba.into()),
        width: w,
        height: h,
        premultiplied_alpha: true,
        data_format: RawImageFormat::RGBA8,
        tag: azul::vec::U8Vec::create(),
    })
    .into_option()
}

/// The camera picture of the person number `who`.
pub(crate) fn camera(who: usize) -> Option<ImageRef> {
    image(CAMERA, camera_rgba(who))
}

/// The shared screen.
pub(crate) fn screen() -> Option<ImageRef> {
    image(SCREEN, screen_rgba())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pictures_have_their_size_and_people_differ() {
        assert_eq!(camera_rgba(0).len(), CAMERA.0 * CAMERA.1 * 4);
        assert_eq!(screen_rgba().len(), SCREEN.0 * SCREEN.1 * 4);
        assert_ne!(camera_rgba(0), camera_rgba(1));
    }
}
