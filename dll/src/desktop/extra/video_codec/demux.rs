//! MP4 -> H.264 Annex-B demuxer for the video decoder (`video-native` feature).
//!
//! Extracts the H.264 track from an MP4 container, converts 4-byte length-prefixed AVCC samples
//! into Annex-B start-code NAL streams, and prepends `avcC` SPS/PPS before each keyframe so
//! `gpu-video` `EncodedInputChunk` decoding can start on any IDR. Pure Rust (`mp4` crate),
//! testable without a GPU.

use std::io::{Cursor, Read, Seek};

use azul_core::image_turn::Turn;
use mp4::{MediaType, Mp4Reader};

// Shared AVCC -> Annex-B conversion used by both this demuxer and the VideoToolbox encoder.
use super::container::append_avcc_as_annexb;
use crate::desktop::extra::byte_source::{ByteSource, Wait};

/// Where one access unit of an H.264 track is in its file, and when it is
/// shown: what a player needs to schedule it without reading it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SampleInfo {
    /// Where its bytes are in the file, and how many.
    pub offset: u64,
    pub size: u32,
    /// Its presentation time in milliseconds.
    pub pts_ms: f64,
    pub is_keyframe: bool,
}

/// Why [`H264Index::chunk`] handed out no access unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChunkError {
    /// Its bytes have not arrived (a download): they are asked for, try again.
    NotYet,
    /// It cannot be read (the file ends inside it, a read failed): why.
    Failed(String),
}

/// Header-only index of an MP4's H.264 track (`moov` parameters and sample offsets),
/// allowing [`chunk`](Self::chunk) to read access units on demand without buffering the whole file.
#[derive(Debug, Clone)]
pub(crate) struct H264Index {
    pub width: u32,
    pub height: u32,
    /// What puts a decoded picture upright: the track's matrix (`tkhd`).
    pub turn: Turn,
    pub fps: f32,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    /// Every access unit, in decode order.
    pub samples: Vec<SampleInfo>,
    /// A fragmented MP4 (`moof` boxes) is read whole: its access units.
    eager: Option<Vec<H264Chunk>>,
    /// The length of the file: no access unit goes beyond it.
    file_len: u64,
}

/// No file has more pictures than two days of film with 60 of them a second.
const MOST_PICTURES: u64 = 10_368_000;

/// The number of pictures that a file says it has, when it can be true. Each of them takes at least `bytes_each` bytes of the file, so a
/// file of 700 bytes that names 4 billion pictures is refused here, before memory is taken for them.
fn pictures(count: u64, bytes_each: u64, file_len: u64) -> Result<usize, String> {
    match count.checked_mul(bytes_each) {
        Some(bytes) if bytes <= file_len && count <= MOST_PICTURES => usize::try_from(count).map_err(|e| e.to_string()),
        Some(_) | None => Err(format!("the MP4 names {count} pictures in {file_len} bytes, which cannot be")),
    }
}

/// Counts what the readers of a whole file hold in memory. The parameter sets are repeated in front of every keyframe, so a small file
/// that names many keyframes without a content would become many times its size.
struct Held {
    bytes: u64,
    most: u64,
}

impl Held {
    fn of_file(file_len: u64) -> Held {
        // the access units of a real film are together no longer than its file; the room on top is for the repeated parameter sets
        Held { bytes: 0, most: file_len.saturating_mul(2).saturating_add(1024 * 1024) }
    }

    fn add(&mut self, annexb: &[u8]) -> Result<(), String> {
        self.bytes = self.bytes.saturating_add(annexb.len() as u64);
        if self.bytes <= self.most {
            Ok(())
        } else {
            Err(format!("the pictures of the MP4 are longer than {} bytes, more than its file can hold", self.most))
        }
    }
}

/// Pictures a second, in whole pictures; 0 when the file does not say how long it is.
fn frame_rate(count: u64, duration: u64, timescale: u32) -> f32 {
    let milliseconds = u128::from(duration) * 1000 / u128::from(timescale.max(1));
    if milliseconds == 0 { 0.0 } else { (u128::from(count) * 1000 / milliseconds) as f32 }
}

/// The values of a table of `(how many pictures, value)` runs, one value for each of the first `count` pictures. A run can say 4 billion
/// pictures: what lies behind the last picture is not walked through.
fn spread<T: Copy>(runs: &[(u32, T)], count: usize) -> impl Iterator<Item = T> + '_ {
    runs.iter().flat_map(|&(pictures, value)| core::iter::repeat_n(value, pictures as usize)).take(count)
}

