//! How different two pictures look to a person: SSIMULACRA 2, from 100 (the same) down. At 90 nobody finds a difference who switches between
//! the two, at 80 nobody who has them side by side.

use ssimulacra2::{compute_frame_ssimulacra2, ColorPrimaries, Rgb, TransferCharacteristic};

/// A large picture is compared in parts of this many pixels a side: the measure holds some thirty numbers for each pixel.
const PART: usize = 1024;
/// The most parts that are compared, spread over the picture.
const PARTS: usize = 4;

fn part(rgba: &[u8], width: usize, (x, y, w, h): (usize, usize, usize, usize), behind: f32) -> Option<Rgb> {
    let mut out = Vec::with_capacity(w * h);
    for row in y..y + h {
        for p in rgba.get((row * width + x) * 4..(row * width + x + w) * 4)?.chunks_exact(4) {
            let solid = f32::from(p[3]) / 255.0;
            out.push([p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0 * solid + behind * (1.0 - solid)));
        }
    }
    Rgb::new(out, w, h, TransferCharacteristic::SRGB, ColorPrimaries::BT709).ok()
}

/// Where a side of `length` is cut: parts of [`PART`], the last one as long as the others.
fn cuts(length: usize) -> Vec<(usize, usize)> {
    if length <= PART {
        return vec![(0, length)];
    }
    let count = length.div_ceil(PART);
    (0..count).map(|n| (n * (length - PART) / (count - 1), PART)).collect()
}

/// The mean of the parts and the worst of them. `None`: the picture is too small for the measure (8 pixels a side).
pub fn alike(one: &[u8], two: &[u8], width: usize, height: usize, alpha: bool) -> Option<(f64, f64)> {
    let all: Vec<(usize, usize, usize, usize)> = cuts(height).into_iter().flat_map(|(y, h)| cuts(width).into_iter().map(move |(x, w)| (x, y, w, h))).collect();
    let step = all.len().div_ceil(PARTS);
    let mut scores = Vec::new();
    for &at in all.iter().step_by(step) {
        for &behind in if alpha { &[0.0, 1.0][..] } else { &[0.0][..] } {
            scores.push(compute_frame_ssimulacra2(part(one, width, at, behind)?, part(two, width, at, behind)?).ok()?);
        }
    }
    let worst = scores.iter().copied().fold(f64::INFINITY, f64::min);
    Some((scores.iter().sum::<f64>() / scores.len() as f64, worst))
}
