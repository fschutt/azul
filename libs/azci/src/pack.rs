//! `azci tool pack <file> --encoding azc1|zstd|identity --out <file>`: the stream that a store
//! keeps for a tool, written to a file.
//!
//! The encoder and the decoder of a node are this one crate version, so what is packed here is
//! what a node unpacks. Before the file is put in place, it is unpacked once more and its
//! sha384 must be that of the plain file. The answer is one line,
//! `sha384:<hex of the plain file> <stored size> <encoding>`, which upload.py reads without
//! looking into the file.

use std::{
    fs,
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
};

use azlin_compress::{Budget, Limits, Options, StreamEncoder, MAX_SEGMENT_SIZE};

use crate::{
    encoding::{self, Encoding, LARGEST_PLAIN, MOST_WINDOW_LOG},
    replicate,
};

const USAGE: &str = "usage: azci tool pack FILE --encoding E --out FILE (`azci tool --help` lists the flags)";

/// How `pack` writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packing {
    pub encoding: Encoding,
    /// The zstd level, 1 to 22 (azc1: 1 to 19).
    pub level: i32,
    /// zstd: the base 2 logarithm of the window, up to [`MOST_WINDOW_LOG`]. With one the frame
    /// also looks for matches over the whole window (long distance matching).
    pub window_log: Option<u32>,
}

impl Packing {
    pub const MOST_LEVEL: i32 = 22;
    pub const MOST_AZC1_LEVEL: i32 = 19;

    /// What `azci tool pack` does without flags: the level and window of `zstd -19 --long=27`.
    pub fn standard(encoding: Encoding) -> Packing {
        Packing {
            encoding,
            level: 19,
            window_log: (encoding == Encoding::Zstd).then_some(MOST_WINDOW_LOG),
        }
    }

    pub fn check(&self) -> Result<(), String> {
        let most = if self.encoding == Encoding::Azc1 { Packing::MOST_AZC1_LEVEL } else { Packing::MOST_LEVEL };
        if !(1..=most).contains(&self.level) {
            return Err(format!(
                "the level {} is not one of 1 to {most} for {}",
                self.level,
                self.encoding.name()
            ));
        }
        match self.window_log {
            Some(log) if self.encoding != Encoding::Zstd => {
                Err(format!("a window of 2^{log} is for zstd, not {}", self.encoding.name()))
            }
            Some(log) if !(10..=MOST_WINDOW_LOG).contains(&log) => {
                Err(format!("the window 2^{log} is not one of 2^10 to 2^{MOST_WINDOW_LOG}"))
            }
            _ => Ok(()),
        }
    }
}

/// The stored stream of `reader`, written to `writer`. `plain_len` is the length of the
/// plain bytes, which the container plans its time on.
pub fn encode_into(
    how: &Packing,
    plain_len: u64,
    mut reader: impl Read,
    writer: impl Write,
) -> Result<(), String> {
    how.check()?;
    match how.encoding {
        Encoding::Identity => {
            let mut writer = writer;
            io::copy(&mut reader, &mut writer).map_err(|e| e.to_string())?;
            writer.flush().map_err(|e| e.to_string())
        }
        Encoding::Azc1 => {
            let options = Options {
                segment_size: MAX_SEGMENT_SIZE,
                max_zstd_level: how.level,
                transforms: false,
                dictionaries: false,
                limits: Limits { codec_time: Budget::UNLIMITED, ..Limits::default() },
                ..Options::idle()
            };
            let mut encoder = StreamEncoder::new(writer, &options, Some(plain_len))
                .map_err(|e| format!("azc1: {e}"))?;
            io::copy(&mut reader, &mut encoder).map_err(|e| format!("azc1: {e}"))?;
            encoder.finish().map_err(|e| format!("azc1: {e}"))?;
            Ok(())
        }
        Encoding::Zstd => {
            let failed = |e: io::Error| format!("zstd: {e}");
            let mut encoder = zstd::stream::write::Encoder::new(writer, how.level).map_err(failed)?;
            // the frame says how long the file is, and a small file gets a small window
            encoder.set_pledged_src_size(Some(plain_len)).map_err(failed)?;
            if let Some(log) = how.window_log {
                encoder.window_log(log).map_err(failed)?;
                encoder.long_distance_matching(true).map_err(failed)?;
            }
            encoder.include_checksum(true).map_err(failed)?;
            io::copy(&mut reader, &mut encoder).map_err(failed)?;
            let mut writer = encoder.finish().map_err(failed)?;
            writer.flush().map_err(failed)
        }
    }
}

