//! Reads what a player needs out of an MP4 without its pictures: the H.264 track, its
//! parameter sets, and where each picture is.
//!
//! The file comes from somebody else, so every length and every count in it is a claim. Three
//! rules make a false one harmless:
//!
//! - A box is a slice of the box around it (`Boxes`). It cannot reach beyond it, and one that
//!   is shorter than its own header is refused, so no walk stands still or goes back.
//! - A table is read only when its bytes are there (`Numbers::table`). 40 bytes that name 4
//!   billion entries are refused before the first of them is counted.
//! - What takes no bytes (the pictures of a fragment that all have one size) is counted
//!   against the length of the file (`pictures`).

use std::io::{Read, Seek, SeekFrom};

use azul_core::image_turn::Turn;

use super::demux::{pictures, presentation_ms, SampleInfo, SampleTable};

/// The name of a box.
type Name = [u8; 4];

/// The index of a film with [`MOST_PICTURES`](super::demux::MOST_PICTURES) pictures, 44 bytes
/// for each in its tables, is shorter than this.
const LONGEST_INDEX: u64 = 512 * 1024 * 1024;

/// The H.264 track of a film and all of its pictures.
pub(super) struct Film {
    pub width: u32,
    pub height: u32,
    /// What puts a decoded picture upright: the track's matrix (`tkhd`).
    pub turn: Turn,
    /// Ticks in a second, never 0.
    pub timescale: u32,
    /// How long the film is, in ticks; 0: the file does not say.
    pub duration: u64,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    /// Every picture, in the order in which they are decoded.
    pub samples: Vec<SampleInfo>,
}

/// Reads the index of the film in `reader`, which is `len` bytes long. The pictures themselves
/// are not read.
pub(super) fn read_film<R: Read + Seek>(mut reader: R, len: u64) -> Result<Film, String> {
    let mut found: Option<Track> = None;
    let mut at = 0u64;
    while let Some(top) = top_box(&mut reader, at, len)? {
        if &top.name == b"moov" && found.is_none() {
            found = Some(Track::of_index(&top.content(&mut reader, len)?, len)?);
        } else if let (b"moof", Some(track)) = (&top.name, found.as_mut()) {
            if top.end > len {
                // The film was cut off while it was written: it ends with the fragment before.
                break;
            }
            track.add_fragment(&top.content(&mut reader, len)?, at, len)?;
        }
        at = top.end;
    }
    let track = found.ok_or_else(|| String::from("the MP4 has no index (moov)"))?;
    Ok(Film {
        width: track.width,
        height: track.height,
        turn: track.turn,
        timescale: track.timescale,
        // a film in fragments often names no length: its pictures do
        duration: if track.duration == 0 {
            track.shown_for
        } else {
            track.duration
        },
        sps: track.sps,
        pps: track.pps,
        samples: track.samples,
    })
}

/// A box of the file itself.
struct TopBox {
    name: Name,
    /// Where its content begins in the file, and where the next box does.
    content: u64,
    end: u64,
}

impl TopBox {
    fn content<R: Read + Seek>(&self, reader: &mut R, file_len: u64) -> Result<Vec<u8>, String> {
        let length = self.end - self.content;
        if self.end > file_len || length > LONGEST_INDEX {
            return Err(format!(
                "the MP4 has {file_len} bytes and names an index of {length}"
            ));
        }
        read_at(reader, self.content, length)
    }
}

/// The bytes `at..at + length` of the file. The memory grows with what is read.
fn read_at<R: Read + Seek>(reader: &mut R, at: u64, length: u64) -> Result<Vec<u8>, String> {
    let read = |e: std::io::Error| format!("the MP4 cannot be read at {at}: {e}");
    reader.seek(SeekFrom::Start(at)).map_err(read)?;
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(length)
        .read_to_end(&mut bytes)
        .map_err(read)?;
    if bytes.len() as u64 == length {
        Ok(bytes)
    } else {
        Err(format!("the MP4 ends inside its index, at {at}"))
    }
}

