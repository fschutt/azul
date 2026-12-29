//! `azproxy package FOLDER FILE.sdt`: the one packager of the zip form, shared by `azproxy` and AzDrive.
//!
//! [`pack`] reads the `azproxy.json` of the folder ([`crate::sitefile`]; it makes one of the `sdt.toml` of an older folder), checks the folder against it (design section 3, checks 1 to 23), makes the precompressed
//! variants the file asks for, writes the zip next to its place under a part name, reads it back with the reader the proxy uses, and only
//! then gives it its name. A run that stops anywhere before that leaves no file. Nothing here reads the clock, the environment or a
//! random source on its own: the caller passes the time, the ledger of this computer (site ids and version numbers) and the random source.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{BufWriter, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, PoisonError,
    },
};

use azul_crypto::rng::Rng;

use crate::{
    browser_check,
    compared::Compared,
    error::{Result, SdtError},
    fate::{Fate, Fates, Step, Why},
    hashed::{self, Keep, Years},
    keys::OwnerKeys,
    limits::{bytes_text, Limits},
    pack_room::{Room, Taken},
    pack_checks::{check_addresses, check_cache, check_root_dir, check_site, refuse_suspects, scan, type_of, Ctx, Suspect, Tree},
    pack_walk::{check_old_declaration, walk, Excludes, Walked},
    partfile::PartFile,
    sdtfile::{self, Build, FileInput, OpenOptions},
    sitefile::{self, Site},
    sitemeta::{Kind, SiteMeta},
    sitemeta_web::{CodeProgram, MODULE_MOST_BYTES},
    sent::{self, Bytes, Sent},
    source::{read_plain_file, Content, FileSource},
    statements,
    suite::DIGEST_BYTES,
    templates,
    zip::{Compress, Variant},
};

/// The version of the azproxy program that the packager belongs to (`min_azproxy` of a folder is checked against it). Every program
/// that packs, the command line and AzDrive, passes this one, so that one folder gives one file whichever of them packs it.
pub const AZPROXY_VERSION: &str = "0.3.3";

/// The oldest azproxy that reads what the packager writes: `min_azproxy` of the text it makes itself. It rises only with the
/// format, never with a release, so that the servers of a network that are not updated yet go on taking new pages.
pub const LEAST_AZPROXY: &str = "0.2.0";

/// A file of fewer bytes than this gets no variant: the headers cost more than the bytes save.
pub const VARIANT_MIN_BYTES: u64 = 512;
/// A file of more bytes than this gets no variant: the time of the best level of the codec grows with the size.
pub const VARIANT_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// The most bytes of variants that are held in memory before the file is written.
pub const VARIANT_MEMORY: u64 = 256 * 1024 * 1024;
/// A variant is kept when it is at least this many percent smaller than the file.
pub const VARIANT_GAIN_PERCENT: u64 = 5;

/// What the packager asks of the computer: the id of the site and the numbers of its versions.
pub trait Ledger {
    /// The id the site of `meta` keeps in every version (made and kept at the first package).
    ///
    /// # Errors
    ///
    /// `sdt-site-*` when the id cannot be read or kept.
    fn site_id(&mut self, meta: &SiteMeta) -> Result<[u8; 16]>;

    /// The highest version of the site that this computer built or a server holds, `None` for a new site.
    ///
    /// # Errors
    ///
    /// `sdt-io` when the list cannot be read.
    fn highest_version(&mut self, meta: &SiteMeta) -> Result<Option<u64>>;
}

/// A ledger with the two answers fixed (a test, or a caller that keeps its own).
#[derive(Clone, Copy, Debug)]
pub struct FixedLedger {
    pub site_id: [u8; 16],
    pub highest: Option<u64>,
}

impl Ledger for FixedLedger {
    fn site_id(&mut self, _meta: &SiteMeta) -> Result<[u8; 16]> {
        Ok(self.site_id)
    }

    fn highest_version(&mut self, _meta: &SiteMeta) -> Result<Option<u64>> {
        Ok(self.highest)
    }
}

/// The file of a version that loads the code of its server functions, as a path of the site.
pub static FUNCTIONS_BOOT: &str = "/_azl/server/azl-boot.php";
/// The program that a site brings for its server functions, as a path of the site. It lies there in every package, wherever the folder has it: the
/// proxy gives nobody a file of this folder, and the files around the program may be for everybody.
pub static FUNCTIONS_MODULE: &str = "/_azl/server/functions.wasm";

/// What is packaged, and how.
#[derive(Clone, Debug)]
pub struct Request<'a> {
    /// The folder that holds `azproxy.json`.
    pub folder: &'a Path,
    /// The file to write.
    pub out: &'a Path,
    /// `--version N`: the number to give this build; it must be above every version of the site that is known.
    pub version: Option<u64>,
    /// `--allow PATH`: paths that look like secrets and go in on purpose.
    pub allow: &'a [String],
    /// The time of the build, in seconds since 1970.
    pub now: u64,
    /// The end of the file (`until` of `[build]`), in seconds since 1970: the signed text says the file is not to be taken after it.
    /// It has to be after `now`; `None` names no end.
    pub until: Option<u64>,
    /// The name of the program, as `[build] generator` writes it (`azproxy 0.2.0`).
    pub generator: &'a str,
    /// The version of the program, for `min_azproxy` (`0.2.0`).
    pub program_version: &'a str,
    /// What makes the files with which a browser runs the PHP of the site. Without it the pages of such a site come from the server, and a
    /// warning says so.
    pub browser: Option<&'a dyn ForBrowser>,
}

/// Makes the files that a package holds for the browser of a visitor besides the ones of the folder: the PHP runtime and the archive of the
/// site's code. It is asked for a site whose PHP runs in the browser ([`crate::sitemeta_web::Web::php_in_browser`]).
pub trait ForBrowser: std::fmt::Debug {
    /// The files to add, below `/_azl/`. `sizes` has the files that go into the package with other bytes than the ones of the folder, and how
    /// many: PHP in the browser reads those.
    ///
    /// # Errors
    ///
    /// Whatever must not go into a package, with the file and the way out.
    fn add(&self, meta: &SiteMeta, files: &[crate::pack_walk::Walked], sizes: &BTreeMap<String, u64>, limits: &Limits) -> Result<Added>;
}

/// What [`ForBrowser::add`] made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub files: Vec<Extra>,
    /// One sentence each.
    pub warnings: Vec<String>,
    /// The script, by its path as the app sees it, that PHP runs before each script on the server. The command of `[run]` gets it as a setting.
    pub prepend: Option<String>,
}

/// A file that is in the package and not in the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extra {
    /// Its path in the site, below `/_azl/`.
    pub path: String,
    pub bytes: Vec<u8>,
    /// The brotli form of the same bytes, when there is one; the package is read back, so a wrong one is found.
    pub br: Option<Vec<u8>>,
}

