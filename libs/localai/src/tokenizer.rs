//! The tokenizer of the Qwen3 models (and of Kev, which is Qwen3 with five more delimiters): byte-level BPE read from a Hugging Face
//! `tokenizer.json`, in plain Rust.
//!
//! What the file says, and what is done with it:
//!
//! 1. Added tokens (`<|im_start|>`, `<think>`, the Kev delimiters) are found in the raw text, longest match at the leftmost place. Text
//!    that is not an added token goes on to the next steps. The caller who must never produce a delimiter from user text escapes it
//!    first (`kev::escape`).
//! 2. NFC, the normalizer of the file (`unicode::nfc`). Each piece between added tokens is normalized on its own.
//! 3. The pre-tokenizer splits a piece into words with the Qwen pattern. The pattern has a look-ahead (`\s+(?!\S)`), which the `regex`
//!    crate cannot do, so [`split`] is written by hand, alternative by alternative (the comments quote them).
//! 4. Each word is mapped byte by byte to the 256 visible characters of GPT-2's byte-level alphabet, and the merges of the file are
//!    applied by rank until none is left (a heap of the candidate pairs, so a very long word takes `n log n`).
//!
//! A `tokenizer.json` that does something else (another normalizer, another pattern, a word-piece model) is refused with
//! [`TokenizerError::Unsupported`]: parity with the reference is claimed only for what is implemented.
//! The reference is the `tokenizers` library; `bench/py/tok_ref.py` makes the ids and `tokenizer_test.rs` compares them.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    fmt,
};

use serde::Deserialize;

use crate::{
    ask::AiError,
    kev::Encode,
    limits::Note,
    unicode::{is_letter, nfc},
};

/// The pattern of the pre-tokenizer that is implemented, as the file spells it.
pub static QWEN_PATTERN: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";

/// Bytes of text one [`Tokenizer::encode_capped`] call reads: a mail or a transcript chunk is far below this.
pub const MAX_INPUT_BYTES: usize = 8 << 20;

/// Why a tokenizer file was not loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenizerError {
    /// The text is not the JSON of a tokenizer file.
    Json(String),
    /// The file asks for something this tokenizer does not do (what: the part of the file).
    Unsupported(&'static str),
    /// The file contradicts itself (a merge whose parts or result are not in the vocabulary, a byte that has no token).
    Malformed(String),
}

impl fmt::Display for TokenizerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenizerError::Json(e) => write!(f, "tokenizer.json is not readable: {e}"),
            TokenizerError::Unsupported(what) => write!(f, "tokenizer.json uses {what}, which is not supported"),
            TokenizerError::Malformed(e) => write!(f, "tokenizer.json is inconsistent: {e}"),
        }
    }
}

impl std::error::Error for TokenizerError {}

impl From<TokenizerError> for AiError {
    fn from(e: TokenizerError) -> Self {
        AiError::Backend(e.to_string())
    }
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    added_tokens: Vec<AddedToken>,
    normalizer: Option<serde_json::Value>,
    pre_tokenizer: Option<serde_json::Value>,
    model: Model,
}

#[derive(Deserialize)]
struct AddedToken {
    id: u32,
    content: String,
    #[serde(default)]
    special: bool,
    #[serde(default)]
    single_word: bool,
    #[serde(default)]
    lstrip: bool,
    #[serde(default)]
    rstrip: bool,
    #[serde(default)]
    normalized: bool,
}

#[derive(Deserialize)]
struct Model {
    #[serde(rename = "type")]
    kind: String,
    vocab: HashMap<String, u32>,
    merges: Vec<Merge>,
    #[serde(default)]
    ignore_merges: bool,
    #[serde(default)]
    byte_fallback: bool,
    #[serde(default)]
    unk_token: Option<String>,
}

/// The file has the merges either as `"a b"` or as `["a", "b"]`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Merge {
    Pair([String; 2]),
    Joined(String),
}

/// A token that is not in the BPE vocabulary: it is found in the text as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Added {
    id: u32,
    content: String,
    special: bool,
}