/// The box at `at`; none at the end of the file.
fn top_box<R: Read + Seek>(reader: &mut R, at: u64, len: u64) -> Result<Option<TopBox>, String> {
    let left = len.saturating_sub(at);
    if left < 8 {
        return Ok(None);
    }
    let header = read_at(reader, at, left.min(16))?;
    let (name, header_size, size) = box_header(&header, left)?;
    Ok(Some(TopBox {
        name,
        content: at + header_size,
        end: at.saturating_add(size),
    }))
}

/// The name, the length of the header and the whole length of the box that begins with `bytes`,
/// `left` bytes before the end of what it is in. `bytes` holds at least 8.
fn box_header(bytes: &[u8], left: u64) -> Result<(Name, u64, u64), String> {
    let mut numbers = Numbers(bytes);
    let (short, name) = (numbers.u32()?, numbers.name()?);
    let (header, size) = match short {
        // the last box, up to the end
        0 => (8, left),
        1 => (16, numbers.u64()?),
        size => (8, u64::from(size)),
    };
    if size < header {
        return Err(format!(
            "the MP4 has a box of {size} bytes, shorter than its own header"
        ));
    }
    Ok((name, header, size))
}

/// The boxes in the content of a box, one after the other.
struct Boxes<'a>(&'a [u8]);

impl<'a> Boxes<'a> {
    /// The next box: its name and its content. Fewer than 8 bytes at the end are no box
    /// (`QuickTime` ends some lists with a zero).
    fn next_box(&mut self) -> Result<Option<(Name, &'a [u8])>, String> {
        let left = self.0.len() as u64;
        if left < 8 {
            return Ok(None);
        }
        let (name, header, size) = box_header(self.0, left)?;
        if size > left {
            return Err(format!(
                "the MP4 has a box of {size} bytes in one with {left} left"
            ));
        }
        // both are no more than the length of the slice
        let (whole, rest) = self.0.split_at(size as usize);
        self.0 = rest;
        Ok(Some((name, &whole[header as usize..])))
    }

    /// The content of the first box `name` in `content`.
    fn find(content: &'a [u8], name: &Name) -> Result<Option<&'a [u8]>, String> {
        let mut boxes = Boxes(content);
        while let Some((found, inside)) = boxes.next_box()? {
            if found == *name {
                return Ok(Some(inside));
            }
        }
        Ok(None)
    }

    /// [`find`](Self::find) for a box that must be there.
    fn need(content: &'a [u8], name: &Name) -> Result<&'a [u8], String> {
        Self::find(content, name)?
            .ok_or_else(|| format!("the MP4 has no {} box", String::from_utf8_lossy(name)))
    }
}

/// The numbers in the content of a box, one after the other.
struct Numbers<'a>(&'a [u8]);

impl<'a> Numbers<'a> {
    fn bytes(&mut self, count: usize) -> Result<&'a [u8], String> {
        let Some((taken, rest)) = self.0.split_at_checked(count) else {
            return Err(format!(
                "the MP4 has a box that ends {} bytes into a field of {count}",
                self.0.len()
            ));
        };
        self.0 = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        self.bytes(N)?
            .try_into()
            .map_err(|_| String::from("the MP4 has a field of another length"))
    }

    fn name(&mut self) -> Result<Name, String> {
        self.array()
    }

    fn u8(&mut self) -> Result<u8, String> {
        self.array().map(u8::from_be_bytes)
    }

    fn u16(&mut self) -> Result<u16, String> {
        self.array().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.array().map(u32::from_be_bytes)
    }

    fn i32(&mut self) -> Result<i32, String> {
        self.array().map(i32::from_be_bytes)
    }

    fn u64(&mut self) -> Result<u64, String> {
        self.array().map(u64::from_be_bytes)
    }