/// What the store of an [`Optimizer`] has for some bytes.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    Found(Vec<u8>),
    Nothing,
    /// It has something that cannot be read, or that is not whole.
    Broken(ErrorKind),
}

/// How it went to keep a result for the next package.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keeping {
    Done,
    /// This optimizer keeps nothing.
    NoStore,
    Failed(ErrorKind),
}

/// Makes the files of a site smaller before they are packed. The files of the folder stay as they are.
pub trait Optimizer: std::fmt::Debug + Sync {
    /// What [`Optimizer::keep`] got for the same bytes and the same `how` in an earlier run.
    fn kept(&self, _source: &[u8], _how: &str) -> Kept {
        Kept::Nothing
    }

    /// Keeps what was made of `source`, so that the next package of a site has only the work of what is new in it.
    fn keep(&self, _source: &[u8], _how: &str, _made: &[u8]) -> Keeping {
        Keeping::NoStore
    }

    /// What goes into the package besides the files of the site, and in place of some of them. Each file of [`step_of`] gets a fate; none of
    /// them stops the packager.
    ///
    /// # Errors
    ///
    /// Only what stops the packager: a file of the folder that cannot be read.
    fn optimize(&self, meta: &SiteMeta, files: &[crate::pack_walk::Walked]) -> Result<Optimized>;
}

/// What an [`Optimizer`] made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Optimized {
    /// The pictures in other forms, below [`PICTURES`].
    pub files: Vec<Extra>,
    /// Files of the site that go into the package with other bytes: the path and the bytes. No page is among them.
    pub changed: Vec<(String, Vec<u8>)>,
    /// What became of the pictures, the styles and the scripts.
    pub fates: Fates,
    /// How many photos named the place where they were taken, and do not any more.
    pub places: usize,
    /// One for each result that could not be kept or read again.
    pub unkept: Vec<ErrorKind>,
    /// One sentence each.
    pub warnings: Vec<String>,
}

/// The step that looks at a file besides [`Step::Copies`], by the end of its name.
#[must_use]
pub fn step_of(path: &str) -> Option<Step> {
    let lower = path.to_ascii_lowercase();
    let ends = |list: &[&str]| list.iter().any(|end| lower.ends_with(end));
    if ends(&[".jpg", ".jpeg", ".jpe", ".jfif", ".png", ".webp", ".avif", ".heic", ".heif", ".tif", ".tiff", ".jxl", ".gif", ".bmp", ".ico"]) {
        Some(Step::Pictures)
    } else if ends(&[".css", ".js", ".mjs", ".svg"]) {
        Some(Step::Texts)
    } else {
        None
    }
}

/// The fates of the pictures and the texts of a site that no optimizer looks at.
fn not_looked_at(meta: &SiteMeta, files: &[crate::pack_walk::Walked]) -> Fates {
    let mut fates = Fates::default();
    for file in files {
        let Some(step) = step_of(&file.path) else { continue };
        let on = match step {
            Step::Pictures => meta.optimize.pictures,
            Step::Texts => meta.optimize.texts,
            Step::Copies => continue,
        };
        fates.add(step, &file.path, Fate::Left(if on { Why::NotInThisProgram } else { Why::TurnedOff }));
    }
    fates
}

/// The folder of the proxy for the pictures in other forms: `/_azl/pic/avif/photo.jpg` is `/photo.jpg` as AVIF. The server gives it at the
/// address of the picture to a browser that names the kind in `Accept`.
pub static PICTURES: &str = "/_azl/pic/";

/// The signed text with the setting `auto_prepend_file` in the command of `[run]`; `None` when the command does not start `php`.
fn with_prepend(text: &str, prepend: &str) -> Option<String> {
    let head = "command = [\"php\"";
    let table = text.find("\n[run]\n")? + 1;
    let end = text[table + 1..].find("\n[").map_or(text.len(), |at| table + 1 + at);
    let at = table + text[table..end].find(&format!("\n{head}"))? + 1 + head.len();
    Some(format!("{}, \"-d\", {}{}", &text[..at], sdtfile::quote(&format!("auto_prepend_file={prepend}")), &text[at..]))
}

/// The tag of the page script in the HTML of a site that a browser keeps.
pub static START_TAG: &str = "<script src=\"/_azl/start.js\" defer></script>";

/// One file of the folder in the list of what was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackedFile {
    pub path: String,
    /// Its bytes in the folder, and the ones that a visitor gets.
    pub bytes: Bytes,
    /// Whether a browser keeps it for a year, and why.
    pub keep: Keep,
}

/// What [`pack`] made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packaged {
    pub name: String,
    pub hosts: Vec<String>,
    pub kind: Kind,
    pub version: u64,
    pub site_id: [u8; 16],
    /// The files of the site.
    pub files: usize,
    /// The variants beside them.
    pub variants: usize,
    /// What became of each file.
    pub fates: Fates,
    /// How many photos named the place where they were taken, and do not any more.
    pub places: usize,
    /// What a visitor gets: the bytes of the folder, and the ones that go out.
    pub sent: Sent,
    /// Each file of the folder, by its path.
    pub list: Vec<PackedFile>,
    /// The files that a browser keeps for a year without asking.
    pub years: Years,
    /// The bytes of the files unpacked.
    pub unpacked_bytes: u64,
    /// The bytes of the `.sdt` file.
    pub size: u64,
    /// The root that records name: the hash of `sdt.toml` as signed.
    pub build_id: [u8; DIGEST_BYTES],
    pub publisher: [u8; DIGEST_BYTES],
    pub meta_bytes: usize,
    /// What the packager noticed and went on: one sentence each.
    pub warnings: Vec<String>,
    /// The `azproxy.json` that this run wrote, for a folder that had only an `sdt.toml`: the caller says so
    /// ([`sitefile::made_text`]).
    pub made: Option<PathBuf>,
}

fn compressible(meta: &SiteMeta, path: &str) -> bool {
    let kind = type_of(meta, path);
    let by_type = kind.starts_with("text/") || kind.contains("json") || kind.contains("xml") || kind.contains("javascript") || kind == "application/wasm";
    let lower = path.to_ascii_lowercase();
    by_type || [".ttf", ".otf", ".eot", ".map", ".ico", ".bmp", ".wasm", ".svg"].iter().any(|end| lower.ends_with(end))
}

fn already_compressed(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".mp4", ".webm", ".mp3", ".ogg", ".opus", ".woff", ".woff2", ".zip", ".gz", ".br", ".zst", ".xz", ".bz2", ".7z", ".pdf", ".jar", ".heic", ".mov"].iter().any(|end| lower.ends_with(end))
}