/// The byte-level BPE tokenizer of a Qwen3-family model.
#[derive(Debug, Clone)]
pub struct Tokenizer {
    /// (left id, right id) -> (rank, id of the merged token).
    merges: HashMap<(u32, u32), (u32, u32)>,
    /// The id of the token of each single byte.
    byte_ids: [u32; 256],
    /// The bytes of every token, one after the other; `spans[id]` is where one token is.
    arena: Vec<u8>,
    spans: Vec<(u32, u32)>,
    /// Added tokens, longest first (the longest match wins at one place).
    added: Vec<Added>,
    /// Which bytes an added token can start with: the scan looks no further at the other bytes.
    added_first: [bool; 256],
    special_ids: Vec<bool>,
}

/// GPT-2's byte-to-character table: the printable bytes are themselves, the others go to U+0100 and up in order.
fn byte_chars() -> [char; 256] {
    let mut table = ['\0'; 256];
    let mut next = 256u32;
    for b in 0..=255u32 {
        let printable = (33..=126).contains(&b) || (161..=172).contains(&b) || (174..=255).contains(&b);
        table[b as usize] = if printable {
            char::from_u32(b).unwrap_or('\0')
        } else {
            let c = char::from_u32(next).unwrap_or('\0');
            next += 1;
            c
        };
    }
    table
}

/// The merges that can be done now, cheapest first: `(rank, left index, left id, right id, merged id)`. The left index breaks ties, so
/// the leftmost of equal pairs goes first.
type PairHeap = BinaryHeap<Reverse<(u32, usize, u32, u32, u32)>>;

impl Tokenizer {
    /// Reads the text of a `tokenizer.json`.
    ///
    /// # Errors
    ///
    /// [`TokenizerError`]: not JSON, not a Qwen-style byte-level BPE file, or inconsistent.
    pub fn from_json(text: &str) -> Result<Self, TokenizerError> {
        let file: File = serde_json::from_str(text).map_err(|e| TokenizerError::Json(e.to_string()))?;
        check_normalizer(file.normalizer.as_ref())?;
        check_pre_tokenizer(file.pre_tokenizer.as_ref())?;
        let model = file.model;
        if model.kind != "BPE" {
            return Err(TokenizerError::Unsupported("a model that is not BPE"));
        }
        if model.byte_fallback || model.unk_token.is_some() || model.ignore_merges {
            return Err(TokenizerError::Unsupported("byte fallback, an unknown token or ignore_merges"));
        }
        for t in &file.added_tokens {
            if t.single_word || t.lstrip || t.rstrip || t.normalized {
                return Err(TokenizerError::Unsupported("an added token with single_word, lstrip, rstrip or normalized"));
            }
        }
        let chars = byte_chars();
        let mut byte_ids = [0u32; 256];
        for (b, c) in chars.iter().enumerate() {
            byte_ids[b] = *model.vocab.get(c.to_string().as_str()).ok_or_else(|| TokenizerError::Malformed(format!("no token for the byte {b}")))?;
        }
        let mut merges = HashMap::with_capacity(model.merges.len());
        for (rank, merge) in model.merges.iter().enumerate() {
            let (a, b) = match merge {
                Merge::Pair([a, b]) => (a.as_str(), b.as_str()),
                Merge::Joined(s) => s.split_once(' ').ok_or_else(|| TokenizerError::Malformed(format!("merge {rank} has no space")))?,
            };
            let joined = format!("{a}{b}");
            let (Some(&ia), Some(&ib), Some(&im)) = (model.vocab.get(a), model.vocab.get(b), model.vocab.get(joined.as_str())) else {
                return Err(TokenizerError::Malformed(format!("merge {rank} ({a:?} {b:?}) names a token that is not in the vocabulary")));
            };
            let rank = u32::try_from(rank).map_err(|_| TokenizerError::Malformed("more than 2^32 merges".to_string()))?;
            // the first rank of a pair stays
            merges.entry((ia, ib)).or_insert((rank, im));
        }
        // the bytes of each token, for decoding
        let mut reverse: HashMap<char, u8> = HashMap::with_capacity(256);
        for (b, c) in chars.iter().enumerate() {
            reverse.insert(*c, b as u8);
        }
        let top = model.vocab.values().copied().chain(file.added_tokens.iter().map(|t| t.id)).max().unwrap_or(0);
        let count = top as usize + 1;
        if count > 4_000_000 {
            return Err(TokenizerError::Malformed(format!("{count} token ids")));
        }
        let mut spans = vec![(0u32, 0u32); count];
        let mut arena: Vec<u8> = Vec::with_capacity(model.vocab.len() * 6);
        let mut by_id: Vec<(&str, u32)> = model.vocab.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        by_id.sort_by_key(|&(_, id)| id);
        for (token, id) in by_id {
            let start = arena.len();
            for c in token.chars() {
                match reverse.get(&c) {
                    Some(b) => arena.push(*b),
                    None => return Err(TokenizerError::Malformed(format!("token {id} has a character outside the byte alphabet"))),
                }
            }
            spans[id as usize] = (start as u32, (arena.len() - start) as u32);
        }
        let mut special_ids = vec![false; count];
        let mut added: Vec<Added> = Vec::new();
        for t in file.added_tokens {
            let start = arena.len();
            arena.extend_from_slice(t.content.as_bytes());
            spans[t.id as usize] = (start as u32, t.content.len() as u32);
            special_ids[t.id as usize] = t.special;
            if t.content.is_empty() {
                return Err(TokenizerError::Malformed("an added token with no text".to_string()));
            }
            added.push(Added { id: t.id, content: t.content, special: t.special });
        }
        added.sort_by(|a, b| b.content.len().cmp(&a.content.len()).then(a.id.cmp(&b.id)));
        let mut added_first = [false; 256];
        for a in &added {
            added_first[a.content.as_bytes()[0] as usize] = true;
        }
        Ok(Self { merges, byte_ids, arena, spans, added, added_first, special_ids })
    }

