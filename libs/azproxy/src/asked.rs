//! What several visitors of a site ask for, as its server wrote it down ([`crate::kept::asked`]): what the owner reads of it.

use std::path::Path;

use azdrive_cli::tools::perm;
use serde_json::Value;

const MOST_FILE: u64 = 256 * 1024;

/// The lines for a person, of what [`crate::kept::asked::MostAsked::to_json`] wrote.
#[must_use]
pub fn lines(of: &Value) -> Vec<String> {
    let rows = |key: &str| of[key].as_array().cloned().unwrap_or_default();
    let visitors = |row: &Value| row["visitors"].as_u64().unwrap_or(0);
    let mut out: Vec<String> = rows("pages")
        .iter()
        .map(|row| {
            let from = if row["from"] == "memory" { "from memory".to_string() } else { format!("from the app: {}", row["words"].as_str().unwrap_or("not known")) };
            format!("{} ({} visitors), {from}", row["page"].as_str().unwrap_or(""), visitors(row))
        })
        .collect();
    out.extend(rows("cookies").iter().map(|row| format!("{} visitors come with the cookie {} and get every page from the app", visitors(row), row["name"].as_str().unwrap_or(""))));
    out
}

/// What the running server wrote last; `None` when it wrote nothing yet.
#[must_use]
pub fn load(file: &Path) -> Option<Value> {
    serde_json::from_slice::<Value>(&perm::read_capped(file, MOST_FILE).ok()?).ok().filter(Value::is_object)
}
