//! The first page of a Word file, read without the rest of it.
//!
//! [`first_page`] inflates the main part of the document only as far as it has to: until the wished number of blocks (paragraphs and
//! tables of the body) have ended. It cuts the text there, closes the elements that are still open, and writes a small package of its
//! own. The package holds that text and the parts the reader needs around it: relationships, styles, numbering, settings, theme.
//! Pictures, embedded files and large parts are left out. [`crate::docx_read::read`] then reads the package, so the first page is
//! what the full read gives for those blocks.
//!
//! A run keeps its font and size only where they differ from the body font of the part that was read. A document that changes its body
//! font after the first page can look a little different in the full import, which replaces this view. A picture is not in the first page.

use std::io::Read as _;

use crate::{
    docx::Kind,
    docx_read,
    package::{zip_refusal, Limits, Refusal},
    peek::{self, local_name, Writer, COPY_BUDGET, COPY_SMALL_BYTES, COPY_XML_BYTES, EASY_PART_BYTES},
    xml_lite::{next_tag, Tag},
};

/// The first blocks of a Word file, read.
#[derive(Debug, Clone, PartialEq)]
pub struct Peek {
    /// What [`docx_read::read`] returns for the package of the first blocks. Its report counts what that package has, not the file.
    pub read: docx_read::Read,
    /// The file has more blocks than were read.
    pub more: bool,
    /// The bytes of the main part that were inflated to find the first blocks.
    pub bytes_read: u64,
}

/// The first chunk of the main part that is inflated. A chunk is twice as large as the one before, up to [`CHUNK_MAX`].
const CHUNK_FIRST: usize = 16 << 10;

/// The largest chunk of the main part that is inflated at once.
const CHUNK_MAX: usize = 256 << 10;

/// The deepest nesting of elements the scan follows. Real documents nest tables a dozen levels deep at most.
const MAX_DEPTH: usize = 256;

/// The elements a block may sit in without leaving the body: content controls, custom XML, tracked insertions and deletions.
fn is_transparent(local: &str) -> bool {
    matches!(local, "sdt" | "sdtContent" | "customXml" | "ins" | "del" | "moveFrom" | "moveTo" | "smartTag")
}

/// A block of the body.
fn is_block(local: &str) -> bool {
    matches!(local, "p" | "tbl")
}

/// Where the scan of the main part stands. It sees the tags of the text as they arrive, keeps the open elements, and counts the blocks
/// that end directly in the body.
struct Scan {
    /// How many blocks the first page holds at most.
    want: usize,
    /// The first byte not scanned yet: the end of the last tag that was whole.
    pos: usize,
    /// The open elements from the root. The flag says whether a block may end directly in the element: it is true for the body and for the
    /// content controls in it.
    stack: Vec<(String, bool)>,
    /// The blocks that ended in the body so far.
    blocks: usize,
    /// The end of the last block that ended; 0 before the first.
    cut: usize,
    /// The closing tags that make the text up to `cut` a whole document.
    closers: String,
    /// Known once `blocks` has reached `want`: whether another block follows.
    more: Option<bool>,
    /// The text has bytes that are no UTF-8 at `pos` or after it, so it cannot be scanned further.
    bad: bool,
}

impl Scan {
    fn new(want: usize) -> Self {
        Self { want, pos: 0, stack: Vec::new(), blocks: 0, cut: 0, closers: String::new(), more: None, bad: false }
    }

    /// Whether a block that ends now ends in the body: the element it sits in is the body or a content control of it.
    fn in_body(&self) -> bool {
        self.stack.last().is_some_and(|(_, holds)| *holds)
    }

