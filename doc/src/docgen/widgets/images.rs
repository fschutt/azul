//! The preview pictures as small PNG files.
//!
//! A preview has few colors: flat fills, a few gradients and the anti-aliased grays of text. The
//! encoder writes an indexed PNG with at most `max_colors` palette entries. A picture that
//! already has so few colors keeps all of them; any other is reduced by median cut, which keeps
//! the most used colors apart. The deflate level is the highest the `png` crate offers.

use std::collections::HashMap;

use super::render::Shot;

type Color = [u8; 4];

/// A set of distinct colors with their pixel counts, cut by median cut.
struct Bucket {
    colors: Vec<(Color, u32)>,
}

impl Bucket {
    fn pixels(&self) -> u64 {
        self.colors.iter().map(|(_, n)| u64::from(*n)).sum()
    }

    /// The channel with the widest range, and that range.
    fn widest(&self) -> (usize, u8) {
        let mut best = (0, 0);
        for ch in 0..4 {
            let lo = self.colors.iter().map(|(c, _)| c[ch]).min().unwrap_or(0);
            let hi = self.colors.iter().map(|(c, _)| c[ch]).max().unwrap_or(0);
            if hi - lo > best.1 {
                best = (ch, hi - lo);
            }
        }
        best
    }

    /// Splits at the weighted median of the widest channel.
    fn split(mut self) -> (Self, Self) {
        let (channel, _) = self.widest();
        self.colors.sort_by_key(|(c, _)| c[channel]);
        let half = self.pixels() / 2;
        let mut seen = 0u64;
        let mut at = 1;
        for (i, (_, n)) in self.colors.iter().enumerate() {
            seen += u64::from(*n);
            if seen >= half {
                at = (i + 1).clamp(1, self.colors.len() - 1);
                break;
            }
        }
        let upper = self.colors.split_off(at);
        (self, Self { colors: upper })
    }

    /// The mean color, weighted by pixels.
    fn mean(&self) -> Color {
        let total = self.pixels().max(1);
        let mut sum = [0u64; 4];
        for (c, n) in &self.colors {
            for ch in 0..4 {
                sum[ch] += u64::from(c[ch]) * u64::from(*n);
            }
        }
        let mut out = [0u8; 4];
        for ch in 0..4 {
            out[ch] = ((sum[ch] + total / 2) / total) as u8;
        }
        out
    }
}

/// The palette of `histogram`: every color if there are at most `max_colors`, else the means of
/// the median cut buckets.
fn palette_of(histogram: &HashMap<Color, u32>, max_colors: usize) -> Vec<Color> {
    let mut colors: Vec<(Color, u32)> = histogram.iter().map(|(c, n)| (*c, *n)).collect();
    // A fixed order: the output must not depend on the hasher.
    colors.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    if colors.len() <= max_colors {
        return colors.into_iter().map(|(c, _)| c).collect();
    }
    let mut buckets = vec![Bucket { colors }];
    while buckets.len() < max_colors {
        // The bucket with the most pixels that can still be split.
        let Some(i) = buckets
            .iter()
            .enumerate()
            .filter(|(_, b)| b.colors.len() > 1)
            .max_by_key(|(_, b)| (b.pixels(), b.colors.len()))
            .map(|(i, _)| i)
        else {
            break;
        };
        let bucket = buckets.swap_remove(i);
        let (a, b) = bucket.split();
        buckets.push(a);
        buckets.push(b);
    }
    let mut palette: Vec<(Color, u64)> = buckets.iter().map(|b| (b.mean(), b.pixels())).collect();
    palette.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    palette.into_iter().map(|(c, _)| c).collect()
}

fn distance(a: Color, b: Color) -> u32 {
    (0..4)
        .map(|i| {
            let d = i32::from(a[i]) - i32::from(b[i]);
            (d * d) as u32
        })
        .sum()
}

/// The index of the palette entry nearest to `c`.
fn nearest(palette: &[Color], c: Color) -> u8 {
    let mut best = (0usize, u32::MAX);
    for (i, p) in palette.iter().enumerate() {
        let d = distance(*p, c);
        if d < best.1 {
            best = (i, d);
            if d == 0 {
                break;
            }
        }
    }
    best.0 as u8
}

/// An indexed PNG of `shot` with at most `max_colors` (1 to 256) colors.
///
/// # Errors
/// The encoder of the `png` crate fails.
pub fn encode_png(shot: &Shot, max_colors: usize) -> Result<Vec<u8>, String> {
    let max_colors = max_colors.clamp(1, 256);
    let mut histogram: HashMap<Color, u32> = HashMap::new();
    for px in shot.rgba.chunks_exact(4) {
        *histogram.entry([px[0], px[1], px[2], px[3]]).or_insert(0) += 1;
    }
    let palette = palette_of(&histogram, max_colors);
    let mut index_of: HashMap<Color, u8> = HashMap::with_capacity(histogram.len());
    for color in histogram.keys() {
        index_of.insert(*color, nearest(&palette, *color));
    }
    let indices: Vec<u8> = shot
        .rgba
        .chunks_exact(4)
        .map(|px| index_of[&[px[0], px[1], px[2], px[3]]])
        .collect();

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, shot.width, shot.height);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(png::Filter::NoFilter);
        encoder.set_palette(
            palette
                .iter()
                .flat_map(|c| [c[0], c[1], c[2]])
                .collect::<Vec<u8>>(),
        );
        if palette.iter().any(|c| c[3] != 255) {
            encoder.set_trns(palette.iter().map(|c| c[3]).collect::<Vec<u8>>());
        }
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("png header: {e}"))?;
        writer
            .write_image_data(&indices)
            .map_err(|e| format!("png data: {e}"))?;
        writer.finish().map_err(|e| format!("png end: {e}"))?;
    }
    Ok(out)
}