/// The bytes of `data` as a brotli stream: the best quality up to 4 MiB, a lower one with a wider window above (the time grows with the size).
///
/// # Errors
///
/// `sdt-io` when the codec fails.
pub fn brotli_bytes(data: &[u8]) -> Result<Vec<u8>> {
    // 24 bits are the widest window that every browser takes.
    let (quality, window) = if data.len() <= 4 * 1024 * 1024 { (11, 22) } else { (9, 24) };
    brotli_at(data, quality, window)
}

fn brotli_at(data: &[u8], quality: u32, window: u32) -> Result<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(data.len() / 3 + 64);
    let mut writer = brotli::CompressorWriter::new(&mut out, 64 * 1024, quality, window);
    writer.write_all(data).map_err(|error| SdtError::io(format!("brotli could not pack the bytes: {error}")))?;
    let _ = writer.into_inner();
    Ok(out)
}

/// [`brotli_bytes`] with a quality from 0 to 11, for bytes that are packed while somebody waits.
///
/// # Errors
///
/// `sdt-io` when the codec fails.
pub fn brotli_with(data: &[u8], quality: u32) -> Result<Vec<u8>> {
    brotli_at(data, quality.min(11), 22)
}

/// A reader of what a brotli stream holds.
pub fn brotli_reader(bytes: &[u8]) -> impl std::io::Read + '_ {
    brotli::Decompressor::new(bytes, 4096)
}

/// The bytes of `data` as a gzip stream at level 9, with no time and no name in the header, so the same bytes make the same file.
///
/// # Errors
///
/// `sdt-io` when the codec fails.
pub fn gzip_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::GzBuilder::new().mtime(0).write(Vec::with_capacity(data.len() / 3 + 32), flate2::Compression::new(9));
    encoder.write_all(data).map_err(|error| SdtError::io(format!("gzip could not pack the bytes: {error}")))?;
    encoder.finish().map_err(|error| SdtError::io(format!("gzip could not pack the bytes: {error}")))
}

/// The bytes a variant stream unpacks to, at most `cap` of them and one more. A gzip stream has one part and nothing behind it: some
/// browsers read on there and some do not.
pub(crate) fn unpack_variant(variant: Variant, bytes: &[u8], cap: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let result = match variant {
        Variant::Gzip => {
            let mut decoder = flate2::bufread::GzDecoder::new(bytes);
            let read = Read::by_ref(&mut decoder).take(cap.saturating_add(1)).read_to_end(&mut out);
            if read.is_ok() && out.len() as u64 <= cap && !decoder.into_inner().is_empty() {
                return Err(SdtError::zip("sdt-variant-differs", "a gzip variant goes on behind its end"));
            }
            read
        }
        Variant::Br => brotli::Decompressor::new(bytes, 4096).take(cap.saturating_add(1)).read_to_end(&mut out),
        Variant::Zstd => return Err(SdtError::zip("sdt-pack-variant", "a zstd variant is not read by this program")),
    };
    result.map_err(|error| SdtError::zip("sdt-pack-readback", format!("a {} variant does not unpack: {error}", variant.dir())))?;
    Ok(out)
}

/// The text of the variants that `[optimize]` asks for, refused when one of them is not made by this program.
fn wanted_variants(meta: &SiteMeta) -> Result<Vec<Variant>> {
    let mut wanted = meta.optimize.variants.clone();
    wanted.sort();
    wanted.dedup();
    if wanted.contains(&Variant::Zstd) {
        return Err(SdtError::input("sdt-pack-variant", "sdt.toml [optimize] variants: zstd is not made by this version of azproxy; br and gzip are: write variants = [\"br\", \"gzip\"]"));
    }
    Ok(wanted)
}

struct Made {
    name: String,
    bytes: Vec<u8>,
}

/// The copies of one file, and what could not be kept of them.
struct Copies {
    made: Vec<(Variant, Vec<u8>)>,
    unkept: Vec<ErrorKind>,
}

/// The copies of one file: each only when it is worth it.
fn copies_of(bytes: &[u8], wanted: &[Variant], optimizer: Option<&dyn Optimizer>) -> Result<Copies> {
    let mut copies = Copies { made: Vec::new(), unkept: Vec::new() };
    for &variant in wanted {
        let how = match variant {
            Variant::Br => "br-1",
            Variant::Gzip => "gzip-1",
            Variant::Zstd => continue,
        };
        let kept = match optimizer.map_or(Kept::Nothing, |optimizer| optimizer.kept(bytes, how)) {
            Kept::Found(packed) => Some(packed),
            Kept::Nothing => None,
            Kept::Broken(why) => {
                copies.unkept.push(why);
                None
            }
        };
        let packed = match kept {
            Some(packed) => packed,
            None => {
                let packed = if variant == Variant::Br { brotli_bytes(bytes)? } else { gzip_bytes(bytes)? };
                match optimizer.map_or(Keeping::NoStore, |optimizer| optimizer.keep(bytes, how, &packed)) {
                    Keeping::Done | Keeping::NoStore => {}
                    Keeping::Failed(why) => copies.unkept.push(why),
                }
                packed
            }
        };
        if (packed.len() as u64).saturating_mul(100) <= (bytes.len() as u64).saturating_mul(100 - VARIANT_GAIN_PERCENT) {
            copies.made.push((variant, packed));
        }
    }
    Ok(copies)
}