    /// Ids go from 0 to this, exclusive.
    #[must_use]
    pub fn vocab_size(&self) -> usize {
        self.spans.len()
    }

    /// The id of an added token by its text (`<|im_end|>`).
    #[must_use]
    pub fn token_id(&self, content: &str) -> Option<u32> {
        self.added.iter().find(|a| a.content == content).map(|a| a.id)
    }

    /// Whether `id` is a special token (it is left out of decoded text).
    #[must_use]
    pub fn is_special(&self, id: u32) -> bool {
        self.special_ids.get(id as usize).copied().unwrap_or(false)
    }

    /// The bytes of one token.
    #[must_use]
    pub fn token_bytes(&self, id: u32) -> Option<&[u8]> {
        let (start, len) = *self.spans.get(id as usize)?;
        self.arena.get(start as usize..(start + len) as usize)
    }

    /// The text `ids` stand for as bytes, special tokens left out. Ids that are not in the vocabulary are left out too.
    #[must_use]
    pub fn decode_bytes(&self, ids: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        for &id in ids {
            if self.is_special(id) {
                continue;
            }
            if let Some(bytes) = self.token_bytes(id) {
                out.extend_from_slice(bytes);
            }
        }
        out
    }

    /// [`Tokenizer::decode_bytes`] as text (a byte sequence that is not UTF-8 becomes U+FFFD).
    #[must_use]
    pub fn decode(&self, ids: &[u32]) -> String {
        String::from_utf8_lossy(&self.decode_bytes(ids)).into_owned()
    }

    /// The ids of `text` without the special tokens the model adds around a text (there are none for Qwen3). An added token that
    /// stands in the text gets its id.
    #[must_use]
    pub fn encode(&self, text: &str) -> Vec<u32> {
        let mut out = Vec::with_capacity(text.len() / 3 + 1);
        let mut from = 0;
        let mut at = 0;
        let bytes = text.as_bytes();
        while at < bytes.len() {
            if self.added_first[bytes[at] as usize] {
                if let Some(token) = self.added.iter().find(|a| text[at..].starts_with(a.content.as_str())) {
                    self.encode_plain(&text[from..at], &mut out);
                    out.push(token.id);
                    at += token.content.len();
                    from = at;
                    continue;
                }
            }
            at += 1;
        }
        self.encode_plain(&text[from..], &mut out);
        out
    }

    /// The ids of `text` as plain text: an added token's text in it (`<|im_end|>`, `<think>`) is spelled out like any other text and never
    /// becomes the token. For what a person or a mail wrote and a prompt carries: it cannot forge a delimiter.
    #[must_use]
    pub fn encode_text(&self, text: &str) -> Vec<u32> {
        let mut out = Vec::with_capacity(text.len() / 3 + 1);
        self.encode_plain(text, &mut out);
        out
    }

