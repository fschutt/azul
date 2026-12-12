//! Default values for the fields of the data files of the site, for `#[serde(default = "...")]`.

/// `true`: a flag that is on unless the file says otherwise.
pub fn yes() -> bool {
    true
}

#[cfg(test)]
#[path = "serde_defaults_test.rs"]
mod serde_defaults_test;