impl H264Index {
    /// Indexes the H.264 track from `reader` (`len` bytes) without reading media data
    /// (except fragmented MP4s, whose `moof` access units are read eagerly).
    pub(crate) fn read<R: Read + Seek>(reader: R, len: u64) -> Result<H264Index, String> {
        let mut reader = Mp4Reader::read_header(reader, len)
            .map_err(|e| format!("mp4 header parse failed: {e}"))?;

        // The H.264/AVC video track: its parameters and its sample table.
        let mut found = None;
        for track in reader.tracks().values() {
            if track.media_type().ok() != Some(MediaType::H264) {
                continue;
            }
            let (Ok(sps), Ok(pps)) = (
                track.sequence_parameter_set(),
                track.picture_parameter_set(),
            ) else {
                continue;
            };
            let stbl = &track.trak.mdia.minf.stbl;
            let (sizes, sample_count) = if track.trafs.is_empty() && stbl.stsz.sample_size > 0 {
                let count = pictures(u64::from(stbl.stsz.sample_count), u64::from(stbl.stsz.sample_size), len)?;
                (vec![stbl.stsz.sample_size; count], count)
            } else if track.trafs.is_empty() {
                // each size takes 4 bytes in the table
                (stbl.stsz.sample_sizes.clone(), pictures(stbl.stsz.sample_sizes.len() as u64, 4, len)?)
            } else {
                let runs = || track.trafs.iter().filter_map(|traf| traf.trun.as_ref());
                if let Some(size) = runs().flat_map(|run| &run.sample_sizes).find(|size| u64::from(**size) > len) {
                    return Err(format!("the MP4 names a picture of {size} bytes, and it has {len}"));
                }
                let count = pictures(runs().map(|run| u64::from(run.sample_count)).sum(), 4, len)?;
                // the crate divides by the pictures in one fragment to find the keyframes
                if count < track.trafs.len() {
                    return Err(format!("the MP4 has {} fragments for {count} pictures", track.trafs.len()));
                }
                (Vec::new(), count)
            };
            let media = &track.trak.mdia.mdhd;
            let table = SampleTable {
                sizes,
                chunk_offsets: match (&stbl.stco, &stbl.co64) {
                    (Some(stco), _) => stco.entries.iter().map(|o| u64::from(*o)).collect(),
                    (None, Some(co64)) => co64.entries.clone(),
                    (None, None) => Vec::new(),
                },
                chunk_runs: stbl
                    .stsc
                    .entries
                    .iter()
                    .map(|e| (e.first_chunk, e.samples_per_chunk))
                    .collect(),
                deltas: stbl
                    .stts
                    .entries
                    .iter()
                    .map(|e| (e.sample_count, e.sample_delta))
                    .collect(),
                offsets: stbl.ctts.as_ref().map_or_else(Vec::new, |c| {
                    c.entries
                        .iter()
                        .map(|e| (e.sample_count, e.sample_offset))
                        .collect()
                }),
                sync: stbl.stss.as_ref().map(|s| s.entries.clone()),
            };
            found = Some((
                track.track_id(),
                u32::from(track.width()),
                u32::from(track.height()),
                sps.to_vec(),
                pps.to_vec(),
                sample_count,
                f64::from(media.timescale.max(1)),
                frame_rate(sample_count as u64, media.duration, media.timescale),
                !track.trafs.is_empty(),
                table,
                {
                    let m = &track.trak.tkhd.matrix;
                    Turn::of_matrix(m.a, m.b, m.c, m.d)
                },
            ));
            break;
        }
        let (track_id, width, height, sps, pps, sample_count, timescale, fps, fragmented, table, turn) =
            found.ok_or_else(|| String::from("no H.264/AVC video track in MP4"))?;
        if sps.is_empty() || pps.is_empty() {
            return Err(String::from("H.264 track has no SPS/PPS in its avcC box"));
        }

        if fragmented {
            // `moof` fragments: the mp4 crate places their samples; read them whole.
            let mut chunks = Vec::with_capacity(sample_count);
            let mut held = Held::of_file(len);
            // at most MOST_PICTURES, which fits
            for sid in 1..=sample_count as u32 {
                let sample = match reader.read_sample(track_id, sid) {
                    Ok(Some(s)) => s,
                    Ok(None) => continue,
                    Err(e) => return Err(format!("read_sample {sid} failed: {e}")),
                };
                let annexb = annexb_access_unit(&sample.bytes, sample.is_sync, &sps, &pps);
                held.add(&annexb)?;
                chunks.push(H264Chunk {
                    annexb,
                    pts_ms: presentation_ms(sample.start_time, sample.rendering_offset, timescale),
                    is_keyframe: sample.is_sync,
                });
            }
            let samples = chunks
                .iter()
                .map(|c| SampleInfo {
                    offset: 0,
                    size: 0,
                    pts_ms: c.pts_ms,
                    is_keyframe: c.is_keyframe,
                })
                .collect();
            return Ok(H264Index {
                width,
                height,
                turn,
                fps,
                sps,
                pps,
                samples,
                eager: Some(chunks),
                file_len: len,
            });
        }

        let samples = table.samples(timescale)?;
        Ok(H264Index {
            width,
            height,
            turn,
            fps,
            sps,
            pps,
            samples,
            eager: None,
            file_len: len,
        })
    }