/// Does `work` for each of `items` with all processors; the results are in the order of the items.
pub fn side_by_side<T: Sync, R: Send>(items: &[T], workers: usize, work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers.clamp(1, items.len().max(1)) {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(at) else { return };
                let result = work(item);
                done.lock().unwrap_or_else(PoisonError::into_inner).push((at, result));
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_by_key(|&(at, _)| at);
    done.into_iter().map(|(_, result)| result).collect()
}

/// The processors of this computer.
#[must_use]
pub fn processors() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

/// The copies of all files, and what became of each file.
#[derive(Default)]
struct AllCopies {
    made: Vec<Made>,
    fates: Fates,
    unkept: Vec<ErrorKind>,
}

fn make_variants(meta: &SiteMeta, files: &[crate::pack_walk::Walked], changed: &Changed, wanted: &[Variant], optimizer: Option<&dyn Optimizer>, warnings: &mut Vec<String>) -> Result<AllCopies> {
    let mut all = AllCopies::default();
    // The script of the browser check gets no variant: it is about 2 KiB and cached for good after the first page. The largest files begin,
    // so that none of them is left for one processor at the end.
    let len_of = |file: &crate::pack_walk::Walked| changed.page(&file.path).map_or(file.len, |bytes| bytes.len() as u64);
    let mut packed: Vec<&crate::pack_walk::Walked> = Vec::new();
    for file in files {
        let why = if meta.routes.only_for_the_app(&file.path) {
            Why::Closed
        } else if !compressible(meta, &file.path) {
            Why::Kind
        } else if wanted.is_empty() {
            Why::TurnedOff
        } else if len_of(file) < VARIANT_MIN_BYTES {
            Why::TooSmall
        } else if len_of(file) > VARIANT_MAX_BYTES {
            Why::TooLarge
        } else {
            packed.push(file);
            continue;
        };
        all.fates.add(Step::Copies, &file.path, Fate::Left(why));
    }
    packed.sort_by_key(|file| std::cmp::Reverse(len_of(file)));
    let copies = side_by_side(&packed, processors(), |file| match changed.page(&file.path) {
        Some(bytes) => copies_of(bytes, wanted, optimizer),
        None => copies_of(&read_plain_file(&file.disk, Some(file.len), VARIANT_MAX_BYTES)?, wanted, optimizer),
    });
    let mut in_order = Vec::with_capacity(packed.len());
    for (file, copies) in packed.iter().zip(copies) {
        in_order.push((file.path.as_str(), copies?));
    }
    in_order.sort_by_key(|&(path, _)| path);
    let (mut held, mut skipped) = (0u64, 0usize);
    for (path, copies) in in_order {
        all.unkept.extend(copies.unkept);
        let (worth, mut taken) = (copies.made.len(), 0);
        for (variant, bytes) in copies.made {
            if held.saturating_add(bytes.len() as u64) > VARIANT_MEMORY {
                skipped += 1;
                continue;
            }
            held += bytes.len() as u64;
            taken += 1;
            all.made.push(Made { name: format!("variants/{}{path}", variant.dir()), bytes });
        }
        let fate = match (worth, taken) {
            (0, _) => Fate::AlreadySmall,
            (_, 0) => Fate::Left(Why::NoRoom),
            _ => Fate::Smaller,
        };
        all.fates.add(Step::Copies, path, fate);
    }
    if skipped > 0 {
        warnings.push(format!("{skipped} variants are left out: the variants of one file together stay under {} while the file is written", bytes_text(VARIANT_MEMORY)));
    }
    Ok(all)
}

/// The names in the zip file of a file and of its copy, and their bytes.
fn entries_of(extra: &Extra) -> impl Iterator<Item = (String, usize)> + '_ {
    std::iter::once((format!("files{}", extra.path), extra.bytes.len())).chain(extra.br.iter().map(|br| (format!("variants/{}{}", Variant::Br.dir(), extra.path), br.len())))
}

/// Takes the room for the files of the folder. A text lies in the zip file about as small as its gzip copy.
fn need_files(room: &mut Room, files: &[crate::pack_walk::Walked], changed: &Changed, variants: &[Made]) {
    let gzip = format!("variants/{}", Variant::Gzip.dir());
    let packed: HashMap<&str, usize> = variants.iter().filter_map(|made| Some((made.name.strip_prefix(&gzip)?, made.bytes.len()))).collect();
    for file in files {
        let len = changed.page(&file.path).map_or(file.len, |bytes| bytes.len() as u64);
        // Another writer may need a sixteenth more.
        let small = packed.get(file.path.as_str()).map_or(len, |&copy| len.min(copy as u64 + copy as u64 / 16));
        room.need(&format!("files{}", file.path), len, small);
    }
}

/// Leaves out the copies, and after them the picture forms, that the limits have no room for, says so of each file that has none any more, and
/// counts them.
fn leave_out(room: &mut Room, variants: &mut Vec<Made>, forms: &mut Vec<Extra>, fates: &mut Fates) -> usize {
    let before = variants.len() + forms.len();
    let (mut copies_out, mut forms_out) = (Vec::new(), Vec::new());
    variants.retain(|made| match room.offer(&made.name, made.bytes.len() as u64) {
        Taken::In => true,
        Taken::NoRoom => {
            copies_out.extend(path_behind_kind(&made.name, "variants/").map(str::to_string));
            false
        }
    });
    forms.retain(|form| match room.offer(&format!("files{}", form.path), form.bytes.len() as u64) {
        Taken::In => true,
        Taken::NoRoom => {
            forms_out.extend(path_behind_kind(&form.path, PICTURES).map(str::to_string));
            false
        }
    });
    let have: HashSet<&str> = variants.iter().filter_map(|made| path_behind_kind(&made.name, "variants/")).collect();
    for path in copies_out.iter().collect::<HashSet<_>>().into_iter().filter(|path| !have.contains(path.as_str())) {
        fates.change(Step::Copies, path, Fate::Left(Why::NoRoom));
    }
    let have: HashSet<&str> = forms.iter().filter_map(|form| path_behind_kind(&form.path, PICTURES)).collect();
    for path in forms_out.iter().collect::<HashSet<_>>().into_iter().filter(|path| !have.contains(path.as_str())) {
        fates.change(Step::Pictures, path, Fate::Left(Why::NoRoom));
    }
    before - variants.len() - forms.len()
}

/// `variants/br/app.js` and `/_azl/pic/avif/photo.jpg`: the path of the site begins behind the kind.
fn path_behind_kind<'a>(name: &'a str, folder: &str) -> Option<&'a str> {
    let rest = name.strip_prefix(folder)?;
    rest.find('/').map(|at| &rest[at..])
}

/// The sentence for results that could not be kept: the package is whole, and the next one has the same work again.
fn unkept_text(unkept: &[ErrorKind]) -> Option<String> {
    let first = unkept.first()?;
    Some(format!("{} smaller files could not be kept for the next package ({first}): it makes them again", unkept.len()))
}

/// What a visitor gets of the files, in all and of each: its smallest copy or form.
fn sent_of(meta: &SiteMeta, files: &[crate::pack_walk::Walked], changed: &Changed, variants: &[Made], forms: &[Extra]) -> Result<(Sent, Vec<PackedFile>)> {
    let of_file = |file: &crate::pack_walk::Walked| Bytes { before: file.len, after: changed.page(&file.path).map_or(file.len, |bytes| bytes.len() as u64) };
    let mut all: HashMap<&str, Bytes> = files.iter().map(|file| (file.path.as_str(), of_file(file))).collect();
    let copies = variants.iter().filter_map(|made| Some((path_behind_kind(&made.name, "variants/")?, made.bytes.len())));
    let forms = forms.iter().filter_map(|form| Some((path_behind_kind(&form.path, PICTURES)?, form.bytes.len())));
    for (path, len) in copies.chain(forms) {
        if let Some(bytes) = all.get_mut(path) {
            bytes.after = bytes.after.min(len as u64);
        }
    }
    let page = files.iter().find(|file| meta.routes.address_of(&file.path) == "/index.html" && file.len <= VARIANT_MAX_BYTES).map(|file| read_plain_file(&file.disk, Some(file.len), VARIANT_MAX_BYTES)).transpose()?;
    let list = files.iter().filter_map(|file| Some(PackedFile { path: file.path.clone(), bytes: *all.get(file.path.as_str())?, keep: hashed::keep(&meta.routes.address_of(&file.path), &meta.optimize.hashed_names) })).collect();
    Ok((sent::count(&all, page.as_deref()), list))
}

