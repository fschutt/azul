//! AVIF: the AV1 encoder and the file around what it makes.

use std::{
    io,
    sync::{mpsc::channel, Arc},
};

use avif_serialize::{
    constants::{ColorPrimaries as FilePrimaries, MatrixCoefficients as FileMatrix, TransferCharacteristics as FileTransfer},
    Aviffy,
};
use rav1e::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};

/// The bits of a sample: ten hold smooth skies without steps, and all browsers read them.
const BITS: usize = 10;
const TOP: f32 = 1023.0;

/// How a picture is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct How {
    /// 0 (all there is) to 255.
    pub quantizer: usize,
    /// 0 (slow) to 10 (fast).
    pub speed: u8,
    /// Colours at half the resolution.
    pub halved: bool,
    pub display_p3: bool,
    pub threads: usize,
}

/// What came out.
#[derive(Debug)]
pub struct Made {
    pub file: Vec<u8>,
    /// The pixels that a browser shows of it.
    pub rgba: Vec<u8>,
}

/// Three planes, or one, each as wide and as high as it says.
struct Planes {
    planes: Vec<(usize, usize, Vec<u16>)>,
}

/// The brightness and the two colour differences of BT.601 over the full range, as JPEG has them.
fn planes_of(rgba: &[u8], width: usize, height: usize, halved: bool) -> Planes {
    let sample = |value: f32| (value.clamp(0.0, 1.0) * TOP + 0.5) as u16;
    let mut y = Vec::with_capacity(width * height);
    let (mut u, mut v) = (Vec::with_capacity(width * height), Vec::with_capacity(width * height));
    for p in rgba.chunks_exact(4) {
        let (r, g, b) = (f32::from(p[0]) / 255.0, f32::from(p[1]) / 255.0, f32::from(p[2]) / 255.0);
        let light = 0.299 * r + 0.587 * g + 0.114 * b;
        y.push(sample(light));
        u.push((b - light) / 1.772 + 0.5);
        v.push((r - light) / 1.402 + 0.5);
    }
    let whole = |plane: &[f32]| (width, height, plane.iter().map(|&value| sample(value)).collect());
    let half = |plane: &[f32]| {
        let (w, h) = (width.div_ceil(2), height.div_ceil(2));
        let mut out = Vec::with_capacity(w * h);
        for cy in 0..h {
            for cx in 0..w {
                let (x, y) = (cx * 2, cy * 2);
                let (x1, y1) = ((x + 1).min(width - 1), (y + 1).min(height - 1));
                out.push(sample((plane[y * width + x] + plane[y * width + x1] + plane[y1 * width + x] + plane[y1 * width + x1]) / 4.0));
            }
        }
        (w, h, out)
    };
    let colours = if halved { [half(&u), half(&v)] } else { [whole(&u), whole(&v)] };
    Planes { planes: std::iter::once((width, height, y)).chain(colours).collect() }
}

/// Back to RGBA the way a browser does it: a colour at half the resolution is mixed from its four neighbours.
fn rgba_of(planes: &Planes, width: usize, height: usize, halved: bool) -> Vec<u8> {
    let at = |plane: usize, x: usize, y: usize| -> f32 {
        let (w, h, data) = &planes.planes[plane];
        f32::from(data[y.min(h - 1) * w + x.min(w - 1)]) / TOP
    };
    let colour = |plane: usize, x: usize, y: usize| -> f32 {
        if !halved {
            return at(plane, x, y);
        }
        let (near_x, near_y) = (x / 2, y / 2);
        let far_x = if x % 2 == 0 { near_x.saturating_sub(1) } else { near_x + 1 };
        let far_y = if y % 2 == 0 { near_y.saturating_sub(1) } else { near_y + 1 };
        (9.0 * at(plane, near_x, near_y) + 3.0 * at(plane, far_x, near_y) + 3.0 * at(plane, near_x, far_y) + at(plane, far_x, far_y)) / 16.0
    };
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let (light, u, v) = (at(0, x, y), colour(1, x, y) - 0.5, colour(2, x, y) - 0.5);
            out.extend_from_slice(&[byte(light + 1.402 * v), byte(light - 0.344_136 * u - 0.714_136 * v), byte(light + 1.772 * u), 255]);
        }
    }
    out
}

/// The threads of the encoder. They belong to the piece of work of azlin-contain that asks for them, so one that panics costs that picture
/// and not the program. `None`: this computer has no thread left.
pub fn threads(many: usize) -> Option<Arc<ThreadPool>> {
    let builder = ThreadPoolBuilder::new().num_threads(many.max(1)).spawn_handler(|thread| {
        let (begun, begins) = channel();
        azlin_contain::spawn(Box::new(move || {
            if begun.send(()).is_ok() {
                thread.run();
            }
        }));
        // The work is dropped, and this end closes, where no thread could be started.
        begins.recv().map_err(io::Error::other)
    });
    builder.build().ok().map(Arc::new)
}