    /// The version of a box and its flags.
    fn version_and_flags(&mut self) -> Result<(u8, u32), String> {
        let word = self.u32()?;
        Ok(((word >> 24) as u8, word & 0x00FF_FFFF))
    }

    /// A number that has 8 bytes in version 1 of its box and 4 before.
    fn wide(&mut self, version: u8) -> Result<u64, String> {
        if version == 1 {
            self.u64()
        } else {
            self.u32().map(u64::from)
        }
    }

    /// The bytes of `count` entries of `N` bytes, if there are so many.
    fn table<const N: usize>(&mut self, count: u32) -> Result<&'a [[u8; N]], String> {
        let bytes = usize::try_from(count)
            .ok()
            .and_then(|count| count.checked_mul(N));
        match bytes {
            Some(bytes) if bytes <= self.0.len() => Ok(self.bytes(bytes)?.as_chunks().0),
            Some(_) | None => Err(format!(
                "the MP4 names {count} entries in a table of {} bytes",
                self.0.len()
            )),
        }
    }
}

/// The table in the content of a box that holds nothing else: version and flags, the number of
/// entries, the entries.
fn table_of<const N: usize>(content: &[u8]) -> Result<&[[u8; N]], String> {
    let mut numbers = Numbers(content);
    numbers.version_and_flags()?;
    let count = numbers.u32()?;
    numbers.table(count)
}

const fn first_u32(entry: [u8; 8]) -> u32 {
    let [a, b, c, d, ..] = entry;
    u32::from_be_bytes([a, b, c, d])
}

const fn second_u32(entry: [u8; 8]) -> u32 {
    let [.., a, b, c, d] = entry;
    u32::from_be_bytes([a, b, c, d])
}

/// What holds for the pictures of a fragment that say nothing themselves.
#[derive(Clone, Copy, Default)]
struct Defaults {
    duration: Option<u32>,
    size: Option<u32>,
    flags: Option<u32>,
}

/// The flag of a picture that needs others before it: it is no keyframe.
const NOT_A_KEYFRAME: u32 = 0x0001_0000;

/// The H.264 track of a film while its file is read.
struct Track {
    id: u32,
    width: u32,
    height: u32,
    turn: Turn,
    timescale: u32,
    duration: u64,
    sps: Vec<u8>,
    pps: Vec<u8>,
    samples: Vec<SampleInfo>,
    /// When the next picture is decoded, in ticks.
    next: u64,
    /// The ticks of all pictures together.
    shown_for: u64,
    /// The pictures of all tracks in the fragments so far.
    in_fragments: u64,
    /// What the index says for the fragments of each track (`trex`).
    defaults: Vec<(u32, Defaults)>,
}

/// The fields of the sample description (`avc1`).
struct Avc {
    width: u32,
    height: u32,
    sps: Vec<u8>,
    pps: Vec<u8>,
}

impl Track {
    /// The first H.264 track in the content of a `moov`.
    fn of_index(moov: &[u8], file_len: u64) -> Result<Self, String> {
        let mut defaults = Vec::new();
        if let Some(mvex) = Boxes::find(moov, b"mvex")? {
            let mut boxes = Boxes(mvex);
            while let Some((name, content)) = boxes.next_box()? {
                if &name == b"trex" {
                    let mut numbers = Numbers(content);
                    numbers.version_and_flags()?;
                    let track = numbers.u32()?;
                    numbers.u32()?; // which sample description
                    let of_track = Defaults {
                        duration: Some(numbers.u32()?),
                        size: Some(numbers.u32()?),
                        flags: Some(numbers.u32()?),
                    };
                    defaults.push((track, of_track));
                }
            }
        }
        let mut boxes = Boxes(moov);
        while let Some((name, trak)) = boxes.next_box()? {
            if &name != b"trak" {
                continue;
            }
            let mdia = Boxes::need(trak, b"mdia")?;
            let Some(minf) = Boxes::find(mdia, b"minf")? else {
                continue;
            };
            let Some(stbl) = Boxes::find(minf, b"stbl")? else {
                continue;
            };
            let Some(avc) = Avc::of_table(stbl)? else {
                continue;
            };
            let (id, turn) = track_header(Boxes::need(trak, b"tkhd")?)?;
            let (timescale, duration) = media_header(Boxes::need(mdia, b"mdhd")?)?;
            let table = sample_table(stbl, file_len)?;
            let decoded_until = table.ticks();
            return Ok(Self {
                id,
                width: avc.width,
                height: avc.height,
                turn,
                timescale,
                duration,
                sps: avc.sps,
                pps: avc.pps,
                samples: table.samples(f64::from(timescale))?,
                next: decoded_until,
                shown_for: decoded_until,
                in_fragments: 0,
                defaults,
            });
        }
        Err(String::from("no H.264/AVC video track in MP4"))
    }