/// What the packager changes or adds: the pages with the browser check and the script of the check.
#[derive(Clone, Default)]
struct Changed {
    pages: Vec<(String, Vec<u8>)>,
    /// The path in the site and the bytes.
    script: Option<(String, Vec<u8>)>,
    /// The hash of the script (`sha256-...`), for the CSP.
    hash: Option<String>,
}

impl Changed {
    fn page(&self, path: &str) -> Option<&Vec<u8>> {
        self.pages.binary_search_by(|(have, _)| have.as_str().cmp(path)).ok().map(|at| &self.pages[at].1)
    }
}

/// The browser check (DESIGN 5.10): the script, and every HTML page with its tag before `</head>`. A page of more than
/// [`VARIANT_MAX_BYTES`], a page without a head or a body (a fragment) and one whose bytes a service worker compares are left as they are. The
/// script goes in at the top of the site, unless a file of the site already holds its bytes under its name (`azproxy package REPO` writes it
/// into the docroot).
fn browser_check_of(meta: &SiteMeta, files: &[crate::pack_walk::Walked], warnings: &mut Vec<String>) -> Result<Changed> {
    let baseline: Vec<&str> = match (&meta.package.browser_baseline, meta.package.browser_check) {
        (_, false) => Vec::new(),
        (Some(names), true) => names.iter().map(String::as_str).collect(),
        (None, true) => browser_check::server_baseline(),
    };
    if baseline.is_empty() && !meta.package.busy_banner {
        return Ok(Changed::default());
    }
    let script = browser_check::script_with(&baseline, meta.package.busy_banner);
    let name = browser_check::file_name(&script);
    let path = format!("/{name}");
    let mut there = false;
    for file in files.iter().filter(|file| file.path.rsplit('/').next() == Some(name.as_str())) {
        let same = file.len == script.len() as u64 && read_plain_file(&file.disk, Some(file.len), VARIANT_MAX_BYTES)? == script.as_bytes();
        if !same && file.path == path {
            return Err(SdtError::input("sdt-pack-browser-check", format!("{path} is a file of the site and the name of the browser check: rename the file, or write [package] browser_check = false")));
        }
        there |= same;
    }
    let tag = browser_check::tag(&script, "/");
    let compared = Compared::of(files)?;
    let mut pages = Vec::new();
    let mut without: Vec<&str> = Vec::new();
    for file in files.iter().filter(|file| browser_check::is_page(&file.path) && file.len <= VARIANT_MAX_BYTES) {
        let bytes = read_plain_file(&file.disk, Some(file.len), VARIANT_MAX_BYTES)?;
        if let Some(with) = browser_check::inject(&bytes, &tag) {
            if compared.holds(&file.path) {
                without.push(&file.path);
            } else {
                pages.push((file.path.clone(), with));
            }
        }
    }
    warnings.extend(kept_pages("browser check", &without));
    pages.sort_by(|a, b| a.0.cmp(&b.0));
    let hash = browser_check::hash_source(&script);
    if pages.is_empty() && !there {
        return Ok(Changed::default());
    }
    Ok(Changed { pages, script: (!there).then(|| (path, script.into_bytes())), hash: Some(hash) })
}

/// What the owner hears about pages that keep their bytes, because a service worker compares them.
fn kept_pages(what: &str, pages: &[&str]) -> Option<String> {
    let shown = pages.iter().take(5).copied().collect::<Vec<_>>().join(", ");
    let more = if pages.len() > 5 { format!(" and {} more", pages.len() - 5) } else { String::new() };
    (!pages.is_empty()).then(|| format!("no {what} in {shown}{more}: the service worker of the site compares the file with a hash"))
}

/// The page script ([`START_TAG`]) in every HTML page that does not name it yet.
fn start_tag_into(files: &[crate::pack_walk::Walked], changed: &mut Changed, warnings: &mut Vec<String>) -> Result<()> {
    let compared = Compared::of(files)?;
    let mut without: Vec<&str> = Vec::new();
    for file in files.iter().filter(|file| browser_check::is_page(&file.path) && file.len <= VARIANT_MAX_BYTES) {
        let at = changed.pages.binary_search_by(|(have, _)| have.as_str().cmp(&file.path));
        let bytes = match at {
            Ok(at) => std::mem::take(&mut changed.pages[at].1),
            Err(_) => read_plain_file(&file.disk, Some(file.len), VARIANT_MAX_BYTES)?,
        };
        let with = browser_check::insert(&bytes, START_TAG, b"/_azl/start.js");
        match (at, with) {
            (Ok(at), with) => changed.pages[at].1 = with.unwrap_or(bytes),
            (Err(_), Some(_)) if compared.holds(&file.path) => without.push(&file.path),
            (Err(at), Some(with)) => changed.pages.insert(at, (file.path.clone(), with)),
            (Err(_), None) => {}
        }
    }
    warnings.extend(kept_pages("page script", &without));
    Ok(())
}

/// Two service workers cannot have one address: the one that registers last takes the place of the other. A script of the site that registers
/// its own is refused, unless `allow` names the file.
fn check_own_worker(ctx: &Ctx<'_>, files: &[crate::pack_walk::Walked], allow: &[String]) -> Result<()> {
    for file in files.iter().filter(|file| file.len <= VARIANT_MAX_BYTES && !crate::pack_walk::is_allowed(&file.path, allow)) {
        let lower = file.path.to_ascii_lowercase();
        if ![".js", ".mjs", ".html", ".htm"].iter().any(|end| lower.ends_with(end)) {
            continue;
        }
        let bytes = read_plain_file(&file.disk, Some(file.len), VARIANT_MAX_BYTES)?;
        if browser_check::find_ci(&bytes, b"serviceWorker.register(").is_some() {
            return Err(SdtError::input(
                "sdt-pack-service-worker",
                format!("{} registers a service worker of its own, and a site whose pages run in the browser has the one of azproxy: take the line out, or name the file in [package] allow when it is never run for the whole site", ctx.shown(&file.path)),
            ));
        }
    }
    Ok(())
}

/// The text of the site that is signed: without the keys of the browser check, and with the hash of its script in each
/// Content-Security-Policy that restricts scripts. A policy written with an escape in it is left as it is, with a warning.
fn built_text(authored: &str, meta: &SiteMeta, changed: &Changed, warnings: &mut Vec<String>) -> String {
    let mut text = browser_check::strip_author_keys(authored);
    let Some(hash) = &changed.hash else { return text };
    for rule in &meta.headers {
        for (name, value) in &rule.set {
            if name != "Content-Security-Policy" {
                continue;
            }
            let Some(with) = browser_check::csp_with_hash(value, hash) else { continue };
            let quoted = format!("\"{value}\"");
            if value.contains(['"', '\\']) || !text.contains(&quoted) {
                warnings.push(format!("the Content-Security-Policy of {} is written with an escape: add '{hash}' to its script-src for the browser check", rule.pattern));
                continue;
            }
            text = text.replace(&quoted, &format!("\"{with}\""));
        }
    }
    text
}