/// One still picture through the encoder: the AV1 data and the planes a decoder gets out of it.
fn encode(planes: &Planes, sampling: ChromaSampling, how: How, pool: &Arc<ThreadPool>) -> Option<(Vec<u8>, Planes)> {
    let &(width, height, _) = planes.planes.first()?;
    let color = (sampling != ChromaSampling::Cs400).then_some(ColorDescription {
        color_primaries: if how.display_p3 { ColorPrimaries::SMPTE432 } else { ColorPrimaries::BT709 },
        transfer_characteristics: TransferCharacteristics::SRGB,
        matrix_coefficients: MatrixCoefficients::BT601,
    });
    let config = EncoderConfig {
        width,
        height,
        bit_depth: BITS,
        chroma_sampling: sampling,
        pixel_range: PixelRange::Full,
        color_description: color,
        still_picture: true,
        quantizer: how.quantizer,
        min_quantizer: u8::try_from(how.quantizer).unwrap_or(u8::MAX),
        // Tiles let several processors work on one large picture; small ones lose by them.
        tiles: (width * height / (512 * 512)).clamp(1, how.threads.max(1)),
        ..EncoderConfig::with_speed_preset(how.speed)
    };
    let mut context: Context<u16> = Config::new().with_encoder_config(config).with_thread_pool(Arc::clone(pool)).new_context().ok()?;
    let mut frame = context.new_frame();
    for (plane, (w, _, data)) in frame.planes.iter_mut().zip(&planes.planes) {
        let bytes: Vec<u8> = data.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        plane.copy_from_raw_u8(&bytes, w * 2, 2);
    }
    context.send_frame(frame).ok()?;
    context.flush();
    let mut data = Vec::new();
    let mut shown = None;
    loop {
        match context.receive_packet() {
            Ok(mut packet) => {
                data.append(&mut packet.data);
                shown = packet.rec.or(shown);
            }
            Err(EncoderStatus::Encoded) => {}
            Err(EncoderStatus::LimitReached) => break,
            Err(_) => return None,
        }
    }
    let shown = shown?;
    let back = shown
        .planes
        .iter()
        .zip(&planes.planes)
        .map(|(plane, &(w, h, _))| {
            let (stride, rows) = (plane.cfg.stride, plane.data_origin());
            let mut out = Vec::with_capacity(w * h);
            for y in 0..h {
                out.extend_from_slice(rows.get(y * stride..y * stride + w)?);
            }
            Some((w, h, out))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((data, Planes { planes: back }))
}

/// The picture as an AVIF file. `None`: the encoder refuses it.
pub fn write(rgba: &[u8], width: usize, height: usize, alpha: bool, how: How, pool: &Arc<ThreadPool>) -> Option<Made> {
    let planes = planes_of(rgba, width, height, how.halved);
    let sampling = if how.halved { ChromaSampling::Cs420 } else { ChromaSampling::Cs444 };
    let (colour, back) = encode(&planes, sampling, how, pool)?;
    let mut shown = rgba_of(&back, width, height, how.halved);
    let solid = if alpha {
        // The edges of a shape show an error sooner than its inside does.
        let mask = Planes { planes: vec![(width, height, rgba.chunks_exact(4).map(|p| (f32::from(p[3]) / 255.0 * TOP + 0.5) as u16).collect())] };
        let (data, back) = encode(&mask, ChromaSampling::Cs400, How { quantizer: how.quantizer.min(40), ..how }, pool)?;
        for (p, &value) in shown.chunks_exact_mut(4).zip(&back.planes.first()?.2) {
            p[3] = (f32::from(value) / TOP * 255.0 + 0.5) as u8;
        }
        Some(data)
    } else {
        None
    };
    let mut file = Aviffy::new();
    file.set_full_color_range(true)
        .set_matrix_coefficients(FileMatrix::Bt601)
        .set_transfer_characteristics(FileTransfer::Srgb)
        .set_color_primaries(if how.display_p3 { FilePrimaries::DisplayP3 } else { FilePrimaries::Bt709 })
        .set_chroma_subsampling((how.halved, how.halved))
        .set_seq_profile(u8::from(!how.halved))
        .set_width(u32::try_from(width).ok()?)
        .set_height(u32::try_from(height).ok()?)
        .set_bit_depth(BITS as u8);
    let mut out = Vec::with_capacity(colour.len() + 512);
    file.write_slice(&mut out, &colour, solid.as_deref()).ok()?;
    Some(Made { file: out, rgba: shown })
}