    /// Adds the pictures of the fragment whose `moof` box is at `at` in the file.
    fn add_fragment(&mut self, moof: &[u8], at: u64, file_len: u64) -> Result<(), String> {
        // Where the pictures of a track begin that does not say it: behind those of the track
        // before.
        let mut behind = at;
        let mut boxes = Boxes(moof);
        while let Some((name, traf)) = boxes.next_box()? {
            if &name == b"traf" {
                behind = self.add_track_fragment(traf, at, behind, file_len)?;
            }
        }
        Ok(())
    }

    /// Adds the pictures of one `traf`, if they are of this track, and returns where they end.
    fn add_track_fragment(
        &mut self,
        traf: &[u8],
        moof: u64,
        behind: u64,
        file_len: u64,
    ) -> Result<u64, String> {
        let mut head = Numbers(Boxes::need(traf, b"tfhd")?);
        let (_, flags) = head.version_and_flags()?;
        let track = head.u32()?;
        let base = if flags & 0x01 != 0 {
            head.u64()?
        } else if flags & 0x02_0000 != 0 {
            moof
        } else {
            behind
        };
        if flags & 0x02 != 0 {
            head.u32()?; // which sample description
        }
        let of_track = self
            .defaults
            .iter()
            .find(|(id, _)| *id == track)
            .map(|(_, d)| *d)
            .unwrap_or_default();
        let defaults = Defaults {
            duration: if flags & 0x08 != 0 {
                Some(head.u32()?)
            } else {
                of_track.duration
            },
            size: if flags & 0x10 != 0 {
                Some(head.u32()?)
            } else {
                of_track.size
            },
            flags: if flags & 0x20 != 0 {
                Some(head.u32()?)
            } else {
                of_track.flags
            },
        };
        let mine = track == self.id;
        if let (true, Some(tfdt)) = (mine, Boxes::find(traf, b"tfdt")?) {
            let mut numbers = Numbers(tfdt);
            let (version, _) = numbers.version_and_flags()?;
            self.next = numbers.wide(version)?;
        }
        let mut offset = base;
        let mut boxes = Boxes(traf);
        while let Some((name, trun)) = boxes.next_box()? {
            if &name == b"trun" {
                offset = self.add_run(trun, defaults, mine, base, offset, file_len)?;
            }
        }
        Ok(offset)
    }