/// What `pack` made.
#[derive(Debug, PartialEq, Eq)]
pub struct Packed {
    /// `sha384:<hex>` of the plain file.
    pub digest: String,
    pub stored: u64,
    pub encoding: Encoding,
}

impl Packed {
    pub fn line(&self) -> String {
        format!("{} {} {}", self.digest, self.stored, self.encoding.name())
    }
}

/// Packs `input` into `out`. `out` is put in place only once it unpacks to `input`.
pub fn pack(input: &Path, out: &Path, how: &Packing) -> Result<Packed, String> {
    how.check()?;
    let failed = |path: &Path| {
        let path = path.to_path_buf();
        move |e: std::io::Error| format!("{}: {e}", path.display())
    };
    let meta = fs::metadata(input).map_err(failed(input))?;
    if !meta.is_file() {
        return Err(format!("{}: not a file", input.display()));
    }
    let plain_len = meta.len();
    if plain_len == 0 {
        return Err(format!("{}: the file is empty", input.display()));
    }
    if plain_len > LARGEST_PLAIN {
        return Err(format!("{}: larger than the most a tool may be ({LARGEST_PLAIN} bytes)", input.display()));
    }
    let same = matches!((input.canonicalize(), out.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if same {
        return Err("--out is the file itself".to_string());
    }
    // the rename below puts the file in the place of a link of this name; the folder in front of it is looked at here
    crate::step_place::named_here(out.parent().unwrap_or(Path::new("")))?;
    let digest = replicate::sha384_of(input)?;
    let part = out.with_extension(format!("{}.part", std::process::id()));
    let made = write_and_check(input, &part, plain_len, how, &digest);
    let stored = match made {
        Ok(stored) => stored,
        Err(why) => {
            let _ = fs::remove_file(&part);
            return Err(why);
        }
    };
    fs::rename(&part, out).map_err(failed(out))?;
    Ok(Packed { digest, stored, encoding: how.encoding })
}

/// Writes `part`, unpacks it, compares the digest. The size of `part`.
fn write_and_check(
    input: &Path,
    part: &Path,
    plain_len: u64,
    how: &Packing,
    digest: &str,
) -> Result<u64, String> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let reading = BufReader::new(fs::File::open(input).map_err(|e| failed(input, e))?);
    let writing = BufWriter::new(fs::OpenOptions::new().write(true).create_new(true).open(part).map_err(|e| failed(part, e))?);
    encode_into(how, plain_len, reading, writing)?;
    let back = replicate::sha384(|sink| {
        let stream = fs::File::open(part).map_err(|e| failed(part, e))?;
        encoding::decode_into(how.encoding, BufReader::new(stream), sink).map(|_| ())
    })?;
    if back != digest {
        return Err(format!("the packed file {} unpacks to the digest {back} and the file it was made from has {digest}", part.display()));
    }
    Ok(fs::metadata(part).map_err(|e| failed(part, e))?.len())
}

/// `azci tool pack ...`
pub fn command(args: &[String]) -> Result<(), String> {
    let (mut input, mut out, mut encoding) = (None, None, None);
    let (mut level, mut window) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--encoding" => encoding = Some(Encoding::parse(args.next().ok_or(USAGE)?)?),
            "--out" => out = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--level" => {
                let text = args.next().ok_or(USAGE)?;
                level = Some(text.parse::<i32>().map_err(|_| format!("the level {text:?} is not a number"))?);
            }
            "--window-log" => {
                let text = args.next().ok_or(USAGE)?;
                window = Some(text.parse::<u32>().map_err(|_| format!("the window {text:?} is not a number"))?);
            }
            flag if flag.starts_with("--") => return Err(USAGE.to_string()),
            file => {
                if input.replace(PathBuf::from(file)).is_some() {
                    return Err(USAGE.to_string());
                }
            }
        }
    }
    let (Some(input), Some(out), Some(encoding)) = (input, out, encoding) else {
        return Err(USAGE.to_string());
    };
    let mut how = Packing::standard(encoding);
    if let Some(level) = level {
        how.level = level;
    }
    if window.is_some() {
        how.window_log = window;
    }
    let packed = pack(&input, &out, &how)?;
    crate::say(&packed.line());
    Ok(())
}

#[cfg(test)]
#[path = "pack_test.rs"]
mod tests;