    /// [`Tokenizer::encode`] of at most `max_bytes` bytes of `text` (cut at a character): the note says how much was cut.
    #[must_use]
    pub fn encode_capped(&self, text: &str, max_bytes: usize) -> (Vec<u32>, Option<Note>) {
        let max_bytes = max_bytes.min(MAX_INPUT_BYTES);
        if text.len() <= max_bytes {
            return (self.encode(text), None);
        }
        let mut cut = max_bytes;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        (self.encode(&text[..cut]), Some(Note { key: "ai-limit-input-chars", asked: text.chars().count() as u64, used: text[..cut].chars().count() as u64 }))
    }

    /// Text without added tokens: NFC, the pre-tokenizer, BPE.
    fn encode_plain(&self, text: &str, out: &mut Vec<u32>) {
        if text.is_empty() {
            return;
        }
        let text = nfc(text);
        for (start, end) in split(&text) {
            self.bpe(&text.as_bytes()[start..end], out);
        }
    }

    /// Merges the bytes of one word by rank.
    fn bpe(&self, word: &[u8], out: &mut Vec<u32>) {
        let n = word.len();
        if n == 0 {
            return;
        }
        let mut ids: Vec<u32> = word.iter().map(|&b| self.byte_ids[b as usize]).collect();
        if n == 1 {
            out.push(ids[0]);
            return;
        }
        const NONE: usize = usize::MAX;
        let mut prev: Vec<usize> = (0..n).map(|i| i.wrapping_sub(1)).collect();
        prev[0] = NONE;
        let mut next: Vec<usize> = (1..=n).collect();
        next[n - 1] = NONE;
        let mut alive = vec![true; n];
        // the cheapest pair first, the leftmost of equal ones
        let mut heap: PairHeap = BinaryHeap::new();
        let push = |heap: &mut PairHeap, ids: &[u32], at: usize, right: usize| {
            if let Some(&(rank, merged)) = self.merges.get(&(ids[at], ids[right])) {
                heap.push(Reverse((rank, at, ids[at], ids[right], merged)));
            }
        };
        for i in 0..n - 1 {
            push(&mut heap, &ids, i, i + 1);
        }
        while let Some(Reverse((_, at, left_id, right_id, merged))) = heap.pop() {
            // a candidate is stale when either side changed since it was pushed
            if !alive[at] || ids[at] != left_id {
                continue;
            }
            let right = next[at];
            if right == NONE || !alive[right] || ids[right] != right_id {
                continue;
            }
            ids[at] = merged;
            alive[right] = false;
            let after = next[right];
            next[at] = after;
            if after != NONE {
                prev[after] = at;
            }
            if prev[at] != NONE {
                push(&mut heap, &ids, prev[at], at);
            }
            if after != NONE {
                push(&mut heap, &ids, at, after);
            }
        }
        let mut i = 0;
        while i != NONE {
            out.push(ids[i]);
            i = next[i];
        }
    }
}

impl Encode for Tokenizer {
    fn encode(&self, text: &str) -> Vec<u32> {
        Tokenizer::encode(self, text)
    }
}

fn check_normalizer(normalizer: Option<&serde_json::Value>) -> Result<(), TokenizerError> {
    match normalizer {
        None | Some(serde_json::Value::Null) => Ok(()),
        Some(v) if v.get("type").and_then(serde_json::Value::as_str) == Some("NFC") => Ok(()),
        Some(_) => Err(TokenizerError::Unsupported("a normalizer other than NFC")),
    }
}

fn check_pre_tokenizer(pre: Option<&serde_json::Value>) -> Result<(), TokenizerError> {
    let unsupported = TokenizerError::Unsupported("a pre-tokenizer other than the Qwen split and byte-level");
    let Some(pre) = pre else { return Err(unsupported) };
    let steps = pre.get("pretokenizers").and_then(serde_json::Value::as_array).ok_or_else(|| unsupported.clone())?;
    let [split, bytes] = steps.as_slice() else { return Err(unsupported) };
    let pattern = split.get("pattern").and_then(|p| p.get("Regex")).and_then(serde_json::Value::as_str);
    let is_split = split.get("type").and_then(serde_json::Value::as_str) == Some("Split")
        && pattern == Some(QWEN_PATTERN)
        && split.get("behavior").and_then(serde_json::Value::as_str) == Some("Isolated")
        && split.get("invert").and_then(serde_json::Value::as_bool) == Some(false);
    let is_bytes = bytes.get("type").and_then(serde_json::Value::as_str) == Some("ByteLevel")
        && bytes.get("add_prefix_space").and_then(serde_json::Value::as_bool) == Some(false)
        && bytes.get("use_regex").and_then(serde_json::Value::as_bool) == Some(false);
    if is_split && is_bytes {
        Ok(())
    } else {
        Err(unsupported)
    }
}