fn normalized_allow(meta: &SiteMeta, more: &[String]) -> Vec<String> {
    let mut allow: Vec<String> = meta.package.allow.clone();
    allow.extend(more.iter().map(|path| if path.starts_with('/') { path.clone() } else { format!("/{path}") }));
    allow
}

fn check_version(meta: &SiteMeta, request: &Request<'_>, highest: Option<u64>) -> Result<u64> {
    let host = meta.site.hosts.first().map_or("this site", String::as_str);
    match (request.version, highest) {
        (Some(wanted), Some(top)) if wanted <= top => {
            let again = if wanted == top { format!("; this build is {wanted} again") } else { format!("; this build is {wanted}") };
            Err(SdtError::input("sdt-pack-version", format!("version {top} is the highest build of {host} on this computer{again}: package without --version, or give a number above {top}")))
        }
        (Some(wanted), _) => Ok(wanted),
        (None, Some(top)) => top.checked_add(1).ok_or_else(|| SdtError::input("sdt-pack-version", format!("version {top} of {host} is the last number there is: give a version below 2^53"))),
        (None, None) => Ok(1),
    }
}

/// The largest version number that `sdt.toml` carries (JSON-safe, 2^53 - 1).
pub const MAX_VERSION: u64 = (1 << 53) - 1;

fn out_inside_root(out: &Path, root_dir: &Path, excludes: &Excludes) -> Result<()> {
    let Ok(root_abs) = fs::canonicalize(root_dir) else { return Ok(()) };
    let parent = out.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let Ok(parent_abs) = fs::canonicalize(parent) else { return Ok(()) };
    let Ok(inside) = parent_abs.strip_prefix(&root_abs) else { return Ok(()) };
    let name = out.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
    let mut site_path = String::new();
    for part in inside.components() {
        site_path.push('/');
        site_path.push_str(&part.as_os_str().to_string_lossy());
    }
    site_path.push('/');
    site_path.push_str(&name);
    if excludes.holds_file(&site_path) {
        return Ok(());
    }
    Err(SdtError::input("sdt-pack-out", format!("{} lies inside the folder that is packaged, and the next package would take it in: write it next to the folder, or leave it out with [package] exclude = [\"{site_path}\"]", out.display())))
}

/// Packages a folder (design section 3).
///
/// # Errors
///
/// The first check that fails, as one sentence with a stable code: `sdt-pack-*`, `sdt-toml-*`, `sdt-folder-*`, `sdt-secret-name`,
/// `sdt-too-large` with the setting that raises the cap, `sdt-input-changed` for a file that changes while it is read, `sdt-io`.
pub fn pack(request: &Request<'_>, ledger: &mut dyn Ledger, owner: &OwnerKeys, limits: &Limits, rng: &mut dyn Rng) -> Result<Packaged> {
    pack_with(request, &[], ledger, owner, limits, rng)
}

/// [`pack`] with files that the caller made for the proxy: each has a path below [`statements::RESERVED`], which the proxy gives to nobody.
///
/// # Errors
///
/// As [`pack`], and `sdt-pack-functions` for a site with server functions in PHP and without the file that loads them ([`FUNCTIONS_BOOT`]).
pub fn pack_with(request: &Request<'_>, own: &[(String, Vec<u8>)], ledger: &mut dyn Ledger, owner: &OwnerKeys, limits: &Limits, rng: &mut dyn Rng) -> Result<Packaged> {
    pack_smaller(request, own, None, ledger, owner, limits, rng)
}

/// [`pack_with`] with what makes the files of the site smaller, unless the site says `"optimize": { "pictures": false }`.
///
/// # Errors
///
/// As [`pack_with`], and what the optimizer cannot read.
pub fn pack_smaller(request: &Request<'_>, own: &[(String, Vec<u8>)], optimizer: Option<&dyn Optimizer>, ledger: &mut dyn Ledger, owner: &OwnerKeys, limits: &Limits, rng: &mut dyn Rng) -> Result<Packaged> {
    if request.until.is_some_and(|end| end <= request.now) {
        return Err(SdtError::input("sdt-pack-until", "the end of the file is not after the time of the build: give --valid-days a number of days from 1"));
    }
    let site = sitefile::read(request.folder, request.program_version, limits)?;
    let mut notes: Vec<String> = site.meta.web.warnings();
    let mut made = None;
    if let Some(text) = &site.made {
        match sitefile::keep(request.folder, text, rng) {
            Ok(path) => made = Some(path),
            Err(error) => notes.push(format!("{} could not be written, so this package is made of sdt.toml ({})", sitefile::FILE, error.detail)),
        }
    }
    if site.old_beside {
        notes.push(sitefile::beside_text(request.folder));
    }
    match pack_site(request, &site, own, optimizer, ledger, owner, limits, rng) {
        Ok(mut packaged) => {
            packaged.warnings = packaged.warnings.iter().map(|warning| sitefile::reword(warning)).collect();
            packaged.warnings.extend(notes);
            packaged.warnings.sort();
            packaged.warnings.dedup();
            packaged.made = made;
            Ok(packaged)
        }
        Err(error) => {
            // The person sees a new file in the folder also when the packager stops after it.
            let new = made.map_or_else(String::new, |path| format!(". ({})", sitefile::made_text(&path)));
            Err(SdtError { detail: format!("{}{new}", sitefile::reword(&error.detail)), ..error })
        }
    }
}

/// The files of the folder of a site that look like secrets and that nobody named yet: what [`pack`] refuses.
///
/// # Errors
///
/// What [`sitefile::read`] says about the site file, and what stands in the way of reading the folder.
pub fn suspects(folder: &Path, allow: &[String], program_version: &str, limits: &Limits) -> Result<Vec<Suspect>> {
    let site = sitefile::read(folder, program_version, limits)?;
    let meta = &site.meta;
    let root_dir = check_root_dir(folder, &meta.package.root)?;
    let found = walk(&root_dir, &Excludes::new(&meta.package.exclude)?, skipped(meta), limits)?;
    let allow = normalized_allow(meta, allow);
    let tree = Tree::new(&found.files);
    Ok(scan(&Ctx { meta, tree: &tree, files: &found.files, root: &meta.package.root, root_abs: "", allow: &allow })?.suspects)
}

/// The files beside the site that are no part of it.
static BESIDE: [&str; 5] = [sitefile::FILE, sitefile::OLD_FILE, sitefile::SCHEMA_FILE, statements::FILE, statements::TEXT_FILE];

fn skipped(meta: &SiteMeta) -> &'static [&'static str] {
    if meta.package.root == "." { &BESIDE } else { &[] }
}