    /// Access unit `index` (decode order) as Annex-B, the parameter sets in
    /// front of a keyframe, read from `source`: [`ChunkError::NotYet`] while
    /// its bytes have not arrived (with `Wait::No`; they are asked for).
    pub(crate) fn chunk(
        &self,
        source: &dyn ByteSource,
        index: usize,
        wait: Wait,
    ) -> Result<H264Chunk, ChunkError> {
        if let Some(chunks) = &self.eager {
            return chunks
                .get(index)
                .cloned()
                .ok_or_else(|| ChunkError::Failed(format!("there is no access unit {index}")));
        }
        let Some(sample) = self.samples.get(index) else {
            return Err(ChunkError::Failed(format!("there is no access unit {index}")));
        };
        // the size stands in the file: no memory for one that goes beyond its end
        if sample.offset.checked_add(u64::from(sample.size)).is_none_or(|end| end > self.file_len) {
            return Err(ChunkError::Failed(format!("the file ends inside access unit {index}")));
        }
        let mut avcc = vec![0u8; sample.size as usize];
        let mut done = 0usize;
        while done < avcc.len() {
            match source.read_at(sample.offset + done as u64, &mut avcc[done..], wait) {
                Ok(0) => {
                    return Err(ChunkError::Failed(format!(
                        "the file ends inside access unit {index}"
                    )))
                }
                Ok(n) => done += n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    return Err(ChunkError::NotYet)
                }
                Err(e) => return Err(ChunkError::Failed(e.to_string())),
            }
        }
        Ok(H264Chunk {
            annexb: annexb_access_unit(&avcc, sample.is_keyframe, &self.sps, &self.pps),
            pts_ms: sample.pts_ms,
            is_keyframe: sample.is_keyframe,
        })
    }
}

/// Converts one AVCC sample to Annex-B, prepending SPS/PPS before keyframes.
fn annexb_access_unit(avcc: &[u8], keyframe: bool, sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut annexb = Vec::with_capacity(avcc.len() + 16 + sps.len() + pps.len());
    if keyframe {
        annexb.extend_from_slice(&START_CODE);
        annexb.extend_from_slice(sps);
        annexb.extend_from_slice(&START_CODE);
        annexb.extend_from_slice(pps);
    }
    append_avcc_as_annexb(avcc, &mut annexb);
    annexb
}

/// A track's sample table, as the `stbl` boxes say it (copied out: the mp4
/// crate's box types cannot be named here).
struct SampleTable {
    /// Every sample's size (`stsz`).
    sizes: Vec<u32>,
    /// Where each chunk starts in the file (`stco` / `co64`).
    chunk_offsets: Vec<u64>,
    /// `(first chunk, samples per chunk)` runs, 1-based chunks (`stsc`).
    chunk_runs: Vec<(u32, u32)>,
    /// `(count, ticks)` decode-time steps (`stts`).
    deltas: Vec<(u32, u32)>,
    /// `(count, ticks)` composition offsets (`ctts`; none without B-frames).
    offsets: Vec<(u32, i32)>,
    /// The 1-based numbers of the keyframes (`stss`); `None`: every sample is one.
    sync: Option<Vec<u32>>,
}

impl SampleTable {
    /// Every sample, in decode order: where it is, how long, when shown,
    /// whether a keyframe.
    fn samples(&self, timescale: f64) -> Result<Vec<SampleInfo>, String> {
        let count = self.sizes.len();
        // Offsets: each chunk holds the samples its run says, back to back.
        let mut offsets = Vec::with_capacity(count);
        'runs: for (i, &(first_chunk, per_chunk)) in self.chunk_runs.iter().enumerate() {
            let next_first = self
                .chunk_runs
                .get(i + 1)
                .map_or(self.chunk_offsets.len() as u64 + 1, |r| u64::from(r.0));
            for chunk in u64::from(first_chunk)..next_first {
                let Some(mut at) = chunk
                    .checked_sub(1)
                    .and_then(|c| self.chunk_offsets.get(c as usize))
                    .copied()
                else {
                    break 'runs;
                };
                for _ in 0..per_chunk {
                    let Some(size) = self.sizes.get(offsets.len()) else {
                        break 'runs;
                    };
                    offsets.push(at);
                    at = at.saturating_add(u64::from(*size));
                }
            }
        }
        if offsets.len() < count {
            return Err(format!(
                "the MP4's sample table places {} of its {count} access units",
                offsets.len()
            ));
        }
        // Decode times (`stts`); a table that ends early continues the last time.
        let mut decode = Vec::with_capacity(count);
        let mut t = 0u64;
        for delta in spread(&self.deltas, count) {
            decode.push(t);
            t += u64::from(delta);
        }
        decode.resize(count, t);
        // Composition offsets (`ctts`) shift decode time to presentation time.
        let mut shown: Vec<i32> = spread(&self.offsets, count).collect();
        shown.resize(count, 0);
        // Keyframes (`stss`, 1-based); without the box every sample is one.
        let keyframe: Vec<bool> = match &self.sync {
            Some(numbers) => {
                let mut v = vec![false; count];
                for &n in numbers {
                    if let Some(slot) = (n as usize).checked_sub(1).and_then(|k| v.get_mut(k)) {
                        *slot = true;
                    }
                }
                v
            }
            None => vec![true; count],
        };
        Ok((0..count)
            .map(|k| SampleInfo {
                offset: offsets[k],
                size: self.sizes[k],
                pts_ms: presentation_ms(decode[k], shown[k], timescale),
                is_keyframe: keyframe[k],
            })
            .collect())
    }
}

