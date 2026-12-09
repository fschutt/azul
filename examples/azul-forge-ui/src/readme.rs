//! A README as blocks of formatted plain text. azul has no markdown widget yet, so the first
//! release reads the few forms every README uses (headings, fenced code, bullet lists,
//! paragraphs) and shows the rest as it is. The text of a block is never cut or changed.

/// One block of a README.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// `# Title` (level 1) to `###### Title` (level 6).
    Heading { level: u8, text: String },
    /// Lines up to the next empty line, joined with spaces.
    Paragraph(String),
    /// A fenced block, its lines as they are.
    Code(Vec<String>),
    /// One item of a `-`, `*` or `+` list.
    Bullet(String),
}

/// The most blocks one README gives; the rest is left out (a README of a million lines is
/// a mistake, not a document).
pub const MAX_BLOCKS: usize = 2000;

/// The blocks of `text`.
#[must_use]
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut fence: Option<Vec<String>> = None;
    let flush = |paragraph: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            out.push(Block::Paragraph(paragraph.join(" ")));
            paragraph.clear();
        }
    };
    for line in text.lines() {
        if out.len() >= MAX_BLOCKS {
            break;
        }
        let trimmed = line.trim_end();
        if let Some(code) = fence.as_mut() {
            if trimmed.trim_start().starts_with("```") {
                out.push(Block::Code(std::mem::take(code)));
                fence = None;
            } else {
                code.push(trimmed.to_string());
            }
            continue;
        }
        let stripped = trimmed.trim_start();
        if stripped.starts_with("```") {
            flush(&mut paragraph, &mut out);
            fence = Some(Vec::new());
        } else if stripped.is_empty() {
            flush(&mut paragraph, &mut out);
        } else if let Some((level, title)) = heading(stripped) {
            flush(&mut paragraph, &mut out);
            out.push(Block::Heading { level, text: title.to_string() });
        } else if let Some(item) = bullet(stripped) {
            flush(&mut paragraph, &mut out);
            out.push(Block::Bullet(item.to_string()));
        } else {
            paragraph.push(stripped);
        }
    }
    flush(&mut paragraph, &mut out);
    // A fence that never closed still shows what it held.
    if let Some(code) = fence {
        out.push(Block::Code(code));
    }
    out
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        Some((u8::try_from(hashes).unwrap_or(6), line[hashes..].trim()))
    } else {
        None
    }
}

fn bullet(line: &str) -> Option<&str> {
    ["- ", "* ", "+ "].iter().find_map(|mark| line.strip_prefix(mark)).map(str::trim)
}

#[cfg(test)]
#[path = "readme_test.rs"]
mod readme_test;