    /// Scans the tags of `raw` from `pos` on. A tag that is not whole yet stays for the next call.
    ///
    /// # Errors
    /// [`Refusal::Unreadable`] when the elements nest deeper than [`MAX_DEPTH`].
    fn advance(&mut self, raw: &[u8]) -> Result<(), Refusal> {
        if self.bad || self.more.is_some() {
            return Ok(());
        }
        let base = self.pos;
        let tail = raw.get(base..).unwrap_or_default();
        let text = match std::str::from_utf8(tail) {
            Ok(text) => text,
            Err(e) => {
                // an incomplete character at the end waits for the next bytes; any other invalid byte ends the scan
                self.bad = e.error_len().is_some();
                std::str::from_utf8(tail.get(..e.valid_up_to()).unwrap_or_default()).unwrap_or("")
            }
        };
        let mut at = 0;
        while let Some(tag) = next_tag(text, at) {
            at = tag.end;
            self.pos = base + tag.end;
            self.on_tag(&tag, base)?;
            if self.more.is_some() {
                break;
            }
        }
        Ok(())
    }

    fn on_tag(&mut self, tag: &Tag<'_>, base: usize) -> Result<(), Refusal> {
        let local = local_name(tag.name);
        if tag.closing {
            let Some(depth) = self.stack.iter().rposition(|(name, _)| name.as_str() == tag.name) else {
                return Ok(());
            };
            let was_top = depth + 1 == self.stack.len();
            let held = self.stack.get(depth).is_some_and(|(_, holds)| *holds);
            self.stack.truncate(depth);
            if was_top && is_block(local) && self.in_body() {
                self.block_ended(base + tag.end);
            } else if self.blocks >= self.want && ((held && local == "body") || self.stack.is_empty()) {
                self.more = Some(false);
            }
            return Ok(());
        }
        let parent_in_body = self.in_body();
        if parent_in_body && is_block(local) {
            if self.blocks >= self.want {
                self.more = Some(true);
                return Ok(());
            }
            if tag.empty {
                self.block_ended(base + tag.end);
                return Ok(());
            }
        }
        if tag.empty {
            return Ok(());
        }
        if self.stack.len() >= MAX_DEPTH {
            return Err(Refusal::Unreadable(String::from("the main part nests its elements too deeply")));
        }
        let holds = if local == "body" { self.stack.len() == 1 } else { parent_in_body && is_transparent(local) };
        self.stack.push((tag.name.to_string(), holds));
        Ok(())
    }

    /// A block ended at `end`: the cut moves there, and the tags that close the open elements are noted.
    fn block_ended(&mut self, end: usize) {
        if self.blocks >= self.want {
            return;
        }
        self.blocks += 1;
        self.cut = end;
        self.closers.clear();
        for (name, _) in self.stack.iter().rev() {
            self.closers.push_str("</");
            self.closers.push_str(name);
            self.closers.push('>');
        }
    }

    /// The text up to the cut with the closing tags.
    fn cut_text(&self, raw: &[u8]) -> Vec<u8> {
        let mut text = raw.get(..self.cut).unwrap_or_default().to_vec();
        text.extend_from_slice(self.closers.as_bytes());
        text
    }
}

/// Whether a part other than the main one goes into the package of the first page. `budget` is what is left to spend on the optional ones.
fn keeps(name: &str, size: u64, packed: u64, budget: &mut u64) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("word/media/") || lower.starts_with("word/embeddings/") {
        return false;
    }
    let required = lower == "[content_types].xml"
        || lower.ends_with(".rels")
        || lower.starts_with("word/theme/")
        || matches!(lower.as_str(), "word/styles.xml" | "word/numbering.xml" | "word/settings.xml" | "word/fonttable.xml");
    if required {
        return size <= COPY_XML_BYTES;
    }
    if size > COPY_SMALL_BYTES || packed > *budget {
        return false;
    }
    *budget -= packed;
    true
}

/// The package of the first blocks and what finding them learned.
struct Cut {
    zip: Vec<u8>,
    more: bool,
    bytes_read: u64,
}