/// 4-byte Annex-B start code, prefixed before every NAL unit.
const START_CODE: [u8; 4] = [0, 0, 0, 1];

/// One demuxed access unit (one frame's worth of NALs), Annex-B framed.
#[derive(Debug, Clone)]
pub struct H264Chunk {
    /// Annex-B bytes: start-code-prefixed NALs, with SPS+PPS prepended on
    /// keyframes so a decoder can start mid-stream.
    pub annexb: Vec<u8>,
    /// Presentation timestamp in milliseconds.
    pub pts_ms: f64,
    /// Whether this access unit is a keyframe (IDR).
    pub is_keyframe: bool,
}

/// A fully-demuxed H.264 elementary stream plus the metadata a player needs.
#[derive(Debug, Clone)]
pub struct DemuxedH264 {
    /// Coded picture width in pixels.
    pub width: u32,
    /// Coded picture height in pixels.
    pub height: u32,
    /// What puts a decoded picture upright: the track's matrix (`tkhd`).
    pub turn: Turn,
    /// Nominal frame rate (fps), best-effort from the track.
    pub fps: f32,
    /// Sequence parameter set (raw NAL bytes, no start code).
    pub sps: Vec<u8>,
    /// Picture parameter set (raw NAL bytes, no start code).
    pub pps: Vec<u8>,
    /// Access units in decode order.
    pub chunks: Vec<H264Chunk>,
}

/// Demuxes an in-memory MP4 into an Annex-B H.264 stream (assuming 4-byte NAL length prefixes).
pub fn demux_mp4_h264(mp4_bytes: &[u8]) -> Result<DemuxedH264, String> {
    let len = mp4_bytes.len() as u64;
    let mut index = H264Index::read(Cursor::new(mp4_bytes), len)?;
    let chunks = match index.eager.take() {
        Some(chunks) => chunks,
        None => {
            let mut held = Held::of_file(len);
            let mut chunks = Vec::with_capacity(index.samples.len());
            for i in 0..index.samples.len() {
                let chunk = index.chunk(&mp4_bytes, i, Wait::Yes).map_err(|why| match why {
                    ChunkError::NotYet => String::from("bytes in memory did not arrive"),
                    ChunkError::Failed(why) => why,
                })?;
                held.add(&chunk.annexb)?;
                chunks.push(chunk);
            }
            chunks
        }
    };
    Ok(DemuxedH264 {
        width: index.width,
        height: index.height,
        turn: index.turn,
        fps: index.fps,
        sps: index.sps,
        pps: index.pps,
        chunks,
    })
}

/// Computes presentation timestamp in milliseconds from decode time, `ctts` offset, and `timescale`.
fn presentation_ms(start_time: u64, rendering_offset: i32, timescale: f64) -> f64 {
    (start_time as f64 + f64::from(rendering_offset)) * 1000.0 / timescale
}

#[cfg(test)]
mod demux_tests {
    use super::*;

    /// Verifies splitting two length-prefixed AVCC NALs into Annex-B without prepending SPS/PPS.
    #[test]
    fn avcc_to_annexb_splits_length_prefixed_nals() {
        // [len=3][AA BB CC][len=2][DD EE]
        let avcc = [0, 0, 0, 3, 0xAA, 0xBB, 0xCC, 0, 0, 0, 2, 0xDD, 0xEE];
        let mut out = Vec::new();
        append_avcc_as_annexb(&avcc, &mut out);
        assert_eq!(
            out,
            vec![
                0, 0, 0, 1, 0xAA, 0xBB, 0xCC, // first NAL
                0, 0, 0, 1, 0xDD, 0xEE, // second NAL
            ]
        );
    }

