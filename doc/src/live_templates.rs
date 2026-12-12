//! Templates and stylesheets are `include_str!`-compiled into the binary so a
//! production deploy is self-contained and reproducible from one artifact.
//! While iterating on the site's texts that is the wrong trade: every edit to
//! `doc/templates/index.template.html` cost a five-minute rebuild of azul-doc
//! before a 35-second deploy could show it.
//!
//! In a `deploy debug` run the deploy switches this module to *live* mode,
//! and every site that used to read the compiled-in copy asks [`get`]
//! instead, which returns the current file under `doc/templates/` when it
//! can be read and the compiled-in copy otherwise. Production deploys never
//! enable live mode, so CI output is unaffected.
//!
//! The files are looked up from the working directory, which the tool sets
//! to `doc/` of the checkout it operates on (see `resolve_project_root` in
//! `main.rs`). So the same binary, built on another machine, shows the
//! wording of the checkout it is started in. The data files of the site
//! (`site_map.toml`, `product_pages.toml`, ...) are read the same way through
//! [`data`].

use std::{
    borrow::Cow,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

static LIVE: AtomicBool = AtomicBool::new(false);

/// `doc/templates`, as seen from the working directory (`doc/`). This used to
/// be a path baked in at compile time, which names a folder of the machine
/// that built the tool.
const TEMPLATE_DIR: &str = "templates";

/// `doc/`, as seen from the working directory.
const DOC_DIR: &str = ".";

/// Switch to reading templates from disk (debug deploys only).
pub fn enable() {
    LIVE.store(true, Ordering::Relaxed);
}

/// True once [`enable`] has run.
pub fn is_live() -> bool {
    LIVE.load(Ordering::Relaxed)
}

/// The template `name` (a file name under `doc/templates/`): the on-disk
/// file in live mode, the compiled-in `compiled` copy otherwise. A read error
/// in live mode is reported once per call and falls back to `compiled`, so a
/// renamed or missing file degrades to the compiled behaviour instead of
/// aborting the deploy.
///
/// A stylesheet that writes a list of declarations once and uses it twice
/// (see [`crate::css_palette`]) is returned with the list written out.
pub fn get(name: &str, compiled: &'static str) -> Cow<'static, str> {
    let text = if is_live() {
        read_from(Path::new(TEMPLATE_DIR), name, compiled)
    } else {
        Cow::Borrowed(compiled)
    };
    if !name.ends_with(".css") {
        return text;
    }
    match crate::css_palette::expand(&text) {
        Ok(Some(written_out)) => Cow::Owned(written_out),
        Ok(None) => text,
        Err(e) => panic!("{name} has a wrong palette marker, {e}"),
    }
}

/// The template `name` (a literal: a file name under `doc/templates/`) read through [`get`]. The name is written once. The
/// compiled-in copy is the file of that name, read when the tool is built.
macro_rules! template {
    ($name:literal) => {
        $crate::live_templates::get($name, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/templates/", $name)))
    };
}
pub(crate) use template;

/// The templates `names` (literals, as for [`template!`]) joined through [`join`], in the order given.
macro_rules! templates_joined {
    ($($name:literal),+ $(,)?) => {
        $crate::live_templates::join(&[$(($name, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/templates/", $name)))),+])
    };
}
pub(crate) use templates_joined;

/// A data file of the site, `rel` being its path under `doc/` (for example
/// `site_map.toml` or `storage_pages/storage_server.toml`): the on-disk file
/// in live mode, the compiled-in copy otherwise. The same rules as [`get`].
pub fn data(rel: &str, compiled: &'static str) -> Cow<'static, str> {
    if is_live() {
        return read_from(Path::new(DOC_DIR), rel, compiled);
    }
    Cow::Borrowed(compiled)
}

/// Reads the text of a data file as TOML into `C`, and hands the value to `check`, which lists what
/// is wrong with it. A text that is no TOML of that shape is one problem, `not readable: ...`. A
/// value with no problem goes through `into`, which takes the part of it that the caller wants.
pub fn parse_checked<C, T>(
    text: &str,
    check: impl FnOnce(&C) -> Vec<String>,
    into: impl FnOnce(C) -> T,
) -> Result<T, Vec<String>>
where
    C: serde::de::DeserializeOwned,
{
    let content: C = toml::from_str(text).map_err(|e| vec![format!("not readable: {e}")])?;
    let problems = check(&content);
    if problems.is_empty() {
        Ok(into(content))
    } else {
        Err(problems)
    }
}

/// The data file `rel` (its path under `doc/`) read through [`data`] and `parse`. A file that is not
/// valid stops the program with its problems, one on each line: a test keeps the compiled-in file
/// valid.
pub fn load_data<T>(
    rel: &str,
    compiled: &'static str,
    parse: impl FnOnce(&str) -> Result<T, Vec<String>>,
) -> T {
    parse(&data(rel, compiled)).unwrap_or_else(|problems| {
        panic!("doc/{rel} is not valid:\n  {}", problems.join("\n  "))
    })
}

/// The file `name` under `dir`, or `compiled` with a line on stderr when it
/// cannot be read.
fn read_from(dir: &Path, name: &str, compiled: &'static str) -> Cow<'static, str> {
    let path = dir.join(name);
    match std::fs::read_to_string(&path) {
        Ok(s) => Cow::Owned(s),
        Err(e) => {
            eprintln!(
                "[live-templates] cannot read {}: {e} - using the compiled-in copy",
                path.display()
            );
            Cow::Borrowed(compiled)
        }
    }
}

/// Concatenation of several templates (the page-family stylesheets are
/// served as one `<style>` block), each resolved through [`get`].
pub fn join(parts: &[(&str, &'static str)]) -> String {
    let mut out = String::new();
    for (name, compiled) in parts {
        out.push_str(&get(name, compiled));
    }
    out
}

#[cfg(test)]
#[path = "live_templates_test.rs"]
mod live_templates_test;