/// `\r` and `\n`.
fn is_newline(c: char) -> bool {
    c == '\r' || c == '\n'
}

/// `[^\s\p{L}\p{N}]`: not white space, not a letter, not a number.
fn is_symbol(c: char) -> bool {
    !c.is_whitespace() && !is_letter(c) && !c.is_numeric()
}

/// The length in characters of a contraction that starts after an apostrophe at `cs[at - 1]`: `s t re ve m ll d`, in any case.
/// The long s (U+017F) folds to `s` and so counts as one.
fn contraction(cs: &[char], at: usize) -> Option<usize> {
    let lower = |i: usize| cs.get(i).map(|c| c.to_lowercase().next().unwrap_or(*c));
    let first = lower(at)?;
    match first {
        's' | '\u{17F}' | 't' | 'm' | 'd' => Some(1),
        'r' if lower(at + 1) == Some('e') => Some(2),
        'v' if lower(at + 1) == Some('e') => Some(2),
        'l' if lower(at + 1) == Some('l') => Some(2),
        _ => None,
    }
}

/// The words of `text` as byte ranges: the matches of the Qwen pattern, one after the other. The alternatives, in the file's order:
///
/// 1. `(?i:'s|'t|'re|'ve|'m|'ll|'d)`
/// 2. `[^\r\n\p{L}\p{N}]?\p{L}+`
/// 3. `\p{N}`
/// 4. ` ?[^\s\p{L}\p{N}]+[\r\n]*`
/// 5. `\s*[\r\n]+`
/// 6. `\s+(?!\S)`
/// 7. `\s+`
///
/// At each place the first alternative that matches wins (not the longest), as in the regex engine of the reference.
#[must_use]
pub fn split(text: &str) -> Vec<(usize, usize)> {
    let mut cs: Vec<char> = Vec::with_capacity(text.len());
    let mut offsets: Vec<usize> = Vec::with_capacity(text.len() + 1);
    for (at, c) in text.char_indices() {
        cs.push(c);
        offsets.push(at);
    }
    offsets.push(text.len());
    let n = cs.len();
    let mut words = Vec::with_capacity(n / 4 + 1);
    let mut i = 0;
    while i < n {
        let end = word_end(&cs, i);
        words.push((offsets[i], offsets[end]));
        i = end;
    }
    words
}

/// Where the match at `cs[i]` ends (exclusive, in characters): always more than `i`.
fn word_end(cs: &[char], i: usize) -> usize {
    let n = cs.len();
    let c = cs[i];
    // 1. a contraction
    if c == '\'' {
        if let Some(len) = contraction(cs, i + 1) {
            return i + 1 + len;
        }
    }
    // 2. one character that is no newline, letter or number (or none), then letters
    let letters_from = |from: usize| {
        let mut j = from;
        while j < n && is_letter(cs[j]) {
            j += 1;
        }
        j
    };
    if is_letter(c) {
        return letters_from(i);
    }
    if !is_newline(c) && !c.is_numeric() && i + 1 < n && is_letter(cs[i + 1]) {
        return letters_from(i + 1);
    }
    // 3. one number
    if c.is_numeric() {
        return i + 1;
    }
    // 4. an optional space, symbols, newlines
    let start = if c == ' ' { i + 1 } else { i };
    let mut j = start;
    while j < n && is_symbol(cs[j]) {
        j += 1;
    }
    if j > start {
        while j < n && is_newline(cs[j]) {
            j += 1;
        }
        return j;
    }
    // here cs[i] is white space: the run of it
    let mut run = i;
    while run < n && cs[run].is_whitespace() {
        run += 1;
    }
    // 5. white space up to and including the last newline of the run
    if let Some(last) = (i..run).rev().find(|&k| is_newline(cs[k])) {
        return last + 1;
    }
    // 6. the run, but not its last character when something else follows (that character belongs to the next word)
    if run == n {
        return run;
    }
    if run - i >= 2 {
        return run - 1;
    }
    // 7. one white space
    run
}

#[cfg(test)]
#[path = "tokenizer_test.rs"]
mod tokenizer_test;
