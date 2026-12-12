//! The caps. Every input has one: a file, a line, the nesting, the items of a file, the files of a
//! root, the results of a query. A cap that is hit is reported as a `Note` (see `model`), never a
//! crash. The defaults are the numbers of the brief; `Options` can change the file size and the
//! number of files, and a settings page of the app can show them.

/// The largest file the index reads (bytes). Bigger files are left out and reported.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// The longest line the scanner reads (bytes). The rest of a longer line is one junk token.
pub const DEFAULT_MAX_LINE_BYTES: u32 = 64 * 1024;
/// The deepest nesting of items and blocks the scanner follows. Deeper groups are skipped.
pub const DEFAULT_MAX_DEPTH: u32 = 256;
/// The most items one file adds (fields and variants count).
pub const DEFAULT_MAX_ITEMS_PER_FILE: u32 = 200_000;
/// The most tokens the lexer keeps of one file.
pub const DEFAULT_MAX_TOKENS: u32 = 2_000_000;
/// The most files one root indexes.
pub const DEFAULT_MAX_FILES_PER_ROOT: u32 = 400_000;
/// The most leaves one `use` tree flattens into.
pub const DEFAULT_MAX_USE_LEAVES: u32 = 4096;
/// The longest path (bytes) the index looks at.
pub const DEFAULT_MAX_PATH_BYTES: usize = 4096;
/// The most results any query returns, whatever the caller asks for.
pub const MAX_QUERY_RESULTS: usize = 5000;
/// The text of unsaved buffers the index keeps for its queries, per root. A buffer over it is
/// scanned but its text is not kept (`Note::OverlayTextDropped`); queries then read the file on disk.
pub const MAX_OVERLAY_BYTES: usize = 64 << 20;
/// The deepest directory nesting the walker follows.
pub const MAX_DIR_DEPTH: u32 = 64;

/// The limits the scanner works under. A copy sits in `Options`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_file_bytes: u64,
    pub max_line_bytes: u32,
    pub max_depth: u32,
    pub max_items_per_file: u32,
    pub max_tokens: u32,
    pub max_use_leaves: u32,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            max_depth: DEFAULT_MAX_DEPTH,
            max_items_per_file: DEFAULT_MAX_ITEMS_PER_FILE,
            max_tokens: DEFAULT_MAX_TOKENS,
            max_use_leaves: DEFAULT_MAX_USE_LEAVES,
        }
    }
}