    /// A film whose track asks for a quarter turn is indexed and demuxed with it.
    #[test]
    fn a_film_made_upright_on_a_phone_names_its_quarter_turn() {
        let mut file = twelve_frames();
        let source = |file: &[u8]| {
            let bytes: Arc<dyn ByteSource> =
                Arc::new(crate::desktop::extra::byte_source::MemorySource::new(file.to_vec()));
            H264Index::read(SourceReader::new(bytes, Wait::Yes), file.len() as u64).expect("indexed")
        };
        assert_eq!(source(&file).turn, Turn::default(), "the muxer's own films are not turned");
        // The matrix of the only track header (version 0: 40 bytes after the box's version).
        let tkhd = file.windows(4).position(|w| w == b"tkhd").expect("a track header");
        let at = tkhd + 4 + if file[tkhd + 4] == 1 { 52 } else { 40 };
        assert_eq!(file[at..at + 4], [0, 1, 0, 0], "the matrix starts with 1.0");
        file[at..at + 4].fill(0);
        file[at + 4..at + 8].copy_from_slice(&[0, 1, 0, 0]);
        file[at + 12..at + 16].copy_from_slice(&[0xff, 0xff, 0, 0]);
        file[at + 16..at + 20].fill(0);
        let index = source(&file);
        let quarter = Turn {
            quarters: 1,
            mirror: false,
        };
        assert_eq!((index.width, index.height, index.turn), (320, 180, quarter));
        assert_eq!(demux_mp4_h264(&file).expect("demuxed").turn, quarter);
        // Flipped left to right: [-1 0; 0 1]. The film stands, it is not upside down.
        file[at..at + 4].copy_from_slice(&[0xff, 0xff, 0, 0]);
        file[at + 4..at + 8].fill(0);
        file[at + 12..at + 16].fill(0);
        file[at + 16..at + 20].copy_from_slice(&[0, 1, 0, 0]);
        let flipped = Turn {
            quarters: 0,
            mirror: true,
        };
        assert_eq!(source(&file).turn, flipped);
    }

    /// Verifies `ctts` composition offsets adjust presentation time relative to decode time for B-frames.
    #[test]
    fn a_presentation_time_includes_the_composition_offset() {
        // 15360 ticks per second (BBB's timescale), 512 ticks per frame.
        assert_eq!(presentation_ms(0, 1024, 15360.0), 1024.0 * 1000.0 / 15360.0);
        assert_eq!(presentation_ms(512, 1536, 15360.0), 2048.0 * 1000.0 / 15360.0);
        assert_eq!(presentation_ms(1024, 0, 15360.0), 1024.0 * 1000.0 / 15360.0);
        assert_eq!(presentation_ms(1536, -512, 15360.0), 1024.0 * 1000.0 / 15360.0);
    }

    /// A truncated length prefix (claims 9 bytes, only 2 present) stops cleanly.
    #[test]
    fn avcc_to_annexb_tolerates_truncated_tail() {
        let avcc = [0, 0, 0, 9, 0x11, 0x22];
        let mut out = Vec::new();
        append_avcc_as_annexb(&avcc, &mut out);
        assert!(out.is_empty(), "an unsatisfiable length must emit nothing");
    }

    /// End-to-end against a real H.264 MP4 (the big-buck-bunny sample the user
    /// pointed at). Soft-skips when the sample isn't present so CI without the
    /// asset still passes.
    #[test]
    fn demux_big_buck_bunny_480p() {
        let path = "/tmp/video-media-samples/big-buck-bunny-480p-30sec.mp4";
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(_) => {
                eprintln!("[demux test] sample {path} absent — skipping");
                return;
            }
        };
        let d = demux_mp4_h264(&bytes).expect("demux must succeed on a valid H.264 MP4");

        assert_eq!(d.width, 854, "big-buck-bunny 480p is 854x480");
        assert_eq!(d.height, 480);
        assert!(d.fps > 20.0 && d.fps < 40.0, "≈30fps, got {}", d.fps);
        assert!(!d.sps.is_empty() && !d.pps.is_empty(), "SPS/PPS extracted");
        // SPS NAL header: forbidden_zero_bit 0 + nal_ref_idc + type 7 (SPS).
        assert_eq!(d.sps[0] & 0x1f, 7, "first SPS byte is a type-7 NAL");
        assert_eq!(d.pps[0] & 0x1f, 8, "first PPS byte is a type-8 NAL");