/// Inflates the main part until `max_blocks` blocks (at least one) have ended, and writes the package of them. The main part is read
/// up to `cap` bytes.
fn cut_package(bytes: &[u8], limits: &Limits, max_blocks: usize, cap: u64) -> Result<Cut, Refusal> {
    let want = max_blocks.max(1);
    let mut source = peek::open(bytes, limits)?;
    let package = source.package();
    let Some(main) = package.docx_main().map(str::to_string) else {
        return Err(Refusal::WrongKind { found: package.kind() });
    };
    let index = source.index_of(&main).ok_or_else(|| Refusal::Unreadable(main.clone()))?;
    let cap = cap.min(limits.max_xml_bytes);

    let mut scan = Scan::new(want);
    let mut raw: Vec<u8> = Vec::new();
    let mut eof = false;
    let mut damaged: Option<String> = None;
    {
        let mut part = source.zip.by_index(index).map_err(|e| zip_refusal(&e))?;
        let mut buf = vec![0_u8; CHUNK_MAX];
        let mut chunk = CHUNK_FIRST;
        loop {
            scan.advance(&raw)?;
            if scan.more.is_some() || scan.bad || eof || raw.len() as u64 >= cap {
                break;
            }
            let room = usize::try_from(cap - raw.len() as u64).map_or(chunk, |left| left.min(chunk));
            match part.read(&mut buf[..room]) {
                Ok(0) => eof = true,
                Ok(n) => {
                    raw.extend_from_slice(&buf[..n]);
                    chunk = (chunk * 2).min(CHUNK_MAX);
                }
                Err(e) => {
                    damaged = Some(e.to_string());
                    eof = true;
                }
            }
        }
    }
    let bytes_read = raw.len() as u64;
    let whole = eof && damaged.is_none() && !scan.bad;
    let (text, more) = if scan.blocks >= want {
        (scan.cut_text(&raw), scan.more.unwrap_or(!eof))
    } else if whole {
        // fewer blocks than wished: the whole part is the first page
        (raw, false)
    } else if scan.cut > 0 {
        (scan.cut_text(&raw), true)
    } else if scan.bad {
        return Err(Refusal::Unreadable(format!("{main} is not UTF-8 text")));
    } else if let Some(why) = damaged {
        return Err(Refusal::Unreadable(why));
    } else {
        // not a single block ended within the bytes the first look may read
        return Err(Refusal::PartTooLarge { name: main, max: cap });
    };

    let mut out = Writer::empty();
    out.put(&main, &text)?;
    let mut budget = COPY_BUDGET;
    for (i, item) in source.items.iter().enumerate() {
        if item.dir || item.name == main || !keeps(&item.name, item.size, item.packed, &mut budget) {
            continue;
        }
        out.copy(&mut source.zip, i, &item.name)?;
    }
    Ok(Cut { zip: out.finish()?, more, bytes_read })
}

/// Reads the first page of the Word file at `bytes`: at most `max_blocks` blocks (paragraphs and tables of the body; at least one),
/// found without inflating the rest of the main part. The main part is read up to 4 MiB.
///
/// `more` is true when the file has blocks after those. A file with fewer blocks than `max_blocks` is read whole, apart from its
/// pictures and its large parts, and `more` is false. The blocks are the first blocks of what [`docx_read::read`] gives for the file.
///
/// # Errors
/// The [`Refusal`] the checks of [`crate::package::open`] give, [`Refusal::PartTooLarge`] when no block ends within the 4 MiB of the
/// main part, and the refusal of [`docx_read::read`] for the package of the first blocks. The app then waits for the full import.
pub fn first_page(bytes: &[u8], limits: &Limits, max_blocks: usize) -> Result<Peek, Refusal> {
    let cut = cut_package(bytes, limits, max_blocks, EASY_PART_BYTES)?;
    let read = docx_read::read(&cut.zip, limits)?;
    Ok(Peek { read, more: cut.more, bytes_read: cut.bytes_read })
}

/// The headings of what was read, in order, each with its level (1 to 6) and its text.
#[must_use]
pub fn outline(read: &docx_read::Read) -> Vec<(u8, String)> {
    read.document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            Kind::Heading(level) => Some((*level, block.text())),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
#[path = "docx_peek_test.rs"]
mod docx_peek_test;