/// Takes the program of the server functions out of the files of the site: what is left may be given to everybody.
///
/// For example, a site with `"code": "files/server/pay.wasm::checkout_begin"` has `/server/pay.wasm` in its folder. In the package the program is
/// [`FUNCTIONS_MODULE`], and nothing is at `/server/pay.wasm`.
fn take_program(meta: &SiteMeta, files: &mut Vec<Walked>, limits: &Limits) -> Result<Option<(String, Vec<u8>)>> {
    let file = match meta.web.program() {
        None | Some(CodeProgram::Php) => return Ok(None),
        Some(CodeProgram::Module(file)) => file,
    };
    let refuse = |why: String| Err(SdtError::input("sdt-pack-functions", format!("the program of the server functions, {file}, {why}")));
    let path = file.strip_prefix("files").unwrap_or(file);
    let Some(at) = files.iter().position(|walked| walked.path == path) else {
        return refuse("is not in the folder: build it first (cargo build --release --target wasm32-wasip1) and copy it there, or change code".to_string());
    };
    if files[at].len > MODULE_MOST_BYTES {
        return refuse(format!("has {} and the most is {}: build it with --release and strip = true", bytes_text(files[at].len), bytes_text(MODULE_MOST_BYTES)));
    }
    let bytes = files.remove(at).content(limits).read()?;
    // The four letters and the version 1: a component of the newer kind has another number there.
    if !bytes.starts_with(b"\0asm\x01\0\0\0") {
        return refuse("is no WebAssembly program that the server can start: build it for the target wasm32-wasip1".to_string());
    }
    Ok(Some((FUNCTIONS_MODULE.to_string(), bytes)))
}