        assert!(
            d.chunks.len() > 100,
            "30s @30fps ≈ 900 frames, got {}",
            d.chunks.len()
        );
        let first = &d.chunks[0];
        assert!(first.is_keyframe, "first access unit must be an IDR");
        assert_eq!(&first.annexb[0..4], &START_CODE, "Annex-B framed");
        // Keyframe carries the prepended SPS (type 7) right after the start code.
        assert_eq!(first.annexb[4] & 0x1f, 7, "keyframe begins with SPS");
        let keyframes = d.chunks.iter().filter(|c| c.is_keyframe).count();
        assert!(keyframes >= 1, "at least one keyframe");
    }

    // Streaming index: header-only track metadata with on-demand chunk reads.

    use std::sync::{Arc, Mutex, PoisonError};

    use crate::desktop::extra::byte_source::SourceReader;

    /// A sequence parameter set (NAL type 7) and a picture parameter set (type 8).
    const SPS: [u8; 8] = [0x67, 0x64, 0x00, 0x1f, 0xac, 0xd9, 0x40, 0x50];
    const PPS: [u8; 4] = [0x68, 0xeb, 0xe3, 0xcb];

    /// An access unit as an encoder hands it out (Annex-B, the parameter sets in
    /// front of a keyframe), and as the demuxer hands it back.
    fn access_unit(keyframe: bool, n: u8) -> Vec<u8> {
        let mut out = Vec::new();
        if keyframe {
            for nal in [&SPS[..], &PPS[..], &[0x65, 0x88, 0x84, n, n, n][..]] {
                out.extend_from_slice(&START_CODE);
                out.extend_from_slice(nal);
            }
        } else {
            out.extend_from_slice(&START_CODE);
            out.extend_from_slice(&[0x41, 0x9a, 0x02, n, n]);
        }
        out
    }

    /// Builds 12 frames at 25 fps with a trailing `moov` box (keyframe every fourth frame).
    fn twelve_frames() -> Vec<u8> {
        let mut muxer = super::super::container::Mp4Muxer::create(320, 180, 25.0);
        for i in 0..12_u8 {
            assert!(muxer.write_annexb(azul_css::U8Vec::from_vec(access_unit(i % 4 == 0, i))));
        }
        muxer.finish().as_ref().to_vec()
    }

    /// The top-level boxes of an MP4: (type, start, end).
    fn top_boxes(file: &[u8]) -> Vec<([u8; 4], usize, usize)> {
        let mut out = Vec::new();
        let mut at = 0usize;
        while at + 8 <= file.len() {
            let size = u32::from_be_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]]);
            let kind = [file[at + 4], file[at + 5], file[at + 6], file[at + 7]];
            let end = if size == 0 { file.len() } else { at + size as usize };
            out.push((kind, at, end));
            if end <= at {
                break;
            }
            at = end;
        }
        out
    }

    /// A file of which only some byte ranges have arrived.
    struct Partial {
        bytes: Vec<u8>,
        here: Mutex<Vec<(usize, usize)>>,
    }

    impl Partial {
        fn arrive(&self, start: usize, end: usize) {
            self.here
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((start, end));
        }
        /// The end of the arrived range `offset` is in.
        fn here_until(&self, offset: usize) -> Option<usize> {
            self.here
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .filter(|(s, e)| *s <= offset && offset < *e)
                .map(|(_, e)| *e)
                .max()
        }
    }

    impl ByteSource for Partial {
        fn byte_len(&self) -> Option<u64> {
            Some(self.bytes.len() as u64)
        }
        fn read_at(&self, offset: u64, buf: &mut [u8], _wait: Wait) -> std::io::Result<usize> {
            let offset = offset as usize;
            if offset >= self.bytes.len() {
                return Ok(0);
            }
            let Some(until) = self.here_until(offset) else {
                return Err(std::io::Error::from(std::io::ErrorKind::WouldBlock));
            };
            let n = buf.len().min(until - offset);
            buf[..n].copy_from_slice(&self.bytes[offset..offset + n]);
            Ok(n)
        }
        fn has(&self, offset: u64, len: u64) -> bool {
            self.here_until(offset as usize)
                .is_some_and(|until| offset + len <= until as u64)
        }
        fn name(&self) -> String {
            String::from("partial")
        }
    }

    /// Verifies streaming playback reads a trailing `moov` header, returns `NotYet` while
    /// sample bytes are missing, and yields exact chunks once those bytes arrive.
    #[test]
    fn an_mp4_indexes_from_its_header_and_hands_a_chunk_out_only_when_its_bytes_are_here() {
        let file = twelve_frames();
        let boxes = top_boxes(&file);
        let at = |kind: &[u8; 4]| boxes.iter().position(|b| &b.0 == kind);
        let (_, mdat_start, mdat_end) = boxes[at(b"mdat").expect("an mdat")];
        assert!(at(b"moov") > at(b"mdat"), "the muxer writes the index last");
        let source = Arc::new(Partial {
            bytes: file.clone(),
            here: Mutex::new(Vec::new()),
        });
        // Everything but the media data: the file type, the media box's header,
        // the index at the end.
        source.arrive(0, mdat_start + 16);
        source.arrive(mdat_end, file.len());

        let index = H264Index::read(SourceReader::new(source.clone(), Wait::Yes), file.len() as u64)
            .expect("indexed from the header alone");
        assert_eq!((index.width, index.height), (320, 180));
        assert!((index.fps - 25.0).abs() < 0.01, "fps {}", index.fps);
        assert_eq!(index.samples.len(), 12);
        for (i, s) in index.samples.iter().enumerate() {
            assert_eq!(s.is_keyframe, i % 4 == 0, "sample {i}'s keyframe flag");
            assert!((s.pts_ms - 40.0 * i as f64).abs() < 0.01, "sample {i} at {}", s.pts_ms);
            assert!(
                s.offset >= mdat_start as u64 && s.offset + u64::from(s.size) <= mdat_end as u64,
                "sample {i} lies in the media data"
            );
        }
        assert_eq!(
            index.chunk(&*source, 0, Wait::No).map(|c| c.annexb),
            Err(ChunkError::NotYet),
            "its bytes have not arrived"
        );

        source.arrive(mdat_start, mdat_end);
        let whole = demux_mp4_h264(&file).expect("the whole file demuxes");
        assert_eq!(whole.chunks.len(), 12);
        for i in 0..12 {
            let chunk = index.chunk(&*source, i, Wait::No).expect("here now");
            assert_eq!(chunk.annexb, access_unit(i % 4 == 0, i as u8), "access unit {i}");
            assert_eq!(chunk.annexb, whole.chunks[i].annexb);
            assert_eq!(chunk.is_keyframe, whole.chunks[i].is_keyframe);
            assert!((chunk.pts_ms - whole.chunks[i].pts_ms).abs() < 1e-9);
        }
        assert!(matches!(index.chunk(&*source, 12, Wait::No), Err(ChunkError::Failed(_))));
    }

    /// Where the content of the box `kind` begins in `file` (the first box with this name).
    fn content_of(file: &[u8], kind: &[u8; 4]) -> usize {
        file.windows(4).position(|name| name == kind).expect("the box is there") + 4
    }

    /// `file` with the big-endian number `value` at `at`.
    fn with_number(mut file: Vec<u8>, at: usize, value: u32) -> Vec<u8> {
        file[at..at + 4].copy_from_slice(&value.to_be_bytes());
        file
    }

    /// A film of a few hundred bytes says that it has 4 billion pictures. Both readers refuse it, and take no memory for them (it was 16 GB).
    ///
    /// Mutation: the count of the file taken as it is, for either reader.
    #[test]
    fn a_small_file_that_names_billions_of_pictures_is_refused() {
        // stsz: version and flags, the size of all pictures (0: a table follows), how many
        let file = twelve_frames();
        let stsz = content_of(&file, b"stsz");
        for size_of_each in [1, 1000, u32::MAX] {
            let file = with_number(with_number(file.clone(), stsz + 4, size_of_each), stsz + 8, u32::MAX);
            let why = H264Index::read(Cursor::new(&file[..]), file.len() as u64).map(|index| index.samples.len()).expect_err("4 billion pictures");
            assert!(why.contains("4294967295 pictures"), "{why}");
            assert_eq!(demux_mp4_h264(&file).map(|film| film.chunks.len()), Err(why));
        }
    }

    /// A box: its length, its name, its content.
    fn a_box(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        [&(content.len() as u32 + 8).to_be_bytes()[..], name, content].concat()
    }

    /// A film in fragments (`moof`): the counts stand in the fragments then, and are compared with the length of the file as well. More
    /// fragments than pictures are refused too, because the crate would divide by zero.
    ///
    /// Mutation: memory taken for the count of a fragment; the pictures of an empty fragment asked for.
    #[test]
    fn fragments_that_name_too_many_pictures_or_none_are_refused() {
        let numbers = |numbers: &[u32]| numbers.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
        // the track 1, and a run of pictures without a size for each
        let fragment = |pictures: u32| a_box(b"traf", &[a_box(b"tfhd", &numbers(&[0, 1])), a_box(b"trun", &numbers(&[0, pictures]))].concat());
        let film = |fragments: Vec<Vec<u8>>| {
            let moof = a_box(b"moof", &[a_box(b"mfhd", &numbers(&[0, 1])), fragments.concat()].concat());
            [twelve_frames(), moof].concat()
        };
        let why = |file: Vec<u8>| demux_mp4_h264(&file).map(|film| film.chunks.len()).expect_err("refused");
        let many = why(film(vec![fragment(1_000_000), fragment(1_000_000)]));
        assert!(many.contains("2000000 pictures"), "{many}");
        assert_eq!(why(film(vec![fragment(2), fragment(0), fragment(0)])), "the MP4 has 3 fragments for 2 pictures");
    }

    /// One picture says that it is 4 GB long. It is refused by itself, and the pictures before it are still shown.
    ///
    /// Mutation: memory taken for the size before it is compared with the length of the file.
    #[test]
    fn a_picture_that_goes_beyond_the_file_is_refused_and_the_others_are_shown() {
        let file = twelve_frames();
        let last_size = content_of(&file, b"stsz") + 12 + 11 * 4;
        let file = with_number(file, last_size, 0xFFFF_FFF0);
        let index = H264Index::read(Cursor::new(&file[..]), file.len() as u64).expect("the table can be read");
        assert_eq!(index.samples.len(), 12);
        assert_eq!(index.chunk(&&file[..], 10, Wait::Yes).map(|c| c.annexb), Ok(access_unit(false, 10)));
        let refused = Err(ChunkError::Failed(String::from("the file ends inside access unit 11")));
        assert_eq!(index.chunk(&&file[..], 11, Wait::Yes).map(|c| c.annexb), refused);
        assert_eq!(demux_mp4_h264(&file).map(|film| film.chunks.len()), Err(String::from("the file ends inside access unit 11")));
    }

    /// A table of times whose runs are 4 billion pictures long, 1000 of them, for a film of 3 pictures: only the 3 are walked through.
    ///
    /// Mutation: a loop over the whole run (hours).
    #[test]
    fn a_run_behind_the_last_picture_is_not_walked_through() {
        let table = SampleTable {
            sizes: vec![10; 3],
            chunk_offsets: vec![100],
            chunk_runs: vec![(1, 3)],
            deltas: [vec![(1, 40)], vec![(u32::MAX, 20); 1000]].concat(),
            offsets: [vec![(2, 5)], vec![(u32::MAX, -5); 1000]].concat(),
            sync: None,
        };
        let samples = table.samples(1000.0).expect("a table");
        assert_eq!(samples.iter().map(|s| (s.offset, s.pts_ms)).collect::<Vec<_>>(), [(100, 5.0), (110, 45.0), (120, 55.0)]);
    }

    /// Many keyframes without a content would each get a copy of the parameter sets: the readers of a whole file stop at twice its length.
    ///
    /// Mutation: the parameter sets not counted.
    #[test]
    fn what_a_whole_file_becomes_in_memory_is_bounded_by_its_length() {
        let mut held = Held::of_file(1000);
        let most = 2 * 1000 + 1024 * 1024;
        assert_eq!(held.add(&vec![0; most]), Ok(()));
        assert!(held.add(&[0]).is_err());
        assert_eq!(pictures(MOST_PICTURES, 0, 0), Ok(10_368_000));
        assert!(pictures(MOST_PICTURES + 1, 0, u64::MAX).is_err());
        assert_eq!((pictures(5, 4, 20), pictures(6, 4, 20).is_err(), pictures(u64::MAX, 2, u64::MAX).is_err()), (Ok(5), true, true));
    }

    /// A film with the time scale 0 has no frame rate, and is no reason to end the app.
    ///
    /// Mutation: the time scale of the file as the divisor.
    #[test]
    fn a_time_scale_of_zero_is_read() {
        assert_eq!((frame_rate(12, 12, 25), frame_rate(12, 0, 25), frame_rate(12, 480, 0)), (25.0, 0.0, 0.0));
        // mdhd: version and flags, made, changed, the time scale
        let file = twelve_frames();
        let mdhd = content_of(&file, b"mdhd");
        let film = demux_mp4_h264(&with_number(file, mdhd + 12, 0)).expect("a film");
        assert_eq!(film.chunks.len(), 12);
    }

    /// The index of a real clip (B-frames: `ctts`; an edit list) places and
    /// times every access unit exactly as the mp4 crate's own reading of the
    /// whole file does. Soft-skips without the sample, like the test above.
    #[test]
    fn the_index_of_a_real_clip_matches_the_whole_file_demuxer() {
        let path = "/tmp/video-media-samples/big-buck-bunny-480p-30sec.mp4";
        let Ok(bytes) = std::fs::read(path) else {
            eprintln!("[demux test] sample {path} absent - skipping");
            return;
        };
        let mut whole = Mp4Reader::read_header(Cursor::new(&bytes[..]), bytes.len() as u64).expect("a header");
        let (id, timescale) = whole
            .tracks()
            .values()
            .find(|track| track.media_type().ok() == Some(MediaType::H264))
            .map(|track| (track.track_id(), f64::from(track.timescale())))
            .expect("a film");
        let source: Arc<dyn ByteSource> =
            Arc::new(crate::desktop::extra::byte_source::MemorySource::new(bytes.clone()));
        let index = H264Index::read(SourceReader::new(source.clone(), Wait::Yes), bytes.len() as u64)
            .expect("indexed");
        assert_eq!(index.samples.len(), whole.sample_count(id).expect("a count") as usize);
        for i in 0..index.samples.len() {
            let expected = whole.read_sample(id, i as u32 + 1).expect("read").expect("a sample");
            let chunk = index.chunk(&*source, i, Wait::Yes).expect("read");
            assert_eq!(chunk.annexb, annexb_access_unit(&expected.bytes, expected.is_sync, &index.sps, &index.pps), "access unit {i}");
            assert_eq!(chunk.is_keyframe, expected.is_sync, "access unit {i}");
            let shown_at = presentation_ms(expected.start_time, expected.rendering_offset, timescale);
            assert!((chunk.pts_ms - shown_at).abs() < 1e-9, "access unit {i}");
        }
    }
}
