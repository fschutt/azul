//! `AZ_BACKEND=target/MyApp.sdt`: which value asks for a file, and where it goes.

use std::path::{Path, PathBuf};

/// The file that the program writes instead of opening a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// `target/MyApp.sdt`
    pub file: PathBuf,
    /// `MyApp`
    pub name: String,
}

/// Reads the value of `AZ_BACKEND`. `None` for a value that asks for something else.
#[must_use]
pub fn target(backend: Option<&str>) -> Option<Target> {
    let value = backend?.trim();
    let lower = value.to_ascii_lowercase();
    if !lower.ends_with(".sdt") || lower.contains("://") {
        return None;
    }
    let file = PathBuf::from(value);
    let stem = file.file_stem()?.to_str()?;
    Some(Target { name: name_of(stem), file })
}

/// The name of the app: letters, digits, `-` and `_`, as the package takes it.
fn name_of(stem: &str) -> String {
    let plain: String = stem.chars().take(64).map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let plain = plain.trim_matches(['-', '_']).to_string();
    if plain.is_empty() {
        "App".to_string()
    } else {
        plain
    }
}

impl Target {
    /// The folder of the file.
    #[must_use]
    pub fn folder(&self) -> &Path {
        match self.file.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        }
    }

    /// The folder of the site, for a computer that does not sign: `target/MyApp.sdt.folder`.
    #[must_use]
    pub fn site(&self) -> PathBuf {
        let mut name = self.file.file_name().unwrap_or_default().to_os_string();
        name.push(".folder");
        self.folder().join(name)
    }

    /// The host to write when nobody named one: the id of the app read backwards (`org.example.notes` is `notes.example.org`), else a name
    /// that every browser takes for this computer.
    #[must_use]
    pub fn host(&self, app_id: &str) -> String {
        let parts: Vec<&str> = app_id.split('.').collect();
        let label = |part: &&str| !part.is_empty() && part.len() <= 63 && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !part.starts_with('-') && !part.ends_with('-');
        if parts.len() >= 3 && parts.iter().all(label) && parts[0].bytes().all(|b| b.is_ascii_alphabetic()) {
            return parts.iter().rev().map(|part| part.to_ascii_lowercase()).collect::<Vec<_>>().join(".");
        }
        let name = self.name.to_ascii_lowercase().replace('_', "-");
        format!("{}.localhost", name.trim_matches('-'))
    }
}