/// [`pack`] with the site file that was read.
#[allow(clippy::too_many_arguments)]
fn pack_site(request: &Request<'_>, site: &Site, own: &[(String, Vec<u8>)], optimizer: Option<&dyn Optimizer>, ledger: &mut dyn Ledger, owner: &OwnerKeys, limits: &Limits, rng: &mut dyn Rng) -> Result<Packaged> {
    let meta = &site.meta;
    let wanted = wanted_variants(meta)?;
    let root_dir = check_root_dir(request.folder, &meta.package.root)?;
    let excludes = Excludes::new(&meta.package.exclude)?;
    out_inside_root(request.out, &root_dir, &excludes)?;
    check_old_declaration(request.folder, &root_dir)?;
    let mut found = walk(&root_dir, &excludes, skipped(meta), limits)?;
    if let Some(file) = found.files.iter().find(|file| file.path.starts_with(statements::RESERVED) || meta.routes.address_of(&file.path).starts_with(statements::RESERVED)) {
        return Err(SdtError::input("sdt-pack-statements", format!("{}: the path {} of a site belongs to the proxy: give the folder another name", file.path, statements::RESERVED)));
    }
    if let Some(file) = found.files.iter().find(|file| file.path.ends_with(&format!("/{}", statements::TEXT_FILE))) {
        return Err(SdtError::input("sdt-pack-statements", format!("{} holds the SQL of the statements and stays on this computer: keep it next to sdt.toml, outside of the folder that is packaged, or name it in [package] exclude", file.path)));
    }
    let listed = statements::read_folder(request.folder)?;
    if let Some((path, _)) = own.iter().find(|(path, _)| !path.starts_with(statements::RESERVED) || path == FUNCTIONS_MODULE || *path == statements::ENTRY.trim_start_matches("files")) {
        return Err(SdtError::input("sdt-pack-functions", format!("{path} is no path that the packager may add")));
    }
    if let Some(function) = meta.web.functions.iter().find(|function| function.proposed.is_some()) {
        return Err(SdtError::input("sdt-pack-functions", format!("the server function {} is proposed and not confirmed: read its entry in {}, then remove the line \"proposed\", or the whole entry", function.name, sitefile::FILE)));
    }
    if meta.web.program() == Some(CodeProgram::Php) && !own.iter().any(|(path, _)| path == FUNCTIONS_BOOT) {
        return Err(SdtError::input("sdt-pack-functions", "a site with server functions in PHP is packaged with azproxy package, which finds their code"));
    }
    let program = take_program(meta, &mut found.files, limits)?;
    let own: Vec<&(String, Vec<u8>)> = own.iter().chain(&program).collect();
    let tree = Tree::new(&found.files);
    let root_abs = fs::canonicalize(&root_dir).map(|path| path.to_string_lossy().to_string()).unwrap_or_default();
    let allow = normalized_allow(meta, request.allow);
    let ctx = Ctx { meta, tree: &tree, files: &found.files, root: &meta.package.root, root_abs: &root_abs, allow: &allow };
    let scanned = scan(&ctx)?;
    refuse_suspects(&scanned.suspects)?;
    check_site(&ctx)?;
    let mut warnings = scanned.warnings;
    warnings.extend(check_cache(&ctx)?);
    warnings.extend(check_addresses(&ctx)?);
    for host in &meta.site.hosts {
        if templates::is_example(host) {
            warnings.push(format!("sdt.toml [site] hosts: {host} is the example host of the templates: write the host of your site"));
        }
    }
    let version = check_version(meta, request, ledger.highest_version(meta)?)?;
    if version > MAX_VERSION {
        return Err(SdtError::input("sdt-pack-version", format!("version {version} is above {MAX_VERSION}, the largest number a package carries")));
    }
    let site_id = ledger.site_id(meta)?;
    let mut changed = browser_check_of(meta, &found.files, &mut warnings)?;
    // The files of the server part stay byte for byte: nobody loads them over the network.
    let (for_visitors, for_the_app): (Vec<_>, Vec<_>) = found.files.iter().cloned().partition(|file| !meta.routes.only_for_the_app(&file.path));
    let mut smaller = match optimizer {
        Some(optimizer) => optimizer.optimize(meta, &for_visitors)?,
        None => Optimized { fates: not_looked_at(meta, &for_visitors), ..Optimized::default() },
    };
    for file in &for_the_app {
        if let Some(step) = step_of(&file.path) {
            smaller.fates.add(step, &file.path, Fate::Left(Why::Closed));
        }
    }
    for (path, bytes) in std::mem::take(&mut smaller.changed) {
        // A page that has the browser check in it already is not changed again.
        if let Err(at) = changed.pages.binary_search_by(|(have, _)| have.as_str().cmp(&path)) {
            changed.pages.insert(at, (path, bytes));
        }
    }
    let mut added = Added::default();
    if meta.web.php_in_browser() {
        match request.browser {
            Some(browser) => {
                // With files for the browser every page gets the start tag, see below.
                let mut tagged = changed.clone();
                start_tag_into(&found.files, &mut tagged, &mut Vec::new())?;
                let sizes = tagged.pages.iter().map(|(path, bytes)| (path.clone(), bytes.len() as u64)).collect();
                added = browser.add(meta, &found.files, &sizes, limits)?;
            }
            None => warnings.push("the PHP of this site runs on the server: this program has no PHP runtime for the browser".to_string()),
        }
        warnings.append(&mut added.warnings);
    }
    if meta.web.app || !added.files.is_empty() {
        check_own_worker(&ctx, &found.files, &allow)?;
        start_tag_into(&found.files, &mut changed, &mut warnings)?;
    }
    warnings.append(&mut smaller.warnings);
    let mut built = built_text(&site.signed, meta, &changed, &mut warnings);
    if let Some(prepend) = &added.prepend {
        match with_prepend(&built, prepend) {
            Some(text) => built = text,
            None => warnings.push(format!("run.command does not start php, so {prepend} is not run before the pages: put {START_TAG} into the head of each page")),
        }
    }
    let copies = make_variants(meta, &found.files, &changed, &wanted, optimizer, &mut warnings)?;
    let mut variants = copies.made;
    let mut fates = std::mem::take(&mut smaller.fates);
    fates.extend(copies.fates);
    let mut room = Room::new(limits, built.len());
    let brought = own.iter().map(|(path, bytes)| (path, bytes)).chain(changed.script.iter().map(|(path, bytes)| (path, bytes)));
    let brought = brought.map(|(path, bytes)| (format!("files{path}"), bytes.len())).chain(listed.iter().map(|bytes| (statements::ENTRY.to_string(), bytes.len())));
    for (name, len) in brought.chain(added.files.iter().flat_map(entries_of)) {
        room.need(&name, len as u64, len as u64);
    }
    need_files(&mut room, &found.files, &changed, &variants);
    let without = leave_out(&mut room, &mut variants, &mut smaller.files, &mut fates);
    if without > 0 {
        warnings.push(format!("{without} smaller copies and pictures are left out: with them the package is over a limit"));
    }
    warnings.extend(unkept_text(&[smaller.unkept.as_slice(), &copies.unkept].concat()));
    let (sent, list) = sent_of(meta, &for_visitors, &changed, &variants, &smaller.files)?;
    let addresses: Vec<_> = for_visitors.iter().map(|file| meta.routes.address_of(&file.path)).collect();
    let years = hashed::years(addresses.iter().map(|address| &**address), &meta.optimize.hashed_names);
    let plains: Vec<crate::pack_walk::Plain> = found.files.iter().map(|file| file.content(limits)).collect();
    let mut inputs: Vec<FileInput<'_>> = Vec::with_capacity(plains.len() + variants.len());
    for (file, plain) in found.files.iter().zip(&plains) {
        let compress = if already_compressed(&file.path) { Compress::Stored } else { Compress::Smallest };
        match changed.page(&file.path) {
            Some(bytes) => inputs.push(FileInput { name: format!("files{}", file.path), content: bytes, compress }),
            None => inputs.push(FileInput { name: format!("files{}", file.path), content: plain, compress }),
        }
    }
    if let Some((path, bytes)) = &changed.script {
        inputs.push(FileInput { name: format!("files{path}"), content: bytes, compress: Compress::Smallest });
    }
    for (path, bytes) in &own {
        inputs.push(FileInput { name: format!("files{path}"), content: bytes, compress: Compress::Smallest });
    }
    if let Some(bytes) = &listed {
        inputs.push(FileInput { name: statements::ENTRY.to_string(), content: bytes, compress: Compress::Smallest });
    }
    for extra in added.files.iter().chain(&smaller.files) {
        if !extra.path.starts_with(statements::RESERVED) {
            return Err(SdtError::input("sdt-pack-own-path", format!("{} is not below {}", extra.path, statements::RESERVED)));
        }
        let compress = if extra.path.starts_with(PICTURES) { Compress::Stored } else { Compress::Smallest };
        inputs.push(FileInput { name: format!("files{}", extra.path), content: &extra.bytes, compress });
        if let Some(br) = &extra.br {
            inputs.push(FileInput { name: format!("variants/{}{}", Variant::Br.dir(), extra.path), content: br, compress: Compress::Stored });
        }
    }
    for variant in &variants {
        inputs.push(FileInput { name: variant.name.clone(), content: &variant.bytes, compress: Compress::Stored });
    }
    let build = Build { authored: &built, version, built_at: request.now, until: request.until, generator: request.generator, site_id, program_version: request.program_version };
    let part = PartFile::create(request.out, rng)?;
    let (writer, written) = sdtfile::write(BufWriter::new(part), &build, &inputs, owner, limits, rng)?;
    let part = writer.into_inner().map_err(|error| SdtError::io(format!("{} cannot be written: {}", request.out.display(), error.error())))?;
    read_back(part.part_path(), &written, request.program_version, limits)?;
    part.commit()?;
    Ok(Packaged {
        name: meta.site.name.clone(),
        hosts: meta.site.hosts.clone(),
        kind: meta.site.kind,
        version,
        site_id,
        files: found.files.len() + own.len() + usize::from(changed.script.is_some()) + usize::from(listed.is_some()) + added.files.len(),
        variants: variants.len() + added.files.iter().filter(|extra| extra.br.is_some()).count(),
        fates,
        places: smaller.places,
        years,
        sent,
        list,
        unpacked_bytes: found.total + added.files.iter().map(|extra| extra.bytes.len() as u64).sum::<u64>(),
        size: written.size,
        build_id: written.build_id,
        publisher: written.publisher,
        meta_bytes: written.meta_bytes,
        warnings,
        made: None,
    })
}

/// Check 26: the file that was written is read with the reader the proxy uses, and every entry is checked against its digest. `written` is what
/// [`sdtfile::write`] returned for the file at `part`; the converter of the old form checks its file the same way.
///
/// # Errors
///
/// `sdt-pack-readback` when the file does not read back, an entry does not match its digest or a variant does not unpack to its file.
pub fn read_back(part: &Path, written: &sdtfile::Written, program_version: &str, limits: &Limits) -> Result<()> {
    let entries = written.entries;
    let source = FileSource::open(part)?;
    let options = OpenOptions { limits: limits.clone(), program_version: program_version.to_string(), publisher: Some(written.publisher) };
    let opened = sdtfile::open(&source, &options).map_err(|error| SdtError::zip("sdt-pack-readback", format!("the file that was written does not read back: {error}")))?;
    if opened.build_id != written.build_id || opened.index.entries.len() != entries + 2 {
        return Err(SdtError::zip("sdt-pack-readback", format!("the file that was written reads back with {} entries and another build id than it was made with", opened.index.entries.len())));
    }
    opened
        .verify_copies(&source)
        .map_err(|error| if error.code == "sdt-pack-readback" { error } else { SdtError::zip("sdt-pack-readback", format!("the file that was written does not read back: {error}")) })
}

#[cfg(test)]
#[path = "pack_test.rs"]
mod tests;
