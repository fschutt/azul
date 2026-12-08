//! The feature blocks of the Storage Server page.
//!
//! The words and the pictures of every block are in `doc/storage_pages/storage_server.toml`. This
//! module reads the file, checks it and turns every block into a feature of the product page.

use crate::docgen::product_page::{Feature, Image, ITEMS_MAX, ITEM_WORDS_MAX};
use serde_derive::Deserialize;

/// The content file, compiled into the binary.
pub static CONTENT: &str = include_str!("../../../storage_pages/storage_server.toml");

/// The content file as the generator reads it: the file of the checkout in live mode, the compiled-in
/// copy otherwise.
pub fn content_text() -> std::borrow::Cow<'static, str> {
    crate::live_templates::data("storage_pages/storage_server.toml", CONTENT)
}

/// The folder of the pictures on the site, below the root.
pub const IMAGE_DIR: &str = "storage-pages/img";

/// A picture of AzCtl. The file is in `doc/storage_pages/img/`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    pub file: String,
    pub alt: String,
    pub width: u32,
    pub height: u32,
}

/// One feature block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub name: String,
    /// One or two short sentences.
    pub text: String,
    /// A compact list under the text: at most [`ITEMS_MAX`] lines of at most [`ITEM_WORDS_MAX`]
    /// words.
    #[serde(default)]
    pub items: Vec<String>,
    /// One or two words beside the heading, for example `Preliminary`.
    #[serde(default)]
    pub flag: Option<String>,
    /// Absent for a feature AzCtl shows today, `planned` for one that is not built.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub image: Option<Picture>,
}

/// The whole content file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Content {
    /// Where the downloadable files are (see `downloads.rs`).
    #[serde(default)]
    pub downloads: Option<super::downloads::Settings>,
    /// The download buttons, in the order they are shown.
    #[serde(default, rename = "download")]
    pub download: Vec<super::downloads::Download>,
    #[serde(default, rename = "feature")]
    pub features: Vec<Block>,
}

impl Content {
    /// Reads and checks the content file.
    pub fn parse(text: &str) -> Result<Content, String> {
        let content: Content =
            toml::from_str(text).map_err(|e| format!("storage_server.toml is not readable: {e}"))?;
        let problems = content.problems();
        if problems.is_empty() {
            Ok(content)
        } else {
            Err(format!("storage_server.toml:\n  {}", problems.join("\n  ")))
        }
    }

    /// Everything that is wrong with the file.
    pub fn problems(&self) -> Vec<String> {
        let mut out = super::downloads::problems(&self.downloads, &self.download);
        if self.features.is_empty() {
            out.push("there is no feature".to_string());
        }
        let mut names: Vec<&str> = Vec::new();
        for f in &self.features {
            let what = format!("`{}`", f.name);
            if f.name.trim().is_empty() || f.text.trim().is_empty() {
                out.push(format!("{what}: a feature needs a name and a sentence"));
            }
            if names.contains(&f.name.as_str()) {
                out.push(format!("{what} is listed twice"));
            }
            names.push(&f.name);
            if f.text.split(". ").count() > 2 || f.text.split_whitespace().count() > 40 {
                out.push(format!("{what}: at most two sentences and 40 words"));
            }
            if f.items.len() > ITEMS_MAX {
                out.push(format!("{what}: at most {ITEMS_MAX} items"));
            }
            for item in &f.items {
                if item.trim().is_empty() || item.split_whitespace().count() > ITEM_WORDS_MAX {
                    out.push(format!(
                        "{what}: an item is one line of at most {ITEM_WORDS_MAX} words"
                    ));
                }
            }
            if let Some(flag) = &f.flag {
                if flag.trim().is_empty() || flag.split_whitespace().count() > 2 {
                    out.push(format!("{what}: the flag is one or two words"));
                }
            }
            match f.status.as_deref() {
                None | Some("planned") => {}
                Some(other) => out.push(format!("{what}: the status `{other}`; use `planned` or nothing")),
            }
            if let Some(img) = &f.image {
                if img.alt.trim().is_empty() || img.width == 0 || img.height == 0 {
                    out.push(format!("{what}: the picture needs an alt text and a size"));
                }
            }
        }
        out
    }

    /// The blocks as features of a product page.
    pub fn features(&self) -> Vec<Feature> {
        self.features
            .iter()
            .map(|b| Feature {
                name: b.name.clone(),
                text: b.text.clone(),
                items: b.items.clone(),
                flag: b.flag.clone(),
                status: b.status.clone(),
                image: b.image.as_ref().map(|i| Image {
                    src: format!("/{IMAGE_DIR}/{}", i.file),
                    alt: i.alt.clone(),
                    width: i.width,
                    height: i.height,
                }),
                code: None,
            })
            .collect()
    }
}