    /// Adds the pictures of one `trun`, if they are of this track (`mine`), and returns where
    /// they end. `base` is what its offset counts from, `behind` the end of the run before.
    fn add_run(
        &mut self,
        trun: &[u8],
        defaults: Defaults,
        mine: bool,
        base: u64,
        behind: u64,
        file_len: u64,
    ) -> Result<u64, String> {
        let mut numbers = Numbers(trun);
        let (_, flags) = numbers.version_and_flags()?;
        let count = numbers.u32()?;
        // The fields of a picture can all be absent: then this is the only thing that stops a
        // run of 4 billion.
        self.in_fragments = self.in_fragments.saturating_add(u64::from(count));
        pictures(self.in_fragments, 4, file_len)?;
        let mut offset = if flags & 0x01 != 0 {
            let from_base = numbers.i32()?;
            base.checked_add_signed(i64::from(from_base))
                .ok_or_else(|| {
                    format!("the MP4 has pictures at {base}{from_base:+}, outside of it")
                })?
        } else {
            behind
        };
        let mut first_flags = if flags & 0x04 != 0 {
            Some(numbers.u32()?)
        } else {
            None
        };
        for _ in 0..count {
            let duration = if flags & 0x100 != 0 {
                Some(numbers.u32()?)
            } else {
                defaults.duration
            };
            let size = if flags & 0x200 != 0 {
                Some(numbers.u32()?)
            } else {
                defaults.size
            };
            let own_flags = if flags & 0x400 != 0 {
                Some(numbers.u32()?)
            } else {
                defaults.flags
            };
            let shown_later = if flags & 0x800 != 0 {
                numbers.i32()?
            } else {
                0
            };
            let Some(size) = size else {
                return Err(String::from(
                    "the MP4 has a fragment that does not say how long its pictures are",
                ));
            };
            if mine {
                self.samples.push(SampleInfo {
                    offset,
                    size,
                    pts_ms: presentation_ms(self.next, shown_later, f64::from(self.timescale)),
                    is_keyframe: first_flags.or(own_flags).unwrap_or(0) & NOT_A_KEYFRAME == 0,
                });
                let ticks = u64::from(duration.unwrap_or(0));
                self.next = self.next.saturating_add(ticks);
                self.shown_for = self.shown_for.saturating_add(ticks);
            }
            first_flags = None;
            offset = offset.saturating_add(u64::from(size));
        }
        Ok(offset)
    }
}

impl Avc {
    /// The H.264 description in the content of an `stbl`; none for a track of another kind.
    fn of_table(stbl: &[u8]) -> Result<Option<Self>, String> {
        let Some(stsd) = Boxes::find(stbl, b"stsd")? else {
            return Ok(None);
        };
        let mut numbers = Numbers(stsd);
        numbers.version_and_flags()?;
        numbers.u32()?; // how many descriptions: the boxes say it themselves
        let Some(avc1) = Boxes::find(numbers.0, b"avc1")? else {
            return Ok(None);
        };
        let mut fields = Numbers(avc1);
        fields.bytes(24)?; // reserved, which data reference, predefined
        let (width, height) = (u32::from(fields.u16()?), u32::from(fields.u16()?));
        fields.bytes(50)?; // resolution, reserved, frame count, name of the encoder, depth
        let mut avcc = Numbers(Boxes::need(fields.0, b"avcC")?);
        avcc.bytes(5)?; // version, profile, compatibility, level, length of a length
        let sps = first_unit(&mut avcc, 0x1F)?;
        let pps = first_unit(&mut avcc, 0xFF)?;
        if sps.is_empty() || pps.is_empty() {
            return Err(String::from("H.264 track has no SPS/PPS in its avcC box"));
        }
        Ok(Some(Self {
            width,
            height,
            sps,
            pps,
        }))
    }
}

/// The first of a list of parameter sets, empty for an empty list. The number of them stands in
/// front, in the bits `mask`.
fn first_unit(avcc: &mut Numbers<'_>, mask: u8) -> Result<Vec<u8>, String> {
    let mut first = Vec::new();
    for i in 0..avcc.u8()? & mask {
        let length = avcc.u16()?;
        let unit = avcc.bytes(usize::from(length))?;
        if i == 0 {
            first = unit.to_vec();
        }
    }
    Ok(first)
}

