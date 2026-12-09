//! The session: what was open when AzCode was last used, kept in the settings (`session`) and opened again at
//! the next start that names no folder or file of its own - the folder, the files in their tabs' order, the
//! caret of each, the tab in front. Plain Rust over the text; the window's side of it is
//! [`crate::commands::restore_session`] and [`crate::commands::keep_session`].

/// The settings value that keeps the session (a JSON object).
pub const SESSION_KEY: &str = "session";

/// The most files a session keeps (the first ones; the rest are not opened again).
pub const MAX_FILES: usize = 60;

/// One file of the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Where the file is on disk.
    pub path: String,
    /// The caret's line (counted from 0) and byte column in it.
    pub line: usize,
    pub column: usize,
}

/// What was open.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Session {
    /// The workspace's folder, when one was open.
    pub folder: Option<String>,
    /// The files, in the order of their tabs.
    pub files: Vec<Entry>,
    /// The tab in front: an index into `files`.
    pub active: usize,
}

impl Session {
    /// Whether nothing was open (there is nothing to open again).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.folder.is_none() && self.files.is_empty()
    }

    /// The session as the settings keep it.
    #[must_use]
    pub fn to_json(&self) -> String {
        let files: Vec<serde_json::Value> = self
            .files
            .iter()
            .take(MAX_FILES)
            .map(|e| serde_json::json!({ "path": e.path, "line": e.line, "column": e.column }))
            .collect();
        serde_json::json!({ "folder": self.folder, "files": files, "active": self.active }).to_string()
    }

    /// The session a settings value holds; `None` for text that is not one. Entries that are not a path with
    /// a place are left out, and no more than [`MAX_FILES`] are read.
    #[must_use]
    pub fn from_json(text: &str) -> Option<Session> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let object = value.as_object()?;
        let folder = object.get("folder").and_then(|f| f.as_str()).filter(|f| !f.is_empty()).map(str::to_string);
        let number = |v: Option<&serde_json::Value>| v.and_then(serde_json::Value::as_u64).and_then(|n| usize::try_from(n).ok());
        let files: Vec<Entry> = object
            .get("files")
            .and_then(|f| f.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|item| {
                        let path = item.get("path")?.as_str().filter(|p| !p.is_empty())?.to_string();
                        Some(Entry {
                            path,
                            line: number(item.get("line")).unwrap_or(0),
                            column: number(item.get("column")).unwrap_or(0),
                        })
                    })
                    .take(MAX_FILES)
                    .collect()
            })
            .unwrap_or_default();
        let active = number(object.get("active")).unwrap_or(0).min(files.len().saturating_sub(1));
        Some(Session { folder, files, active })
    }
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