/// The number of a track and its turn (`tkhd`).
fn track_header(tkhd: &[u8]) -> Result<(u32, Turn), String> {
    let mut numbers = Numbers(tkhd);
    let (version, _) = numbers.version_and_flags()?;
    numbers.wide(version)?; // made
    numbers.wide(version)?; // changed
    let id = numbers.u32()?;
    numbers.u32()?; // reserved
    numbers.wide(version)?; // duration
    numbers.bytes(16)?; // reserved, layer, group, volume, reserved
    let (a, b, _, c, d) = (
        numbers.i32()?,
        numbers.i32()?,
        numbers.i32()?,
        numbers.i32()?,
        numbers.i32()?,
    );
    Ok((id, Turn::of_matrix(a, b, c, d)))
}

/// The ticks in a second, never 0, and the length of a track in ticks, 0 when it is not known
/// (`mdhd`).
fn media_header(mdhd: &[u8]) -> Result<(u32, u64), String> {
    let mut numbers = Numbers(mdhd);
    let (version, _) = numbers.version_and_flags()?;
    numbers.wide(version)?; // made
    numbers.wide(version)?; // changed
    let timescale = numbers.u32()?.max(1);
    let duration = numbers.wide(version)?;
    let not_known = if version == 1 {
        u64::MAX
    } else {
        u64::from(u32::MAX)
    };
    Ok((timescale, if duration == not_known { 0 } else { duration }))
}

/// The tables of the content of an `stbl`. The pictures that they name are not more than the
/// file can hold.
fn sample_table(stbl: &[u8], file_len: u64) -> Result<SampleTable, String> {
    let mut stsz = Numbers(Boxes::need(stbl, b"stsz")?);
    stsz.version_and_flags()?;
    let (size_of_all, count) = (stsz.u32()?, stsz.u32()?);
    let sizes = if size_of_all > 0 {
        vec![size_of_all; pictures(u64::from(count), u64::from(size_of_all), file_len)?]
    } else {
        let sizes = stsz.table::<4>(count)?;
        pictures(sizes.len() as u64, 4, file_len)?;
        sizes.iter().map(|size| u32::from_be_bytes(*size)).collect()
    };
    let chunk_offsets = match (Boxes::find(stbl, b"stco")?, Boxes::find(stbl, b"co64")?) {
        (Some(stco), _) => table_of::<4>(stco)?
            .iter()
            .map(|at| u64::from(u32::from_be_bytes(*at)))
            .collect(),
        (None, Some(co64)) => table_of::<8>(co64)?
            .iter()
            .map(|at| u64::from_be_bytes(*at))
            .collect(),
        (None, None) => Vec::new(),
    };
    let chunk_runs = match Boxes::find(stbl, b"stsc")? {
        // first chunk, pictures in each, which sample description
        Some(stsc) => table_of::<12>(stsc)?
            .iter()
            .map(|[a, b, c, d, e, f, g, h, ..]| {
                (
                    u32::from_be_bytes([*a, *b, *c, *d]),
                    u32::from_be_bytes([*e, *f, *g, *h]),
                )
            })
            .collect(),
        None => Vec::new(),
    };
    let deltas = match Boxes::find(stbl, b"stts")? {
        Some(stts) => table_of::<8>(stts)?
            .iter()
            .map(|run| (first_u32(*run), second_u32(*run)))
            .collect(),
        None => Vec::new(),
    };
    let offsets = match Boxes::find(stbl, b"ctts")? {
        Some(ctts) => table_of::<8>(ctts)?
            .iter()
            .map(|run| (first_u32(*run), second_u32(*run).cast_signed()))
            .collect(),
        None => Vec::new(),
    };
    let sync = match Boxes::find(stbl, b"stss")? {
        Some(stss) => Some(
            table_of::<4>(stss)?
                .iter()
                .map(|n| u32::from_be_bytes(*n))
                .collect(),
        ),
        None => None,
    };
    Ok(SampleTable {
        sizes,
        chunk_offsets,
        chunk_runs,
        deltas,
        offsets,
        sync,
    })
}

#[cfg(test)]
#[path = "film_index_test.rs"]
mod film_index_test;
